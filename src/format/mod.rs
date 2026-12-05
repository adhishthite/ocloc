use crate::report::{
    BriefReport, ContextManifest, ExplainReport, LanguageListEntry, ScanReport, TreeNode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputFormat {
    #[default]
    Table,
    Json,
    Ndjson,
    Csv,
    Markdown,
    Html,
    GitHub,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FormatOptions {
    pub color: bool,
    pub show_stats: bool,
    pub show_classify: bool,
    pub show_tokens: bool,
    pub tokens_exact: bool,
    pub show_complexity: bool,
    pub summary_only: bool,
    pub budget: Option<u64>,
}

pub fn render_scan(report: &ScanReport, format: OutputFormat, _opts: &FormatOptions) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(report).unwrap_or_default(),
        _ => format!(
            "{} files, {} code\n",
            report.totals.files, report.totals.counts.code
        ),
    }
}

pub fn render_tree(
    tree: &TreeNode,
    report: &ScanReport,
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(tree).unwrap_or_default(),
        _ => format!("{} ({} code)\n", tree.name, report.totals.counts.code),
    }
}

pub fn render_context(
    manifest: &ContextManifest,
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(manifest).unwrap_or_default(),
        _ => format!("{}/{} tokens\n", manifest.used_tokens, manifest.available),
    }
}

pub fn render_brief(brief: &BriefReport, format: OutputFormat, _opts: &FormatOptions) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(brief).unwrap_or_default(),
        _ => format!("# Brief: {}\n", brief.root),
    }
}

pub fn render_explain(
    report: &ExplainReport,
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(report).unwrap_or_default(),
        _ => format!("{}: {}\n", report.path, report.language),
    }
}

pub fn render_languages(
    langs: &[LanguageListEntry],
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(langs).unwrap_or_default(),
        _ => format!("{} languages\n", langs.len()),
    }
}

#[cfg(feature = "git")]
pub fn render_diff(
    report: &crate::report::DiffCliReport,
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(report).unwrap_or_default(),
        _ => format!(
            "files: {}, +{} -{}\n",
            report.diff.files_total, report.diff.totals.code_added, report.diff.totals.code_removed
        ),
    }
}

#[cfg(feature = "git")]
pub fn render_compare(
    cmp: &ocloc_git::RevisionComparison,
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(cmp).unwrap_or_default(),
        _ => format!(
            "{} -> {}: net {}\n",
            cmp.base.revision.short, cmp.head.revision.short, cmp.delta.total_net
        ),
    }
}

#[cfg(feature = "git")]
pub fn render_history(
    points: &[ocloc_git::HistoryPoint],
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(points).unwrap_or_default(),
        _ => format!("{} history points\n", points.len()),
    }
}

#[cfg(feature = "git")]
pub fn render_hotspots(
    entries: &[ocloc_git::HotspotEntry],
    format: OutputFormat,
    _opts: &FormatOptions,
) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(entries).unwrap_or_default(),
        _ => format!("{} hotspots\n", entries.len()),
    }
}
