//! Configuration files: user `~/.config/ocloc/config.toml` and project `.ocloc.toml`.
//!
//! Precedence is CLI > project > user. Every scalar and list overrides the lower layer
//! as a whole; `[languages.<Name>]` tables merge by name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use ocloc_core::Registry;
use serde::{Deserialize, Serialize};

use crate::cli::args::{ColorChoice, DocstringArg, EmbeddedArg, FormatChoice};
use crate::engine::{SortBy, TokenMode};

pub const PROJECT_FILE: &str = ".ocloc.toml";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub defaults: Defaults,
    pub diff: DiffConfig,
    /// User languages: `[languages.Name]` with the `languages.toml` schema minus `name`.
    pub languages: BTreeMap<String, toml::Table>,
}

/// Default options for scans (and the commands built on scans).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Defaults {
    pub format: Option<FormatChoice>,
    pub color: Option<ColorChoice>,
    pub sort: Option<SortBy>,
    pub top: Option<usize>,
    pub threads: Option<usize>,
    pub tokens: Option<TokenMode>,
    pub docstrings: Option<DocstringArg>,
    pub embedded: Option<EmbeddedArg>,
    pub hidden: Option<bool>,
    pub no_ignore: Option<bool>,
    pub follow_symlinks: Option<bool>,
    pub all: Option<bool>,
    pub skip_empty: Option<bool>,
    /// Mutually exclusive with `all = true` in the same file. A layer that enables one
    /// of them turns the other off for lower layers.
    pub skip_vendored: Option<bool>,
    pub dedup: Option<bool>,
    pub complexity: Option<bool>,
    pub classify: Option<bool>,
    pub stats: Option<bool>,
    pub ext: Option<Vec<String>>,
    pub lang: Option<Vec<String>>,
    pub exclude_lang: Option<Vec<String>>,
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub ignore_file: Option<Vec<PathBuf>>,
    /// Byte sizes such as `"1k"` or `"2m"`.
    pub min_size: Option<String>,
    pub max_size: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiffConfig {
    pub fail_on_threshold: Option<bool>,
    pub policy: PolicyConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PolicyConfig {
    pub max_code_added: Option<u64>,
    pub max_code_churn: Option<u64>,
    pub max_total_changed: Option<u64>,
    pub max_files: Option<u64>,
    /// `["Rust:500", "Python:100"]`.
    pub max_code_added_lang: Option<Vec<String>>,
    pub min_test_ratio: Option<f64>,
}

/// `hi.field.or(lo.field)` for every listed field.
macro_rules! overlay {
    ($lo:expr, $hi:expr; $($f:ident),+ $(,)?) => {
        $( $lo.$f = $hi.$f.or($lo.$f.take()); )+
    };
}

impl Config {
    pub fn parse(src: &str, origin: &Path) -> Result<Self> {
        let config: Self =
            toml::from_str(src).with_context(|| format!("invalid config {}", origin.display()))?;
        let d = &config.defaults;
        if d.all == Some(true) && d.skip_vendored == Some(true) {
            anyhow::bail!(
                "invalid config {}: defaults.all and defaults.skip_vendored cannot both be true",
                origin.display()
            );
        }
        Ok(config)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let src = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        Self::parse(&src, path)
    }

    /// Applies `hi` on top of `self`.
    pub fn overlay(mut self, hi: Config) -> Self {
        let (d, h) = (&mut self.defaults, hi.defaults);
        // `all` counts vendored files and `skip_vendored` never reads them: the higher
        // layer that enables one disables the other.
        if h.all == Some(true) {
            d.skip_vendored = None;
        } else if h.skip_vendored == Some(true) {
            d.all = None;
        }
        overlay!(d, h; format, color, sort, top, threads, tokens, docstrings, embedded,
            hidden, no_ignore, follow_symlinks, all, skip_empty, skip_vendored, dedup,
            complexity, classify, stats, ext, lang, exclude_lang, include, exclude,
            ignore_file, min_size, max_size);
        let (p, hp) = (&mut self.diff.policy, hi.diff.policy);
        overlay!(p, hp; max_code_added, max_code_churn, max_total_changed, max_files,
            max_code_added_lang, min_test_ratio);
        self.diff.fail_on_threshold = hi.diff.fail_on_threshold.or(self.diff.fail_on_threshold);
        self.languages.extend(hi.languages);
        self
    }

    /// The built-in registry, or one overlaid with `[languages.*]` definitions.
    pub fn registry(&self) -> Result<Option<Registry>> {
        if self.languages.is_empty() {
            return Ok(None);
        }
        let langs: Vec<toml::Table> = self
            .languages
            .iter()
            .map(|(name, t)| {
                let mut t = t.clone();
                t.insert("name".into(), toml::Value::String(name.clone()));
                t
            })
            .collect();
        let mut doc = toml::Table::new();
        doc.insert(
            "language".into(),
            toml::Value::Array(langs.into_iter().map(toml::Value::Table).collect()),
        );
        let src = toml::to_string(&doc)?;
        Ok(Some(
            Registry::with_user_toml(&src).context("invalid [languages] in config")?,
        ))
    }
}

/// `$XDG_CONFIG_HOME/ocloc/config.toml`, else `~/.config/ocloc/config.toml`.
pub fn user_config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".config")))?;
    Some(base.join("ocloc").join("config.toml"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Finds `.ocloc.toml` from `start` upward. The search stops after the Git root (a
/// directory containing `.git`) or the home directory.
pub fn find_project_config(start: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(start).ok()?;
    let mut dir = if start.is_dir() {
        start.as_path()
    } else {
        start.parent()?
    };
    let home = home_dir().and_then(|h| std::fs::canonicalize(h).ok());
    loop {
        let candidate = dir.join(PROJECT_FILE);
        if candidate.is_file() {
            return Some(candidate);
        }
        if dir.join(".git").exists() || home.as_deref() == Some(dir) {
            return None;
        }
        dir = dir.parent()?;
    }
}

/// The merged configuration and the files it came from (lowest precedence first).
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub config: Config,
    pub sources: Vec<PathBuf>,
}

/// Loads `user` (if it exists) and the project config found from `start`.
pub fn load_from(user: Option<&Path>, start: &Path) -> Result<Loaded> {
    let mut out = Loaded::default();
    let project = find_project_config(start);
    for path in user
        .filter(|p| p.is_file())
        .into_iter()
        .chain(project.as_deref())
    {
        out.config = std::mem::take(&mut out.config).overlay(Config::read(path)?);
        out.sources.push(path.to_path_buf());
    }
    Ok(out)
}

pub fn load(start: &Path) -> Result<Loaded> {
    load_from(user_config_path().as_deref(), start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_overrides_user_and_languages_merge() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        let user = root.join("user.toml");
        std::fs::write(
            &user,
            r#"
[defaults]
hidden = true
sort = "files"
exclude = ["target"]

[diff.policy]
max_code_added = 10

[languages.Zonk]
extensions = ["zonk"]
line_comments = [";;"]
"#,
        )
        .unwrap();
        std::fs::write(
            root.join(PROJECT_FILE),
            r#"
[defaults]
sort = "name"
exclude = ["dist"]

[diff.policy]
max_code_added_lang = ["Rust:5"]
"#,
        )
        .unwrap();

        let loaded = load_from(Some(&user), &root.join("a/b")).unwrap();
        assert_eq!(loaded.sources.len(), 2);
        let c = &loaded.config;
        assert_eq!(c.defaults.hidden, Some(true));
        assert_eq!(c.defaults.sort, Some(SortBy::Name));
        assert_eq!(
            c.defaults.exclude.as_deref(),
            Some(&["dist".to_string()][..])
        );
        assert_eq!(c.diff.policy.max_code_added, Some(10));
        assert_eq!(
            c.diff.policy.max_code_added_lang.as_deref(),
            Some(&["Rust:5".to_string()][..])
        );
        let reg = c.registry().unwrap().unwrap();
        let id = reg.by_name("zonk").unwrap();
        assert_eq!(reg.name(id), "Zonk");
    }

    #[test]
    fn search_stops_at_git_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(PROJECT_FILE), "").unwrap();
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        std::fs::create_dir_all(root.join("repo/src")).unwrap();
        assert_eq!(find_project_config(&root.join("repo/src")), None);
        assert!(find_project_config(root).is_some());
    }

    #[test]
    fn all_and_skip_vendored_exclude_each_other() {
        let parse = |src: &str| Config::parse(src, Path::new("x.toml"));
        let err = parse("[defaults]\nall = true\nskip_vendored = true\n").unwrap_err();
        assert!(
            format!("{err:#}").contains("cannot both be true"),
            "{err:#}"
        );
        // `false` on either side is not a conflict.
        let c = parse("[defaults]\nall = false\nskip_vendored = true\n").unwrap();
        assert_eq!(c.defaults.skip_vendored, Some(true));

        let all = parse("[defaults]\nall = true\n").unwrap();
        let skip = parse("[defaults]\nskip_vendored = true\n").unwrap();
        let other = parse("[defaults]\nhidden = true\n").unwrap();
        // The higher layer wins, and the lower layer's other setting is dropped.
        let d = all.clone().overlay(skip.clone()).defaults;
        assert_eq!((d.all, d.skip_vendored), (None, Some(true)));
        let d = skip.clone().overlay(all.clone()).defaults;
        assert_eq!((d.all, d.skip_vendored), (Some(true), None));
        // A layer that sets neither keeps the lower layer's choice.
        let d = skip.overlay(other.clone()).defaults;
        assert_eq!((d.all, d.skip_vendored), (None, Some(true)));
        let d = all.overlay(other).defaults;
        assert_eq!((d.all, d.skip_vendored), (Some(true), None));
    }

    #[test]
    fn rejects_unknown_keys() {
        let err = Config::parse("[defaults]\nbogus = 1\n", Path::new("x.toml")).unwrap_err();
        assert!(format!("{err:#}").contains("bogus"));
        assert!(
            Config::parse("[languages.Rust]\n", Path::new("x"))
                .unwrap()
                .registry()
                .is_err()
        );
    }
}
