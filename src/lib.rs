pub use ocloc_core as core;
#[cfg(feature = "git")]
pub use ocloc_git as git;

pub fn run() -> anyhow::Result<()> {
    Ok(())
}
