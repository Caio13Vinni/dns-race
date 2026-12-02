//! Terminal presentation: per-resolver result lines and the fastest summary.

pub mod json;

use crate::analysis::{summarize, DivergenceReport, ResolverStats};
use crate::cli::Config;
use crate::engine::query::QueryOutcome;
use crate::engine::{fastest, ResolverResult, RoundResults};

/// Prints the human-readable report for one race round to stdout.
pub fn print_report(config: &Config, results: &[ResolverResult], divergence: &DivergenceReport) {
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
            QueryOutcome::Success { latency, .. } | QueryOutcome::NxDomain { latency } => {
                println!(
                    "Fastest resolver: {} ({:.2} ms)",
                    winner.resolver,
                    latency.as_secs_f64() * 1000.0
                )
            }
            QueryOutcome::Failure(_) => unreachable!("fastest only returns answered queries"),
        },
        None => println!("Fastest resolver: none (all queries failed)"),
    }
    for line in format_divergence(divergence, false) {
        println!("{line}");
    }
    println!("{}", format_ttl(divergence));
}

/// Prints the human-readable report for a multi-round benchmark to stdout:
/// one section per round, then a per-resolver summary across all rounds.
pub fn print_rounds_report(
    config: &Config,
    rounds: &[RoundResults],
    divergence: &DivergenceReport,
) {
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
    for line in format_divergence(divergence, true) {
        println!("{line}");
    }
    println!("{}", format_ttl(divergence));
}

/// Renders the divergence verdict, plus one line per divergent result.
/// Round numbers are shown only in multi-round reports.
fn format_divergence(divergence: &DivergenceReport, show_rounds: bool) -> Vec<String> {
    if divergence.is_inconclusive() {
        return vec![
            "Divergence: inconclusive (fewer than 2 responses with answers to compare)".to_string(),
        ];
    }
    if !divergence.detected {
        return vec![format!(
            "Divergence: none (all resolvers agree on [{}])",
            join_ips(&divergence.reference_answers)
        )];
    }
    let mut lines = vec![format!(
        "Divergence: DETECTED in {}/{} round(s) (answers differ from the reference set; \
         this can be legitimate, e.g. load balancing or CDNs)",
        divergence.divergent_rounds, divergence.rounds_analyzed
    )];
    for outlier in &divergence.outliers {
        let detail = format!(
            "{} returned [{}], reference [{}]",
            outlier.resolver,
            join_ips(&outlier.answers),
            join_ips(&divergence.reference_answers)
        );
        if show_rounds {
            lines.push(format!("  round {}: {detail}", outlier.round));
        } else {
            lines.push(format!("  {detail}"));
        }
    }
    lines
}

/// Renders the informational min-TTL comparison across successful responses.
fn format_ttl(divergence: &DivergenceReport) -> String {
    match (divergence.ttl_min, divergence.ttl_max) {
        (Some(min), Some(max)) if min == max => format!("TTL: consistent (min TTL {min}s)"),
        (Some(min), Some(max)) => {
            format!("TTL: differs across resolvers (min {min}s, max {max}s)")
        }
        _ => "TTL: unknown (no successful responses)".to_string(),
    }
}

fn join_ips(ips: &[std::net::IpAddr]) -> String {
    ips.iter()
        .map(|ip| ip.to_string())
        .collect::<Vec<_>>()
        .join(", ")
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
        QueryOutcome::NxDomain { latency } => format!(
            "{:<22} {:>8.2} ms  NXDOMAIN (name does not exist)",
            result.resolver,
            latency.as_secs_f64() * 1000.0,
        ),
        QueryOutcome::Failure(err) => format!("{:<22} {err}", result.resolver),
    }
}

/// True when at least one resolver answered, with records or a valid negative
/// (NXDOMAIN) response (drives exit code).
pub fn any_success(results: &[ResolverResult]) -> bool {
    results.iter().any(|result| {
        matches!(
            result.outcome,
            QueryOutcome::Success { .. } | QueryOutcome::NxDomain { .. }
        )
    })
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

        // NXDOMAIN is a valid answer, not a failure.
        let nxdomain = vec![ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::NxDomain {
                latency: Duration::from_millis(9),
            },
        }];
        assert!(any_success(&nxdomain));
    }

    #[test]
    fn result_line_renders_nxdomain_with_latency() {
        let result = ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::NxDomain {
                latency: Duration::from_millis(9),
            },
        };
        assert_eq!(
            format_result(&result),
            "1.1.1.1:53                 9.00 ms  NXDOMAIN (name does not exist)"
        );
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

    use crate::analysis::{DivergenceReport, DivergentAnswer};

    fn agreed_divergence() -> DivergenceReport {
        DivergenceReport {
            detected: false,
            successful_queries: 2,
            rounds_analyzed: 1,
            divergent_rounds: 0,
            reference_answers: vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))],
            outliers: vec![],
            ttl_min: Some(3600),
            ttl_max: Some(3600),
        }
    }

    fn divergent_report() -> DivergenceReport {
        DivergenceReport {
            detected: true,
            successful_queries: 3,
            rounds_analyzed: 2,
            divergent_rounds: 1,
            reference_answers: vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))],
            outliers: vec![DivergentAnswer {
                round: 2,
                resolver: SocketAddr::from(([9, 9, 9, 9], 53)),
                answers: vec![IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4))],
            }],
            ttl_min: Some(60),
            ttl_max: Some(3600),
        }
    }

    #[test]
    fn divergence_line_reports_agreement() {
        assert_eq!(
            format_divergence(&agreed_divergence(), false),
            vec!["Divergence: none (all resolvers agree on [93.184.215.14])"]
        );
    }

    #[test]
    fn divergence_line_reports_inconclusive_without_two_successes() {
        let mut report = agreed_divergence();
        report.successful_queries = 1;
        assert_eq!(
            format_divergence(&report, false),
            vec!["Divergence: inconclusive (fewer than 2 responses with answers to compare)"]
        );
    }

    #[test]
    fn divergence_lines_list_outliers_with_round_only_in_multi_round() {
        let report = divergent_report();
        assert_eq!(
            format_divergence(&report, false),
            vec![
                "Divergence: DETECTED in 1/2 round(s) (answers differ from the reference set; \
                 this can be legitimate, e.g. load balancing or CDNs)",
                "  9.9.9.9:53 returned [1.2.3.4], reference [93.184.215.14]"
            ]
        );
        assert_eq!(
            format_divergence(&report, true),
            vec![
                "Divergence: DETECTED in 1/2 round(s) (answers differ from the reference set; \
                 this can be legitimate, e.g. load balancing or CDNs)",
                "  round 2: 9.9.9.9:53 returned [1.2.3.4], reference [93.184.215.14]"
            ]
        );
    }

    #[test]
    fn ttl_line_reports_consistent_differing_and_unknown() {
        assert_eq!(
            format_ttl(&agreed_divergence()),
            "TTL: consistent (min TTL 3600s)"
        );
        assert_eq!(
            format_ttl(&divergent_report()),
            "TTL: differs across resolvers (min 60s, max 3600s)"
        );
        let mut report = agreed_divergence();
        report.ttl_min = None;
        report.ttl_max = None;
        assert_eq!(
            format_ttl(&report),
            "TTL: unknown (no successful responses)"
        );
    }
}
