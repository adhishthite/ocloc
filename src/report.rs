use ocloc_core::{Counts, FileClass, LineClass};
use serde::Serialize;

pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ChildLangSummary {
    pub language: String,
    pub counts: Counts,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LangSummary {
    pub language: String,
    pub files: u64,
    pub counts: Counts,
    pub bytes: u64,
    pub tokens: u64,
    pub complexity: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ChildLangSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClassSummary {
    pub class: FileClass,
    pub files: u64,
    pub counts: Counts,
    pub bytes: u64,
    pub tokens: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HiddenSummary {
    pub generated_files: u64,
    pub generated_lines: u64,
    pub vendored_files: u64,
    pub vendored_lines: u64,
    pub minified_files: u64,
    pub minified_lines: u64,
    pub binary_files: u64,
    pub empty_files: u64,
    pub duplicate_files: u64,
    pub errored_files: u64,
}

impl HiddenSummary {
    pub const fn hidden_code_files(&self) -> u64 {
        self.generated_files + self.vendored_files + self.minified_files
    }

    pub const fn hidden_code_lines(&self) -> u64 {
        self.generated_lines + self.vendored_lines + self.minified_lines
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub path: String,
    pub language: String,
    pub class: FileClass,
    pub counts: Counts,
    pub bytes: u64,
    pub tokens: u64,
    pub complexity: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TotalsSummary {
    pub files: u64,
    pub counts: Counts,
    pub bytes: u64,
    pub tokens: u64,
    pub complexity: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanStats {
    pub files_visited: u64,
    pub files_analyzed: u64,
    pub files_ignored: u64,
    pub files_empty: u64,
    pub files_binary: u64,
    pub files_duplicate: u64,
    pub files_errored: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<FileClass>,
    pub files: u64,
    pub counts: Counts,
    pub bytes: u64,
    pub tokens: u64,
    pub complexity: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub top_languages: Vec<(String, u64)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanReport {
    pub schema_version: u32,
    pub paths: Vec<String>,
    pub languages: Vec<LangSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by_class: Vec<ClassSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by_file: Vec<FileEntry>,
    pub hidden: HiddenSummary,
    pub totals: TotalsSummary,
    pub stats: ScanStats,
    pub show_tokens: bool,
    pub tokens_exact: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_budget: Option<u64>,
    pub show_complexity: bool,
    pub included_all_classes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree: Option<TreeNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextItem {
    pub path: String,
    pub language: String,
    pub class: FileClass,
    pub tokens: u64,
    pub lines: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextOmission {
    pub path: String,
    pub tokens: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextManifest {
    pub schema_version: u32,
    pub source: String,
    pub tokenizer: String,
    pub exact: bool,
    pub budget: u64,
    pub reserved: u64,
    pub available: u64,
    pub used_tokens: u64,
    pub remaining_tokens: u64,
    pub fits: bool,
    pub included: Vec<ContextItem>,
    pub omitted: Vec<ContextOmission>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BriefReport {
    pub schema_version: u32,
    pub root: String,
    pub total_files: u64,
    pub counts: Counts,
    pub bytes: u64,
    pub tokens: u64,
    pub tokens_exact: bool,
    pub test_ratio: f64,
    pub comment_density: f64,
    pub generated_share: f64,
    pub build_systems: Vec<String>,
    pub top_languages: Vec<LangSummary>,
    pub top_dirs: Vec<TreeNode>,
    pub largest_files: Vec<FileEntry>,
    pub hidden: HiddenSummary,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplainLine {
    pub line_number: usize,
    pub class: LineClass,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplainReport {
    pub schema_version: u32,
    pub path: String,
    pub language: String,
    pub detection_reason: String,
    pub class: FileClass,
    pub is_binary: bool,
    pub is_minified: bool,
    pub counts: Counts,
    pub tokens: u64,
    pub complexity: u32,
    pub lines: Vec<ExplainLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LanguageListEntry {
    pub id: u16,
    pub name: String,
    pub category: String,
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PolicyViolation {
    pub rule: String,
    pub message: String,
    pub actual: String,
    pub limit: String,
}

#[cfg(feature = "git")]
#[derive(Debug, Clone, Serialize)]
pub struct DiffCliReport {
    pub schema_version: u32,
    #[serde(flatten)]
    pub diff: ocloc_git::DiffReport,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<PolicyViolation>,
}
