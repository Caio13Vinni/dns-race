//! Terminal presentation: per-resolver result lines and the fastest summary.

pub mod json;
pub mod style;

use colored::Color;

use crate::analysis::{summarize, DivergenceReport, ResolverStats};
use crate::cli::Config;
use crate::engine::query::QueryOutcome;
use crate::engine::{fastest, ResolverResult, RoundResults};
use style::{format_latency, latency_bar, Palette, ANSWERED_SYMBOL, FAILED_SYMBOL};

/// Prints the human-readable report for one race round to stdout.
pub fn print_report(
    config: &Config,
    results: &[ResolverResult],
    divergence: &DivergenceReport,
    palette: Palette,
) {
    println!(
        "Querying {} records for {} from {} resolver(s) (timeout {} ms)",
        config.record_type,
        config.domain,
        results.len(),
        config.timeout.as_millis(),
    );
    let max = max_answered_latency(results);
    for result in results {
        println!("{}", format_result(result, palette, max));
    }
    match fastest(results) {
        Some(winner) => match &winner.outcome {
            QueryOutcome::Success { latency, .. } | QueryOutcome::NxDomain { latency } => {
                println!(
                    "{}",
                    palette.paint_bold(
                        &format!(
                            "Fastest resolver: {} ({:.2} ms)",
                            winner.resolver,
                            latency.as_secs_f64() * 1000.0
                        ),
                        Color::Green,
                    )
                )
            }
            QueryOutcome::Failure(_) => unreachable!("fastest only returns answered queries"),
        },
        None => println!("Fastest resolver: none (all queries failed)"),
    }
    for line in format_divergence(divergence, false, palette) {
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
    palette: Palette,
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
        println!(
            "{}",
            palette.paint_bold(
                &format!("Round {}/{}", round.round, config.rounds),
                Color::Cyan
            )
        );
        let max = max_answered_latency(&round.results);
        for result in &round.results {
            println!("{}", format_result(result, palette, max));
        }
    }

    let stats = summarize(rounds);
    println!();
    println!(
        "{}",
        palette.paint_bold(&format!("Summary ({} rounds)", config.rounds), Color::Cyan)
    );
    for stat in &stats {
        println!("{}", format_stats(stat, palette));
    }
    println!("{}", format_fastest(&stats, palette));
    for line in format_divergence(divergence, true, palette) {
        println!("{line}");
    }
    println!("{}", format_ttl(divergence));
}

/// Renders the divergence verdict, plus one line per divergent result.
/// Round numbers are shown only in multi-round reports.
fn format_divergence(
    divergence: &DivergenceReport,
    show_rounds: bool,
    palette: Palette,
) -> Vec<String> {
    if divergence.is_inconclusive() {
        return vec![palette.paint(
            "Divergence: inconclusive (fewer than 2 responses with answers to compare)",
            Color::Yellow,
        )];
    }
    if !divergence.detected {
        return vec![palette.paint(
            &format!(
                "Divergence: none (all resolvers agree on [{}])",
                join_ips(&divergence.reference_answers)
            ),
            Color::Green,
        )];
    }
    let mut lines = vec![palette.paint_bold(
        &format!(
            "Divergence: DETECTED in {}/{} round(s) (answers differ from the reference set; \
             this can be legitimate, e.g. load balancing or CDNs)",
            divergence.divergent_rounds, divergence.rounds_analyzed
        ),
        Color::Red,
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
fn format_stats(stats: &ResolverStats, palette: Palette) -> String {
    let status = format!(
        "{:<22} {}/{} ok",
        stats.resolver, stats.successes, stats.rounds
    );
    match (stats.min_latency, stats.avg_latency, stats.max_latency) {
        (Some(min), Some(avg), Some(max)) => format!(
            "{status}  min {}  avg {}  max {}",
            format_latency(palette, min),
            format_latency(palette, avg),
            format_latency(palette, max),
        ),
        _ => format!("{status}  (no successful responses)"),
    }
}

/// Renders the fastest-resolver line: the lowest average latency among
/// resolvers with at least one success.
fn format_fastest(stats: &[ResolverStats], palette: Palette) -> String {
    match stats
        .iter()
        .filter_map(|stat| stat.avg_latency.map(|avg| (stat.resolver, avg)))
        .min_by_key(|(_, avg)| *avg)
    {
        Some((resolver, avg)) => palette.paint_bold(
            &format!(
                "Fastest resolver: {} (avg {:.2} ms)",
                resolver,
                avg.as_secs_f64() * 1000.0
            ),
            Color::Green,
        ),
        None => "Fastest resolver: none (all queries failed)".to_string(),
    }
}

/// The slowest latency among answered queries (success or NXDOMAIN), used
/// as the scale for the latency bars of a round.
fn max_answered_latency(results: &[ResolverResult]) -> Option<std::time::Duration> {
    results
        .iter()
        .filter_map(|result| match &result.outcome {
            QueryOutcome::Success { latency, .. } | QueryOutcome::NxDomain { latency } => {
                Some(*latency)
            }
            QueryOutcome::Failure(_) => None,
        })
        .max()
}

fn format_result(
    result: &ResolverResult,
    palette: Palette,
    max: Option<std::time::Duration>,
) -> String {
    let resolver = format!("{:<22}", result.resolver.to_string());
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
                "{} {} {}  {}  [{}]  (min TTL: {}s)",
                palette.paint(ANSWERED_SYMBOL, Color::Green),
                palette.paint_bold(&resolver, Color::White),
                format_latency(palette, *latency),
                bar_or_placeholder(result, palette, max),
                answers,
                min_ttl
            )
        }
        QueryOutcome::NxDomain { latency } => format!(
            "{} {} {}  {}  NXDOMAIN (name does not exist)",
            palette.paint(ANSWERED_SYMBOL, Color::Green),
            palette.paint_bold(&resolver, Color::White),
            format_latency(palette, *latency),
            bar_or_placeholder(result, palette, max),
        ),
        QueryOutcome::Failure(err) => format!(
            "{} {} {}",
            palette.paint(FAILED_SYMBOL, Color::Red),
            palette.paint_bold(&resolver, Color::White),
            palette.dim(&err.to_string()),
        ),
    }
}

