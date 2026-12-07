//! Command dispatch: merges CLI flags with configuration, runs the engine, and renders.

pub mod args;

use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::{CommandFactory, Parser};
use ocloc_core::{DocstringMode, EmbeddedMode, LangId, Registry, ScanOptions};

use self::args::{
    AnalysisArgs, BriefArgs, Cli, ColorChoice, Command, ConfigArgs, ContextArgs, DocstringArg,
    EmbeddedArg, ExplainArgs, FilterArgs, FormatArgs, GlobalArgs, LanguagesArgs, ScanArgs,
    TreeArgs,
};
use crate::config::{self, Loaded};
use crate::engine::context::{ContextConfig, plan};
use crate::engine::scan::{ScanConfig, scan};
use crate::engine::tree::build_tree;
use crate::engine::{TokenMode, brief, explain};
use crate::format::{self, FormatOptions, OutputFormat};
use crate::report::{LanguageListEntry, ScanReport};

pub const EXIT_OK: u8 = 0;
pub const EXIT_ERROR: u8 = 1;
pub const EXIT_POLICY: u8 = 2;

/// Parses `argv`, runs the command, and returns the process exit code.
///
/// Usage errors exit with 1 (not clap's default 2) so that 2 always means a policy
/// violation.
pub fn run<I, T>(argv: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            return if e.use_stderr() { EXIT_ERROR } else { EXIT_OK };
        }
    };
    match dispatch(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            EXIT_ERROR
        }
    }
}

fn start_dir(cli: &Cli) -> PathBuf {
    let p: Option<&PathBuf> = match &cli.command {
        None => cli.scan.paths.iter().find(|p| p.as_os_str() != "-"),
        Some(Command::Tree(a)) => a.path.as_ref(),
        Some(Command::Context(a)) => a.path.as_ref(),
        Some(Command::Brief(a)) => a.path.as_ref(),
        Some(Command::Explain(a)) => Some(&a.file),
        #[cfg(feature = "git")]
        Some(Command::Diff(a)) => a.repo.as_ref(),
        #[cfg(feature = "git")]
        Some(Command::Compare(a)) => a.repo.as_ref(),
        #[cfg(feature = "git")]
        Some(Command::History(a)) => a.repo.as_ref(),
        #[cfg(feature = "git")]
        Some(Command::Hotspots(a)) => a.repo.as_ref(),
        Some(Command::Languages(_) | Command::Config(_) | Command::Completions(_)) => None,
    };
    p.cloned().unwrap_or_else(|| PathBuf::from("."))
}

fn dispatch(cli: Cli) -> Result<u8> {
    if let Some(Command::Completions(a)) = &cli.command {
        let mut buf = Vec::new();
        clap_complete::generate(a.shell, &mut Cli::command(), "ocloc", &mut buf);
        emit(cli.global.output.as_deref(), &String::from_utf8_lossy(&buf))?;
        return Ok(EXIT_OK);
    }
    let loaded = config::load(&start_dir(&cli))?;
    let registry = loaded.config.registry()?;
    let env = Env {
        loaded,
        registry,
        global: cli.global,
    };
    match cli.command {
        None => env.scan(&cli.scan),
        Some(Command::Tree(a)) => env.tree(&a),
        Some(Command::Context(a)) => env.context(&a),
        Some(Command::Brief(a)) => env.brief(&a),
        Some(Command::Explain(a)) => env.explain(&a),
        Some(Command::Languages(a)) => env.languages(&a),
        Some(Command::Config(a)) => env.config(&a),
        Some(Command::Completions(_)) => unreachable!("handled above"),
        #[cfg(feature = "git")]
        Some(Command::Diff(a)) => env.diff(&a),
        #[cfg(feature = "git")]
        Some(Command::Compare(a)) => env.compare(&a),
        #[cfg(feature = "git")]
        Some(Command::History(a)) => env.history(&a),
        #[cfg(feature = "git")]
        Some(Command::Hotspots(a)) => env.hotspots(&a),
    }
}

