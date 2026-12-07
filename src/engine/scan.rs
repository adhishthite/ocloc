//! Parallel filesystem scan: traversal, filtering, single-open reads, and dense per-worker
//! aggregation into a [`ScanReport`].

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use ignore::overrides::OverrideBuilder;
use ignore::{DirEntry, WalkBuilder, WalkState};
use ocloc_core::{
    Counts, DirClassFlags, EmbeddedMode, FileClass, FileReport, LangId, PathProbe, Registry,
    ScanOptions, StreamingScanner, is_binary, scan_text_bytes,
};
#[cfg(all(feature = "git", unix))]
use ocloc_git::blobs::{BlobReader, WorktreeBlobs};
use thread_local::ThreadLocal;
use xxhash_rust::xxh3::{Xxh3, xxh3_64};

#[cfg(not(all(feature = "git", unix)))]
use self::no_blobs::{BlobReader, WorktreeBlobs};

use super::{SortBy, TokenMode, sort_files, sort_languages};
use crate::report::{
    ChildLangSummary, ClassSummary, FileEntry, HiddenSummary, LangSummary, SCHEMA_VERSION,
    ScanReport, ScanStats, TotalsSummary,
};

/// First read size, and the per-worker buffer size kept between files.
const CHUNK: usize = 64 * 1024;
/// Files larger than this are streamed in `CHUNK` pieces instead of read whole.
const WHOLE_MAX: u64 = 1024 * 1024;
/// A worker buffer that grew past this is shrunk back to `CHUNK` after use.
const SHRINK_ABOVE: usize = 256 * 1024;
/// Version-control metadata directories that are never walked.
const VCS_DIRS: [&str; 4] = [".git", ".hg", ".svn", ".jj"];
/// Descriptors kept free for the process itself: standard streams, an output file, and
/// inherited descriptors (persistent Git pack handles are budgeted separately).
const RESERVED_FDS: u64 = 32;

/// Which descriptor-hungry shortcuts a scan may use. A plain walk keeps one descriptor per
/// thread: the directory it lists, or the file it reads. Scanning inline keeps a file open
/// beside a directory listing (two), and a cached directory for sibling opens adds a third.
/// With a low descriptor limit these would fail files that a plain walk reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FdPlan {
    inline: bool,
    /// Only read on Unix.
    #[cfg_attr(not(unix), allow(dead_code))]
    sibling_open: bool,
}

impl FdPlan {
    /// `limit` is the soft limit on open descriptors, `None` for no limit.
    fn for_limit(limit: Option<u64>, threads: usize) -> Self {
        let fits =
            |per_thread: u64| limit.is_none_or(|l| l >= per_thread * threads as u64 + RESERVED_FDS);
        Self {
            inline: fits(2),
            sibling_open: fits(3),
        }
    }

    fn detect(threads: usize) -> Self {
        Self::for_limit(descriptor_limit(), threads)
    }
}

#[cfg(unix)]
fn descriptor_limit() -> Option<u64> {
    rustix::process::getrlimit(rustix::process::Resource::Nofile).current
}

#[cfg(not(unix))]
fn descriptor_limit() -> Option<u64> {
    None
}

/// Everything a scan needs. Language filters are resolved ids, not names.
#[derive(Debug, Clone, Default)]
pub struct ScanConfig {
    /// Inputs; `-` reads stdin. Empty means `.`.
    pub paths: Vec<PathBuf>,
    pub ext: Vec<String>,
    pub langs: Vec<LangId>,
    pub exclude_langs: Vec<LangId>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub ignore_files: Vec<PathBuf>,
    pub hidden: bool,
    pub no_ignore: bool,
    pub follow_symlinks: bool,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub skip_empty: bool,
    /// Do not descend into vendored directories (`node_modules`, `vendor`, ...) below a
    /// scan root. Their files are never listed, opened, or read. A root itself is always
    /// scanned, even when its own name is a vendored name.
    pub skip_vendored: bool,
    pub dedup: bool,
    /// Walker threads; 0 = available parallelism.
    pub threads: usize,
    /// `compute_tokens` is derived from `tokens`; set the other fields here.
    pub scan: ScanOptions,
    pub tokens: Option<TokenMode>,
    pub tokens_budget: Option<u64>,
    pub include_all_classes: bool,
    /// Fill `ScanReport::by_file`.
    pub collect_files: bool,
    pub sort: SortBy,
    pub verbose: bool,
    /// Read unmodified tracked files from Git packs instead of opening them (same bytes,
    /// no per-file `open`). `None` = the `OCLOC_GIT_OBJECTS` variable (`0` or `1`), else
    /// on for macOS, where `open` dominates a scan.
    pub git_objects: Option<bool>,
}

impl ScanConfig {
    fn resolved_threads(&self) -> usize {
        if self.threads > 0 {
            return self.threads.clamp(1, 256);
        }
        std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(1, 256)
    }

    fn scan_options(&self) -> ScanOptions {
        ScanOptions {
            compute_tokens: self.tokens == Some(TokenMode::Fast),
            ..self.scan
        }
    }

    fn git_objects_enabled(&self) -> bool {
        self.git_objects
            .unwrap_or_else(|| match std::env::var("OCLOC_GIT_OBJECTS").as_deref() {
                Ok("0") => false,
                Ok("1") => true,
                // Elsewhere `open` is cheap, and inflating a blob costs more than reading
                // the file.
                _ => cfg!(target_os = "macos"),
            })
    }
}

/// Read-only state shared by all workers. It owns its inputs because the walker's entry
/// filter must be `'static`.
struct Ctx {
    cfg: ScanConfig,
    reg: Registry,
    opts: ScanOptions,
    /// Lowercased `--ext` values without leading dots.
    ext: HashSet<String>,
    /// Indexed by `LangId`; `None` = all languages allowed.
    lang_ok: Option<Vec<bool>>,
    exact: Option<TokenMode>,
    /// Per walked directory root, in `Roots` order: its unmodified tracked files, readable
    /// from Git packs. Empty when pack reads are off.
    blobs: Vec<Option<WorktreeBlobs>>,
    fds: FdPlan,
}

