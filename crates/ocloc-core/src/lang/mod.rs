//! Language registry: compile-time built-in tables plus an optional user TOML overlay.

pub(crate) mod classify;
pub(crate) mod detect;
pub(crate) mod spec;
pub(crate) mod syntax;

use std::collections::HashMap;
use std::sync::Arc;

use crate::{CoreError, LangId};
use syntax::{Embedded, Syntax};

/// Broad language category (drives `ocloc languages` grouping and default file classes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Programming,
    Markup,
    Config,
    Data,
    Prose,
}

impl Category {
    const ALL: [Category; 5] = [
        Self::Programming,
        Self::Markup,
        Self::Config,
        Self::Data,
        Self::Prose,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Programming => "programming",
            Self::Markup => "markup",
            Self::Config => "config",
            Self::Data => "data",
            Self::Prose => "prose",
        }
    }
}

/// Static metadata of a built-in language.
#[derive(Debug)]
pub struct LangDef {
    pub name: &'static str,
    pub category: Category,
    pub extensions: &'static [&'static str],
    pub filenames: &'static [&'static str],
    pub interpreters: &'static [&'static str],
    pub aliases: &'static [&'static str],
}

/// Extension lookup result.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ExtHit {
    One(u16),
    /// Candidates in priority order (first is the default) plus the canonical extension key.
    Ambiguous(&'static [u16], &'static str),
}

mod generated {
    use super::syntax::{Embedded, Syntax};
    use super::{Category, ExtHit, LangDef};
    include!(concat!(env!("OUT_DIR"), "/languages.rs"));
}

pub use generated::langs;
use generated::{EXTENSIONS, FILENAMES, INTERPRETERS, LANGS, NAMES, SYNTAX};
pub(crate) use generated::{N_BUILTIN, is_compound_tail};

/// Language registry (static built-in + optional user TOML overlay).
///
/// Cloning is cheap: the user overlay is shared.
#[derive(Clone)]
pub struct Registry {
    user: Option<Arc<UserLayer>>,
}

struct UserLang {
    name: String,
    category: Category,
    extensions: Vec<String>,
    filenames: Vec<String>,
    syntax: Syntax,
}

/// User-defined languages get ids `N_BUILTIN..`; their extensions, filenames, interpreters,
/// and names take priority over built-in entries.
struct UserLayer {
    langs: Vec<UserLang>,
    ext: HashMap<String, u16>,
    filenames: HashMap<String, u16>,
    interpreters: HashMap<String, u16>,
    names: HashMap<String, u16>,
}

static BUILTIN_REGISTRY: Registry = Registry { user: None };