/// Writes `text` to `output` or stdout. A closed stdout pipe (`ocloc | head`) is not an
/// error.
fn emit(output: Option<&Path>, text: &str) -> Result<()> {
    if let Some(p) = output {
        return std::fs::write(p, text).with_context(|| format!("writing {}", p.display()));
    }
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

fn resolve_langs(reg: &Registry, names: &[String]) -> Result<Vec<LangId>> {
    names
        .iter()
        .map(|n| {
            reg.by_name(n.trim())
                .with_context(|| format!("unknown language {n:?} (see `ocloc languages`)"))
        })
        .collect()
}

/// `cli` when non-empty, else the config value.
fn pick<T: Clone>(cli: &[T], cfg: &Option<Vec<T>>) -> Vec<T> {
    if cli.is_empty() {
        cfg.clone().unwrap_or_default()
    } else {
        cli.to_vec()
    }
}

struct Env {
    loaded: Loaded,
    registry: Option<Registry>,
    global: GlobalArgs,
}

impl Env {
    fn reg(&self) -> &Registry {
        self.registry.as_ref().unwrap_or(Registry::builtin())
    }

    fn defaults(&self) -> &config::Defaults {
        &self.loaded.config.defaults
    }

    fn emit(&self, text: &str) -> Result<()> {
        emit(self.global.output.as_deref(), text)
    }

    fn color(&self) -> bool {
        match self
            .global
            .color
            .or(self.defaults().color)
            .unwrap_or_default()
        {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                self.global.output.is_none()
                    && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                    && io::stdout().is_terminal()
            }
        }
    }

    fn format(&self, f: &FormatArgs) -> OutputFormat {
        f.choice()
            .or(self.defaults().format)
            .map_or(OutputFormat::Table, Into::into)
    }

    fn format_opts(&self) -> FormatOptions {
        let d = self.defaults();
        FormatOptions {
            color: self.color(),
            show_stats: d.stats.unwrap_or(false),
            show_classify: d.classify.unwrap_or(false),
            ..Default::default()
        }
    }

    fn scan_options(&self, analysis: Option<&AnalysisArgs>) -> ScanOptions {
        let d = self.defaults();
        let docstrings = analysis.and_then(|a| a.docstrings).or(d.docstrings);
        let embedded = analysis.and_then(|a| a.embedded).or(d.embedded);
        ScanOptions {
            docstrings: match docstrings {
                Some(DocstringArg::Code) => DocstringMode::Code,
                _ => DocstringMode::Comment,
            },
            embedded: match embedded {
                Some(EmbeddedArg::Split) => EmbeddedMode::Split,
                Some(EmbeddedArg::Ignore) => EmbeddedMode::Ignore,
                _ => EmbeddedMode::Nested,
            },
            compute_tokens: false,
            compute_complexity: analysis.is_some_and(|a| a.complexity)
                || d.complexity.unwrap_or(false),
        }
    }

    /// Merges filter and analysis flags with configured defaults.
    fn scan_config(
        &self,
        paths: Vec<PathBuf>,
        f: &FilterArgs,
        analysis: Option<&AnalysisArgs>,
    ) -> Result<ScanConfig> {
        let d = self.defaults();
        let reg = self.reg();
        let size = |cli: Option<u64>, cfg: &Option<String>, what: &str| -> Result<Option<u64>> {
            match (cli, cfg) {
                (Some(v), _) => Ok(Some(v)),
                (None, Some(s)) => crate::engine::parse_bytes(s)
                    .map(Some)
                    .map_err(|e| anyhow::anyhow!("config {what}: {e}")),
                (None, None) => Ok(None),
            }
        };
        // `--all` counts vendored files and `--skip-vendored` never reads them. Both on the
        // command line is a usage error; otherwise a flag overrides the configured other.
        let cli_all = analysis.is_some_and(|a| a.all);
        if cli_all && f.skip_vendored {
            bail!("--skip-vendored cannot be used with --all");
        }
        let (include_all_classes, skip_vendored) = if cli_all {
            (true, false)
        } else if f.skip_vendored {
            (false, true)
        } else {
            (d.all.unwrap_or(false), d.skip_vendored.unwrap_or(false))
        };
        Ok(ScanConfig {
            paths,
            ext: pick(&f.ext, &d.ext),
            langs: resolve_langs(reg, &pick(&f.lang, &d.lang))?,
            exclude_langs: resolve_langs(reg, &pick(&f.exclude_lang, &d.exclude_lang))?,
            include: pick(&f.include, &d.include),
            exclude: pick(&f.exclude, &d.exclude),
            ignore_files: pick(&f.ignore_file, &d.ignore_file),
            hidden: f.hidden || d.hidden.unwrap_or(false),
            no_ignore: f.no_ignore || d.no_ignore.unwrap_or(false),
            follow_symlinks: f.follow_symlinks || d.follow_symlinks.unwrap_or(false),
            min_size: size(f.min_size, &d.min_size, "min_size")?,
            max_size: size(f.max_size, &d.max_size, "max_size")?,
            skip_empty: f.skip_empty || d.skip_empty.unwrap_or(false),
            skip_vendored,
            dedup: f.dedup || d.dedup.unwrap_or(false),
            threads: f.threads.or(d.threads).unwrap_or(0),
            scan: self.scan_options(analysis),
            tokens: analysis.and_then(|a| a.tokens).or(d.tokens),
            tokens_budget: None,
            include_all_classes,
            collect_files: false,
            sort: d.sort.unwrap_or_default(),
            verbose: self.global.verbose,
            git_objects: None,
        })
    }

    fn scan(&self, a: &ScanArgs) -> Result<u8> {
        let mut cfg = self.scan_config(a.paths.clone(), &a.filter, Some(&a.analysis))?;
        cfg.collect_files = a.by_file;
        cfg.sort = a.sort.unwrap_or(cfg.sort);
        cfg.tokens_budget = a.budget;
        if a.budget.is_some() && cfg.tokens.is_none() {
            cfg.tokens = Some(TokenMode::Fast);
        }
        #[cfg(feature = "git")]
        let mut report = match &a.rev {
            Some(rev) => self.scan_rev(&cfg, rev, a.by_file)?,
            None => scan(&cfg, self.reg())?,
        };
        #[cfg(not(feature = "git"))]
        let mut report = scan(&cfg, self.reg())?;
        if let Some(n) = a.top.or(self.defaults().top) {
            report.languages.truncate(n);
            report.by_file.truncate(n);
        }
        let opts = FormatOptions {
            show_stats: a.stats || self.defaults().stats.unwrap_or(false),
            show_classify: a.classify || self.defaults().classify.unwrap_or(false),
            ..self.report_opts(&report)
        };
        self.emit(&format::render_scan(&report, self.format(&a.fmt), &opts))?;
        Ok(EXIT_OK)
    }

    fn report_opts(&self, r: &ScanReport) -> FormatOptions {
        FormatOptions {
            show_tokens: r.show_tokens,
            tokens_exact: r.tokens_exact,
            show_complexity: r.show_complexity,
            budget: r.tokens_budget,
            ..self.format_opts()
        }
    }

    fn tree(&self, a: &TreeArgs) -> Result<u8> {
        let root = a.path.clone().unwrap_or_else(|| PathBuf::from("."));
        if !root.is_dir() {
            bail!("{} is not a directory", root.display());
        }
        let mut cfg = self.scan_config(vec![root.clone()], &a.filter, Some(&a.analysis))?;
        cfg.collect_files = true;
        cfg.sort = a.sort.unwrap_or(cfg.sort);
        let report = scan(&cfg, self.reg())?;
        let tree = build_tree(&root, &report.by_file, a.depth, cfg.sort);
        let opts = self.report_opts(&report);
        self.emit(&format::render_tree(
            &tree,
            &report,
            self.format(&a.fmt),
            &opts,
        ))?;
        Ok(EXIT_OK)
    }

    fn context(&self, a: &ContextArgs) -> Result<u8> {
        let root = a.path.clone().unwrap_or_else(|| PathBuf::from("."));
        if a.reserve > a.budget {
            bail!("--reserve ({}) exceeds --budget ({})", a.reserve, a.budget);
        }
        let cfg = self.scan_config(vec![root.clone()], &a.filter, None)?;
        #[cfg(feature = "git")]
        let changes = {
            use crate::engine::context::git_changes;
            use ocloc_git::DiffSource;
            let reg = self.reg();
            if let Some(t) = &a.merge_base {
                let src = DiffSource::MergeBase {
                    target: t.clone(),
                    head: None,
                };
                Some(git_changes(&root, src, format!("git merge-base {t}"), reg)?)
            } else if a.staged {
                Some(git_changes(
                    &root,
                    DiffSource::Staged,
                    "git staged".into(),
                    reg,
                )?)
            } else if a.working_tree {
                let src = DiffSource::Worktree {
                    include_untracked: true,
                };
                Some(git_changes(&root, src, "git working tree".into(), reg)?)
            } else {
                None
            }
        };
        #[cfg(not(feature = "git"))]
        let changes = None;
        let ccfg = ContextConfig {
            budget: a.budget,
            reserve: a.reserve,
            tokenizer: a.tokenizer,
        };
        let manifest = plan(&cfg, self.reg(), &ccfg, changes.as_ref())?;
        let opts = FormatOptions {
            show_tokens: true,
            tokens_exact: manifest.exact,
            budget: Some(a.budget),
            ..self.format_opts()
        };
        self.emit(&format::render_context(
            &manifest,
            self.format(&a.fmt),
            &opts,
        ))?;
        Ok(EXIT_OK)
    }

    fn brief(&self, a: &BriefArgs) -> Result<u8> {
        let root = a.path.clone().unwrap_or_else(|| PathBuf::from("."));
        if !root.is_dir() {
            bail!("{} is not a directory", root.display());
        }
        let cfg = self.scan_config(vec![root.clone()], &a.filter, None)?;
        let report = brief::brief(&cfg, &root, self.reg())?;
        let opts = FormatOptions {
            show_tokens: true,
            tokens_exact: report.tokens_exact,
            ..self.format_opts()
        };
        self.emit(&format::render_brief(&report, self.format(&a.fmt), &opts))?;
        Ok(EXIT_OK)
    }

    fn explain(&self, a: &ExplainArgs) -> Result<u8> {
        let analysis = AnalysisArgs {
            docstrings: a.docstrings,
            ..Default::default()
        };
        let opts = self.scan_options(Some(&analysis));
        let report = explain::explain(&a.file, self.reg(), opts, a.lines)?;
        let fopts = FormatOptions {
            show_tokens: true,
            show_complexity: true,
            ..self.format_opts()
        };
        self.emit(&format::render_explain(
            &report,
            self.format(&a.fmt),
            &fopts,
        ))?;
        Ok(EXIT_OK)
    }

    fn languages(&self, a: &LanguagesArgs) -> Result<u8> {
        let reg = self.reg();
        let needle = a.search.as_deref().map(str::to_lowercase);
        let list: Vec<LanguageListEntry> = reg
            .all_languages()
            .into_iter()
            .map(|(id, name)| LanguageListEntry {
                id: id.0,
                name,
                category: reg.category(id).map_or("", |c| c.as_str()).to_string(),
                extensions: reg
                    .extensions_for(id)
                    .into_iter()
                    .map(String::from)
                    .collect(),
                filenames: reg
                    .filenames_for(id)
                    .into_iter()
                    .map(String::from)
                    .collect(),
                builtin: reg.is_builtin(id),
            })
            .filter(|l| {
                needle.as_deref().is_none_or(|n| {
                    l.name.to_lowercase().contains(n)
                        || l.extensions
                            .iter()
                            .any(|e| e.to_lowercase() == n.trim_start_matches('.'))
                        || l.filenames.iter().any(|f| f.to_lowercase() == n)
                })
            })
            .collect();
        self.emit(&format::render_languages(
            &list,
            self.format(&a.fmt),
            &self.format_opts(),
        ))?;
        Ok(EXIT_OK)
    }

    fn config(&self, a: &ConfigArgs) -> Result<u8> {
        if a.print {
            self.emit(&toml::to_string_pretty(&self.loaded.config)?)?;
            return Ok(EXIT_OK);
        }
        let user = config::user_config_path();
        let mut out = String::new();
        match &user {
            Some(p) if p.is_file() => out += &format!("user:    {} (loaded)\n", p.display()),
            Some(p) => out += &format!("user:    {} (not found)\n", p.display()),
            None => out += "user:    (no home directory)\n",
        }
        let project = self
            .loaded
            .sources
            .iter()
            .find(|p| p.file_name().is_some_and(|n| n == config::PROJECT_FILE));
        match project {
            Some(p) => out += &format!("project: {} (loaded)\n", p.display()),
            None => out += &format!("project: no {} found\n", config::PROJECT_FILE),
        }
        out += "\nRun `ocloc config --print` to show the effective settings.\n";
        self.emit(&out)?;
        Ok(EXIT_OK)
    }
}