impl Ctx {
    fn new(cfg: &ScanConfig, reg: &Registry) -> Self {
        let lang_ok = (!cfg.langs.is_empty() || !cfg.exclude_langs.is_empty()).then(|| {
            let mut ok = vec![cfg.langs.is_empty(); reg.len()];
            for l in &cfg.langs {
                if let Some(v) = ok.get_mut(l.0 as usize) {
                    *v = true;
                }
            }
            for l in &cfg.exclude_langs {
                if let Some(v) = ok.get_mut(l.0 as usize) {
                    *v = false;
                }
            }
            ok
        });
        Self {
            cfg: cfg.clone(),
            reg: reg.clone(),
            opts: cfg.scan_options(),
            ext: cfg
                .ext
                .iter()
                .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                .collect(),
            lang_ok,
            exact: cfg.tokens.filter(|t| t.is_exact()),
            blobs: Vec::new(),
            fds: FdPlan::detect(cfg.resolved_threads()),
        }
    }

    fn lang_allowed(&self, id: LangId) -> bool {
        self.lang_ok
            .as_ref()
            .is_none_or(|ok| ok.get(id.0 as usize).copied().unwrap_or(false))
    }

    fn ext_allowed(&self, path: &Path) -> bool {
        if self.ext.is_empty() {
            return true;
        }
        let mut buf = [0u8; 32];
        let Some(ext) = path.extension().map(|e| e.as_encoded_bytes()) else {
            return false;
        };
        let Some(dst) = buf.get_mut(..ext.len()) else {
            return false;
        };
        for (d, s) in dst.iter_mut().zip(ext) {
            *d = s.to_ascii_lowercase();
        }
        std::str::from_utf8(dst).is_ok_and(|e| self.ext.contains(e))
    }
}

/// Totals for one `(language, class)` cell.
#[derive(Debug, Clone, Default)]
struct Accum {
    files: u64,
    counts: Counts,
    bytes: u64,
    tokens: u64,
    complexity: u64,
    /// Nested embedded-language lines (already included in `counts`).
    children: Vec<(LangId, Counts)>,
}

impl Accum {
    fn merge(&mut self, o: &Accum) {
        self.files += o.files;
        self.counts.merge(&o.counts);
        self.bytes += o.bytes;
        self.tokens += o.tokens;
        self.complexity += o.complexity;
        for (l, c) in &o.children {
            merge_child(&mut self.children, *l, c);
        }
    }
}

fn merge_child(children: &mut Vec<(LangId, Counts)>, lang: LangId, c: &Counts) {
    match children.iter_mut().find(|(l, _)| *l == lang) {
        Some((_, acc)) => acc.merge(c),
        None => children.push((lang, *c)),
    }
}

/// Candidate retained for deterministic post-walk deduplication when `--dedup` is enabled.
struct DedupCandidate {
    key: Option<(u64, u64)>,
    lang: LangId,
    class: FileClass,
    report: FileReport,
    path: PathBuf,
}

/// One worker's results, merged once at the end.
#[derive(Default)]
struct Partial {
    /// Dense table indexed by `lang * FileClass::COUNT + class`.
    acc: Vec<Accum>,
    hidden: HiddenSummary,
    stats: ScanStats,
    files: Vec<FileEntry>,
    dedup: Vec<DedupCandidate>,
}

impl Partial {
    fn new(n_langs: usize) -> Self {
        Self {
            acc: vec![Accum::default(); n_langs * FileClass::COUNT],
            ..Default::default()
        }
    }

    fn merge(&mut self, o: Partial) {
        for (a, b) in self.acc.iter_mut().zip(&o.acc) {
            if b.files > 0 || b.counts.lines() > 0 {
                a.merge(b);
            }
        }
        let (h, oh) = (&mut self.hidden, &o.hidden);
        h.binary_files += oh.binary_files;
        h.empty_files += oh.empty_files;
        h.duplicate_files += oh.duplicate_files;
        h.errored_files += oh.errored_files;
        let (s, os) = (&mut self.stats, &o.stats);
        s.files_visited += os.files_visited;
        s.files_analyzed += os.files_analyzed;
        s.files_ignored += os.files_ignored;
        s.files_empty += os.files_empty;
        s.files_binary += os.files_binary;
        s.files_duplicate += os.files_duplicate;
        s.files_errored += os.files_errored;
        self.files.extend(o.files);
        self.dedup.extend(o.dedup);
    }

    fn error(&mut self, verbose: bool, what: &dyn std::fmt::Display) {
        self.hidden.errored_files += 1;
        self.stats.files_errored += 1;
        if verbose {
            eprintln!("ocloc: {what}");
        }
    }

    fn ignored(&mut self) {
        self.stats.files_ignored += 1;
    }
}

/// Language and class settled from a file's leading bytes.
struct Picked {
    lang: LangId,
    class: FileClass,
}

impl Picked {
    /// A file already classified as vendored, generated, or minified keeps that class
    /// whatever its content says, so the scanner can skip its own minification test.
    fn check_minify(&self) -> bool {
        !matches!(
            self.class,
            FileClass::Vendored | FileClass::Generated | FileClass::Minified
        )
    }
}

/// Per-thread scanner with reusable buffers.
struct Worker {
    /// Read buffer. Kept at `CHUNK` bytes between files.
    buf: Vec<u8>,
    blob_reader: BlobReader,
    /// Parent of the previous file, and a descriptor for it once a second sibling follows.
    #[cfg(unix)]
    directory: (PathBuf, Option<File>),
    /// Parent of the previous file (relative to its root) and its class flags.
    flags: (Vec<u8>, DirClassFlags),
    part: Partial,
}

impl Worker {
    fn new(ctx: &Ctx) -> Self {
        Self {
            buf: vec![0; CHUNK],
            blob_reader: BlobReader::default(),
            #[cfg(unix)]
            directory: Default::default(),
            flags: Default::default(),
            part: Partial::new(ctx.reg.len()),
        }
    }