impl Registry {
    pub fn builtin() -> &'static Self {
        &BUILTIN_REGISTRY
    }

    /// Built-in languages overlaid with user definitions (same schema as `languages.toml`,
    /// `[[language]]` tables only). User languages get ids `>= N_BUILTIN`.
    pub fn with_user_toml(toml_str: &str) -> Result<Self, CoreError> {
        let err = CoreError::InvalidLanguageConfig;
        let file = spec::LanguagesFile::parse(toml_str).map_err(err)?;
        if !file.ambiguous.is_empty() {
            return Err(err(
                "[ambiguous] is only supported for built-in languages".into()
            ));
        }
        let mut layer = UserLayer {
            langs: Vec::with_capacity(file.languages.len()),
            ext: HashMap::new(),
            filenames: HashMap::new(),
            interpreters: HashMap::new(),
            names: HashMap::new(),
        };
        for spec in &file.languages {
            spec.validate().map_err(err)?;
            let id = u16::try_from(N_BUILTIN + layer.langs.len())
                .map_err(|_| err("too many languages".into()))?;
            for name in std::iter::once(&spec.name).chain(&spec.aliases) {
                let key = name.to_lowercase();
                if NAMES.contains_key(key.as_str()) || layer.names.insert(key, id).is_some() {
                    return Err(err(format!(
                        "language name or alias {name:?} already exists"
                    )));
                }
            }
            for (map, keys) in [
                (&mut layer.ext, &spec.extensions),
                (&mut layer.filenames, &spec.filenames),
                (&mut layer.interpreters, &spec.interpreters),
            ] {
                for k in keys {
                    map.insert(k.to_lowercase(), id);
                }
            }
            layer.langs.push(UserLang {
                name: spec.name.clone(),
                category: Category::ALL[spec.category_index()],
                extensions: spec.extensions.clone(),
                filenames: spec.filenames.clone(),
                syntax: syntax_from_spec(spec),
            });
        }
        Ok(Self {
            user: Some(Arc::new(layer)),
        })
    }

    pub fn len(&self) -> usize {
        N_BUILTIN + self.user.as_ref().map_or(0, |u| u.langs.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_builtin(&self, id: LangId) -> bool {
        (id.0 as usize) < N_BUILTIN
    }

    fn user_lang(&self, id: LangId) -> Option<&UserLang> {
        let idx = (id.0 as usize).checked_sub(N_BUILTIN)?;
        self.user.as_ref()?.langs.get(idx)
    }

    pub fn name(&self, id: LangId) -> &str {
        match LANGS.get(id.0 as usize) {
            Some(def) => def.name,
            None => self.user_lang(id).map_or("Unknown", |u| u.name.as_str()),
        }
    }

    pub fn category(&self, id: LangId) -> Option<Category> {
        match LANGS.get(id.0 as usize) {
            Some(def) => Some(def.category),
            None => self.user_lang(id).map(|u| u.category),
        }
    }

    pub fn extensions_for(&self, id: LangId) -> Vec<&str> {
        match LANGS.get(id.0 as usize) {
            Some(def) => def.extensions.to_vec(),
            None => self
                .user_lang(id)
                .map(|u| u.extensions.iter().map(String::as_str).collect())
                .unwrap_or_default(),
        }
    }

    pub fn filenames_for(&self, id: LangId) -> Vec<&str> {
        match LANGS.get(id.0 as usize) {
            Some(def) => def.filenames.to_vec(),
            None => self
                .user_lang(id)
                .map(|u| u.filenames.iter().map(String::as_str).collect())
                .unwrap_or_default(),
        }
    }

    /// Static metadata of a built-in language.
    pub fn builtin_def(id: LangId) -> Option<&'static LangDef> {
        LANGS.get(id.0 as usize)
    }

    /// Case-insensitive lookup by name or alias.
    pub fn by_name(&self, name: &str) -> Option<LangId> {
        let mut buf = [0u8; 64];
        let key = detect::lower(name.as_bytes(), &mut buf)?;
        self.lookup_name(key)
    }

    pub fn all_languages(&self) -> Vec<(LangId, String)> {
        (0..self.len())
            .map(|i| {
                let id = LangId(i as u16);
                (id, self.name(id).to_string())
            })
            .collect()
    }

    pub(crate) fn syntax(&self, id: LangId) -> &Syntax {
        match SYNTAX.get(id.0 as usize) {
            Some(s) => s,
            None => self.user_lang(id).map_or(&Syntax::PLAIN, |u| &u.syntax),
        }
    }

    // Lookups take already-lowercased keys.

    pub(crate) fn has_user_layer(&self) -> bool {
        self.user.is_some()
    }

    pub(crate) fn lookup_name(&self, key: &str) -> Option<LangId> {
        if let Some(u) = &self.user
            && let Some(&id) = u.names.get(key)
        {
            return Some(LangId(id));
        }
        NAMES.get(key).map(|&id| LangId(id))
    }

    pub(crate) fn lookup_ext(&self, key: &str) -> Option<ExtHit> {
        if let Some(u) = &self.user
            && let Some(&id) = u.ext.get(key)
        {
            return Some(ExtHit::One(id));
        }
        EXTENSIONS.get(key).copied()
    }

    pub(crate) fn lookup_filename(&self, key: &str) -> Option<LangId> {
        if let Some(u) = &self.user
            && let Some(&id) = u.filenames.get(key)
        {
            return Some(LangId(id));
        }
        FILENAMES.get(key).map(|&id| LangId(id))
    }

    pub(crate) fn lookup_interpreter(&self, key: &str) -> Option<LangId> {
        if let Some(u) = &self.user
            && let Some(&id) = u.interpreters.get(key)
        {
            return Some(LangId(id));
        }
        INTERPRETERS.get(key).map(|&id| LangId(id))
    }
}

