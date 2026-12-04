//! dns-race binary: thin wiring over the `dns_race` library crate.

use std::io::IsTerminal;
use std::process::ExitCode;
use std::time::Duration;

use dns_race::cli;
use dns_race::report::style::Palette;
use dns_race::{
    any_success, detect_divergence, exit_code, print_report, print_rounds_report, race_rounds,
    render_json_report,
};
use indicatif::ProgressBar;

#[tokio::main]
async fn main() -> ExitCode {
    // Invalid arguments are rejected by clap with a usage error (exit code 2).
    let config = cli::parse_config();

    // Colors only on an interactive terminal, never in JSON mode, and always
    // honoring NO_COLOR (https://no-color.org/).
    let palette = match (
        config.json,
        std::io::stdout().is_terminal(),
        std::env::var_os("NO_COLOR"),
    ) {
        (false, true, None) => Palette::Ansi,
        _ => Palette::Plain,
    };

    // The spinner draws to stderr so stdout stays clean for pipes even in
    // terminal report mode.
    let progress = (!config.json && std::io::stderr().is_terminal()).then(|| {
        let bar = ProgressBar::new_spinner();
        bar.set_message(format!(
            "Querying {} resolver(s), {} round(s)...",
            config.resolvers.len(),
            config.rounds
        ));
        bar.enable_steady_tick(Duration::from_millis(100));
        bar
    });

    let rounds = race_rounds(&config).await;
    let divergence = detect_divergence(&rounds);

    if let Some(bar) = progress {
        bar.finish_and_clear();
    }

    if config.json {
        // JSON mode uses one unified multi-round shape even for a single round.
        println!("{}", render_json_report(&config, &rounds, &divergence));
    } else if config.rounds == 1 {
        // `--rounds` is validated as >= 1, so a first round always exists.
        if let Some(round) = rounds.first() {
            print_report(&config, &round.results, &divergence, palette);
        }
    } else {
        print_rounds_report(&config, &rounds, &divergence, palette);
    }

    let succeeded = rounds.iter().any(|round| any_success(&round.results));
    exit_code(succeeded, divergence.detected)
}
