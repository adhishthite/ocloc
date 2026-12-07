//! Command-line interface definition.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};

use crate::engine::{SortBy, TokenMode, parse_bytes, parse_count};
use crate::format::OutputFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatChoice {
    Table,
    Json,
    Ndjson,
    Csv,
    #[value(alias = "markdown")]
    #[serde(alias = "markdown")]
    Md,
    Html,
    Github,
}

impl From<FormatChoice> for OutputFormat {
    fn from(f: FormatChoice) -> Self {
        match f {
            FormatChoice::Table => Self::Table,
            FormatChoice::Json => Self::Json,
            FormatChoice::Ndjson => Self::Ndjson,
            FormatChoice::Csv => Self::Csv,
            FormatChoice::Md => Self::Markdown,
            FormatChoice::Html => Self::Html,
            FormatChoice::Github => Self::GitHub,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocstringArg {
    Comment,
    Code,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmbeddedArg {
    Nested,
    Split,
    Ignore,
}

#[derive(Debug, Parser)]
#[command(
    name = "ocloc",
    version,
    about = "Fast, accurate lines-of-code, Git churn, and LLM context-budget CLI",
    after_help = "Exit codes: 0 = ok, 1 = error, 2 = policy violation (with --fail-on-threshold)."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[command(flatten)]
    pub scan: ScanArgs,
    #[command(flatten)]
    pub global: GlobalArgs,
}

#[derive(Debug, Args)]
pub struct GlobalArgs {
    /// When to color output (NO_COLOR is respected in auto mode)
    #[arg(long, value_enum, global = true)]
    pub color: Option<ColorChoice>,
    /// Write output to FILE instead of stdout
    #[arg(short, long, value_name = "FILE", global = true)]
    pub output: Option<PathBuf>,
    /// Report skipped and unreadable files on stderr
    #[arg(short, long, global = true)]
    pub verbose: bool,
}

#[derive(Debug, Args)]
pub struct FormatArgs {
    /// Output format
    #[arg(long, value_enum, conflicts_with_all = ["json", "csv"])]
    pub format: Option<FormatChoice>,
    /// Alias for --format json
    #[arg(long, conflicts_with = "csv")]
    pub json: bool,
    /// Alias for --format csv
    #[arg(long)]
    pub csv: bool,
}

impl FormatArgs {
    pub fn choice(&self) -> Option<FormatChoice> {
        if self.json {
            Some(FormatChoice::Json)
        } else if self.csv {
            Some(FormatChoice::Csv)
        } else {
            self.format
        }
    }
}

/// File selection and traversal options.
#[derive(Debug, Args, Default)]
pub struct FilterArgs {
    /// Only count files with these extensions (comma-separated or repeated)
    #[arg(long, value_delimiter = ',', value_name = "EXT")]
    pub ext: Vec<String>,
    /// Only count these languages
    #[arg(long, value_delimiter = ',', value_name = "LANG")]
    pub lang: Vec<String>,
    /// Skip these languages
    #[arg(long, value_delimiter = ',', value_name = "LANG")]
    pub exclude_lang: Vec<String>,
    /// Only include paths matching these globs
    #[arg(long, value_name = "GLOB")]
    pub include: Vec<String>,
    /// Exclude paths matching these globs
    #[arg(long, value_name = "GLOB")]
    pub exclude: Vec<String>,
    /// Extra ignore file with .gitignore syntax
    #[arg(long, value_name = "FILE")]
    pub ignore_file: Vec<PathBuf>,
    /// Include hidden files and directories (VCS directories are always skipped)
    #[arg(long)]
    pub hidden: bool,
    /// Do not respect .gitignore, .ignore, or global Git excludes
    #[arg(long)]
    pub no_ignore: bool,
    /// Follow symbolic links
    #[arg(long)]
    pub follow_symlinks: bool,
    /// Skip files smaller than SIZE (e.g. 1k)
    #[arg(long, value_parser = parse_bytes, value_name = "SIZE")]
    pub min_size: Option<u64>,
    /// Skip files larger than SIZE (e.g. 2m)
    #[arg(long, value_parser = parse_bytes, value_name = "SIZE")]
    pub max_size: Option<u64>,
    /// Do not count empty files in language totals
    #[arg(long)]
    pub skip_empty: bool,
    /// Do not enter vendored directories (node_modules, vendor, third_party, ...) below
    /// a scan root; their files are never read. Cannot be combined with --all
    #[arg(long)]
    pub skip_vendored: bool,
    /// Count files with identical content once
    #[arg(long)]
    pub dedup: bool,
    /// Worker threads (0 = all cores)
    #[arg(short = 'j', long, value_name = "N")]
    pub threads: Option<usize>,
}

/// Counting options.
#[derive(Debug, Args, Default)]
pub struct AnalysisArgs {
    /// Count LLM tokens: fast estimate, or exact o200k/cl100k (needs tokens-exact feature)
    #[arg(
        long,
        value_enum,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "fast",
        value_name = "MODE"
    )]
    pub tokens: Option<TokenMode>,
    /// Compute cyclomatic complexity
    #[arg(long)]
    pub complexity: bool,
    /// Count docstrings as comments or code
    #[arg(long, value_enum)]
    pub docstrings: Option<DocstringArg>,
    /// Report embedded languages nested in the host, split out, or ignored
    #[arg(long, value_enum)]
    pub embedded: Option<EmbeddedArg>,
    /// Include generated, vendored, and minified files in totals
    #[arg(long)]
    pub all: bool,
}

#[derive(Debug, Args)]
pub struct ScanArgs {
    /// Files or directories to count ("-" reads stdin)
    #[arg(value_name = "PATHS")]
    pub paths: Vec<PathBuf>,
    #[command(flatten)]
    pub fmt: FormatArgs,
    /// Count a Git revision instead of the working tree
    #[cfg(feature = "git")]
    #[arg(long, value_name = "REV")]
    pub rev: Option<String>,
    /// List every file
    #[arg(long)]
    pub by_file: bool,
    /// Show the breakdown by file class (source, test, docs, ...)
    #[arg(long)]
    pub classify: bool,
    /// Compare total tokens against a budget (e.g. 200k); implies --tokens
    #[arg(long, value_parser = parse_count, value_name = "SIZE")]
    pub budget: Option<u64>,
    /// Sort rows by this column
    #[arg(long, value_enum)]
    pub sort: Option<SortBy>,
    /// Show only the first N rows
    #[arg(long, value_name = "N")]
    pub top: Option<usize>,
    /// Show traversal statistics
    #[arg(long)]
    pub stats: bool,
    #[command(flatten)]
    pub analysis: AnalysisArgs,
    #[command(flatten)]
    pub filter: FilterArgs,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Directory tree with per-directory totals
    Tree(TreeArgs),
    /// Line churn between Git revisions, the index, or the working tree
    #[cfg(feature = "git")]
    Diff(DiffArgs),
    /// Compare totals of two Git revisions
    #[cfg(feature = "git")]
    Compare(CompareArgs),
    /// Plan which files fit into an LLM context budget
    Context(ContextArgs),
    /// One-screen summary of a codebase
    Brief(BriefArgs),
    /// Line counts over Git history
    #[cfg(feature = "git")]
    History(HistoryArgs),
    /// Files with the most churn times complexity
    #[cfg(feature = "git")]
    Hotspots(HotspotsArgs),
    /// Show how each line of a file is classified
    Explain(ExplainArgs),
    /// List supported languages
    Languages(LanguagesArgs),
    /// Show configuration files and effective settings
    Config(ConfigArgs),
    /// Generate shell completions
    Completions(CompletionsArgs),
}

#[derive(Debug, Args)]
pub struct TreeArgs {
    /// Directory to scan
    pub path: Option<PathBuf>,
    /// Levels to show (0 = unlimited)
    #[arg(long, default_value_t = 2)]
    pub depth: usize,
    #[arg(long, value_enum)]
    pub sort: Option<SortBy>,
    #[command(flatten)]
    pub fmt: FormatArgs,
    #[command(flatten)]
    pub analysis: AnalysisArgs,
    #[command(flatten)]
    pub filter: FilterArgs,
}

#[cfg(feature = "git")]
#[derive(Debug, Args)]
pub struct DiffArgs {
    /// Repository (or a path inside it)
    pub repo: Option<PathBuf>,
    /// Base revision (default: HEAD~1)
    #[arg(long, conflicts_with_all = ["merge_base", "staged", "working_tree"])]
    pub base: Option<String>,
    /// Head revision (default: HEAD)
    #[arg(long, conflicts_with_all = ["staged", "working_tree"])]
    pub head: Option<String>,
    /// Diff from the merge base of HEAD (or --head) and REV
    #[arg(long, value_name = "REV", conflicts_with_all = ["staged", "working_tree"])]
    pub merge_base: Option<String>,
    /// HEAD vs the index
    #[arg(long, conflicts_with = "working_tree")]
    pub staged: bool,
    /// Index vs the working tree
    #[arg(long)]
    pub working_tree: bool,
    /// Include untracked files with --working-tree
    #[arg(long, requires = "working_tree")]
    pub include_untracked: bool,
    /// List every changed file
    #[arg(long)]
    pub by_file: bool,
    /// Hide per-file and per-language detail
    #[arg(long)]
    pub summary_only: bool,
    /// Report token deltas (fast estimate)
    #[arg(long)]
    pub tokens: bool,
    /// Report complexity deltas
    #[arg(long)]
    pub complexity: bool,
    /// Include generated, vendored, and minified files in totals
    #[arg(long)]
    pub all: bool,
    /// Only files with these extensions
    #[arg(long, value_delimiter = ',', value_name = "EXT")]
    pub ext: Vec<String>,
    /// Only these languages
    #[arg(long, value_delimiter = ',', value_name = "LANG")]
    pub lang: Vec<String>,
    /// Maximum code lines added
    #[arg(long, value_name = "N")]
    pub max_code_added: Option<u64>,
    /// Maximum code lines added + removed
    #[arg(long, value_name = "N")]
    pub max_code_churn: Option<u64>,
    /// Maximum physical lines added + removed
    #[arg(long, value_name = "N")]
    pub max_total_changed: Option<u64>,
    /// Maximum files changed
    #[arg(long, value_name = "N")]
    pub max_files: Option<u64>,
    /// Per-language code-added limit, LANG:N (repeatable or comma-separated)
    #[arg(long, value_name = "LANG:N")]
    pub max_code_added_lang: Vec<String>,
    /// Minimum test code added per source code line added (e.g. 0.5)
    #[arg(long, value_name = "RATIO")]
    pub min_test_ratio: Option<f64>,
    /// Exit with code 2 when a threshold is violated
    #[arg(long)]
    pub fail_on_threshold: bool,
    #[command(flatten)]
    pub fmt: FormatArgs,
    /// Alias for --format md
    #[arg(long, conflicts_with_all = ["format", "json", "csv"])]
    pub markdown: bool,
    /// Limit the diff to these Git pathspecs
    #[arg(last = true, value_name = "PATHSPEC")]
    pub pathspecs: Vec<String>,
}

#[cfg(feature = "git")]
#[derive(Debug, Args)]
pub struct CompareArgs {
    pub rev_a: String,
    pub rev_b: String,
    /// Repository (or a path inside it)
    pub repo: Option<PathBuf>,
    /// Report token totals (fast estimate)
    #[arg(long)]
    pub tokens: bool,
    #[arg(long)]
    pub complexity: bool,
    #[command(flatten)]
    pub fmt: FormatArgs,
}

#[derive(Debug, Args)]
pub struct ContextArgs {
    /// Directory to plan
    pub path: Option<PathBuf>,
    /// Total context window (e.g. 128k, 1m)
    #[arg(long, value_parser = parse_count, default_value = "128k", value_name = "SIZE")]
    pub budget: u64,
    /// Tokens kept free for prompt and answer (e.g. 8k)
    #[arg(long, value_parser = parse_count, default_value = "0", value_name = "SIZE")]
    pub reserve: u64,
    /// Rank files changed since the merge base with REV first
    #[cfg(feature = "git")]
    #[arg(long, value_name = "REV", conflicts_with_all = ["staged", "working_tree"])]
    pub merge_base: Option<String>,
    /// Rank staged files first
    #[cfg(feature = "git")]
    #[arg(long, conflicts_with = "working_tree")]
    pub staged: bool,
    /// Rank modified and untracked working-tree files first
    #[cfg(feature = "git")]
    #[arg(long)]
    pub working_tree: bool,
    /// Tokenizer used to count packed files
    #[arg(long, value_enum, default_value_t = TokenMode::Fast)]
    pub tokenizer: TokenMode,
    #[command(flatten)]
    pub fmt: FormatArgs,
    #[command(flatten)]
    pub filter: FilterArgs,
}

#[derive(Debug, Args)]
pub struct BriefArgs {
    /// Project root
    pub path: Option<PathBuf>,
    #[command(flatten)]
    pub fmt: FormatArgs,
    #[command(flatten)]
    pub filter: FilterArgs,
}

#[cfg(feature = "git")]
#[derive(Debug, Args)]
pub struct HistoryArgs {
    /// Repository (or a path inside it)
    pub repo: Option<PathBuf>,
    /// Revision to walk back from (default: HEAD)
    #[arg(long)]
    pub rev: Option<String>,
    /// Sampling: daily, weekly, monthly, commit, or every N commits
    #[arg(long, default_value = "commit", value_parser = parse_interval)]
    pub interval: ocloc_git::HistoryInterval,
    /// Maximum points to report
    #[arg(long, value_name = "N")]
    pub max_points: Option<usize>,
    /// Report token totals (fast estimate)
    #[arg(long)]
    pub tokens: bool,
    /// Include generated, vendored, and minified files in totals
    #[arg(long)]
    pub all: bool,
    #[command(flatten)]
    pub fmt: FormatArgs,
}

#[cfg(feature = "git")]
pub fn parse_interval(s: &str) -> Result<ocloc_git::HistoryInterval, String> {
    use ocloc_git::HistoryInterval as I;
    Ok(match s.to_ascii_lowercase().as_str() {
        "daily" | "day" => I::Daily,
        "weekly" | "week" => I::Weekly,
        "monthly" | "month" => I::Monthly,
        "commit" | "every-commit" | "all" => I::EveryCommit,
        n => match n.parse::<usize>() {
            Ok(n) if n > 0 => I::Commits(n),
            _ => {
                return Err(format!(
                    "invalid interval {s:?} (expected daily, weekly, monthly, commit, or N > 0)"
                ));
            }
        },
    })
}

#[cfg(feature = "git")]
#[derive(Debug, Args)]
pub struct HotspotsArgs {
    /// Repository (or a path inside it)
    pub repo: Option<PathBuf>,
    /// Only count commits from the last N days
    #[arg(long, default_value_t = 90)]
    pub since_days: u64,
    /// Maximum commits to examine
    #[arg(long, default_value_t = 1000)]
    pub max_commits: usize,
    /// Number of files to report
    #[arg(long, default_value_t = 20)]
    pub top: usize,
    #[command(flatten)]
    pub fmt: FormatArgs,
}

#[derive(Debug, Args)]
pub struct ExplainArgs {
    pub file: PathBuf,
    /// Only show lines in this range (e.g. 10..40)
    #[arg(long, value_parser = crate::engine::explain::LineRange::parse, value_name = "START..END")]
    pub lines: Option<crate::engine::explain::LineRange>,
    #[arg(long, value_enum)]
    pub docstrings: Option<DocstringArg>,
    #[command(flatten)]
    pub fmt: FormatArgs,
}

#[derive(Debug, Args)]
pub struct LanguagesArgs {
    /// Filter by name or extension (case-insensitive substring)
    #[arg(long)]
    pub search: Option<String>,
    #[command(flatten)]
    pub fmt: FormatArgs,
}

#[derive(Debug, Args)]
pub struct ConfigArgs {
    /// Print the effective merged configuration as TOML
    #[arg(long)]
    pub print: bool,
}

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    pub shell: clap_complete::Shell,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn bare_tokens_means_fast() {
        let cli = Cli::try_parse_from(["ocloc", "--tokens", "src"]).unwrap();
        assert_eq!(cli.scan.analysis.tokens, Some(TokenMode::Fast));
        assert_eq!(cli.scan.paths, [PathBuf::from("src")]);
        let cli = Cli::try_parse_from(["ocloc", "--tokens=o200k"]).unwrap();
        assert_eq!(cli.scan.analysis.tokens, Some(TokenMode::O200k));
    }

    #[test]
    fn json_conflicts_with_format() {
        assert!(Cli::try_parse_from(["ocloc", "--json", "--format", "csv"]).is_err());
        let cli = Cli::try_parse_from(["ocloc", "--json"]).unwrap();
        assert_eq!(cli.scan.fmt.choice(), Some(FormatChoice::Json));
    }

    #[test]
    fn budget_accepts_suffixes() {
        let cli = Cli::try_parse_from(["ocloc", "--budget", "200k"]).unwrap();
        assert_eq!(cli.scan.budget, Some(200_000));
        assert!(Cli::try_parse_from(["ocloc", "--budget", "lots"]).is_err());
    }
}