/// The latency bar for an answered query, scaled to the round's maximum.
fn bar_or_placeholder(
    result: &ResolverResult,
    palette: Palette,
    max: Option<std::time::Duration>,
) -> colored::ColoredString {
    let latency = match &result.outcome {
        QueryOutcome::Success { latency, .. } | QueryOutcome::NxDomain { latency } => *latency,
        QueryOutcome::Failure(_) => unreachable!("failures have no latency bar"),
    };
    match max {
        Some(max) => latency_bar(palette, latency, max),
        None => colored::ColoredString::from(""),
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
    fn result_line_renders_nxdomain_with_latency_and_bar() {
        let result = ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::NxDomain {
                latency: Duration::from_millis(9),
            },
        };
        let max = Some(Duration::from_millis(9));
        assert_eq!(
            format_result(&result, Palette::Plain, max),
            "✓ 1.1.1.1:53                 9.00 ms  ████████████████████  NXDOMAIN (name does not exist)"
        );
    }

    #[test]
    fn result_line_renders_success_with_answers_and_ttl() {
        let result = ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::Success {
                latency: Duration::from_millis(10),
                answers: vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))],
                min_ttl: 3600,
            },
        };
        let max = Some(Duration::from_millis(20));
        assert_eq!(
            format_result(&result, Palette::Plain, max),
            "✓ 1.1.1.1:53                10.00 ms  ██████████░░░░░░░░░░  [93.184.215.14]  (min TTL: 3600s)"
        );
    }

    #[test]
    fn result_line_marks_failures_with_the_failure_symbol() {
        let result = ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::Failure(QueryError::Timeout),
        };
        assert_eq!(
            format_result(&result, Palette::Plain, None),
            "✗ 1.1.1.1:53             timeout"
        );
    }

    #[test]
    fn plain_lines_have_no_ansi_codes_but_ansi_lines_do() {
        let result = ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::Success {
                latency: Duration::from_millis(10),
                answers: vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))],
                min_ttl: 3600,
            },
        };
        let max = Some(Duration::from_millis(20));
        let plain = format_result(&result, Palette::Plain, max);
        assert!(!plain.contains('\u{1b}'), "plain mode: {plain:?}");
        // `colored` suppresses colors when stdout is not a TTY (as under
        // cargo test); force it on for the ANSI assertion.
        colored::control::set_override(true);
        let ansi = format_result(&result, Palette::Ansi, max);
        assert!(ansi.contains('\u{1b}'), "ANSI mode: {ansi:?}");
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
            format_stats(&stats, Palette::Plain),
            "1.1.1.1:53             2/3 ok  min    10.00 ms  avg    20.00 ms  max    30.00 ms"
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
            format_stats(&stats, Palette::Plain),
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
            format_fastest(&stats, Palette::Plain),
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
            format_fastest(&stats, Palette::Plain),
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
            format_divergence(&agreed_divergence(), false, Palette::Plain),
            vec!["Divergence: none (all resolvers agree on [93.184.215.14])"]
        );
    }

    #[test]
    fn divergence_line_reports_inconclusive_without_two_successes() {
        let mut report = agreed_divergence();
        report.successful_queries = 1;
        assert_eq!(
            format_divergence(&report, false, Palette::Plain),
            vec!["Divergence: inconclusive (fewer than 2 responses with answers to compare)"]
        );
    }

    #[test]
    fn divergence_lines_list_outliers_with_round_only_in_multi_round() {
        let report = divergent_report();
        assert_eq!(
            format_divergence(&report, false, Palette::Plain),
            vec![
                "Divergence: DETECTED in 1/2 round(s) (answers differ from the reference set; \
                 this can be legitimate, e.g. load balancing or CDNs)",
                "  9.9.9.9:53 returned [1.2.3.4], reference [93.184.215.14]"
            ]
        );
        assert_eq!(
            format_divergence(&report, true, Palette::Plain),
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