#[cfg(feature = "git")]
mod git_cmds {
    use super::*;
    use crate::cli::args::{CompareArgs, DiffArgs, HistoryArgs, HotspotsArgs};
    use crate::engine::policy::{Policy, evaluate, parse_lang_limits};
    use crate::engine::{sort_files, sort_languages};
    use crate::report::{
        ClassSummary, DiffCliReport, FileEntry, HiddenSummary, LangSummary, SCHEMA_VERSION,
        ScanStats, TotalsSummary,
    };
    use ocloc_core::FileClass;
    use ocloc_git::{
        DiffOptions, DiffSource, HistoryOptions, HotspotOptions, SnapshotFilter, compare_revisions,
        compute_diff, compute_history, compute_hotspots, scan_revision,
    };

    use std::collections::HashSet;

    fn ext_set(exts: &[String]) -> Option<HashSet<String>> {
        (!exts.is_empty()).then(|| {
            exts.iter()
                .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                .collect()
        })
    }

    fn repo_path(p: &Option<PathBuf>) -> PathBuf {
        p.clone().unwrap_or_else(|| PathBuf::from("."))
    }

    impl Env {
        fn lang_names(&self, langs: &[LangId]) -> Option<HashSet<String>> {
            (!langs.is_empty()).then(|| {
                langs
                    .iter()
                    .map(|l| self.reg().name(*l).to_string())
                    .collect()
            })
        }

