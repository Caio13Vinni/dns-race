//! dns-race binary: thin wiring over the `dns_race` library crate.

use std::process::ExitCode;

use dns_race::cli;
use dns_race::{
    any_success, detect_divergence, exit_code, print_report, print_rounds_report, race_rounds,
    render_json_report,
};

#[tokio::main]
async fn main() -> ExitCode {
    // Invalid arguments are rejected by clap with a usage error (exit code 2).
    let config = cli::parse_config();

    let rounds = race_rounds(&config).await;
    let divergence = detect_divergence(&rounds);

    if config.json {
        // JSON mode uses one unified multi-round shape even for a single round.
        println!("{}", render_json_report(&config, &rounds, &divergence));
    } else if config.rounds == 1 {
        // `--rounds` is validated as >= 1, so a first round always exists.
        if let Some(round) = rounds.first() {
            print_report(&config, &round.results, &divergence);
        }
    } else {
        print_rounds_report(&config, &rounds, &divergence);
    }

    let succeeded = rounds.iter().any(|round| any_success(&round.results));
    exit_code(succeeded, divergence.detected)
}
