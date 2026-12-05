use std::path::Path;

use ocloc_core::{Registry, ScanOptions};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("git error: {0}")]
    Other(String),
}

pub fn discover_repo_root(_path: &Path, _reg: &Registry, _opts: &ScanOptions) -> Result<(), GitError> {
    Ok(())
}
