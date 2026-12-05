use crate::{Result, err};
use gix::bstr::ByteSlice;
use serde::Serialize;
use std::{
    collections::BTreeMap,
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
    let Some(oid) = oid else {
        return Ok(Entries::new());
    };
    let commit = repo
        .find_object(oid)
        .map_err(err)?
        .peel_to_commit()
        .map_err(err)?;
    let tree = commit.tree().map_err(err)?;
    let mut entries = Entries::new();
    for e in tree.traverse().breadthfirst.files().map_err(err)? {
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
