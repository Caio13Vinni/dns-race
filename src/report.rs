//! Terminal presentation: per-resolver result lines and the fastest summary.

use crate::cli::Config;
use crate::engine::query::QueryOutcome;
use crate::engine::{fastest, ResolverResult};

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
}
