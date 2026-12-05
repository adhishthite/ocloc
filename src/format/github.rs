#[cfg(feature = "git")]
pub(super) fn annotations(v: &[crate::report::PolicyViolation]) -> String {
    fn escape(s: &str) -> String {
        s.replace('%', "%25")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    }
    v.iter()
        .map(|v| {
            format!(
                "::error title=ocloc policy violation::{}\n",
                escape(&format!(
                    "[{}] {} (actual {}, limit {})",
                    v.rule, v.message, v.actual, v.limit
                ))
            )
        })
        .collect()
}