fn syntax_from_spec(spec: &spec::LanguageSpec) -> Syntax {
    fn bytes(v: &[String]) -> Vec<&[u8]> {
        v.iter().map(|s| s.as_bytes()).collect()
    }
    let line = bytes(&spec.line_comments);
    let block: Vec<(&[u8], &[u8])> = spec
        .block_comments
        .iter()
        .map(|[o, c]| (o.as_bytes(), c.as_bytes()))
        .collect();
    let doc_line = bytes(&spec.doc_line_comments);
    let doc_block = bytes(&spec.doc_block_comments);
    let quotes: Vec<u8> = spec.strings.iter().map(|s| s.as_bytes()[0]).collect();
    let raw: Vec<u8> = spec.raw_strings.iter().map(|s| s.as_bytes()[0]).collect();
    let triple: Vec<u8> = spec
        .triple_strings
        .iter()
        .map(|s| s.as_bytes()[0])
        .collect();
    let embedded = match spec.embedded_index() {
        1 => Embedded::Html,
        2 => Embedded::Markdown,
        _ => Embedded::None,
    };
    Syntax::build(
        &line,
        &block,
        &doc_line,
        &doc_block,
        &quotes,
        &raw,
        &triple,
        spec.multiline_strings,
        spec.nested_comments,
        spec.quirk_bits(),
        embedded,
        spec.category == "programming",
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quirk_bits_match_spec_order() {
        use syntax::*;
        let bits = [
            Q_RUST_RAW,
            Q_CPP_RAW,
            Q_CHAR_LITERALS,
            Q_PYTHON_DOC,
            Q_ELIXIR_DOC,
            Q_TEMPLATE,
            Q_REGEX,
            Q_HEREDOC,
            Q_RUBY_BLOCK,
            Q_POD,
            Q_CSHARP_VERBATIM,
            Q_HASH_NEEDS_SPACE,
            Q_PHP_ATTR,
            Q_COMMENT_AT_LINE_START,
        ];
        assert_eq!(bits.len(), spec::QUIRKS.len());
        for (i, b) in bits.iter().enumerate() {
            assert_eq!(*b, 1 << i, "quirk {}", spec::QUIRKS[i]);
        }
    }

    #[test]
    fn registry_has_160_plus_consistent_languages() {
        let reg = Registry::builtin();
        assert!(reg.len() >= 160, "only {} languages", reg.len());
        for (id, name) in reg.all_languages() {
            assert_eq!(reg.by_name(&name), Some(id), "by_name({name})");
            assert_eq!(reg.by_name(&name.to_uppercase()), Some(id));
            let def = Registry::builtin_def(id).unwrap();
            for ext in def.extensions {
                match reg.lookup_ext(ext) {
                    Some(ExtHit::One(i)) => assert_eq!(i, id.0, "extension .{ext} of {name}"),
                    Some(ExtHit::Ambiguous(c, _)) => {
                        assert!(c.contains(&id.0), ".{ext} of {name}")
                    }
                    None => panic!(".{ext} of {name} not mapped"),
                }
            }
            for f in def.filenames {
                assert_eq!(reg.lookup_filename(&f.to_lowercase()), Some(id), "{f}");
            }
            for i in def.interpreters {
                assert_eq!(reg.lookup_interpreter(&i.to_lowercase()), Some(id), "{i}");
            }
            for a in def.aliases {
                assert_eq!(reg.by_name(a), Some(id), "alias {a}");
            }
            assert!(reg.is_builtin(id));
        }
        assert_eq!(reg.name(LangId::UNKNOWN), "Unknown");
    }

    #[test]
    fn keeps_v1_languages_and_ids() {
        let v1 = [
            "Rust",
            "Python",
            "JavaScript",
            "TypeScript",
            "C",
            "C++",
            "C#",
            "Java",
            "Go",
            "Shell",
            "Perl",
            "Ruby",
            "PHP",
            "HTML",
            "CSS",
            "Markdown",
            "SVG",
            "XML",
            "YAML",
            "TOML",
            "INI",
            "Text",
            "reStructuredText",
            "AsciiDoc",
            "JSON",
            "Starlark",
            "Just",
            "Dockerfile",
            "Make",
            "CMake",
        ];
        let reg = Registry::builtin();
        for (i, name) in v1.iter().enumerate() {
            assert_eq!(reg.name(LangId(i as u16)), *name);
        }
        assert_eq!(langs::RUST, LangId(0));
        assert_eq!(reg.name(langs::CPP), "C++");
        assert_eq!(reg.name(langs::CSHARP), "C#");
        assert_eq!(reg.name(langs::OBJECTIVE_C), "Objective-C");
    }

    #[test]
    fn user_overlay_adds_language_and_overrides_extension() {
        let reg = Registry::with_user_toml(
            r#"
            [[language]]
            name = "Zonk"
            category = "config"
            extensions = ["zonk", "rs"]
            interpreters = ["zonk"]
            line_comments = [";;"]
            "#,
        )
        .unwrap();
        let id = reg.by_name("zonk").unwrap();
        assert!(!reg.is_builtin(id));
        assert_eq!(id.0 as usize, N_BUILTIN);
        assert_eq!(reg.name(id), "Zonk");
        assert_eq!(reg.category(id), Some(Category::Config));
        assert_eq!(reg.extensions_for(id), vec!["zonk", "rs"]);
        assert_eq!(
            reg.detect_path(std::path::Path::new("a.rs")),
            crate::PathDetection::Matched(id)
        );
        assert_eq!(reg.syntax(id).tier, syntax::Tier::LineOnly);

        assert!(Registry::with_user_toml("[[language]]\nname = \"Rust\"").is_err());
        assert!(Registry::with_user_toml("[[language]]\nname = \"X\"\nbogus = 1").is_err());
        assert!(
            Registry::with_user_toml("[[language]]\nname = \"X\"\nquirks = [\"nope\"]").is_err()
        );
    }
}
