use std::process::ExitCode;

/// Exit codes: 0 = ok, 1 = error, 2 = policy violation.
fn main() -> ExitCode {
    ExitCode::from(ocloc::run(std::env::args_os()))
}
