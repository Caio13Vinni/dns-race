//! Aggregation and analysis: per-resolver statistics across rounds.
//!
//! Pure functions over query outcomes; no I/O, fully unit-testable.

use std::net::SocketAddr;
use std::time::Duration;

use crate::engine::query::QueryOutcome;
use crate::engine::RoundResults;

/// Aggregated statistics for one resolver across all attempted rounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolverStats {
    pub resolver: SocketAddr,
    /// Total rounds attempted for this resolver.
    pub rounds: u32,
    /// Rounds that completed successfully.
    pub successes: u32,
    /// `None` when the resolver never succeeded.
    pub min_latency: Option<Duration>,
    /// Mean latency over successful rounds only (truncated to whole units).
    pub avg_latency: Option<Duration>,
    /// `None` when the resolver never succeeded.
    pub max_latency: Option<Duration>,
}

impl ResolverStats {
    /// Aggregates one resolver's outcomes, one entry per attempted round.
    pub fn from_results(resolver: SocketAddr, outcomes: &[&QueryOutcome]) -> ResolverStats {
        let latencies: Vec<Duration> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                QueryOutcome::Success { latency, .. } => Some(*latency),
                QueryOutcome::Failure(_) => None,
            })
            .collect();
        let successes = latencies.len() as u32;
        let (min_latency, avg_latency, max_latency) = if latencies.is_empty() {
            (None, None, None)
        } else {
            let total: Duration = latencies.iter().sum();
            (
                latencies.iter().min().copied(),
                Some(total / successes),
                latencies.iter().max().copied(),
            )
        };
        ResolverStats {
            resolver,
            rounds: outcomes.len() as u32,
            successes,
            min_latency,
            avg_latency,
            max_latency,
        }
    }
}

/// Aggregates per-resolver statistics across all rounds, preserving the
/// resolver order of the first round.
pub fn summarize(rounds: &[RoundResults]) -> Vec<ResolverStats> {
    let Some(first) = rounds.first() else {
        return Vec::new();
    };
    first
        .results
        .iter()
        .enumerate()
        .map(|(index, result)| {
            let outcomes: Vec<&QueryOutcome> = rounds
                .iter()
                .filter_map(|round| round.results.get(index).map(|r| &r.outcome))
                .collect();
            ResolverStats::from_results(result.resolver, &outcomes)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::query::QueryError;
    use crate::engine::ResolverResult;

    fn resolver(octets: [u8; 4]) -> SocketAddr {
        SocketAddr::from((octets, 53))
    }

    fn success(ms: u64) -> QueryOutcome {
        QueryOutcome::Success {
            latency: Duration::from_millis(ms),
            answers: vec![],
            min_ttl: 0,
        }
    }

    fn failure() -> QueryOutcome {
        QueryOutcome::Failure(QueryError::Timeout)
    }

    fn refs(outcomes: &[QueryOutcome]) -> Vec<&QueryOutcome> {
        outcomes.iter().collect()
    }

    #[test]
    fn stats_all_success() {
        let outcomes = [success(10), success(20), success(30)];
        let stats = ResolverStats::from_results(resolver([1, 1, 1, 1]), &refs(&outcomes));
        assert_eq!(stats.rounds, 3);
        assert_eq!(stats.successes, 3);
        assert_eq!(stats.min_latency, Some(Duration::from_millis(10)));
        assert_eq!(stats.avg_latency, Some(Duration::from_millis(20)));
        assert_eq!(stats.max_latency, Some(Duration::from_millis(30)));
    }

    #[test]
    fn stats_all_failure_has_no_latencies() {
        let outcomes = [failure(), failure()];
        let stats = ResolverStats::from_results(resolver([1, 1, 1, 1]), &refs(&outcomes));
        assert_eq!(stats.rounds, 2);
        assert_eq!(stats.successes, 0);
        assert_eq!(stats.min_latency, None);
        assert_eq!(stats.avg_latency, None);
        assert_eq!(stats.max_latency, None);
    }

    #[test]
    fn stats_mixed_rounds_average_only_successes() {
        let outcomes = [success(10), failure(), success(30)];
        let stats = ResolverStats::from_results(resolver([8, 8, 8, 8]), &refs(&outcomes));
        assert_eq!(stats.rounds, 3);
        assert_eq!(stats.successes, 2);
        assert_eq!(stats.min_latency, Some(Duration::from_millis(10)));
        assert_eq!(stats.avg_latency, Some(Duration::from_millis(20)));
        assert_eq!(stats.max_latency, Some(Duration::from_millis(30)));
    }

    #[test]
    fn summarize_preserves_resolver_order_across_rounds() {
        let first = resolver([1, 1, 1, 1]);
        let second = resolver([8, 8, 8, 8]);
        let make_round = |round: u32, first_outcome, second_outcome| RoundResults {
            round,
            results: vec![
                ResolverResult {
                    resolver: first,
                    outcome: first_outcome,
                },
                ResolverResult {
                    resolver: second,
                    outcome: second_outcome,
                },
            ],
        };
        let rounds = vec![
            make_round(1, success(10), failure()),
            make_round(2, success(30), failure()),
        ];

        let stats = summarize(&rounds);
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].resolver, first);
        assert_eq!(stats[0].successes, 2);
        assert_eq!(stats[0].avg_latency, Some(Duration::from_millis(20)));
        assert_eq!(stats[1].resolver, second);
        assert_eq!(stats[1].successes, 0);
        assert_eq!(stats[1].avg_latency, None);
    }

    #[test]
    fn summarize_empty_rounds_is_empty() {
        assert!(summarize(&[]).is_empty());
    }
}
