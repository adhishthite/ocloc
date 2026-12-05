//! Parallel filesystem scan: traversal, filtering, single-open reads, and dense per-worker
//! aggregation into a [`ScanReport`].

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use ignore::overrides::OverrideBuilder;
use ignore::{DirEntry, ParallelVisitor, ParallelVisitorBuilder, WalkBuilder, WalkState};
use ocloc_core::{
    Counts, EmbeddedMode, FileClass, FileReport, LangId, PathDetection, Registry, ScanOptions,
    StreamingScanner, is_binary, scan_bytes,
};
use xxhash_rust::xxh3::{Xxh3, xxh3_64};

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
}

/// Read-only state shared by all workers.
struct Ctx<'a> {
    cfg: &'a ScanConfig,
    reg: &'a Registry,
    opts: ScanOptions,
    /// Lowercased `--ext` values without leading dots.
    ext: HashSet<String>,
    /// Indexed by `LangId`; `None` = all languages allowed.
    lang_ok: Option<Vec<bool>>,
    exact: Option<TokenMode>,
}

impl<'a> Ctx<'a> {
    fn new(cfg: &'a ScanConfig, reg: &'a Registry) -> Self {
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
            cfg,
            reg,
            opts: cfg.scan_options(),
            ext: cfg
                .ext
                .iter()
                .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                .collect(),
            lang_ok,
            exact: cfg.tokens.filter(|t| t.is_exact()),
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

/// Per-thread scanner with a reusable read buffer.
struct Worker<'a> {
    ctx: &'a Ctx<'a>,
    buf: Vec<u8>,
    part: Partial,
}

impl<'a> Worker<'a> {
    fn new(ctx: &'a Ctx<'a>) -> Self {
        Self {
            ctx,
            buf: vec![0; CHUNK],
            part: Partial::new(ctx.reg.len()),
        }
    }

    /// Scans one regular file. `rel` is relative to its scan root (used for
    /// classification); `path` is how it is opened and reported.
    fn file(&mut self, path: &Path, rel: &Path) {
        let ctx = self.ctx;
        self.part.stats.files_visited += 1;
        if !ctx.ext_allowed(path) {
            return self.part.ignored();
        }
        let by_path = ctx.reg.detect_path(path);
        if let PathDetection::Matched(id) = by_path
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
        if let Err(e) = self.read_and_scan(path, rel, by_path) {
            self.part.error(ctx.cfg.verbose, &PathErr(path, &e));
        }
    }

    fn read_and_scan(&mut self, path: &Path, rel: &Path, by_path: PathDetection) -> io::Result<()> {
        let ctx = self.ctx;
        let mut file = File::open(path)?;
        self.buf.resize(CHUNK, 0);
        let n = read_full(&mut file, &mut self.buf)?;
        if n == 0 {
            self.part.hidden.empty_files += 1;
            self.part.stats.files_empty += 1;
            if ctx.cfg.skip_empty {
                return Ok(());
            }
        }
        let sample = &self.buf[..n];
        if is_binary(sample) {
            self.part.hidden.binary_files += 1;
            self.part.stats.files_binary += 1;
            return Ok(());
        }
        let lang = match by_path {
            PathDetection::Matched(id) => id,
            _ => match ctx.reg.detect(path, sample) {
                Some(id) if ctx.lang_allowed(id) => id,
                _ => {
                    self.part.ignored();
                    return Ok(());
                }
            },
        };
        let class = ctx.reg.classify_file(rel, sample, Some(lang), None);

        let (report, dedup_key) = if n < CHUNK {
            self.scan_whole(lang, n)
        } else if file.metadata()?.len() > WHOLE_MAX {
            self.scan_stream(&mut file, lang, n)?
        } else {
            self.buf.truncate(n);
            file.read_to_end(&mut self.buf)?;
            let len = self.buf.len();
            let r = self.scan_whole(lang, len);
            if self.buf.capacity() > SHRINK_ABOVE {
                self.buf.truncate(CHUNK);
                self.buf.shrink_to(CHUNK);
            }
            r
        };
        if ctx.cfg.dedup {
            self.part.dedup.push(DedupCandidate {
                key: dedup_key,
                lang,
                class,
                report,
                path: path.to_path_buf(),
            });
        } else {
            self.part.add(ctx, lang, class, &report, path);
        }
        Ok(())
    }

    /// Scans `buf[..len]` and returns an optional `(len, hash)` key when `--dedup` is active.
    fn scan_whole(&mut self, lang: LangId, len: usize) -> (FileReport, Option<(u64, u64)>) {
        let ctx = self.ctx;
        let data = &self.buf[..len];
        let dedup_key = (ctx.cfg.dedup && len > 0).then(|| (len as u64, xxh3_64(data)));
        let mut r = scan_bytes(ctx.reg, lang, data, &ctx.opts);
        if let Some(mode) = ctx.exact {
            r.tokens = mode.count(data);
        }
        (r, dedup_key)
    }

