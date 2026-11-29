//! Terminal presentation: per-resolver result lines and the fastest summary.

pub mod json;

use crate::analysis::{summarize, ResolverStats};
use crate::cli::Config;
use crate::engine::query::QueryOutcome;
use crate::engine::{fastest, ResolverResult, RoundResults};

/// Prints the human-readable report for one race round to stdout.
pub fn print_report(config: &Config, results: &[ResolverResult]) {
    println!(
        "Querying {} records for {} from {} resolver(s) (timeout {} ms)",
        config.record_type,
        config.domain,
        results.len(),
        config.timeout.as_millis(),
    );
    for result in results {
        println!("{}", format_result(result));
    }
    match fastest(results) {
        Some(winner) => match &winner.outcome {
            QueryOutcome::Success { latency, .. } => println!(
                "Fastest resolver: {} ({:.2} ms)",
                winner.resolver,
                latency.as_secs_f64() * 1000.0
            ),
            QueryOutcome::Failure(_) => unreachable!("fastest only returns successes"),
        },
        None => println!("Fastest resolver: none (all queries failed)"),
    }
}

/// Prints the human-readable report for a multi-round benchmark to stdout:
/// one section per round, then a per-resolver summary across all rounds.
pub fn print_rounds_report(config: &Config, rounds: &[RoundResults]) {
    println!(
        "Querying {} records for {} from {} resolver(s) (timeout {} ms, {} rounds)",
        config.record_type,
        config.domain,
        config.resolvers.len(),
        config.timeout.as_millis(),
        config.rounds,
    );
    for round in rounds {
        println!();
        println!("Round {}/{}", round.round, config.rounds);
        for result in &round.results {
            println!("{}", format_result(result));
        }
    }

    let stats = summarize(rounds);
    println!();
    println!("Summary ({} rounds)", config.rounds);
    for stat in &stats {
        println!("{}", format_stats(stat));
    }
    println!("{}", format_fastest(&stats));
}

/// Renders one resolver's cross-round statistics as a summary line.
fn format_stats(stats: &ResolverStats) -> String {
    let status = format!(
        "{:<22} {}/{} ok",
        stats.resolver, stats.successes, stats.rounds
    );
    match (stats.min_latency, stats.avg_latency, stats.max_latency) {
        (Some(min), Some(avg), Some(max)) => format!(
            "{status}  min {:.2} ms  avg {:.2} ms  max {:.2} ms",
            min.as_secs_f64() * 1000.0,
            avg.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0,
        ),
        _ => format!("{status}  (no successful responses)"),
    }
}

/// Renders the fastest-resolver line: the lowest average latency among
/// resolvers with at least one success.
fn format_fastest(stats: &[ResolverStats]) -> String {
    match stats
        .iter()
        .filter_map(|stat| stat.avg_latency.map(|avg| (stat.resolver, avg)))
        .min_by_key(|(_, avg)| *avg)
    {
        Some((resolver, avg)) => format!(
            "Fastest resolver: {} (avg {:.2} ms)",
            resolver,
            avg.as_secs_f64() * 1000.0
        ),
        None => "Fastest resolver: none (all queries failed)".to_string(),
    }
}

fn format_result(result: &ResolverResult) -> String {
    match &result.outcome {
        QueryOutcome::Success {
            latency,
            answers,
            min_ttl,
        } => {
            let answers = answers
                .iter()
                .map(|ip| ip.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{:<22} {:>8.2} ms  [{}]  (min TTL: {}s)",
                result.resolver,
                latency.as_secs_f64() * 1000.0,
                answers,
                min_ttl
            )
        }
        QueryOutcome::Failure(err) => format!("{:<22} {err}", result.resolver),
    }
}

/// True when at least one resolver answered successfully (drives exit code).
pub fn any_success(results: &[ResolverResult]) -> bool {
    results
        .iter()
        .any(|result| matches!(result.outcome, QueryOutcome::Success { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::query::QueryError;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::time::Duration;

    #[test]
    fn any_success_reflects_outcomes() {
        let failures = vec![ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::Failure(QueryError::Timeout),
        }];
        assert!(!any_success(&failures));

        let mixed = vec![
            ResolverResult {
                resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
                outcome: QueryOutcome::Failure(QueryError::Timeout),
            },
            ResolverResult {
                resolver: SocketAddr::from(([8, 8, 8, 8], 53)),
                outcome: QueryOutcome::Success {
                    latency: Duration::from_millis(12),
                    answers: vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))],
                    min_ttl: 3600,
                },
            },
        ];
        assert!(any_success(&mixed));
    }

    #[test]
    fn stats_line_renders_latencies_for_successful_resolver() {
        let stats = ResolverStats {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            rounds: 3,
            successes: 2,
            min_latency: Some(Duration::from_millis(10)),
            avg_latency: Some(Duration::from_millis(20)),
            max_latency: Some(Duration::from_millis(30)),
        };
        assert_eq!(
            format_stats(&stats),
            "1.1.1.1:53             2/3 ok  min 10.00 ms  avg 20.00 ms  max 30.00 ms"
        );
    }

    #[test]
    fn stats_line_renders_failing_resolver_without_latencies() {
        let stats = ResolverStats {
            resolver: SocketAddr::from(([9, 9, 9, 9], 53)),
            rounds: 3,
            successes: 0,
            min_latency: None,
            avg_latency: None,
            max_latency: None,
        };
        assert_eq!(
            format_stats(&stats),
            "9.9.9.9:53             0/3 ok  (no successful responses)"
        );
    }

    #[test]
    fn fastest_line_picks_lowest_average_latency() {
        let stats = vec![
            ResolverStats {
                resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
                rounds: 2,
                successes: 2,
                min_latency: Some(Duration::from_millis(10)),
                avg_latency: Some(Duration::from_millis(25)),
                max_latency: Some(Duration::from_millis(40)),
            },
            ResolverStats {
                resolver: SocketAddr::from(([8, 8, 8, 8], 53)),
                rounds: 2,
                successes: 1,
                min_latency: Some(Duration::from_millis(12)),
                avg_latency: Some(Duration::from_millis(12)),
                max_latency: Some(Duration::from_millis(12)),
            },
            ResolverStats {
                resolver: SocketAddr::from(([9, 9, 9, 9], 53)),
                rounds: 2,
                successes: 0,
                min_latency: None,
                avg_latency: None,
                max_latency: None,
            },
        ];
        assert_eq!(
            format_fastest(&stats),
            "Fastest resolver: 8.8.8.8:53 (avg 12.00 ms)"
        );
    }

    #[test]
    fn fastest_line_reports_none_when_all_rounds_failed() {
        let stats = vec![ResolverStats {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            rounds: 2,
            successes: 0,
            min_latency: None,
            avg_latency: None,
            max_latency: None,
        }];
        assert_eq!(
            format_fastest(&stats),
            "Fastest resolver: none (all queries failed)"
        );
    }
}