        /// Scans a Git revision and reshapes the snapshot into a scan report.
        pub(super) fn scan_rev(
            &self,
            cfg: &ScanConfig,
            rev: &str,
            by_file: bool,
        ) -> Result<ScanReport> {
            if cfg.tokens.is_some_and(TokenMode::is_exact) {
                bail!("--rev supports only the fast token estimate (--tokens)");
            }
            let reg = self.reg();
            let repo = cfg
                .paths
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from("."));
            let mut pathspecs = Vec::new();
            if cfg.include.is_empty() && !cfg.exclude.is_empty() {
                pathspecs.push(".".to_string());
            }
            for g in &cfg.include {
                pathspecs.push(g.clone());
            }
            for g in &cfg.exclude {
                let g = g.strip_prefix('!').unwrap_or(g);
                pathspecs.push(format!(":(exclude){g}"));
            }
            let filter = SnapshotFilter {
                min_size: cfg.min_size,
                max_size: cfg.max_size,
                exclude_languages: self.lang_names(&cfg.exclude_langs),
                extensions: ext_set(&cfg.ext),
                languages: self.lang_names(&cfg.langs),
                pathspecs,
                include_all_classes: cfg.include_all_classes,
                skip_vendored: cfg.skip_vendored,
            };
            let opts = ScanOptions {
                compute_tokens: cfg.tokens.is_some(),
                ..cfg.scan
            };
            let snap = scan_revision(&repo, rev, reg, &opts, &filter)?;
            let included = |c: FileClass| cfg.include_all_classes || !c.is_excluded_by_default();

