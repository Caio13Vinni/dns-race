//! dns-race: race DNS resolvers and find the fastest one.
//!
//! The library holds all the logic; the binary is thin wiring and exit codes.

pub mod analysis;
pub mod cli;
pub mod engine;
pub mod report;

use std::process::ExitCode;

pub use analysis::{detect_divergence, DivergenceReport, ResolverStats};
pub use cli::Config;
pub use engine::query::{QueryError, QueryOutcome};
pub use engine::{fastest, race, race_rounds, ResolverResult, RoundResults};
pub use report::json::render_json_report;
pub use report::{any_success, print_report, print_rounds_report};

/// Maps the run outcome to the process exit code:
///
/// - `0`: at least one resolver answered (with records or a valid NXDOMAIN
///   negative response) and all successful resolvers agree.
/// - `1`: every query failed (timeout, network, or protocol error).
/// - `3`: queries succeeded, but at least one resolver returned a divergent
///   answer set (useful for scripts and CI/CD). Divergence means answers
///   differ, not necessarily that any answer is wrong.
///
/// Invalid arguments exit with code 2 via clap, before this function runs.
pub fn exit_code(succeeded: bool, diverged: bool) -> ExitCode {
    if !succeeded {
        ExitCode::FAILURE
    } else if diverged {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_is_success_when_all_resolvers_agree() {
        assert_eq!(exit_code(true, false), ExitCode::SUCCESS);
    }

    #[test]
    fn exit_code_is_failure_when_everything_failed() {
        assert_eq!(exit_code(false, false), ExitCode::FAILURE);
        // Divergence is impossible without successes, but failure dominates.
        assert_eq!(exit_code(false, true), ExitCode::FAILURE);
    }

    #[test]
    fn exit_code_is_3_on_divergence() {
        assert_eq!(exit_code(true, true), ExitCode::from(3));
    }
}
