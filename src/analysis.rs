//! Aggregation and analysis: per-resolver statistics across rounds.
//!
//! Pure functions over query outcomes; no I/O, fully unit-testable.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::engine::query::QueryOutcome;
use crate::engine::RoundResults;

/// Aggregated statistics for one resolver across all attempted rounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolverStats {
    pub resolver: SocketAddr,
    /// Total rounds attempted for this resolver.
    pub rounds: u32,
    /// Rounds the resolver answered, whether with records (success) or a
    /// valid negative response (NXDOMAIN).
    pub successes: u32,
    /// `None` when the resolver never answered.
    pub min_latency: Option<Duration>,
    /// Mean latency over answered rounds only (truncated to whole units).
    pub avg_latency: Option<Duration>,
    /// `None` when the resolver never answered.
    pub max_latency: Option<Duration>,
}

impl ResolverStats {
    /// Aggregates one resolver's outcomes, one entry per attempted round.
    pub fn from_results(resolver: SocketAddr, outcomes: &[&QueryOutcome]) -> ResolverStats {
        let latencies: Vec<Duration> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                QueryOutcome::Success { latency, .. } | QueryOutcome::NxDomain { latency } => {
                    Some(*latency)
                }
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

/// One successful result whose answer set differs from the reference set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DivergentAnswer {
    /// 1-based round number.
    pub round: u32,
    pub resolver: SocketAddr,
    /// The resolver's normalized answer set (sorted, deduplicated).
    pub answers: Vec<IpAddr>,
}

/// Comparison of the answer sets returned by all successful queries.
///
/// The reference set is the most frequent normalized answer set across all
/// successes (ties broken by earliest round, then resolver order). A query is
/// divergent when its set differs from the reference; failed queries and
/// NXDOMAIN responses (which carry no answer set) are excluded. TTL extremes
/// are reported for information only and never affect `detected`.
///
/// Divergence means the resolvers disagree, not that any answer is wrong:
/// load balancing and CDNs legitimately return different address sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DivergenceReport {
    /// True when at least one successful result differs from the reference.
    pub detected: bool,
    /// Total successful queries considered.
    pub successful_queries: u32,
    /// Total rounds analyzed.
    pub rounds_analyzed: u32,
    /// Rounds containing at least one divergent result.
    pub divergent_rounds: u32,
    /// The reference answer set; empty when no query succeeded.
    pub reference_answers: Vec<IpAddr>,
    pub outliers: Vec<DivergentAnswer>,
    /// Smallest min TTL observed across successes; `None` when none succeeded.
    pub ttl_min: Option<u32>,
    /// Largest min TTL observed across successes; `None` when none succeeded.
    pub ttl_max: Option<u32>,
}

impl DivergenceReport {
    /// True when fewer than two queries succeeded, so no comparison is
    /// possible.
    pub fn is_inconclusive(&self) -> bool {
        self.successful_queries < 2
    }
}

/// Normalizes an answer set for comparison: sorted and deduplicated.
pub fn normalize_answers(answers: &[IpAddr]) -> Vec<IpAddr> {
    let mut normalized = answers.to_vec();
    normalized.sort_unstable();
    normalized.dedup();
    normalized
}

