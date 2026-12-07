use crate::{Result, err};
use gix::bstr::ByteSlice;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Absent,
    Blob {
        oid: gix::ObjectId,
        path: PathBuf,
    },
    IndexEntry {
        oid: gix::ObjectId,
        path: PathBuf,
    },
    WorktreeFile {
        abs_path: PathBuf,
        rel_path: PathBuf,
    },
}
impl Endpoint {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Absent => None,
            Self::Blob { path, .. } | Self::IndexEntry { path, .. } => Some(path),
            Self::WorktreeFile { rel_path, .. } => Some(rel_path),
        }
    }
    pub fn read(&self, repo: &gix::Repository) -> Result<Vec<u8>> {
        match self {
            Self::Absent => Ok(Vec::new()),
            Self::Blob { oid, .. } | Self::IndexEntry { oid, .. } => Ok(repo
                .find_object(*oid)
                .map_err(err)?
                .try_into_blob()
                .map_err(err)?
                .take_data()),
            Self::WorktreeFile { abs_path, .. } => Ok(std::fs::read(abs_path)?),
        }
    }
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct GitRefInfo {
    pub reference: String,
    pub short: String,
    pub oid: String,
}
pub(crate) fn info(reference: &str, oid: Option<gix::ObjectId>) -> GitRefInfo {
    let oid = oid.map(|x| x.to_string()).unwrap_or_default();
    GitRefInfo {
        reference: reference.into(),
        short: oid.chars().take(7).collect(),
        oid,
    }
}
pub fn open(path: &Path) -> Result<gix::ThreadSafeRepository> {
    gix::ThreadSafeRepository::discover(path).map_err(err)
}
pub fn discover_repo_root(path: &Path) -> Result<PathBuf> {
    let repo = open(path)?.to_thread_local();
    Ok(repo.workdir().unwrap_or(repo.git_dir()).to_path_buf())
}
pub(crate) fn resolve(repo: &gix::Repository, rev: &str) -> Result<gix::ObjectId> {
    Ok(repo
        .rev_parse_single(rev)
        .map_err(err)?
        .object()
        .map_err(err)?
        .peel_to_commit()
        .map_err(err)?
        .id)
}
pub(crate) type Entries = BTreeMap<PathBuf, Endpoint>;
pub(crate) fn tree(repo: &gix::Repository, oid: Option<gix::ObjectId>) -> Result<Entries> {
    tree_pruned(repo, oid, false)
}

/// Records every entry like [`gix::traverse::tree::Recorder`], but with `skip_vendored`
/// does not descend into vendored subtrees, so their tree and blob objects are never read.
struct PruningRecorder {
    inner: gix::traverse::tree::Recorder,
    skip_vendored: bool,
}

impl gix::traverse::tree::Visit for PruningRecorder {
    fn pop_back_tracked_path_and_set_current(&mut self) {
        self.inner.pop_back_tracked_path_and_set_current();
    }
    fn pop_front_tracked_path_and_set_current(&mut self) {
        self.inner.pop_front_tracked_path_and_set_current();
    }
    fn push_back_tracked_path_component(&mut self, component: &gix::bstr::BStr) {
        self.inner.push_back_tracked_path_component(component);
    }
    fn push_path_component(&mut self, component: &gix::bstr::BStr) {
        self.inner.push_path_component(component);
    }
    fn pop_path_component(&mut self) {
        self.inner.pop_path_component();
    }
    fn visit_tree(
        &mut self,
        entry: &gix::objs::tree::EntryRef<'_>,
    ) -> gix::traverse::tree::visit::Action {
        if self.skip_vendored
            && ocloc_core::DirClassFlags::is_vendored_dir_bytes(entry.filename.as_bytes())
        {
            // Neither record nor queue the subtree: its object is never looked up.
            return std::ops::ControlFlow::Continue(false);
        }
        self.inner.visit_tree(entry)
    }
    fn visit_nontree(
        &mut self,
        entry: &gix::objs::tree::EntryRef<'_>,
    ) -> gix::traverse::tree::visit::Action {
        self.inner.visit_nontree(entry)
    }
}