            let mut hidden = HiddenSummary::default();
            for c in snap.by_class.iter().filter(|c| !included(c.class)) {
                let (files, lines) = match c.class {
                    FileClass::Generated => {
                        (&mut hidden.generated_files, &mut hidden.generated_lines)
                    }
                    FileClass::Vendored => (&mut hidden.vendored_files, &mut hidden.vendored_lines),
                    _ => (&mut hidden.minified_files, &mut hidden.minified_lines),
                };
                *files += c.files;
                *lines += c.counts.lines();
            }
            let mut files: Vec<FileEntry> = snap
                .by_file
                .iter()
                .filter(|f| included(f.report.class))
                .map(|f| FileEntry {
                    path: f.path.display().to_string(),
                    language: f.language.clone(),
                    class: f.report.class,
                    counts: f.report.counts,
                    bytes: f.report.bytes,
                    tokens: f.report.tokens,
                    complexity: f.report.complexity,
                })
                .collect();
            let bytes_of = |lang: &str| {
                files
                    .iter()
                    .filter(|f| f.language == lang)
                    .map(|f| f.bytes)
                    .sum()
            };
            let mut languages: Vec<LangSummary> = snap
                .languages
                .iter()
                .map(|l| LangSummary {
                    language: l.language.clone(),
                    files: l.files,
                    counts: l.counts,
                    bytes: bytes_of(&l.language),
                    tokens: l.tokens,
                    complexity: l.complexity,
                    children: Vec::new(),
                })
                .collect();
            sort_languages(&mut languages, cfg.sort);
            sort_files(&mut files, cfg.sort);
            let by_class = snap
                .by_class
                .iter()
                .map(|c| ClassSummary {
                    class: c.class,
                    files: c.files,
                    counts: c.counts,
                    bytes: snap
                        .by_file
                        .iter()
                        .filter(|f| f.report.class == c.class)
                        .map(|f| f.report.bytes)
                        .sum(),
                    tokens: c.tokens,
                })
                .collect();
            let totals = TotalsSummary {
                files: snap.files,
                counts: snap.counts,
                bytes: files.iter().map(|f| f.bytes).sum(),
                tokens: snap.tokens,
                complexity: snap.complexity,
            };
            Ok(ScanReport {
                schema_version: SCHEMA_VERSION,
                paths: vec![format!(
                    "{}@{}",
                    crate::engine::scan::display_path(&repo),
                    snap.revision.short
                )],
                languages,
                by_class,
                by_file: if by_file { files } else { Vec::new() },
                hidden,
                totals,
                stats: ScanStats {
                    files_visited: snap.by_file.len() as u64,
                    files_analyzed: snap.by_file.len() as u64,
                    ..Default::default()
                },
                show_tokens: cfg.tokens.is_some(),
                tokens_exact: false,
                tokens_budget: cfg.tokens_budget,
                show_complexity: cfg.scan.compute_complexity,
                included_all_classes: cfg.include_all_classes,
                tree: None,
            })
        }

