use super::table::Document;
pub(super) fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "\\|")
        .replace('\r', "")
        .replace('\n', "<br>")
}
pub(super) fn render(d: &Document) -> String {
    let mut out = format!("# {}\n\n", escape(&d.title));
    for note in &d.notes {
        out.push_str(&format!("{}\n\n", escape(note)));
    }
    for t in &d.tables {
        let details = t.title == "Changed Files";
        if details {
            out.push_str("<details><summary>Changed Files</summary>\n\n");
        } else if !t.title.is_empty() {
            out.push_str(&format!("## {}\n\n", escape(&t.title)));
        }
        out.push_str(&format!(
            "| {} |\n",
            t.headers
                .iter()
                .map(|c| escape(c))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
        out.push_str(&format!(
            "| {} |\n",
            vec!["---"; t.headers.len()].join(" | ")
        ));
        for row in &t.rows {
            out.push_str(&format!(
                "| {} |\n",
                row.iter()
                    .map(|c| escape(c))
                    .collect::<Vec<_>>()
                    .join(" | ")
            ));
        }
        out.push('\n');
        if details {
            out.push_str("</details>\n\n");
        }
    }
    for note in &d.tail {
        out.push_str(&format!("> {}\n\n", escape(note)));
    }
    out
}