    /// Scans one regular file. `rel` is relative to its scan root (used for
    /// classification); `path` is how it is opened and reported. `blobs` can supply the
    /// content of an unmodified tracked file; its paths are relative to the same root.
    fn file(&mut self, ctx: &Ctx, path: &Path, rel: &Path, blobs: Option<&WorktreeBlobs>) {
        self.part.stats.files_visited += 1;
        if !ctx.ext_allowed(path) {
            return self.part.ignored();
        }
        let probe = ctx.reg.probe_path(path);
        if let PathProbe::Matched(id) = probe
            && !ctx.lang_allowed(id)
        {
            return self.part.ignored();
        }
        if ctx.cfg.min_size.is_some() || ctx.cfg.max_size.is_some() {
            match std::fs::metadata(path) {
                Ok(m) => {
                    let len = m.len();
                    if ctx.cfg.min_size.is_some_and(|min| len < min)
                        || ctx.cfg.max_size.is_some_and(|max| len > max)
                    {
                        return self.part.ignored();
                    }
                }
                Err(e) => return self.part.error(ctx.cfg.verbose, &PathErr(path, &e)),
            }
        }
        if let Some(blobs) = blobs
            && self.scan_blob(ctx, blobs, path, rel, probe).is_some()
        {
            return;
        }
        if let Err(e) = self.read_and_scan(ctx, path, rel, probe) {
            self.part.error(ctx.cfg.verbose, &PathErr(path, &e));
        }
    }

    /// Ancestor-directory class flags of a file in `parent`, reused for consecutive files of
    /// one directory.
    fn dir_flags(&mut self, parent: &Path) -> DirClassFlags {
        let key = parent.as_os_str().as_encoded_bytes();
        if self.flags.0 != key {
            self.flags.0.clear();
            self.flags.0.extend_from_slice(key);
            self.flags.1 = parent
                .components()
                .fold(DirClassFlags::default(), |flags, c| match c {
                    Component::Normal(name) => flags.enter_dir(name),
                    _ => flags,
                });
        }
        self.flags.1
    }

    /// Inspects the first `n` bytes of the file (in `buf`): counts an empty or binary file,
    /// then settles language and class. `None` means the file is finished.
    ///
    /// Every unresolved path gets full content detection: unknown extensions and
    /// extensionless files may still be scripts, modelines, or XML.
    fn sample(&mut self, ctx: &Ctx, rel: &Path, probe: PathProbe, n: usize) -> Option<Picked> {
        if n == 0 {
            self.part.hidden.empty_files += 1;
            self.part.stats.files_empty += 1;
            if ctx.cfg.skip_empty {
                return None;
            }
        }
        let sample = &self.buf[..n];
        if is_binary(sample) {
            self.part.hidden.binary_files += 1;
            self.part.stats.files_binary += 1;
            return None;
        }
        let lang = match probe {
            PathProbe::Matched(id) => Some(id),
            PathProbe::Ambiguous(amb) => Some(ctx.reg.detect_ambiguous(amb, sample)),
            PathProbe::Extensionless | PathProbe::UnknownExtension => {
                ctx.reg.detect_content(sample)
            }
        };
        let Some(lang) = lang.filter(|&id| ctx.lang_allowed(id)) else {
            self.part.ignored();
            return None;
        };
        // The scanner tests minified content on the whole file, in the same pass. That
        // equals the test on the sample unless the sample is a prefix of the file or a
        // byte-order mark shifts the text, so those cases keep the sample test.
        let bom = sample.starts_with(b"\xEF\xBB\xBF")
            || sample.starts_with(b"\xFF\xFE")
            || sample.starts_with(b"\xFE\xFF");
        let sample_test = bom || n >= CHUNK;
        let parent = rel.parent().unwrap_or(Path::new(""));
        let flags = self.dir_flags(parent);
        let name = rel.file_name().unwrap_or_default();
        let class =
            ctx.reg
                .classify_with_dir_flags(name, flags, &self.buf[..n], Some(lang), sample_test);
        Some(Picked { lang, class })
    }

    /// Scans an unmodified tracked file from its Git blob, without opening the file.
    /// `None` means nothing was counted and the file must be read from disk.
    fn scan_blob(
        &mut self,
        ctx: &Ctx,
        blobs: &WorktreeBlobs,
        path: &Path,
        rel: &Path,
        probe: PathProbe,
    ) -> Option<()> {
        let done = self.blob_scan(ctx, blobs, path, rel, probe);
        // A pack read can grow the buffer to a whole file, also when it fails.
        self.shrink_buf();
        done
    }

    fn blob_scan(
        &mut self,
        ctx: &Ctx,
        blobs: &WorktreeBlobs,
        path: &Path,
        rel: &Path,
        probe: PathProbe,
    ) -> Option<()> {
        if blobs.is_disabled() {
            return None;
        }
        let md = std::fs::symlink_metadata(path).ok()?;
        // A file without a known language is usually finished after its detection sample.
        let want = match probe {
            PathProbe::Extensionless | PathProbe::UnknownExtension => CHUNK,
            _ => usize::MAX,
        };
        let len = blobs.read(&mut self.blob_reader, rel, &md, want, &mut self.buf)?;
        let len = usize::try_from(len).ok()?;
        if let Some(pick) = self.sample(ctx, rel, probe, len.min(CHUNK)) {
            // `sample` counted nothing here (the file is neither empty nor finished), so
            // falling back to the disk read is still exact.
            if self.buf.len() < len {
                blobs.read(&mut self.blob_reader, rel, &md, usize::MAX, &mut self.buf)?;
            }
            let (report, dedup_key) = self.scan_whole(ctx, pick.lang, len, pick.check_minify());
            self.record(ctx, path, pick, report, dedup_key);
        }
        Some(())
    }

    /// Shrinks a buffer that grew for one large file.
    fn shrink_buf(&mut self) {
        if self.buf.capacity() > SHRINK_ABOVE {
            self.buf.truncate(CHUNK);
            self.buf.shrink_to(CHUNK);
        }
    }

