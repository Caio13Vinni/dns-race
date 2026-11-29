//! dns-race binary: thin wiring over the `dns_race` library crate.

use std::process::ExitCode;

use dns_race::cli;
use dns_race::{
    any_success, print_report, print_rounds_report, race, race_rounds, render_json_report,
};

#[tokio::main]
async fn main() -> ExitCode {
    // Invalid arguments are rejected by clap with a usage error (exit code 2).
    let config = cli::parse_config();

    let succeeded = if config.json {
        // JSON mode uses one unified multi-round shape even for a single round.
        let rounds = race_rounds(&config).await;
        println!("{}", render_json_report(&config, &rounds));
        rounds.iter().any(|round| any_success(&round.results))
    } else if config.rounds == 1 {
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