        pub(super) fn diff(&self, a: &DiffArgs) -> Result<u8> {
            let reg = self.reg();
            let pc = &self.loaded.config.diff.policy;
            let lang_specs = pick(&a.max_code_added_lang, &pc.max_code_added_lang);
            let policy = Policy {
                max_code_added: a.max_code_added.or(pc.max_code_added),
                max_code_churn: a.max_code_churn.or(pc.max_code_churn),
                max_total_changed: a.max_total_changed.or(pc.max_total_changed),
                max_files: a.max_files.or(pc.max_files),
                max_code_added_lang: parse_lang_limits(reg, &lang_specs)?,
                min_test_ratio: a.min_test_ratio.or(pc.min_test_ratio),
            };
            if policy
                .min_test_ratio
                .is_some_and(|r| !r.is_finite() || r < 0.0)
            {
                bail!("--min-test-ratio must be a non-negative number");
            }
            let source = if a.staged {
                DiffSource::Staged
            } else if a.working_tree {
                DiffSource::Worktree {
                    include_untracked: a.include_untracked,
                }
            } else if let Some(t) = &a.merge_base {
                DiffSource::MergeBase {
                    target: t.clone(),
                    head: a.head.clone(),
                }
            } else {
                DiffSource::Range {
                    base: a.base.clone(),
                    head: a.head.clone(),
                }
            };
            let analysis = AnalysisArgs {
                complexity: a.complexity,
                ..Default::default()
            };
            let opts = DiffOptions {
                source,
                scan: ScanOptions {
                    compute_tokens: a.tokens,
                    ..self.scan_options(Some(&analysis))
                },
                extensions: ext_set(&a.ext),
                languages: self.lang_names(&resolve_langs(reg, &a.lang)?),
                pathspecs: a.pathspecs.clone(),
                include_by_file: a.by_file,
                include_all_classes: a.all || self.defaults().all.unwrap_or(false),
                detect_renames: true,
            };
            let diff = compute_diff(&repo_path(&a.repo), &opts, reg)?;
            let violations = evaluate(&diff, &policy);
            let report = DiffCliReport {
                schema_version: SCHEMA_VERSION,
                diff,
                violations,
            };
            let format = if a.markdown {
                OutputFormat::Markdown
            } else {
                self.format(&a.fmt)
            };
            let fopts = FormatOptions {
                show_tokens: a.tokens,
                show_complexity: a.complexity,
                summary_only: a.summary_only,
                ..self.format_opts()
            };
            self.emit(&format::render_diff(&report, format, &fopts))?;
            let fail =
                a.fail_on_threshold || self.loaded.config.diff.fail_on_threshold.unwrap_or(false);
            if fail && !report.violations.is_empty() {
                for v in &report.violations {
                    eprintln!("policy violation [{}]: {}", v.rule, v.message);
                }
                return Ok(EXIT_POLICY);
            }
            Ok(EXIT_OK)
        }