    fn record(
        &mut self,
        ctx: &Ctx,
        path: &Path,
        pick: Picked,
        report: FileReport,
        dedup_key: Option<(u64, u64)>,
    ) {
        if ctx.cfg.dedup {
            self.part.dedup.push(DedupCandidate {
                key: dedup_key,
                lang: pick.lang,
                class: pick.class,
                report,
                path: path.to_path_buf(),
            });
        } else {
            self.part.add(ctx, pick.lang, pick.class, &report, path);
        }
    }

    /// Opens `path`, through a cached descriptor of its directory when siblings follow each
    /// other. Any failure of that shortcut falls back to an ordinary open.
    #[cfg(unix)]
    fn open(&mut self, ctx: &Ctx, path: &Path) -> io::Result<File> {
        if ctx.fds.sibling_open
            && let Some(file) = self.open_sibling(path)
        {
            return Ok(file);
        }
        match File::open(path) {
            // Out of descriptors: give back the optional one and retry.
            Err(e) if is_fd_limit(&e) && self.directory.1.take().is_some() => File::open(path),
            result => result,
        }
    }

    /// Siblings share the kernel lookup of their parent directory: the second consecutive
    /// file of a directory opens the directory once, and later siblings use `openat` on it.
    /// The first file of a directory (common for single-file inputs) costs nothing extra.
    #[cfg(unix)]
    fn open_sibling(&mut self, path: &Path) -> Option<File> {
        use rustix::fs::{Mode, OFlags, openat};

        let (parent, name) = (path.parent()?, path.file_name()?);
        let (last, fd) = &mut self.directory;
        if last.as_os_str() != parent.as_os_str() {
            last.clear();
            last.push(parent);
            *fd = None;
            return None;
        }
        if parent.as_os_str().is_empty() {
            return None;
        }
        let flags = OFlags::RDONLY | OFlags::CLOEXEC;
        if fd.is_none() {
            *fd = rustix::fs::open(parent, flags | OFlags::DIRECTORY, Mode::empty())
                .ok()
                .map(File::from);
        }
        if let Some(dir) = fd.as_ref()
            && let Ok(file) = openat(dir, name, flags, Mode::empty())
        {
            return Some(file.into());
        }
        // The directory may have moved, or the descriptor limit may be low. Release the
        // optional descriptor and let the ordinary open retry.
        *fd = None;
        None
    }

    #[cfg(not(unix))]
    fn open(&mut self, _ctx: &Ctx, path: &Path) -> io::Result<File> {
        File::open(path)
    }

    fn read_and_scan(
        &mut self,
        ctx: &Ctx,
        path: &Path,
        rel: &Path,
        probe: PathProbe,
    ) -> io::Result<()> {
        let mut file = self.open(ctx, path)?;
        self.buf.resize(CHUNK, 0);
        let n = read_full(&mut file, &mut self.buf)?;
        let Some(pick) = self.sample(ctx, rel, probe, n) else {
            return Ok(());
        };

        let (report, dedup_key) = if n < CHUNK {
            self.scan_whole(ctx, pick.lang, n, pick.check_minify())
        } else if file.metadata()?.len() > WHOLE_MAX {
            self.scan_stream(ctx, &mut file, pick.lang, n)?
        } else {
            self.buf.truncate(n);
            let read = file.read_to_end(&mut self.buf);
            let scanned = read.map(|_| {
                let len = self.buf.len();
                self.scan_whole(ctx, pick.lang, len, pick.check_minify())
            });
            // Also after a failed read: the buffer may have grown before the error.
            self.shrink_buf();
            scanned?
        };
        self.record(ctx, path, pick, report, dedup_key);
        Ok(())
    }

    /// Scans `buf[..len]` and returns an optional `(len, hash)` key when `--dedup` is active.
    /// The bytes must have passed `is_binary`. `check_minify` is `false` only for a file
    /// whose class is already settled.
    fn scan_whole(
        &mut self,
        ctx: &Ctx,
        lang: LangId,
        len: usize,
        check_minify: bool,
    ) -> (FileReport, Option<(u64, u64)>) {
        let data = &self.buf[..len];
        let dedup_key = (ctx.cfg.dedup && len > 0).then(|| (len as u64, xxh3_64(data)));
        let mut r = scan_text_bytes(&ctx.reg, lang, data, &ctx.opts, check_minify);
        if let Some(mode) = ctx.exact {
            r.tokens = mode.count(data);
        }
        (r, dedup_key)
    }

    /// Streams a large file through a fixed 64 KiB buffer (O(1) memory in file size).
    /// Exact token counts split on newline boundaries so line-oriented files stay exact.
    fn scan_stream(
        &mut self,
        ctx: &Ctx,
        file: &mut File,
        lang: LangId,
        first: usize,
    ) -> io::Result<(FileReport, Option<(u64, u64)>)> {
        let mut sc = StreamingScanner::new(&ctx.reg, lang, ctx.opts);
        let mut hasher = ctx.cfg.dedup.then(Xxh3::new);
        let mut tokens = 0u64;
        let mut exact_carry: Vec<u8> = Vec::new();
        let mut n = first;
        while n > 0 {
            let chunk = &self.buf[..n];
            sc.feed(chunk);
            if let Some(h) = &mut hasher {
                h.update(chunk);
            }
            if let Some(mode) = ctx.exact {
                if let Some(nl) = memchr::memrchr(b'\n', chunk) {
                    let head = &chunk[..=nl];
                    if exact_carry.is_empty() {
                        tokens += mode.count(head);
                    } else {
                        exact_carry.extend_from_slice(head);
                        tokens += mode.count(&exact_carry);
                        exact_carry.clear();
                    }
                    exact_carry.extend_from_slice(&chunk[nl + 1..]);
                } else {
                    exact_carry.extend_from_slice(chunk);
                    if exact_carry.len() >= CHUNK * 2 {
                        tokens += mode.count(&exact_carry);
                        exact_carry.clear();
                    }
                }
            }
            n = read_full(file, &mut self.buf[..CHUNK])?;
        }
        if let Some(mode) = ctx.exact
            && !exact_carry.is_empty()
        {
            tokens += mode.count(&exact_carry);
        }
        let mut r = sc.finish();
        let dedup_key = hasher.and_then(|h| (r.bytes > 0).then(|| (r.bytes, h.digest())));
        if ctx.exact.is_some() {
            r.tokens = tokens;
        }
        Ok((r, dedup_key))
    }
}