/// Blobs of a commit's tree. With `skip_vendored`, vendored directories at any depth
/// (`node_modules`, `vendor`, ...) are pruned during traversal.
pub(crate) fn tree_pruned(
    repo: &gix::Repository,
    oid: Option<gix::ObjectId>,
    skip_vendored: bool,
) -> Result<Entries> {
    let Some(oid) = oid else {
        return Ok(Entries::new());
    };
    let commit = repo
        .find_object(oid)
        .map_err(err)?
        .peel_to_commit()
        .map_err(err)?;
    let tree = commit.tree().map_err(err)?;
    let mut recorder = PruningRecorder {
        inner: gix::traverse::tree::Recorder::default(),
        skip_vendored,
    };
    tree.traverse().breadthfirst(&mut recorder).map_err(err)?;
    let mut entries = Entries::new();
    for e in recorder.inner.records {
        if !e.mode.is_blob() {
            continue;
        }
        let path = gix::path::from_bstr(e.filepath.as_bstr())
            .map_err(err)?
            .into_owned();
        entries.insert(path.clone(), Endpoint::Blob { oid: e.oid, path });
    }
    Ok(entries)
}

/// Paired OID-pruned tree diff between two commits.
///
/// Identical-OID subtrees and blobs are skipped in O(1); only differing blobs and
/// one-sided subtrees are expanded into `(old_entries, new_entries)`. Equivalent to
/// building `tree(old)` and `tree(new)` and dropping equal-OID same-path blobs.
pub(crate) fn tree_diff(
    repo: &gix::Repository,
    old_oid: Option<gix::ObjectId>,
    new_oid: Option<gix::ObjectId>,
) -> Result<(Entries, Entries)> {
    let commit_tree = |oid: Option<gix::ObjectId>| -> Result<Option<gix::ObjectId>> {
        let Some(oid) = oid else {
            return Ok(None);
        };
        let commit = repo
            .find_object(oid)
            .map_err(err)?
            .peel_to_commit()
            .map_err(err)?;
        Ok(Some(commit.tree_id().map_err(err)?.detach()))
    };
    let old_tree = commit_tree(old_oid)?;
    let new_tree = commit_tree(new_oid)?;
    let mut old_out = Entries::new();
    let mut new_out = Entries::new();
    match (old_tree, new_tree) {
        (None, None) => {}
        (Some(a), Some(b)) if a == b => {}
        (Some(tree), None) | (None, Some(tree)) => {
            let side = if old_tree.is_some() {
                Side::Old
            } else {
                Side::New
            };
            let root = TreeWork::Expand {
                prefix: Vec::new(),
                tree,
                side,
            };
            walk_trees(repo, root, &mut old_out, &mut new_out)?;
        }
        (Some(old), Some(new)) => {
            let root = TreeWork::Diff {
                prefix: Vec::new(),
                old,
                new,
            };
            walk_trees(repo, root, &mut old_out, &mut new_out)?;
        }
    }
    Ok((old_out, new_out))
}

struct TreeItem {
    name: Vec<u8>,
    oid: gix::ObjectId,
    is_tree: bool,
    is_blob: bool,
}

fn read_tree_items(repo: &gix::Repository, tree_id: gix::ObjectId) -> Result<Vec<TreeItem>> {
    let tree = repo.find_object(tree_id).map_err(err)?.into_tree();
    let mut items = Vec::new();
    for entry in tree.iter() {
        let entry = entry.map_err(err)?;
        let mode = entry.mode();
        items.push(TreeItem {
            name: entry.filename().to_vec(),
            oid: entry.oid().to_owned(),
            is_tree: mode.is_tree(),
            is_blob: mode.is_blob(),
        });
    }
    Ok(items)
}

/// Git's canonical tree entry ordering: directories sort as if suffixed with `/`.
fn cmp_git_tree_entry(a: &TreeItem, b: &TreeItem) -> std::cmp::Ordering {
    let min = a.name.len().min(b.name.len());
    match a.name[..min].cmp(&b.name[..min]) {
        std::cmp::Ordering::Equal => {
            let an = a
                .name
                .get(min)
                .copied()
                .or_else(|| a.is_tree.then_some(b'/'));
            let bn = b
                .name
                .get(min)
                .copied()
                .or_else(|| b.is_tree.then_some(b'/'));
            an.cmp(&bn)
        }
        ord => ord,
    }
}

fn join_git_bytes(prefix: &[u8], name: &[u8]) -> Vec<u8> {
    if prefix.is_empty() {
        return name.to_vec();
    }
    let mut out = Vec::with_capacity(prefix.len() + 1 + name.len());
    out.extend_from_slice(prefix);
    out.push(b'/');
    out.extend_from_slice(name);
    out
}

