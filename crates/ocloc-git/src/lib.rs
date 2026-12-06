#![deny(unsafe_code)]
//! Read-only Git inventory and physical line churn.
#[cfg(unix)]
pub mod blobs;
pub mod diff;
pub mod history;
pub mod hotspots;
pub mod repo;
mod serialize_path;
pub mod snapshot;

pub use diff::*;
pub use history::*;
pub use hotspots::*;
pub use repo::{Endpoint, GitRefInfo, discover_repo_root};
pub use snapshot::*;

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git error: {0}")]
    Other(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
pub type Result<T> = std::result::Result<T, GitError>;
pub(crate) fn err(e: impl std::fmt::Display) -> GitError {
    GitError::Other(e.to_string())
}
