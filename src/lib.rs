//! Fast, accurate lines-of-code, Git churn, and LLM context-budget CLI and library.
//!
//! See [`core`] (`ocloc-core`) for the pure zero-filesystem language registry and SIMD
//! streaming scanner, and [`git`] (`ocloc-git`, behind the default `git` feature) for
//! read-only Git diff, snapshot, history, and hotspot analysis.

pub use ocloc_core as core;
#[cfg(feature = "git")]
pub use ocloc_git as git;

pub mod cli;
pub mod config;
pub mod engine;
pub mod format;
pub mod report;

pub use cli::{EXIT_ERROR, EXIT_OK, EXIT_POLICY, run};
