//! dns-race: race DNS resolvers and find the fastest one.
//!
//! Wiring and exit codes only; the logic lives in the modules.

mod cli;
mod query;
mod race;
mod report;

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    // Invalid arguments are rejected by clap with a usage error (exit code 2).
    let config = cli::parse_config();

    let results = race::race(&config).await;
    report::print_report(&config, &results);

    if report::any_success(&results) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
