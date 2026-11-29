//! Round coordinator: races one concurrent query task per resolver.
//!
//! Each task owns its own socket and outcome; there is no shared mutable
//! state. Results are returned in the same order as the configured resolvers.

pub mod query;

use std::net::SocketAddr;

use tokio::task::JoinSet;

use self::query::{query_once, QueryOutcome};
use crate::cli::Config;

/// Outcome of one resolver's participation in a race round.
#[derive(Debug)]
pub struct ResolverResult {
    pub resolver: SocketAddr,
    pub outcome: QueryOutcome,
}

/// Fires one query per resolver, all concurrently, and collects the results.
pub async fn race(config: &Config) -> Vec<ResolverResult> {
    let mut tasks = JoinSet::new();
    for (index, &resolver) in config.resolvers.iter().enumerate() {
        let domain = config.domain.clone();
        let record_type = config.record_type;
        let timeout = config.timeout;
        tasks.spawn(async move {
            let outcome = query_once(&domain, record_type, resolver, timeout).await;
            (index, ResolverResult { resolver, outcome })
        });
    }

    let mut results = Vec::with_capacity(config.resolvers.len());
    while let Some(joined) = tasks.join_next().await {
        // A task only fails to join if it panicked or was aborted; neither is
        // expected, but degrade to a classified failure instead of panicking.
        let (index, result) = match joined {
            Ok(pair) => pair,
            Err(err) => (
                usize::MAX,
                ResolverResult {
                    resolver: SocketAddr::from(([0, 0, 0, 0], 0)),
                    outcome: QueryOutcome::Failure(query::QueryError::Network(format!(
                        "query task failed to complete: {err}"
                    ))),
                },
            ),
        };
        results.push((index, result));
    }
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Returns the successful result with the lowest latency, if any.
pub fn fastest(results: &[ResolverResult]) -> Option<&ResolverResult> {
    results
        .iter()
        .filter(|result| matches!(result.outcome, QueryOutcome::Success { .. }))
        .min_by_key(|result| match &result.outcome {
            QueryOutcome::Success { latency, .. } => *latency,
            QueryOutcome::Failure(_) => unreachable!("filtered to successes"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::query::QueryError;
    use hickory_proto::rr::{Name, RecordType};
    use std::str::FromStr;
    use std::time::Duration;
    use tokio::net::UdpSocket;

    fn test_config(resolvers: Vec<SocketAddr>, timeout: Duration) -> Config {
        Config {
            domain: Name::from_str("example.com.").expect("static test domain is valid"),
            resolvers,
            record_type: RecordType::A,
            timeout,
            rounds: 1,
        }
    }

    #[tokio::test]
    async fn race_preserves_resolver_order() {
        // Two silent local resolvers; both must time out, in input order.
        let first = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let second = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let addrs = vec![
            first.local_addr().expect("addr"),
            second.local_addr().expect("addr"),
        ];
        let config = test_config(addrs.clone(), Duration::from_millis(100));

        let results = race(&config).await;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].resolver, addrs[0]);
        assert_eq!(results[1].resolver, addrs[1]);
        assert!(results
            .iter()
            .all(|r| matches!(r.outcome, QueryOutcome::Failure(QueryError::Timeout))));
    }

    #[tokio::test]
    async fn race_runs_resolvers_concurrently() {
        // Two silent resolvers with a 300ms timeout each: sequential execution
        // would take >= 600ms; concurrent execution finishes in ~300ms.
        let first = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let second = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let config = test_config(
            vec![
                first.local_addr().expect("addr"),
                second.local_addr().expect("addr"),
            ],
            Duration::from_millis(300),
        );

        let started = std::time::Instant::now();
        let results = race(&config).await;
        assert_eq!(results.len(), 2);
        assert!(
            started.elapsed() < Duration::from_millis(600),
            "queries did not run concurrently: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn fastest_picks_lowest_latency_success() {
        let results = vec![
            ResolverResult {
                resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
                outcome: QueryOutcome::Success {
                    latency: Duration::from_millis(30),
                    answers: vec![],
                    min_ttl: 0,
                },
            },
            ResolverResult {
                resolver: SocketAddr::from(([8, 8, 8, 8], 53)),
                outcome: QueryOutcome::Failure(QueryError::Timeout),
            },
            ResolverResult {
                resolver: SocketAddr::from(([9, 9, 9, 9], 53)),
                outcome: QueryOutcome::Success {
                    latency: Duration::from_millis(10),
                    answers: vec![],
                    min_ttl: 0,
                },
            },
        ];
        let fastest = fastest(&results).expect("a success exists");
        assert_eq!(fastest.resolver, SocketAddr::from(([9, 9, 9, 9], 53)));
    }

    #[test]
    fn fastest_is_none_when_all_fail() {
        let results = vec![ResolverResult {
            resolver: SocketAddr::from(([1, 1, 1, 1], 53)),
            outcome: QueryOutcome::Failure(QueryError::Timeout),
        }];
        assert!(fastest(&results).is_none());
    }
}
