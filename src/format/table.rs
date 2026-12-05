use super::FormatOptions;
use crate::report::*;
use ocloc_core::Counts;
use owo_colors::OwoColorize;

#[derive(Default)]
pub(super) struct Document {
    pub title: String,
    pub notes: Vec<String>,
    pub tables: Vec<Table>,
    pub tail: Vec<String>,
}
pub(super) struct Table {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}
impl Document {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }
    pub fn table(&mut self, title: &str, headers: &[&str], rows: Vec<Vec<String>>) {
        self.tables.push(Table {
            title: title.into(),
            headers: headers.iter().map(|x| (*x).into()).collect(),
            rows,
        });
    }
}
fn clean(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_control() {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}
pub(super) fn render(doc: &Document, opts: &FormatOptions) -> String {
    let title = clean(&doc.title);
    let mut out = if opts.color {
        format!("{}\n", title.bold())
    } else {
        format!("{title}\n")
    };
    for note in &doc.notes {
        out.push_str(&format!("{}\n", clean(note)));
    }
    for table in &doc.tables {
        if table.title == "Tree data" {
            continue;
        }
        if table.title == "Lines" {
            for row in &table.rows {
                out.push_str(&format!(
                    "{:>5} │ {} │ {}\n",
                    clean(&row[0]),
                    clean(&row[1]),
                    clean(&row[2])
                ));
            }
            continue;
        }
        if !table.title.is_empty() {
            out.push_str(&format!("\n{}\n", clean(&table.title)));
        }
        let rows: Vec<_> = std::iter::once(&table.headers)
            .chain(table.rows.iter())
            .map(|row| row.iter().map(|c| clean(c)).collect::<Vec<_>>())
            .collect();
        let widths: Vec<_> = (0..table.headers.len())
            .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
            .collect();
        for (n, row) in rows.iter().enumerate() {
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    out.push_str("  ");
                }
                out.push_str(cell);
                if i + 1 < row.len() {
                    out.push_str(&" ".repeat(widths[i] - cell.chars().count()));
                }
            }
            out.push('\n');
            if n == 0 {
                out.push_str(
                    &widths
                        .iter()
                        .map(|w| "─".repeat(*w))
                        .collect::<Vec<_>>()
                        .join("  "),
                );
                out.push('\n');
            }
        }
    }
    for note in &doc.tail {
        out.push_str(&clean(note));
        out.push('\n');
    }
    out
}
fn counts(c: Counts) -> Vec<String> {
    vec![
        c.blank.to_string(),
        c.comment.to_string(),
        c.code.to_string(),
        c.lines().to_string(),
    ]
}
fn tokens(n: u64, exact: bool) -> String {
    format!("{}{n}", if exact { "" } else { "≈" })
}
fn scan_row(
    name: &str,
    files: u64,
    c: Counts,
    tok: u64,
    complexity: u64,
    r: &ScanReport,
    o: &FormatOptions,
) -> Vec<String> {
    let mut row = vec![name.into(), files.to_string()];
    row.extend(counts(c));
    if r.show_tokens || o.show_tokens {
        row.push(tokens(tok, r.tokens_exact));
    }
    if r.show_complexity || o.show_complexity {
        row.push(complexity.to_string());
    }
    row
}
pub(super) fn scan(r: &ScanReport, o: &FormatOptions) -> Document {
    let mut d = Document::new("ocloc · Source summary");
    let mut headers = vec!["Language", "Files", "Blank", "Comment", "Code", "Total"];
    if r.show_tokens || o.show_tokens {
        headers.push("Tokens");
    }
    if r.show_complexity || o.show_complexity {
        headers.push("Complexity");
    }
    let mut rows: Vec<_> = r
        .languages
        .iter()
        .map(|l| scan_row(&l.language, l.files, l.counts, l.tokens, l.complexity, r, o))
        .collect();
    rows.push(scan_row(
        "Total",
        r.totals.files,
        r.totals.counts,
        r.totals.tokens,
        r.totals.complexity,
        r,
        o,
    ));
    d.table("", &headers, rows);
    if let Some(b) = r.tokens_budget.or(o.budget) {
        d.tail.push(format!(
            "Tokens: {} / {b} ({:.1}% of budget)",
            tokens(r.totals.tokens, r.tokens_exact),
            percent(r.totals.tokens, b)
        ));
    }
    if !r.included_all_classes && r.hidden.hidden_code_lines() > 0 {
        let h = &r.hidden;
        d.tail.push(format!("Hidden: generated {} files / {} lines; vendored {} files / {} lines; minified {} files / {} lines (pass --all to include)",h.generated_files,h.generated_lines,h.vendored_files,h.vendored_lines,h.minified_files,h.minified_lines));
    }
    if o.show_classify && !r.by_class.is_empty() {
        d.table(
            "Classes",
            &["Class", "Files", "Blank", "Comment", "Code", "Total"],
            r.by_class
                .iter()
                .map(|c| {
                    let mut row = vec![label(&c.class), c.files.to_string()];
                    row.extend(counts(c.counts));
                    row
                })
                .collect(),
        );
    }
    if !r.by_file.is_empty() && !o.summary_only {
        let mut fh = headers.clone();
        fh[0] = "Path";
        fh[1] = "Language";
        d.table(
            "Files",
            &fh,
            r.by_file
                .iter()
                .map(|f| {
                    let mut row = scan_row(
                        &f.path,
                        1,
                        f.counts,
                        f.tokens,
                        u64::from(f.complexity),
                        r,
                        o,
                    );
                    row[1] = f.language.clone();
                    row
                })
                .collect(),
        );
    }
    if o.show_stats {
        let elapsed = r.stats.elapsed_seconds.unwrap_or(0.0);
        let rate = |v: u64| {
            if elapsed > 0.0 {
                v as f64 / elapsed
            } else {
                0.0
            }
        };
        d.tail.push(format!("Elapsed: {elapsed:.3}s · Files/s: {:.1} · Lines/s: {:.1} · ignored: {} · binary: {} · empty: {} · duplicate: {} · errored: {}",rate(r.stats.files_analyzed),rate(r.totals.counts.lines()),r.stats.files_ignored,r.stats.files_binary,r.stats.files_empty,r.stats.files_duplicate,r.stats.files_errored));
    }
    d
}
pub(super) fn label<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        })
        .unwrap_or_default()
}
pub(super) fn percent(n: u64, d: u64) -> f64 {
    if d == 0 {
        if n == 0 { 0.0 } else { 100.0 }
    } else {
        n as f64 / d as f64 * 100.0
    }
}
fn bar(n: u64, d: u64) -> String {
    let filled = (percent(n, d) / 100.0 * 12.0).clamp(0.0, 12.0).round() as usize;
    format!("{}{}", "█".repeat(filled), "░".repeat(12 - filled))
}
pub(super) fn tree(t: &TreeNode, o: &FormatOptions) -> Document {
    fn visit(
        t: &TreeNode,
        total: u64,
        prefix: &str,
        connector: &str,
        o: &FormatOptions,
        lines: &mut Vec<String>,
    ) {
        let languages = t
            .top_languages
            .iter()
            .take(3)
            .map(|(l, _)| l.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "{prefix}{connector}{} {} {:5.1}%  {} code{}  {languages}",
            t.name,
            bar(t.counts.code, total),
            percent(t.counts.code, total),
            t.counts.code,
            if o.show_tokens {
                format!(" / {} tokens", tokens(t.tokens, o.tokens_exact))
            } else {
                String::new()
            }
        ));
        let next = format!(
            "{prefix}{}",
            match connector {
                "├── " => "│   ",
                "└── " => "    ",
                _ => "",
            }
        );
        for (i, c) in t.children.iter().enumerate() {
            visit(
                c,
                total,
                &next,
                if i + 1 == t.children.len() {
                    "└── "
                } else {
                    "├── "
                },
                o,
                lines,
            );
        }
    }
    let mut d = Document::new("ocloc · Tree");
    visit(t, t.counts.code, "", "", o, &mut d.tail);
    fn rows(t: &TreeNode, out: &mut Vec<Vec<String>>, o: &FormatOptions) {
        out.push(vec![
            t.path.clone(),
            t.files.to_string(),
            t.counts.blank.to_string(),
            t.counts.comment.to_string(),
            t.counts.code.to_string(),
            t.counts.lines().to_string(),
            tokens(t.tokens, o.tokens_exact),
        ]);
        for c in &t.children {
            rows(c, out, o);
        }
    }
    let mut data = Vec::new();
    rows(t, &mut data, o);
    d.table(
        "Tree data",
        &[
            "Path", "Files", "Blank", "Comment", "Code", "Total", "Tokens",
        ],
        data,
    );
    d
}
pub(super) fn context(m: &ContextManifest) -> Document {
    let mut d = Document::new("ocloc · Context budget");
    d.notes.push(format!(
        "{} {} / {} ({:.1}%) · {}",
        bar(m.used_tokens, m.available),
        m.used_tokens,
        m.available,
        percent(m.used_tokens, m.available),
        if m.fits { "fits" } else { "over budget" }
    ));
    d.table(
        "Included",
        &["Path", "Language", "Tokens", "Reason"],
        m.included
            .iter()
            .map(|i| {
                vec![
                    i.path.clone(),
                    i.language.clone(),
                    tokens(i.tokens, m.exact),
                    i.reason.clone(),
                ]
            })
            .collect(),
    );
    d.table(
        "Omitted",
        &["Path", "Tokens", "Reason"],
        m.omitted
            .iter()
            .map(|i| vec![i.path.clone(), tokens(i.tokens, m.exact), i.reason.clone()])
            .collect(),
    );
    d
}
pub(super) fn brief(b: &BriefReport) -> Document {
    let mut d = Document::new(format!("Brief: {}", b.root));
    d.notes
        .push(format!("Build systems: {}", b.build_systems.join(", ")));
    d.notes.push(format!(
        "{} files · {} code · {} comment · {} blank · {} total · {} tokens",
        b.total_files,
        b.counts.code,
        b.counts.comment,
        b.counts.blank,
        b.counts.lines(),
        tokens(b.tokens, b.tokens_exact)
    ));
    d.notes.push(format!(
        "Test ratio: {:.1}% · Comment density: {:.1}% · Generated share: {:.1}%",
        b.test_ratio * 100.0,
        b.comment_density * 100.0,
        b.generated_share * 100.0
    ));
    d.table(
        "Top languages",
        &["Language", "Files", "Code"],
        b.top_languages
            .iter()
            .take(10)
            .map(|l| {
                vec![
                    l.language.clone(),
                    l.files.to_string(),
                    l.counts.code.to_string(),
                ]
            })
            .collect(),
    );
    d.table(
        "Top directories",
        &["Path", "Files", "Code"],
        b.top_dirs
            .iter()
            .take(10)
            .map(|t| {
                vec![
                    t.path.clone(),
                    t.files.to_string(),
                    t.counts.code.to_string(),
                ]
            })
            .collect(),
    );
    d.table(
        "Largest files",
        &["Path", "Language", "Code"],
        b.largest_files
            .iter()
            .take(10)
            .map(|f| {
                vec![
                    f.path.clone(),
                    f.language.clone(),
                    f.counts.code.to_string(),
                ]
            })
            .collect(),
    );
    d
}
pub(super) fn explain(r: &ExplainReport) -> Document {
    let mut d = Document::new(format!("Explain: {}", r.path));
    d.notes.push(format!(
        "{} · {} · {}",
        r.language,
        r.detection_reason,
        label(&r.class)
    ));
    d.notes.push(format!(
        "{} code · {} comment · {} blank · {} total",
        r.counts.code,
        r.counts.comment,
        r.counts.blank,
        r.counts.lines()
    ));
    d.table(
        "Lines",
        &["Line", "Class", "Text"],
        r.lines
            .iter()
            .map(|l| vec![l.line_number.to_string(), label(&l.class), l.text.clone()])
            .collect(),
    );
    d
}
pub(super) fn languages(l: &[LanguageListEntry]) -> Document {
    let mut d = Document::new("ocloc · Languages");
    d.table(
        "",
        &[
            "ID",
            "Language",
            "Category",
            "Extensions",
            "Filenames",
            "Builtin",
        ],
        l.iter()
            .map(|l| {
                vec![
                    l.id.to_string(),
                    l.name.clone(),
                    l.category.clone(),
                    l.extensions.join(", "),
                    l.filenames.join(", "),
                    l.builtin.to_string(),
                ]
            })
            .collect(),
    );
    d
}