        pub(super) fn compare(&self, a: &CompareArgs) -> Result<u8> {
            let analysis = AnalysisArgs {
                complexity: a.complexity,
                ..Default::default()
            };
            let opts = ScanOptions {
                compute_tokens: a.tokens,
                ..self.scan_options(Some(&analysis))
            };
            let cmp =
                compare_revisions(&repo_path(&a.repo), &a.rev_a, &a.rev_b, self.reg(), &opts)?;
            let fopts = FormatOptions {
                show_tokens: a.tokens,
                show_complexity: a.complexity,
                ..self.format_opts()
            };
            self.emit(&format::render_compare(&cmp, self.format(&a.fmt), &fopts))?;
            Ok(EXIT_OK)
        }

        pub(super) fn history(&self, a: &HistoryArgs) -> Result<u8> {
            let opts = HistoryOptions {
                revision: a.rev.clone(),
                interval: a.interval,
                max_points: a.max_points,
                scan: ScanOptions {
                    compute_tokens: a.tokens,
                    ..self.scan_options(None)
                },
                include_all_classes: a.all || self.defaults().all.unwrap_or(false),
            };
            let points = compute_history(&repo_path(&a.repo), &opts, self.reg())?;
            let fopts = FormatOptions {
                show_tokens: a.tokens,
                ..self.format_opts()
            };
            self.emit(&format::render_history(
                &points,
                self.format(&a.fmt),
                &fopts,
            ))?;
            Ok(EXIT_OK)
        }

        pub(super) fn hotspots(&self, a: &HotspotsArgs) -> Result<u8> {
            let opts = HotspotOptions {
                since_days: (a.since_days > 0).then_some(a.since_days),
                max_commits: (a.max_commits > 0).then_some(a.max_commits),
                top_n: a.top,
                scan: ScanOptions {
                    compute_complexity: true,
                    ..self.scan_options(None)
                },
            };
            let entries = compute_hotspots(&repo_path(&a.repo), &opts, self.reg())?;
            let fopts = FormatOptions {
                show_complexity: true,
                ..self.format_opts()
            };
            self.emit(&format::render_hotspots(
                &entries,
                self.format(&a.fmt),
                &fopts,
            ))?;
            Ok(EXIT_OK)
        }
    }
}
