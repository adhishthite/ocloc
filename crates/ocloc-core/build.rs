//! Compiles `languages.toml` into static tables and `phf` maps (`$OUT_DIR/languages.rs`).
//! Nothing is parsed at runtime for built-in languages.

#[allow(dead_code)]
#[path = "src/lang/spec.rs"]
mod spec;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use spec::{LanguageSpec, LanguagesFile};

const CATEGORY_VARIANTS: [&str; 5] = ["Programming", "Markup", "Config", "Data", "Prose"];
const EMBEDDED_VARIANTS: [&str; 3] = ["None", "Html", "Markdown"];

fn main() {
    println!("cargo::rerun-if-changed=languages.toml");
    println!("cargo::rerun-if-changed=src/lang/spec.rs");

    let src = std::fs::read_to_string("languages.toml").expect("read languages.toml");
    let file = LanguagesFile::parse(&src).unwrap_or_else(|e| panic!("languages.toml: {e}"));
    let checked = validate(&file).unwrap_or_else(|e| panic!("languages.toml: {e}"));
    let code = generate(&file, &checked);

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("languages.rs");
    std::fs::write(out, code).expect("write languages.rs");
}

struct Checked {
    /// extension -> language index, for unambiguous extensions.
    ext: BTreeMap<String, usize>,
    /// extension -> candidate indices (first is the default).
    ambiguous: BTreeMap<String, Vec<usize>>,
    filenames: BTreeMap<String, usize>,
    interpreters: BTreeMap<String, usize>,
    names: BTreeMap<String, usize>,
    consts: Vec<String>,
}

fn validate(file: &LanguagesFile) -> Result<Checked, String> {
    let langs = &file.languages;
    if langs.len() >= u16::MAX as usize {
        return Err("too many languages".into());
    }
    let mut names = BTreeMap::new();
    for (i, l) in langs.iter().enumerate() {
        l.validate()?;
        let own = l.name.to_lowercase();
        for key in std::iter::once(own).chain(l.aliases.iter().map(|a| a.to_lowercase())) {
            if let Some(prev) = names.insert(key.clone(), i)
                && prev != i
            {
                return Err(format!(
                    "name/alias {key:?} used by both {:?} and {:?}",
                    langs[prev].name, l.name
                ));
            }
        }
    }
    let index_of = |name: &str| langs.iter().position(|l| l.name == name);

    let mut ambiguous = BTreeMap::new();
    for (ext, cands) in &file.ambiguous {
        let mut ids = Vec::new();
        for c in cands {
            let id =
                index_of(c).ok_or_else(|| format!("[ambiguous] {ext}: unknown language {c:?}"))?;
            if !langs[id].extensions.contains(ext) {
                return Err(format!(
                    "[ambiguous] {ext}: {c:?} does not claim extension {ext:?}"
                ));
            }
            ids.push(id);
        }
        ambiguous.insert(ext.clone(), ids);
    }

    let mut ext = BTreeMap::new();
    for (i, l) in langs.iter().enumerate() {
        for e in &l.extensions {
            if let Some(ids) = ambiguous.get(e) {
                if !ids.contains(&i) {
                    return Err(format!(
                        "{:?} claims ambiguous extension {e:?} but is not listed in [ambiguous]",
                        l.name
                    ));
                }
                continue;
            }
            if let Some(prev) = ext.insert(e.clone(), i) {
                return Err(format!(
                    "extension {e:?} claimed by both {:?} and {:?} (declare it in [ambiguous])",
                    langs[prev].name, l.name
                ));
            }
        }
    }

    let unique = |what: &str, get: &dyn Fn(&LanguageSpec) -> &Vec<String>| {
        let mut map = BTreeMap::new();
        for (i, l) in langs.iter().enumerate() {
            for v in get(l) {
                if let Some(prev) = map.insert(v.to_lowercase(), i) {
                    return Err(format!(
                        "{what} {v:?} claimed by both {:?} and {:?}",
                        langs[prev].name, l.name
                    ));
                }
            }
        }
        Ok(map)
    };
    let filenames = unique("filename", &|l| &l.filenames)?;
    let interpreters = unique("interpreter", &|l| &l.interpreters)?;

    let mut seen = HashSet::new();
    let mut consts = Vec::new();
    for l in langs {
        let c = const_name(&l.name);
        if !seen.insert(c.clone()) {
            return Err(format!("language constant {c} is not unique"));
        }
        consts.push(c);
    }

    Ok(Checked {
        ext,
        ambiguous,
        filenames,
        interpreters,
        names,
        consts,
    })
}

/// `C++` -> `CPP`, `C#` -> `CSHARP`, `Objective-C` -> `OBJECTIVE_C`, `Cap'n Proto` -> `CAP_N_PROTO`.
fn const_name(name: &str) -> String {
    let mut s = String::new();
    for ch in name.chars() {
        match ch {
            '+' => s.push('P'),
            '#' => s.push_str("SHARP"),
            '*' => s.push_str("STAR"),
            c if c.is_ascii_alphanumeric() => s.push(c.to_ascii_uppercase()),
            _ => {
                if !s.ends_with('_') {
                    s.push('_');
                }
            }
        }
    }
    let s = s.trim_matches('_').to_string();
    if s.starts_with(|c: char| c.is_ascii_digit()) {
        format!("L_{s}")
    } else {
        s
    }
}

fn bytes_lit(s: &str) -> String {
    let mut out = String::from("b\"");
    for b in s.bytes() {
        out.extend(std::ascii::escape_default(b).map(char::from));
    }
    out.push('"');
    out
}

