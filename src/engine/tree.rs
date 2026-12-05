//! Directory tree aggregation over scanned files.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path};

use ocloc_core::{Counts, FileClass};

use super::{SortBy, SortKey};
use crate::report::{FileEntry, TreeNode};

/// Number of languages listed per directory.
const TOP_LANGS: usize = 3;

#[derive(Default)]
struct Node {
    is_dir: bool,
    class: Option<FileClass>,
    files: u64,
    counts: Counts,
    bytes: u64,
    tokens: u64,
    complexity: u64,
    langs: HashMap<String, u64>,
    children: BTreeMap<String, Node>,
}

impl Node {
    fn add(&mut self, f: &FileEntry) {
        self.files += 1;
        self.counts.merge(&f.counts);
        self.bytes += f.bytes;
        self.tokens += f.tokens;
        self.complexity += u64::from(f.complexity);
        *self.langs.entry(f.language.clone()).or_default() += f.counts.code;
    }

    fn into_tree(self, name: String, path: String, sort: SortBy) -> TreeNode {
        let mut top: Vec<(String, u64)> = if self.is_dir {
            self.langs.into_iter().collect()
        } else {
            Vec::new()
        };
        top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top.truncate(TOP_LANGS);
        let mut children: Vec<TreeNode> = self
            .children
            .into_iter()
            .map(|(n, c)| {
                let p = if path.is_empty() || path == "." {
                    n.clone()
                } else {
                    format!("{path}/{n}")
                };
                c.into_tree(n, p, sort)
            })
            .collect();
        children.sort_by(|a, b| sort.compare(&key(a), &key(b)));
        TreeNode {
            name,
            path,
            is_dir: self.is_dir,
            class: self.class,
            files: self.files,
            counts: self.counts,
            bytes: self.bytes,
            tokens: self.tokens,
            complexity: self.complexity,
            top_languages: top,
            children,
        }
    }
}

fn key(n: &TreeNode) -> SortKey<'_> {
    SortKey {
        name: &n.name,
        files: n.files,
        counts: &n.counts,
        bytes: n.bytes,
        tokens: n.tokens,
        complexity: n.complexity,
    }
}

/// Builds a tree rooted at `root` from scanned files (paths as reported by the scan).
/// Levels deeper than `depth` (0 = unlimited) are folded into their ancestor at `depth`.
pub fn build_tree(root: &Path, files: &[FileEntry], depth: usize, sort: SortBy) -> TreeNode {
    let depth = if depth == 0 { usize::MAX } else { depth };
    let root_s = super::scan::display_path(root);
    let base = Path::new(&root_s);
    let mut top = Node {
        is_dir: true,
        ..Default::default()
    };
    for f in files {
        let p = Path::new(&f.path);
        let rel = if root_s == "." {
            p
        } else {
            p.strip_prefix(base).unwrap_or(p)
        };
        let parts: Vec<&str> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => s.to_str(),
                _ => None,
            })
            .collect();
        top.add(f);
        let mut node = &mut top;
        for (i, part) in parts.iter().enumerate().take(depth) {
            let leaf = i + 1 == parts.len();
            node = node.children.entry((*part).to_string()).or_default();
            node.is_dir = !leaf;
            if leaf {
                node.class = Some(f.class);
            }
            node.add(f);
        }
    }
    top.into_tree(root_s.clone(), root_s, sort)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, lang: &str, code: u64) -> FileEntry {
        FileEntry {
            path: path.into(),
            language: lang.into(),
            class: FileClass::Source,
            counts: Counts {
                code,
                ..Default::default()
            },
            bytes: code * 10,
            tokens: 0,
            complexity: 0,
        }
    }

    #[test]
    fn aggregates_and_folds_below_depth() {
        let files = [
            entry("proj/src/a.rs", "Rust", 10),
            entry("proj/src/deep/b.rs", "Rust", 5),
            entry("proj/web/c.js", "JavaScript", 30),
            entry("proj/README.md", "Markdown", 2),
        ];
        let t = build_tree(Path::new("proj"), &files, 2, SortBy::Code);
        assert_eq!(t.name, "proj");
        assert_eq!(t.files, 4);
        assert_eq!(t.counts.code, 47);
        assert_eq!(t.top_languages[0], ("JavaScript".to_string(), 30));
        let names: Vec<_> = t.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["web", "src", "README.md"]);
        let src = &t.children[1];
        assert!(src.is_dir);
        assert_eq!(src.path, "proj/src");
        assert_eq!(src.counts.code, 15);
        // depth 2: `deep` is shown but its contents are folded into it.
        let deep = src.children.iter().find(|c| c.name == "deep").unwrap();
        assert!(deep.children.is_empty());
        assert_eq!(deep.counts.code, 5);
        assert!(!t.children[2].is_dir);
    }

    #[test]
    fn sorts_by_name() {
        let files = [entry("b.rs", "Rust", 1), entry("a.rs", "Rust", 9)];
        let t = build_tree(Path::new("."), &files, 0, SortBy::Name);
        let names: Vec<_> = t.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["a.rs", "b.rs"]);
    }
}