/// Joins Git tree path components with forward slashes on all platforms so paths match
/// `gix::traverse::tree::Recorder` and `gix::pathspec` matching on Windows.
fn join_rel(prefix: &[u8], name: &[u8]) -> Result<PathBuf> {
    let joined = join_git_bytes(prefix, name);
    Ok(gix::path::from_bstr(joined.as_bstr())
        .map_err(err)?
        .into_owned())
}

#[derive(Clone, Copy)]
enum Side {
    Old,
    New,
}

/// One pending unit of tree traversal. Work lives on a heap-backed stack rather than the
/// call stack, so pathologically deep object trees cannot overflow it.
enum TreeWork {
    /// Emit every blob below `tree` on one side.
    Expand {
        prefix: Vec<u8>,
        tree: gix::ObjectId,
        side: Side,
    },
    /// Emit differing blobs between two trees at the same path.
    Diff {
        prefix: Vec<u8>,
        old: gix::ObjectId,
        new: gix::ObjectId,
    },
}

fn insert_blob(prefix: &[u8], item: &TreeItem, out: &mut Entries) -> Result<()> {
    let path = join_rel(prefix, &item.name)?;
    out.insert(
        path.clone(),
        Endpoint::Blob {
            oid: item.oid,
            path,
        },
    );
    Ok(())
}

/// Records an entry present on only one side: a blob is emitted, a subtree is queued.
fn one_sided(
    prefix: &[u8],
    item: &TreeItem,
    side: Side,
    old_out: &mut Entries,
    new_out: &mut Entries,
    children: &mut Vec<TreeWork>,
) -> Result<()> {
    if item.is_tree {
        children.push(TreeWork::Expand {
            prefix: join_git_bytes(prefix, &item.name),
            tree: item.oid,
            side,
        });
    } else if item.is_blob {
        let out = match side {
            Side::Old => old_out,
            Side::New => new_out,
        };
        insert_blob(prefix, item, out)?;
    }
    Ok(())
}

/// Iterative depth-first traversal. Children of each tree are pushed in reverse so they
/// are visited in the same pre-order as a recursive walk.
fn walk_trees(
    repo: &gix::Repository,
    root: TreeWork,
    old_out: &mut Entries,
    new_out: &mut Entries,
) -> Result<()> {
    let mut stack = vec![root];
    let mut children = Vec::new();
    while let Some(work) = stack.pop() {
        match work {
            TreeWork::Expand { prefix, tree, side } => {
                for item in read_tree_items(repo, tree)? {
                    one_sided(&prefix, &item, side, old_out, new_out, &mut children)?;
                }
            }
            TreeWork::Diff { prefix, old, new } => {
                if old != new {
                    diff_tree_level(repo, &prefix, old, new, old_out, new_out, &mut children)?;
                }
            }
        }
        stack.extend(children.drain(..).rev());
    }
    Ok(())
}