fn str_slice(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| format!("{s:?}")).collect();
    format!("&[{}]", parts.join(", "))
}

fn marker_slice(items: &[String]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|s| format!("{} as &[u8]", bytes_lit(s)))
        .collect();
    format!("&[{}]", parts.join(", "))
}

fn quote_bytes(items: &[String]) -> String {
    bytes_lit(&items.concat())
}

fn generate(file: &LanguagesFile, c: &Checked) -> String {
    let langs = &file.languages;
    let mut o = String::new();
    o.push_str("// @generated by build.rs from languages.toml. Do not edit.\n\n");
    writeln!(o, "pub const N_BUILTIN: usize = {};\n", langs.len()).unwrap();

    o.push_str("pub static LANGS: [LangDef; N_BUILTIN] = [\n");
    for l in langs {
        writeln!(
            o,
            "    LangDef {{ name: {:?}, category: Category::{}, extensions: {}, filenames: {}, interpreters: {}, aliases: {} }},",
            l.name,
            CATEGORY_VARIANTS[l.category_index()],
            str_slice(&l.extensions),
            str_slice(&l.filenames),
            str_slice(&l.interpreters),
            str_slice(&l.aliases),
        )
        .unwrap();
    }
    o.push_str("];\n\n");

    o.push_str("pub static SYNTAX: [Syntax; N_BUILTIN] = [\n");
    for l in langs {
        let blocks: Vec<String> = l
            .block_comments
            .iter()
            .map(|[a, b]| format!("({} as &[u8], {} as &[u8])", bytes_lit(a), bytes_lit(b)))
            .collect();
        let triple: Vec<String> = l
            .triple_strings
            .iter()
            .map(|t| t[..1].to_string())
            .collect();
        let quirks = l.quirk_bits();
        // Built-in fast raw-string checks trigger on `"`/`#` after comment openers; verify
        // no built-in language with those quirks has a comment starting with `#` or `"`.
        if l.quirks
            .iter()
            .any(|q| matches!(q.as_str(), "rust_raw" | "cpp_raw" | "csharp_verbatim"))
        {
            for m in l
                .line_comments
                .iter()
                .chain(&l.doc_line_comments)
                .chain(l.block_comments.iter().map(|[a, _]| a))
                .chain(&l.doc_block_comments)
            {
                assert!(
                    !m.starts_with('#') && !m.starts_with('"'),
                    "language {} has raw/verbatim quirk and comment marker {m:?} starting with # or \"",
                    l.name
                );
            }
        }
        writeln!(
            o,
            "    Syntax::build({}, &[{}], {}, {}, {}, {}, {}, {}, {}, {:#x}, Embedded::{}, {}, true),",
            marker_slice(&l.line_comments),
            blocks.join(", "),
            marker_slice(&l.doc_line_comments),
            marker_slice(&l.doc_block_comments),
            quote_bytes(&l.strings),
            quote_bytes(&l.raw_strings),
            quote_bytes(&triple),
            l.multiline_strings,
            l.nested_comments,
            quirks,
            EMBEDDED_VARIANTS[l.embedded_index()],
            l.category == "programming",
        )
        .unwrap();
    }
    o.push_str("];\n\n");

    let mut ext = phf_codegen::Map::new();
    let mut values: HashMap<&str, String> = HashMap::new();
    let mut compound_tails: Vec<&str> = Vec::new();
    for (e, id) in &c.ext {
        values.insert(e, format!("ExtHit::One({id})"));
        if let Some((_, tail)) = e.rsplit_once('.') {
            compound_tails.push(tail);
        }
    }
    for (e, ids) in &c.ambiguous {
        let ids: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        values.insert(
            e,
            format!("ExtHit::Ambiguous(&[{}], {e:?})", ids.join(", ")),
        );
        if let Some((_, tail)) = e.rsplit_once('.') {
            compound_tails.push(tail);
        }
    }
    compound_tails.sort_unstable();
    compound_tails.dedup();
    let mut keys: Vec<&&str> = values.keys().collect();
    keys.sort();
    for k in keys {
        ext.entry(*k, &values[*k]);
    }
    writeln!(
        o,
        "pub static EXTENSIONS: phf::Map<&'static str, ExtHit> = {};\n",
        ext.build()
    )
    .unwrap();
    if compound_tails.is_empty() {
        o.push_str("pub fn is_compound_tail(_ext: &str) -> bool { false }\n\n");
    } else {
        let pats: Vec<String> = compound_tails.iter().map(|t| format!("{t:?}")).collect();
        writeln!(
            o,
            "#[inline]\npub fn is_compound_tail(ext: &str) -> bool {{\n    matches!(ext, {})\n}}\n",
            pats.join(" | ")
        )
        .unwrap();
    }

    for (static_name, map) in [
        ("FILENAMES", &c.filenames),
        ("INTERPRETERS", &c.interpreters),
        ("NAMES", &c.names),
    ] {
        let mut m = phf_codegen::Map::new();
        for (k, v) in map {
            m.entry(k.as_str(), &v.to_string());
        }
        writeln!(
            o,
            "pub static {static_name}: phf::Map<&'static str, u16> = {};\n",
            m.build()
        )
        .unwrap();
    }

    o.push_str(
        "/// Compile-time ids of built-in languages.\npub mod langs {\n    use crate::LangId;\n",
    );
    for (i, (l, name)) in langs.iter().zip(&c.consts).enumerate() {
        writeln!(
            o,
            "    /// {}\n    pub const {name}: LangId = LangId({i});",
            l.name
        )
        .unwrap();
    }
    o.push_str("}\n");
    o
}
