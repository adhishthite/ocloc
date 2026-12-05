pub use ocloc_core as core;
#[cfg(feature = "git")]
pub use ocloc_git as git;

pub mod cli;
pub mod config;
pub mod engine;
pub mod format;
pub mod report;

pub use cli::{EXIT_ERROR, EXIT_OK, EXIT_POLICY, run};