    /// Streams a large file through a fixed 64 KiB buffer (O(1) memory in file size).
    /// Exact token counts split on newline boundaries so line-oriented files stay exact.
    fn scan_stream(
        &mut self,
        file: &mut File,
        lang: LangId,
        first: usize,
    ) -> io::Result<(FileReport, Option<(u64, u64)>)> {
        let ctx = self.ctx;
        let mut sc = StreamingScanner::new(ctx.reg, lang, ctx.opts);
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

/// Builds the parallel visitor for each walker thread; each merges its results on drop.
struct VisitorBuilder<'a> {
    ctx: &'a Ctx<'a>,
    roots: &'a [PathBuf],
    out: &'a Mutex<Vec<Partial>>,
}

impl<'s, 'a: 's> ParallelVisitorBuilder<'s> for VisitorBuilder<'a> {
    fn build(&mut self) -> Box<dyn ParallelVisitor + 's> {
        Box::new(Visitor {
            worker: Worker::new(self.ctx),
            roots: self.roots,
            out: self.out,
        })
    }
}

struct Visitor<'a> {
    worker: Worker<'a>,
    roots: &'a [PathBuf],
    out: &'a Mutex<Vec<Partial>>,
}

impl ParallelVisitor for Visitor<'_> {
    fn visit(&mut self, entry: Result<DirEntry, ignore::Error>) -> WalkState {
        match entry {
            Ok(dent) => {
                // `d_type` from the directory read: symlinks stay symlinks (and are
                // skipped) unless the walker follows them.
                if dent.file_type().is_some_and(|t| t.is_file()) {
                    let path = dent.path();
                    let rel = self
                        .roots
                        .iter()
                        .find_map(|r| path.strip_prefix(r).ok())
                        .filter(|r| !r.as_os_str().is_empty())
                        .unwrap_or(path);
                    self.worker.file(path, rel);
                }
            }
            Err(e) => {
                let verbose = self.worker.ctx.cfg.verbose;
                self.worker.part.error(verbose, &e);
            }
        }
        WalkState::Continue
    }
}

impl Drop for Visitor<'_> {
    fn drop(&mut self) {
        let part = std::mem::take(&mut self.worker.part);
        if let Ok(mut out) = self.out.lock() {
            out.push(part);
        }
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
        .threads(cfg.resolved_threads())
        .filter_entry(|e| !is_vcs_dir(e.file_name()));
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

/// Runs a scan and aggregates it into a report.
pub fn scan(cfg: &ScanConfig, reg: &Registry) -> Result<ScanReport> {
    let start = Instant::now();
    if let Some(t) = cfg.tokens {
        t.ensure_available()?;
    }
    let ctx = Ctx::new(cfg, reg);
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
                stdin(&mut w)?;
            } else if p.is_dir() {
                dirs.push(p.clone());
            } else if p.exists() {
                let rel = p.file_name().map_or(p.as_path(), Path::new);
                w.file(p, rel);
            } else {
                bail!("{}: no such file or directory", p.display());
            }
        }
        total.merge(std::mem::take(&mut w.part));
    }

    if !dirs.is_empty() {
        let out = Mutex::new(Vec::new());
        walk_builder(cfg, &dirs)?
            .build_parallel()
            .visit(&mut VisitorBuilder {
                ctx: &ctx,
                roots: &dirs,
                out: &out,
            });
        for part in out.into_inner().expect("worker results") {
            total.merge(part);
        }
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
fn stdin(w: &mut Worker) -> Result<()> {
    let ctx = w.ctx;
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
    let (r, dedup_key) = w.scan_whole(lang, len);
    if ctx.cfg.dedup {
        w.part.dedup.push(DedupCandidate {
            key: dedup_key,
            lang,
            class,
            report: r,
            path: path.to_path_buf(),
        });
    } else {
        w.part.add(ctx, lang, class, &r, path);
    }
    w.buf = vec![0; CHUNK];
    Ok(())
}

fn build_report(ctx: &Ctx, total: Partial, inputs: &[PathBuf]) -> ScanReport {
    let cfg = ctx.cfg;
    let reg = ctx.reg;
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
    fn display_path_strips_dot_prefix() {
        assert_eq!(display_path(Path::new("./src/a.rs")), "src/a.rs");
        assert_eq!(display_path(Path::new(".")), ".");
        assert_eq!(display_path(Path::new("src")), "src");
    }
}