/// Merges one level of two trees in Git's canonical order. Equal-named subtrees with
/// different OIDs and one-sided subtrees are queued in `children` instead of recursing.
fn diff_tree_level(
    repo: &gix::Repository,
    prefix: &[u8],
    old_id: gix::ObjectId,
    new_id: gix::ObjectId,
    old_out: &mut Entries,
    new_out: &mut Entries,
    children: &mut Vec<TreeWork>,
) -> Result<()> {
    let old_items = read_tree_items(repo, old_id)?;
    let new_items = read_tree_items(repo, new_id)?;
    let (mut i, mut j) = (0usize, 0usize);
    while i < old_items.len() && j < new_items.len() {
        let a = &old_items[i];
        let b = &new_items[j];
        match cmp_git_tree_entry(a, b) {
            std::cmp::Ordering::Less => {
                one_sided(prefix, a, Side::Old, old_out, new_out, children)?;
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                one_sided(prefix, b, Side::New, old_out, new_out, children)?;
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                if a.is_tree && b.is_tree {
                    if a.oid != b.oid {
                        children.push(TreeWork::Diff {
                            prefix: join_git_bytes(prefix, &a.name),
                            old: a.oid,
                            new: b.oid,
                        });
                    }
                } else {
                    match (a.is_blob, b.is_blob) {
                        (true, true) if a.oid != b.oid => {
                            insert_blob(prefix, a, old_out)?;
                            insert_blob(prefix, b, new_out)?;
                        }
                        // A blob replaced by a non-blob (e.g. a symlink with the same OID).
                        (true, false) => insert_blob(prefix, a, old_out)?,
                        (false, true) => insert_blob(prefix, b, new_out)?,
                        _ => {}
                    }
                }
                i += 1;
                j += 1;
            }
        }
    }
    for a in &old_items[i..] {
        one_sided(prefix, a, Side::Old, old_out, new_out, children)?;
    }
    for b in &new_items[j..] {
        one_sided(prefix, b, Side::New, old_out, new_out, children)?;
    }
    Ok(())
}
pub(crate) fn index(repo: &gix::Repository) -> Result<Entries> {
    index_entries(repo, false)
}
pub(crate) fn worktree_index(repo: &gix::Repository) -> Result<Entries> {
    index_entries(repo, true)
}
fn index_entries(repo: &gix::Repository, include_intent: bool) -> Result<Entries> {
    let index = repo.index_or_empty().map_err(err)?;
    let mut entries = Entries::new();
    for e in index.entries() {
        if e.stage_raw() != 0 {
            return Err(err("unmerged index entries are not supported"));
        }
        if !include_intent && e.flags.contains(gix::index::entry::Flags::INTENT_TO_ADD) {
            continue;
        }
        if !matches!(
            e.mode,
            gix::index::entry::Mode::FILE | gix::index::entry::Mode::FILE_EXECUTABLE
        ) {
            continue;
        }
        let path = gix::path::from_bstr(e.path(&index))
            .map_err(err)?
            .into_owned();
        entries.insert(path.clone(), Endpoint::IndexEntry { oid: e.id, path });
    }
    Ok(entries)
}
pub(crate) fn worktree(
    repo: &gix::Repository,
    tracked: &Entries,
    untracked: bool,
) -> Result<Entries> {
    let root = repo
        .workdir()
        .ok_or_else(|| err("working tree is unavailable in a bare repository"))?;
    let mut entries = Entries::new();
    for path in tracked.keys() {
        let abs_path = root.join(path);
        match std::fs::symlink_metadata(&abs_path) {
            Ok(m) if m.is_file() => {
                entries.insert(
                    path.clone(),
                    Endpoint::WorktreeFile {
                        abs_path,
                        rel_path: path.clone(),
                    },
                );
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if untracked {
        // gix status supplies untracked paths with Git ignore rules applied.
        let status = repo
            .status(gix::progress::Discard)
            .map_err(err)?
            .untracked_files(gix::status::UntrackedFiles::Files);
        for item in status.into_index_worktree_iter(Vec::new()).map_err(err)? {
            let item = item.map_err(err)?;
            if let gix::status::index_worktree::Item::DirectoryContents { entry, .. } = item {
                let path = gix::path::from_bstr(entry.rela_path.as_bstr())
                    .map_err(err)?
                    .into_owned();
                let abs_path = root.join(&path);
                if std::fs::symlink_metadata(&abs_path)?.is_file() {
                    entries.insert(
                        path.clone(),
                        Endpoint::WorktreeFile {
                            abs_path,
                            rel_path: path,
                        },
                    );
                }
            }
        }
    }
    Ok(entries)
}

pub(crate) fn exclude_sparse(repo: &gix::Repository, entries: &mut Entries) -> Result<()> {
    let index = repo.index_or_empty().map_err(err)?;
    for e in index.entries() {
        if e.flags.contains(gix::index::entry::Flags::SKIP_WORKTREE) {
            entries.remove(gix::path::from_bstr(e.path(&index)).map_err(err)?.as_ref());
        }
    }
    Ok(())
}

/// Returns the set of shallow-boundary commits (empty for non-shallow repositories).
pub(crate) fn shallow_commits(repo: &gix::Repository) -> Result<HashSet<gix::ObjectId>> {
    Ok(repo
        .shallow_commits()
        .map_err(err)?
        .map(|commits| commits.iter().copied().collect())
        .unwrap_or_default())
}

/// True if the opened object store substitutes any object through a replacement ref.
///
/// `gix` collects replacements at open time from the configured namespace
/// (`gitoxide.objects.replaceRefBase` / `GIT_REPLACE_REF_BASE`, default `refs/replace/`)
/// unless `core.useReplaceRefs=false` or `GIT_NO_REPLACE_OBJECTS` disables them, so this is
/// exactly the set that `find_object` applies.
pub(crate) fn has_object_replacements(repo: &gix::Repository) -> bool {
    !repo.objects.ignore_replacements && repo.objects.store_ref().replacements().next().is_some()
}
