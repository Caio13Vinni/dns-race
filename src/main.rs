//! dns-race binary: thin wiring over the `dns_race` library crate.

use std::process::ExitCode;

use dns_race::cli;
use dns_race::{any_success, print_report, race};

#[tokio::main]
async fn main() -> ExitCode {
    // Invalid arguments are rejected by clap with a usage error (exit code 2).
    let config = cli::parse_config();

    let results = race(&config).await;
    print_report(&config, &results);

    if any_success(&results) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
