use serde::Serialize;
use serde_json::Value;
pub(super) fn pretty<T: Serialize + ?Sized>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("{{\"error\":{:?}}}", e.to_string()))
        + "\n"
}
pub(super) fn ndjson<T: Serialize + ?Sized>(v: &T, summary_only: bool) -> String {
    let Ok(value) = serde_json::to_value(v) else {
        return String::new();
    };
    let rows = if let Value::Array(rows) = &value {
        rows.clone()
    } else {
        let keys: &[&str] = if summary_only {
            &["languages", "included", "lines"]
        } else {
            &["by_file", "languages", "included", "lines", "children"]
        };
        keys.iter()
            .find_map(|k| {
                value
                    .get(k)
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty())
            })
            .cloned()
            .unwrap_or_else(|| vec![value])
    };
    rows.iter()
        .filter_map(|r| serde_json::to_string(r).ok().map(|s| s + "\n"))
        .collect()
}
