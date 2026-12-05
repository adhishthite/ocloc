use super::{
    FormatOptions,
    table::{Document, label},
};
use crate::report::DiffCliReport;
use ocloc_git::{HistoryPoint, HotspotEntry, HunkDelta, RevisionComparison};
fn delta_row(name: String, files: u64, d: &HunkDelta, reclass: bool) -> Vec<String> {
    let mut r = vec![
        name,
        files.to_string(),
        d.code_added.to_string(),
        d.code_removed.to_string(),
        d.code_net.to_string(),
        d.churn.to_string(),
        d.total_net.to_string(),
    ];
    if reclass {
        r.push(d.reclassified_lines.to_string());
    }
    r
}
pub(super) fn diff(r: &DiffCliReport, o: &FormatOptions) -> Document {
    let rdiff = &r.diff;
    let churn = rdiff.totals.churn;
    let size = match churn {
        0..50 => "XS",
        50..200 => "S",
        200..500 => "M",
        500..1500 => "L",
        _ => "XL",
    };
    let mut d = Document::new(format!("ocloc · Diff [{size}]"));
    d.notes.push(format!(
        "A: {} / M: {} / D: {} / R: {} · Physical churn: {churn} · Net: {} · Reclassified: {}",
        rdiff.files_added,
        rdiff.files_modified,
        rdiff.files_deleted,
        rdiff.files_renamed,
        rdiff.totals.total_net,
        rdiff.totals.reclassified_lines
    ));
    let reclass = rdiff.totals.reclassified_lines > 0
        || rdiff
            .languages
            .iter()
            .any(|l| l.delta.reclassified_lines > 0)
        || rdiff.by_file.iter().any(|f| f.delta.reclassified_lines > 0);
    let mut headers = vec![
        "Language",
        "Files",
        "+Code",
        "-Code",
        "Code Net",
        "Churn",
        "Total Net",
    ];
    if reclass {
        headers.push("Reclass");
    }
    let mut rows: Vec<_> = rdiff
        .languages
        .iter()
        .map(|l| delta_row(l.language.clone(), l.files, &l.delta, reclass))
        .collect();
    rows.push(delta_row(
        "Total".into(),
        rdiff.files_total,
        &rdiff.totals,
        reclass,
    ));
    d.table("", &headers, rows);
    if !rdiff.by_file.is_empty() && !o.summary_only {
        headers[0] = "Path";
        headers[1] = "Status";
        d.table(
            "Changed Files",
            &headers,
            rdiff
                .by_file
                .iter()
                .map(|f| {
                    let mut row =
                        delta_row(f.path.to_string_lossy().into_owned(), 1, &f.delta, reclass);
                    row[1] = match label(&f.status).as_str() {
                        "Added" => "A",
                        "Deleted" => "D",
                        "Renamed" => "R",
                        _ => "M",
                    }
                    .into();
                    row
                })
                .collect(),
        );
    }
    for v in &r.violations {
        d.tail.push(format!(
            "Policy violation [{}]: {} (actual {}, limit {})",
            v.rule, v.message, v.actual, v.limit
        ));
    }
    d
}
pub(super) fn compare(c: &RevisionComparison) -> Document {
    let mut d = Document::new(format!(
        "Compare: {} → {}",
        c.base.revision.short, c.head.revision.short
    ));
    d.table(
        "Snapshots",
        &[
            "Revision", "Files", "Blank", "Comment", "Code", "Total", "Tokens",
        ],
        [&c.base, &c.head]
            .into_iter()
            .map(|s| {
                vec![
                    s.revision.reference.clone(),
                    s.files.to_string(),
                    s.counts.blank.to_string(),
                    s.counts.comment.to_string(),
                    s.counts.code.to_string(),
                    s.counts.lines().to_string(),
                    s.tokens.to_string(),
                ]
            })
            .collect(),
    );
    d.table(
        "Change",
        &[
            "Language",
            "Files",
            "+Code",
            "-Code",
            "Code Net",
            "Churn",
            "Total Net",
            "Reclass",
        ],
        vec![delta_row("Total".into(), c.head.files, &c.delta, true)],
    );
    d
}
pub(super) fn history(p: &[HistoryPoint], o: &FormatOptions) -> Document {
    let mut d = Document::new("ocloc · History");
    let mut headers = vec!["Date", "OID", "Files", "Code", "Comment", "Blank", "Total"];
    if o.show_tokens {
        headers.push("Tokens");
    }
    d.table(
        "",
        &headers,
        p.iter()
            .map(|p| {
                let mut r = vec![
                    p.date_iso.clone(),
                    p.short_oid.clone(),
                    p.files.to_string(),
                    p.counts.code.to_string(),
                    p.counts.comment.to_string(),
                    p.counts.blank.to_string(),
                    p.counts.lines().to_string(),
                ];
                if o.show_tokens {
                    r.push(format!(
                        "{}{}",
                        if o.tokens_exact { "" } else { "≈" },
                        p.tokens
                    ));
                }
                r
            })
            .collect(),
    );
    let min = p.iter().map(|p| p.counts.code).min().unwrap_or(0);
    let max = p.iter().map(|p| p.counts.code).max().unwrap_or(0);
    let chars: Vec<_> = "▁▂▃▄▅▆▇█".chars().collect();
    d.tail.push(format!(
        "Code LOC: {}",
        p.iter()
            .map(|p| chars[if max == min {
                0
            } else {
                ((p.counts.code - min) as f64 / (max - min) as f64 * 7.0).round() as usize
            }])
            .collect::<String>()
    ));
    d
}
pub(super) fn hotspots(e: &[HotspotEntry]) -> Document {
    let mut d = Document::new("ocloc · Hotspots");
    d.table(
        "",
        &[
            "Rank",
            "Path",
            "Language",
            "Commits",
            "Churn",
            "Code",
            "Complexity",
            "Score",
        ],
        e.iter()
            .enumerate()
            .map(|(i, e)| {
                vec![
                    (i + 1).to_string(),
                    e.path.to_string_lossy().into_owned(),
                    e.language.clone(),
                    e.commits.to_string(),
                    e.churn.to_string(),
                    e.code.to_string(),
                    e.complexity.to_string(),
                    format!("{:.2}", e.score),
                ]
            })
            .collect(),
    );
    d
}
