use super::table::Document;
pub(super) fn render(d: &Document) -> String {
    let mut w = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::new());
    // A CSV stream has exactly one rectangular schema. Prefer file-level data.
    if let Some(t) = d
        .tables
        .iter()
        .find(|t| t.title == "Files" || t.title == "Changed Files")
        .or_else(|| d.tables.first())
    {
        w.write_record(&t.headers).expect("CSV header");
        for row in &t.rows {
            w.write_record(row).expect("CSV row");
        }
    } else {
        w.write_record(["Summary"]).expect("CSV header");
        for note in d.notes.iter().chain(d.tail.iter()) {
            w.write_record([note]).expect("CSV row");
        }
    }
    String::from_utf8(w.into_inner().expect("CSV buffer")).expect("UTF-8 CSV")
}
