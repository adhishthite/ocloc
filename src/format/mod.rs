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

mod csv_fmt;
#[cfg(feature = "git")]
mod git_tables;
mod github;
mod html;
mod json;
mod markdown;
mod table;

fn render<T: serde::Serialize + ?Sized>(
    value: &T,
    doc: table::Document,
    format: OutputFormat,
    opts: &FormatOptions,
    kind: &str,
) -> String {
    match format {
        OutputFormat::Table => table::render(&doc, opts),
        OutputFormat::Json => json::pretty(value),
        OutputFormat::Ndjson => json::ndjson(value, opts.summary_only),
        OutputFormat::Csv => csv_fmt::render(&doc),
        OutputFormat::Markdown | OutputFormat::GitHub => markdown::render(&doc),
        OutputFormat::Html => html::render(value, &doc, kind),
    }
}
pub fn render_scan(report: &ScanReport, format: OutputFormat, opts: &FormatOptions) -> String {
    render(report, table::scan(report, opts), format, opts, "scan")
}
pub fn render_tree(
    tree: &TreeNode,
    report: &ScanReport,
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(
        tree,
        table::tree(
            tree,
            &FormatOptions {
                show_tokens: opts.show_tokens || report.show_tokens,
                tokens_exact: report.tokens_exact,
                ..*opts
            },
        ),
        format,
        opts,
        "tree",
    )
}
pub fn render_context(
    manifest: &ContextManifest,
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(manifest, table::context(manifest), format, opts, "context")
}
pub fn render_brief(brief: &BriefReport, format: OutputFormat, opts: &FormatOptions) -> String {
    render(brief, table::brief(brief), format, opts, "brief")
}
pub fn render_explain(
    report: &ExplainReport,
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(report, table::explain(report), format, opts, "explain")
}
pub fn render_languages(
    langs: &[LanguageListEntry],
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(langs, table::languages(langs), format, opts, "languages")
}
#[cfg(feature = "git")]
pub fn render_diff(
    report: &crate::report::DiffCliReport,
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    let annotations = if format == OutputFormat::GitHub {
        github::annotations(&report.violations)
    } else {
        String::new()
    };
    annotations + &render(report, git_tables::diff(report, opts), format, opts, "diff")
}
#[cfg(feature = "git")]
pub fn render_compare(
    cmp: &ocloc_git::RevisionComparison,
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(cmp, git_tables::compare(cmp), format, opts, "compare")
}
#[cfg(feature = "git")]
pub fn render_history(
    points: &[ocloc_git::HistoryPoint],
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(
        points,
        git_tables::history(points, opts),
        format,
        opts,
        "history",
    )
}
#[cfg(feature = "git")]
pub fn render_hotspots(
    entries: &[ocloc_git::HotspotEntry],
    format: OutputFormat,
    opts: &FormatOptions,
) -> String {
    render(
        entries,
        git_tables::hotspots(entries),
        format,
        opts,
        "hotspots",
    )
}

#[cfg(test)]
mod tests;
