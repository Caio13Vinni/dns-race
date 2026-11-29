//! dns-race binary: thin wiring over the `dns_race` library crate.

use std::process::ExitCode;

use dns_race::cli;
use dns_race::{any_success, print_report, print_rounds_report, race, race_rounds};

#[tokio::main]
async fn main() -> ExitCode {
    // Invalid arguments are rejected by clap with a usage error (exit code 2).
    let config = cli::parse_config();

    let succeeded = if config.rounds == 1 {
        let results = race(&config).await;
        print_report(&config, &results);
        any_success(&results)
    } else {
        let rounds = race_rounds(&config).await;
        print_rounds_report(&config, &rounds);
        rounds.iter().any(|round| any_success(&round.results))
    };

    if succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