/// Compares the answer sets of all successful queries across all rounds.
pub fn detect_divergence(rounds: &[RoundResults]) -> DivergenceReport {
    let mut successes: Vec<(u32, SocketAddr, Vec<IpAddr>, u32)> = Vec::new();
    for round in rounds {
        for result in &round.results {
            if let QueryOutcome::Success {
                answers, min_ttl, ..
            } = &result.outcome
            {
                successes.push((
                    round.round,
                    result.resolver,
                    normalize_answers(answers),
                    *min_ttl,
                ));
            }
        }
    }

    // Most frequent answer set wins; ties keep the earliest-seen set
    // (strict `>` never replaces the incumbent on equal counts).
    let mut sets: Vec<(&Vec<IpAddr>, usize)> = Vec::new();
    for (_, _, answers, _) in &successes {
        match sets.iter_mut().find(|(set, _)| *set == answers) {
            Some((_, count)) => *count += 1,
            None => sets.push((answers, 1)),
        }
    }
    let mut reference: &[IpAddr] = &[];
    let mut best_count = 0;
    for (set, count) in &sets {
        if *count > best_count {
            best_count = *count;
            reference = set;
        }
    }
    let reference = reference.to_vec();

    let mut divergent_rounds = 0;
    let mut outliers = Vec::new();
    let mut last_round = 0;
    for (round, resolver, answers, _) in &successes {
        if !reference.is_empty() && *answers != reference {
            if *round != last_round {
                divergent_rounds += 1;
                last_round = *round;
            }
            outliers.push(DivergentAnswer {
                round: *round,
                resolver: *resolver,
                answers: answers.clone(),
            });
        }
    }

    let ttl_min = successes.iter().map(|(_, _, _, ttl)| *ttl).min();
    let ttl_max = successes.iter().map(|(_, _, _, ttl)| *ttl).max();

    DivergenceReport {
        detected: !outliers.is_empty(),
        successful_queries: successes.len() as u32,
        rounds_analyzed: rounds.len() as u32,
        divergent_rounds,
        reference_answers: reference,
        outliers,
        ttl_min,
        ttl_max,
    }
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

    fn nxdomain(ms: u64) -> QueryOutcome {
        QueryOutcome::NxDomain {
            latency: Duration::from_millis(ms),
        }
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
    fn stats_count_nxdomain_latency_as_answered() {
        let outcomes = [success(10), nxdomain(30)];
        let stats = ResolverStats::from_results(resolver([1, 1, 1, 1]), &refs(&outcomes));
        assert_eq!(stats.rounds, 2);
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

    fn ips(last_octets: &[u8]) -> Vec<IpAddr> {
        last_octets
            .iter()
            .map(|&last| IpAddr::V4(std::net::Ipv4Addr::new(93, 184, 215, last)))
            .collect()
    }

    fn success_with_answers(answers: Vec<IpAddr>, min_ttl: u32) -> QueryOutcome {
        QueryOutcome::Success {
            latency: Duration::from_millis(10),
            answers,
            min_ttl,
        }
    }

    fn round_with(round: u32, results: Vec<(SocketAddr, QueryOutcome)>) -> RoundResults {
        RoundResults {
            round,
            results: results
                .into_iter()
                .map(|(resolver, outcome)| ResolverResult { resolver, outcome })
                .collect(),
        }
    }

    #[test]
    fn normalize_answers_sorts_and_deduplicates() {
        let answers = ips(&[3, 1, 3, 2, 1]);
        assert_eq!(normalize_answers(&answers), ips(&[1, 2, 3]));
        assert!(normalize_answers(&[]).is_empty());
    }

    #[test]
    fn divergence_is_none_when_all_resolvers_agree() {
        let rounds = vec![round_with(
            1,
            vec![
                (
                    resolver([1, 1, 1, 1]),
                    success_with_answers(ips(&[2, 1, 1]), 3600),
                ),
                (
                    resolver([8, 8, 8, 8]),
                    success_with_answers(ips(&[1, 2]), 3000),
                ),
            ],
        )];
        let report = detect_divergence(&rounds);
        assert!(!report.detected);
        assert!(!report.is_inconclusive());
        assert_eq!(report.successful_queries, 2);
        assert_eq!(report.divergent_rounds, 0);
        assert_eq!(report.reference_answers, ips(&[1, 2]));
        assert!(report.outliers.is_empty());
        assert_eq!(report.ttl_min, Some(3000));
        assert_eq!(report.ttl_max, Some(3600));
    }

    #[test]
    fn divergence_flags_the_minority_resolver() {
        let rounds = vec![round_with(
            1,
            vec![
                (
                    resolver([1, 1, 1, 1]),
                    success_with_answers(ips(&[1]), 3600),
                ),
                (
                    resolver([8, 8, 8, 8]),
                    success_with_answers(ips(&[1]), 3600),
                ),
                (resolver([9, 9, 9, 9]), success_with_answers(ips(&[9]), 60)),
            ],
        )];
        let report = detect_divergence(&rounds);
        assert!(report.detected);
        assert_eq!(report.divergent_rounds, 1);
        assert_eq!(report.reference_answers, ips(&[1]));
        assert_eq!(report.outliers.len(), 1);
        assert_eq!(report.outliers[0].resolver, resolver([9, 9, 9, 9]));
        assert_eq!(report.outliers[0].answers, ips(&[9]));
    }

    #[test]
    fn divergence_tie_breaks_to_the_earliest_set() {
        let rounds = vec![round_with(
            1,
            vec![
                (resolver([1, 1, 1, 1]), success_with_answers(ips(&[1]), 100)),
                (resolver([8, 8, 8, 8]), success_with_answers(ips(&[2]), 100)),
            ],
        )];
        let report = detect_divergence(&rounds);
        assert!(report.detected);
        assert_eq!(report.reference_answers, ips(&[1]));
        assert_eq!(report.outliers[0].resolver, resolver([8, 8, 8, 8]));
    }

    #[test]
    fn divergence_counts_each_divergent_round_once() {
        let rounds = vec![
            round_with(
                1,
                vec![
                    (resolver([1, 1, 1, 1]), success_with_answers(ips(&[1]), 100)),
                    (resolver([8, 8, 8, 8]), success_with_answers(ips(&[9]), 100)),
                ],
            ),
            round_with(
                2,
                vec![
                    (resolver([1, 1, 1, 1]), success_with_answers(ips(&[1]), 100)),
                    (resolver([8, 8, 8, 8]), success_with_answers(ips(&[1]), 100)),
                ],
            ),
            round_with(
                3,
                vec![
                    (resolver([1, 1, 1, 1]), success_with_answers(ips(&[1]), 100)),
                    (resolver([8, 8, 8, 8]), success_with_answers(ips(&[9]), 100)),
                ],
            ),
        ];
        let report = detect_divergence(&rounds);
        assert!(report.detected);
        assert_eq!(report.rounds_analyzed, 3);
        assert_eq!(report.divergent_rounds, 2);
        assert_eq!(report.outliers.len(), 2);
        assert_eq!(report.outliers[0].round, 1);
        assert_eq!(report.outliers[1].round, 3);
    }

    #[test]
    fn divergence_ignores_failed_queries() {
        let rounds = vec![round_with(
            1,
            vec![
                (resolver([1, 1, 1, 1]), success_with_answers(ips(&[1]), 100)),
                (resolver([8, 8, 8, 8]), failure()),
            ],
        )];
        let report = detect_divergence(&rounds);
        assert!(!report.detected);
        assert!(report.is_inconclusive());
        assert_eq!(report.successful_queries, 1);
        assert_eq!(report.reference_answers, ips(&[1]));
    }

    #[test]
    fn divergence_is_empty_when_nothing_succeeded() {
        let rounds = vec![round_with(
            1,
            vec![
                (resolver([1, 1, 1, 1]), failure()),
                (resolver([8, 8, 8, 8]), failure()),
            ],
        )];
        let report = detect_divergence(&rounds);
        assert!(!report.detected);
        assert!(report.is_inconclusive());
        assert!(report.reference_answers.is_empty());
        assert_eq!(report.ttl_min, None);
        assert_eq!(report.ttl_max, None);
    }

    #[test]
    fn divergence_excludes_nxdomain_responses() {
        let rounds = vec![round_with(
            1,
            vec![
                (resolver([1, 1, 1, 1]), nxdomain(10)),
                (resolver([8, 8, 8, 8]), nxdomain(20)),
            ],
        )];
        let report = detect_divergence(&rounds);
        assert!(!report.detected);
        assert!(report.is_inconclusive());
        assert_eq!(report.successful_queries, 0);
        assert!(report.reference_answers.is_empty());
    }
}