/// The process or the system has no file descriptor left.
#[cfg(unix)]
fn is_fd_limit(e: &io::Error) -> bool {
    use rustix::io::Errno;
    matches!(e.raw_os_error(), Some(n) if n == Errno::MFILE.raw_os_error() || n == Errno::NFILE.raw_os_error())
}

fn effective_class(class: FileClass, r: &FileReport) -> FileClass {
    // Content-based minification wins over path-based classes below it in precedence.
    if r.is_minified && !matches!(class, FileClass::Vendored | FileClass::Generated) {
        FileClass::Minified
    } else {
        class
    }
}

impl Partial {
    fn add(&mut self, ctx: &Ctx, lang: LangId, class: FileClass, r: &FileReport, path: &Path) {
        let class = effective_class(class, r);
        self.stats.files_analyzed += 1;
        let idx = |l: LangId| l.0 as usize * FileClass::COUNT + class.index();
        if let Some(a) = self.acc.get_mut(idx(lang)) {
            a.files += 1;
            a.counts.merge(&r.counts);
            a.bytes += r.bytes;
            a.tokens += r.tokens;
            a.complexity += u64::from(r.complexity);
            if ctx.opts.embedded != EmbeddedMode::Split {
                for (child, c) in &r.children {
                    merge_child(&mut a.children, *child, c);
                }
            }
        }
        if ctx.opts.embedded == EmbeddedMode::Split {
            for (child, c) in &r.children {
                if let Some(a) = self.acc.get_mut(idx(*child)) {
                    a.counts.merge(c);
                }
            }
        }
        if ctx.cfg.collect_files {
            self.files.push(FileEntry {
                path: display_path(path),
                language: ctx.reg.name(lang).to_string(),
                class,
                counts: r.counts,
                bytes: r.bytes,
                tokens: r.tokens,
                complexity: r.complexity,
            });
        }
    }
}

struct PathErr<'a>(&'a Path, &'a dyn std::fmt::Display);

impl std::fmt::Display for PathErr<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.0.display(), self.1)
    }
}

fn read_full(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Path as shown to users: the walker path without a leading `./`.
pub fn display_path(path: &Path) -> String {
    let p = path.strip_prefix(".").unwrap_or(path);
    let s = p.to_string_lossy();
    if s.is_empty() {
        ".".into()
    } else if cfg!(windows) {
        s.replace('\\', "/")
    } else {
        s.into_owned()
    }
}

fn is_vcs_dir(name: &std::ffi::OsStr) -> bool {
    VCS_DIRS.iter().any(|d| name == *d)
}

/// The walked directory roots. A path belongs to the deepest root that contains it, so
/// overlapping roots (`/repo` and `/repo/a/b`) resolve a file the same way in every walk and
/// in any input order.
struct Roots(Vec<(PathBuf, usize)>);

impl Roots {
    fn new(dirs: &[PathBuf]) -> Self {
        Self(
            dirs.iter()
                .map(|d| (d.clone(), d.components().count()))
                .collect(),
        )
    }

    /// Index of the deepest root containing `path`, and `path` relative to it. The relative
    /// path is empty for the root itself. Equally deep roots (a repeated input) resolve to
    /// the first.
    fn resolve<'p>(&self, path: &'p Path) -> Option<(usize, &'p Path)> {
        let mut best: Option<(usize, usize, &'p Path)> = None;
        for (i, (root, depth)) in self.0.iter().enumerate() {
            if let Ok(rel) = path.strip_prefix(root)
                && best.is_none_or(|(_, d, _)| *depth > d)
            {
                best = Some((i, *depth, rel));
            }
        }
        best.map(|(i, _, rel)| (i, rel))
    }
}

/// Files and directories of the parallel walk.
///
/// `ignore` enqueues every entry of a directory before any of them runs, so one wide
/// directory would otherwise buffer all its paths. Once enough files are queued for other
/// workers to steal, the enumerating worker scans further files itself, in the directory it
/// is reading. Directories always stay in `ignore`'s work-stealing queue.
///
/// Ordering that the Git object reader needs: `ignore` reports a directory to [`visit`]
/// before it lists the directory's entries, and it lists the entries before another worker
/// can receive any of them. So [`WorktreeBlobs::enter_dir`] has run for a file's directory
/// and all directories above it before the file is scanned, inline or stolen.
///
/// [`visit`]: FileWork::visit
struct FileWork {
    ctx: Arc<Ctx>,
    roots: Roots,
    workers: ThreadLocal<RefCell<Worker>>,
    /// Files accepted by the filter that no worker has started yet.
    queued: AtomicUsize,
    queue_limit: usize,
}

impl FileWork {
    fn with_worker(&self, f: impl FnOnce(&mut Worker)) {
        let worker = self.workers.get_or(|| RefCell::new(Worker::new(&self.ctx)));
        f(&mut worker.borrow_mut());
    }

    fn scan(&self, path: &Path) {
        let (blobs, rel) = match self.roots.resolve(path) {
            Some((i, rel)) if !rel.as_os_str().is_empty() => {
                (self.ctx.blobs.get(i).and_then(Option::as_ref), rel)
            }
            _ => (None, path),
        };
        self.with_worker(|w| w.file(&self.ctx, path, rel, blobs));
    }

    fn enter_dir(&self, path: &Path) {
        if let Some((i, rel)) = self.roots.resolve(path)
            && let Some(Some(blobs)) = self.ctx.blobs.get(i)
        {
            blobs.enter_dir(path, rel);
        }
    }

    /// The walker calls this on the thread that lists a directory, after its ignore and
    /// symlink checks. `false` drops the entry: a version-control directory, a vendored
    /// directory with `skip_vendored`, or a file that this call scanned.
    fn enqueue(&self, entry: &DirEntry) -> bool {
        if is_vcs_dir(entry.file_name()) {
            return false;
        }
        // Prune before the walker lists the directory. Roots (depth 0) never get here,
        // and the depth check keeps that true if `ignore` ever starts filtering them.
        // With `--follow-symlinks`, a followed link reports its target's type, so a link
        // named `node_modules` to a directory is pruned too.
        if self.ctx.cfg.skip_vendored
            && entry.depth() > 0
            && entry.file_type().is_some_and(|t| t.is_dir())
            && DirClassFlags::is_vendored_dir_name(entry.file_name())
        {
            return false;
        }
        if entry.file_type().is_some_and(|t| t.is_file()) {
            if self.queued.load(Ordering::Relaxed) >= self.queue_limit {
                self.scan(entry.path());
                return false;
            }
            // Racing producers can overshoot the soft limit by one per worker.
            self.queued.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    fn visit(&self, entry: Result<DirEntry, ignore::Error>) -> WalkState {
        match entry {
            // `d_type` from the directory read: symlinks stay symlinks (and are skipped)
            // unless the walker follows them.
            Ok(entry) => match entry.file_type() {
                Some(t) if t.is_file() => {
                    // Roots are directories, and the filter never sees them.
                    if entry.depth() != 0 {
                        self.queued.fetch_sub(1, Ordering::Relaxed);
                    }
                    self.scan(entry.path());
                }
                Some(t) if t.is_dir() => self.enter_dir(entry.path()),
                _ => {}
            },
            Err(e) => self.with_worker(|w| w.part.error(self.ctx.cfg.verbose, &e)),
        }
        WalkState::Continue
    }
}

fn walk_builder(cfg: &ScanConfig, roots: &[PathBuf]) -> Result<WalkBuilder> {
    let mut b = WalkBuilder::new(&roots[0]);
    for r in &roots[1..] {
        b.add(r);
    }
    let respect = !cfg.no_ignore;
    b.hidden(!cfg.hidden)
        .ignore(respect)
        .git_ignore(respect)
        .git_global(respect)
        .git_exclude(respect)
        .parents(respect)
        .require_git(false)
        .follow_links(cfg.follow_symlinks)
        .threads(cfg.resolved_threads());
    for f in &cfg.ignore_files {
        if let Some(e) = b.add_ignore(f) {
            bail!("--ignore-file {}: {e}", f.display());
        }
    }
    if !cfg.include.is_empty() || !cfg.exclude.is_empty() {
        let mut ob = OverrideBuilder::new(&roots[0]);
        for g in &cfg.include {
            ob.add(g)
                .with_context(|| format!("invalid --include glob {g:?}"))?;
        }
        for g in &cfg.exclude {
            let g = g.strip_prefix('!').unwrap_or(g);
            ob.add(&format!("!{g}"))
                .with_context(|| format!("invalid --exclude glob {g:?}"))?;
        }
        b.overrides(ob.build()?);
    }
    Ok(b)
}

fn walk_files(ctx: &Arc<Ctx>, roots: &[PathBuf], total: &mut Partial) -> Result<()> {
    let mut builder = walk_builder(&ctx.cfg, roots)?;
    let work = Arc::new(FileWork {
        ctx: Arc::clone(ctx),
        roots: Roots::new(roots),
        workers: ThreadLocal::new(),
        queued: AtomicUsize::new(0),
        queue_limit: if ctx.fds.inline {
            ctx.cfg.resolved_threads() * 16
        } else {
            usize::MAX
        },
    });
    let filter = Arc::clone(&work);
    builder.filter_entry(move |entry| filter.enqueue(entry));
    builder
        .build_parallel()
        .run(|| Box::new(|entry| work.visit(entry)));
    // The walk is over, so only `builder` still holds the filter.
    drop(builder);
    let work = Arc::into_inner(work).expect("walk has finished");
    for worker in work.workers {
        total.merge(worker.into_inner().part);
    }
    Ok(())
}

/// Runs a scan and aggregates it into a report.
pub fn scan(cfg: &ScanConfig, reg: &Registry) -> Result<ScanReport> {
    let start = Instant::now();
    if let Some(t) = cfg.tokens {
        t.ensure_available()?;
    }
    let mut ctx = Ctx::new(cfg, reg);
    let inputs: Vec<PathBuf> = if cfg.paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        cfg.paths.clone()
    };

    let mut total = Partial::new(reg.len());
    let mut dirs = Vec::new();
    {
        // Stdin and explicitly named files are scanned on this thread (explicit files
        // bypass ignore rules, like ripgrep).
        let mut w = Worker::new(&ctx);
        for p in &inputs {
            if p.as_os_str() == "-" {
                stdin(&ctx, &mut w)?;
            } else if p.is_dir() {
                dirs.push(p.clone());
            } else if p.exists() {
                let rel = p.file_name().map_or(p.as_path(), Path::new);
                w.file(&ctx, p, rel, None);
            } else {
                bail!("{}: no such file or directory", p.display());
            }
        }
        total.merge(std::mem::take(&mut w.part));
    }

    let threads = cfg.resolved_threads();
    let fd_limit = descriptor_limit();
    if !dirs.is_empty() && cfg.git_objects_enabled() {
        // Reserve enough descriptors for stdio + parallel walking (2 per thread for inline
        // scans + `RESERVED_FDS`) so persistent pack handles can never starve `read_dir` or
        // `open` under `RLIMIT_NOFILE`.
        let mut pack_budget = fd_limit.map_or(usize::MAX, |l| {
            usize::try_from(l.saturating_sub(RESERVED_FDS + 2 * threads as u64))
                .unwrap_or(usize::MAX)
        });
        ctx.blobs = dirs
            .iter()
            .map(|d| {
                if pack_budget == 0 {
                    return None;
                }
                let b = WorktreeBlobs::discover_with_max_packs(d, WHOLE_MAX, pack_budget)?;
                pack_budget = pack_budget.saturating_sub(b.pack_count());
                Some(b)
            })
            .collect();
    }
    let opened_packs: u64 = ctx
        .blobs
        .iter()
        .flatten()
        .map(|b| b.pack_count() as u64)
        .sum();
    ctx.fds = FdPlan::for_limit(fd_limit.map(|l| l.saturating_sub(opened_packs)), threads);
    let ctx = Arc::new(ctx);
    if !dirs.is_empty() {
        walk_files(&ctx, &dirs, &mut total)?;
    }

    if cfg.dedup {
        let mut candidates = std::mem::take(&mut total.dedup);
        candidates.sort_by(|a, b| {
            let ca = effective_class(a.class, &a.report).index();
            let cb = effective_class(b.class, &b.report).index();
            ca.cmp(&cb)
                .then_with(|| display_path(&a.path).cmp(&display_path(&b.path)))
        });
        let mut seen = HashSet::with_capacity(candidates.len());
        for c in candidates {
            if let Some(key) = c.key
                && !seen.insert(key)
            {
                total.hidden.duplicate_files += 1;
                total.stats.files_duplicate += 1;
                continue;
            }
            total.add(&ctx, c.lang, c.class, &c.report, &c.path);
        }
    }

    let mut report = build_report(&ctx, total, &inputs);
    report.stats.elapsed_seconds = Some(start.elapsed().as_secs_f64());
    Ok(report)
}

/// Scans stdin as one file. The language comes from `--lang`, else from content.
fn stdin(ctx: &Ctx, w: &mut Worker) -> Result<()> {
    let mut data = Vec::new();
    io::stdin()
        .read_to_end(&mut data)
        .context("reading stdin")?;
    let path = Path::new("-");
    w.part.stats.files_visited += 1;
    if data.is_empty() {
        w.part.hidden.empty_files += 1;
        w.part.stats.files_empty += 1;
        if ctx.cfg.skip_empty {
            return Ok(());
        }
    }
    if is_binary(&data) {
        w.part.hidden.binary_files += 1;
        w.part.stats.files_binary += 1;
        return Ok(());
    }
    let Some(lang) = ctx
        .cfg
        .langs
        .first()
        .copied()
        .or_else(|| ctx.reg.detect(path, &data))
    else {
        bail!("cannot detect the language of stdin; pass --lang <NAME>");
    };
    let class = ctx.reg.classify_file(path, &data, Some(lang), None);
    w.buf = data;
    let len = w.buf.len();
    // Stdin keeps the full classification: no directory context, and one file only.
    let (r, dedup_key) = w.scan_whole(ctx, lang, len, true);
    let pick = Picked { lang, class };
    w.record(ctx, path, pick, r, dedup_key);
    w.buf = vec![0; CHUNK];
    Ok(())
}

fn build_report(ctx: &Ctx, total: Partial, inputs: &[PathBuf]) -> ScanReport {
    let cfg = &ctx.cfg;
    let reg = &ctx.reg;
    let included = |c: FileClass| cfg.include_all_classes || !c.is_excluded_by_default();
    let mut hidden = total.hidden;
    let mut totals = TotalsSummary::default();
    let mut languages = Vec::new();
    let mut by_class: Vec<ClassSummary> = Vec::new();

    for (lang_idx, cells) in total.acc.chunks(FileClass::COUNT).enumerate() {
        let lang = LangId(lang_idx as u16);
        let mut sum = Accum::default();
        for (ci, a) in cells.iter().enumerate() {
            if a.files == 0 && a.counts.lines() == 0 {
                continue;
            }
            let class = CLASSES[ci];
            match by_class.iter_mut().find(|c| c.class == class) {
                Some(c) => {
                    c.files += a.files;
                    c.counts.merge(&a.counts);
                    c.bytes += a.bytes;
                    c.tokens += a.tokens;
                }
                None => by_class.push(ClassSummary {
                    class,
                    files: a.files,
                    counts: a.counts,
                    bytes: a.bytes,
                    tokens: a.tokens,
                }),
            }
            if included(class) {
                sum.merge(a);
            } else {
                let lines = a.counts.lines();
                let (files, line_total) = match class {
                    FileClass::Generated => {
                        (&mut hidden.generated_files, &mut hidden.generated_lines)
                    }
                    FileClass::Vendored => (&mut hidden.vendored_files, &mut hidden.vendored_lines),
                    _ => (&mut hidden.minified_files, &mut hidden.minified_lines),
                };
                *files += a.files;
                *line_total += lines;
            }
        }
        if sum.files == 0 && sum.counts.lines() == 0 {
            continue;
        }
        totals.files += sum.files;
        totals.counts.merge(&sum.counts);
        totals.bytes += sum.bytes;
        totals.tokens += sum.tokens;
        totals.complexity += sum.complexity;
        let mut children: Vec<ChildLangSummary> = sum
            .children
            .iter()
            .map(|(l, c)| ChildLangSummary {
                language: reg.name(*l).to_string(),
                counts: *c,
            })
            .collect();
        children.sort_by(|a, b| {
            b.counts
                .code
                .cmp(&a.counts.code)
                .then(a.language.cmp(&b.language))
        });
        languages.push(LangSummary {
            language: reg.name(lang).to_string(),
            files: sum.files,
            counts: sum.counts,
            bytes: sum.bytes,
            tokens: sum.tokens,
            complexity: sum.complexity,
            children,
        });
    }
    by_class.sort_by_key(|c| c.class);
    sort_languages(&mut languages, cfg.sort);

    let mut by_file: Vec<FileEntry> = total
        .files
        .into_iter()
        .filter(|f| included(f.class))
        .collect();
    sort_files(&mut by_file, cfg.sort);

    ScanReport {
        schema_version: SCHEMA_VERSION,
        paths: inputs.iter().map(|p| display_path(p)).collect(),
        languages,
        by_class,
        by_file,
        hidden,
        totals,
        stats: total.stats,
        show_tokens: cfg.tokens.is_some(),
        tokens_exact: cfg.tokens.is_some_and(TokenMode::is_exact),
        tokens_budget: cfg.tokens_budget,
        show_complexity: cfg.scan.compute_complexity,
        included_all_classes: cfg.include_all_classes,
        tree: None,
    }
}

const CLASSES: [FileClass; FileClass::COUNT] = [
    FileClass::Source,
    FileClass::Test,
    FileClass::Docs,
    FileClass::Config,
    FileClass::Generated,
    FileClass::Vendored,
    FileClass::Minified,
];

/// Stand-ins for builds without the Git object reader (`--no-default-features`, or no Unix):
/// nothing is ever served.
#[cfg(not(all(feature = "git", unix)))]
mod no_blobs {
    use std::fs::Metadata;
    use std::path::Path;

    #[derive(Default)]
    pub struct BlobReader {}

    pub enum WorktreeBlobs {}

    impl WorktreeBlobs {
        pub fn discover_with_max_packs(
            _dir: &Path,
            _limit: u64,
            _max_packs: usize,
        ) -> Option<Self> {
            None
        }

        pub fn pack_count(&self) -> usize {
            match *self {}
        }

        pub fn is_disabled(&self) -> bool {
            match *self {}
        }

        pub fn enter_dir(&self, _dir: &Path, _rel: &Path) {
            match *self {}
        }

        pub fn read(
            &self,
            _reader: &mut BlobReader,
            _rel: &Path,
            _md: &Metadata,
            _max: usize,
            _out: &mut Vec<u8>,
        ) -> Option<u64> {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_table_matches_indices() {
        for (i, c) in CLASSES.iter().enumerate() {
            assert_eq!(c.index(), i);
        }
    }

    #[test]
    fn descriptor_plan_follows_the_limit_and_thread_count() {
        let full = FdPlan {
            inline: true,
            sibling_open: true,
        };
        let inline_only = FdPlan {
            inline: true,
            sibling_open: false,
        };
        let plain = FdPlan {
            inline: false,
            sibling_open: false,
        };
        assert_eq!(FdPlan::for_limit(None, 256), full);
        assert_eq!(FdPlan::for_limit(Some(256), 8), full);
        // 3 per thread plus the reserve fits exactly at 56 for 8 threads.
        assert_eq!(FdPlan::for_limit(Some(56), 8), full);
        assert_eq!(FdPlan::for_limit(Some(55), 8), inline_only);
        assert_eq!(FdPlan::for_limit(Some(48), 8), inline_only);
        assert_eq!(FdPlan::for_limit(Some(47), 8), plain);
        assert_eq!(FdPlan::for_limit(Some(256), 120), plain);
        assert_eq!(FdPlan::for_limit(Some(256), 64), full);
        assert_eq!(FdPlan::for_limit(Some(0), 1), plain);
    }

    #[test]
    fn roots_resolve_to_the_deepest_root_in_any_order() {
        let p = |s: &str| PathBuf::from(s);
        for roots in [[p("/r"), p("/r/a/b")], [p("/r/a/b"), p("/r")]] {
            let deep = roots.iter().position(|r| r == Path::new("/r/a/b")).unwrap();
            let shallow = 1 - deep;
            let roots = Roots::new(&roots);
            assert_eq!(
                roots.resolve(Path::new("/r/a/b/x.rs")),
                Some((deep, Path::new("x.rs")))
            );
            assert_eq!(
                roots.resolve(Path::new("/r/a/b")),
                Some((deep, Path::new("")))
            );
            assert_eq!(
                roots.resolve(Path::new("/r/a/c.rs")),
                Some((shallow, Path::new("a/c.rs")))
            );
            assert_eq!(roots.resolve(Path::new("/elsewhere/x.rs")), None);
            // A sibling that merely shares a name prefix is not below the root.
            assert_eq!(
                roots.resolve(Path::new("/r/a/bc/x.rs")),
                Some((shallow, Path::new("a/bc/x.rs")))
            );
        }
        // Equally deep roots (a repeated input) resolve to the first.
        let twice = Roots::new(&[p("/r"), p("/r/")]);
        assert_eq!(
            twice.resolve(Path::new("/r/x.rs")),
            Some((0, Path::new("x.rs")))
        );
        // Relative roots, as the walker reports them.
        let dots = Roots::new(&[p("."), p("./src")]);
        assert_eq!(
            dots.resolve(Path::new("./src/a.rs")),
            Some((1, Path::new("a.rs")))
        );
        assert_eq!(
            dots.resolve(Path::new("./lib/a.rs")),
            Some((0, Path::new("lib/a.rs")))
        );
    }

    #[test]
    fn directory_flags_follow_the_parent_of_each_file() {
        let ctx = Ctx::new(&ScanConfig::default(), Registry::builtin());
        let mut w = Worker::new(&ctx);
        let vendored = w.dir_flags(Path::new("a/vendor/b"));
        assert!(vendored.is_vendored() && !vendored.is_test());
        // The same parent again, then a different one: nothing leaks between directories.
        assert_eq!(w.dir_flags(Path::new("a/vendor/b")), vendored);
        let tests = w.dir_flags(Path::new("x/tests"));
        assert!(tests.is_test() && !tests.is_vendored());
        let docs = w.dir_flags(Path::new("./docs/guide"));
        assert!(docs.is_docs() && !docs.is_test());
        assert_eq!(w.dir_flags(Path::new("")), DirClassFlags::default());
        assert_eq!(w.dir_flags(Path::new("src/lib")), DirClassFlags::default());
    }

    #[test]
    fn display_path_strips_dot_prefix() {
        assert_eq!(display_path(Path::new("./src/a.rs")), "src/a.rs");
        assert_eq!(display_path(Path::new(".")), ".");
        assert_eq!(display_path(Path::new("src")), "src");
    }
}
