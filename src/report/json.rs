//! JSON presentation: stable, versioned, machine-readable output.
//!
//! The schema below is a stability contract for scripts and CI/CD:
//! additive changes keep `version` at 1; breaking changes bump it.

use std::time::Duration;

use serde::Serialize;

use crate::analysis::{summarize, DivergenceReport, ResolverStats};
use crate::cli::Config;
use crate::engine::query::{QueryError, QueryOutcome};
use crate::engine::{ResolverResult, RoundResults};

/// Version of the JSON schema emitted by [`render_json_report`].
const JSON_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize)]
struct JsonReport {
    version: u32,
    domain: String,
    record_type: String,
    timeout_ms: u64,
    rounds: u32,
    results: Vec<JsonResultEntry>,
    summary: Vec<JsonSummaryEntry>,
    fastest: Option<JsonFastest>,
    divergence: JsonDivergence,
}

/// One resolver's outcome in one round. Success entries carry `latency_ms`,
/// `answers` and `min_ttl`; `nxdomain` entries carry only `latency_ms`;
/// failure entries carry `error` instead. Absent fields are omitted from the
/// output entirely.
#[derive(Debug, Serialize)]
struct JsonResultEntry {
    round: u32,
    resolver: String,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    latency_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answers: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_ttl: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Per-resolver statistics across all rounds. Latency fields are omitted
/// when the resolver never succeeded.
#[derive(Debug, Serialize)]
struct JsonSummaryEntry {
    resolver: String,
    rounds: u32,
    successes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_latency_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    avg_latency_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_latency_ms: Option<f64>,
}

#[derive(Debug, Serialize)]
struct JsonFastest {
    resolver: String,
    avg_latency_ms: f64,
}

/// Answer-set comparison across all successful queries. `reference_answers`
/// is the most frequent normalized set; `outliers` lists every result that
/// differs from it. `inconclusive` is true when fewer than two queries
/// succeeded, so agreement can be neither confirmed nor denied; in that case
/// `detected: false` means "no data", not "resolvers agree".
/// `ttl_min`/`ttl_max` are informational and omitted when no query succeeded.
#[derive(Debug, Serialize)]
struct JsonDivergence {
    detected: bool,
    inconclusive: bool,
    successful_queries: u32,
    divergent_rounds: u32,
    reference_answers: Vec<String>,
    outliers: Vec<JsonOutlier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ttl_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ttl_max: Option<u32>,
}

#[derive(Debug, Serialize)]
struct JsonOutlier {
    round: u32,
    resolver: String,
    answers: Vec<String>,
}

impl JsonDivergence {
    fn from_report(report: &DivergenceReport) -> Self {
        JsonDivergence {
            detected: report.detected,
            inconclusive: report.is_inconclusive(),
            successful_queries: report.successful_queries,
            divergent_rounds: report.divergent_rounds,
            reference_answers: report
                .reference_answers
                .iter()
                .map(ToString::to_string)
                .collect(),
            outliers: report
                .outliers
                .iter()
                .map(|outlier| JsonOutlier {
                    round: outlier.round,
                    resolver: outlier.resolver.to_string(),
                    answers: outlier.answers.iter().map(ToString::to_string).collect(),
                })
                .collect(),
            ttl_min: report.ttl_min,
            ttl_max: report.ttl_max,
        }
    }
}

/// Renders the full report as a pretty-printed (2-space indent) JSON document.
///
/// Pure and deterministic: same input, same output. Printing is the caller's
/// job.
pub fn render_json_report(
    config: &Config,
    rounds: &[RoundResults],
    divergence: &DivergenceReport,
) -> String {
    let stats = summarize(rounds);
    let report = JsonReport {
        version: JSON_SCHEMA_VERSION,
        domain: config.domain.to_string(),
        record_type: config.record_type.to_string(),
        timeout_ms: config.timeout.as_millis() as u64,
        rounds: config.rounds,
        results: rounds
            .iter()
            .flat_map(|round| {
                round
                    .results
                    .iter()
                    .map(|result| JsonResultEntry::from_result(round.round, result))
            })
            .collect(),
        summary: stats.iter().map(JsonSummaryEntry::from_stats).collect(),
        fastest: fastest_from_stats(&stats),
        divergence: JsonDivergence::from_report(divergence),
    };
    // Serializing these plain-data DTOs to a String cannot fail; an error
    // here would be a bug, not a recoverable runtime condition.
    serde_json::to_string_pretty(&report).expect("JSON report serialization is infallible")
}

impl JsonResultEntry {
    fn from_result(round: u32, result: &ResolverResult) -> Self {
        let base = JsonResultEntry {
            round,
            resolver: result.resolver.to_string(),
            status: "success",
            latency_ms: None,
            answers: None,
            min_ttl: None,
            error: None,
        };
        match &result.outcome {
            QueryOutcome::Success {
                latency,
                answers,
                min_ttl,
            } => JsonResultEntry {
                latency_ms: Some(to_ms(*latency)),
                answers: Some(answers.iter().map(ToString::to_string).collect()),
                min_ttl: Some(*min_ttl),
                ..base
            },
            QueryOutcome::NxDomain { latency } => JsonResultEntry {
                status: "nxdomain",
                latency_ms: Some(to_ms(*latency)),
                ..base
            },
            QueryOutcome::Failure(err) => JsonResultEntry {
                status: status_of(err),
                error: Some(err.to_string()),
                ..base
            },
        }
    }
}

impl JsonSummaryEntry {
    fn from_stats(stats: &ResolverStats) -> Self {
        JsonSummaryEntry {
            resolver: stats.resolver.to_string(),
            rounds: stats.rounds,
            successes: stats.successes,
            min_latency_ms: stats.min_latency.map(to_ms),
            avg_latency_ms: stats.avg_latency.map(to_ms),
            max_latency_ms: stats.max_latency.map(to_ms),
        }
    }
}

/// Maps a query failure to its stable status string.
fn status_of(error: &QueryError) -> &'static str {
    match error {
        QueryError::Timeout => "timeout",
        QueryError::Network(_) => "network_error",
        QueryError::Protocol(_) => "protocol_error",
    }
}

/// Picks the resolver with the lowest average latency among those with at
/// least one success (same semantics as the terminal report).
fn fastest_from_stats(stats: &[ResolverStats]) -> Option<JsonFastest> {
    stats
        .iter()
        .filter_map(|stat| stat.avg_latency.map(|avg| (stat.resolver, avg)))
        .min_by_key(|(_, avg)| *avg)
        .map(|(resolver, avg)| JsonFastest {
            resolver: resolver.to_string(),
            avg_latency_ms: to_ms(avg),
        })
}

/// Converts a latency to milliseconds, rounded to 2 decimals (same precision
/// as the terminal report) so the JSON stays a clean, stable contract.
fn to_ms(latency: Duration) -> f64 {
    (latency.as_secs_f64() * 100_000.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::query::QueryError;
    use hickory_proto::rr::{Name, RecordType};
    use serde_json::Value;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::str::FromStr;
    use tokio::net::UdpSocket;

    fn test_config(resolvers: Vec<SocketAddr>, rounds: u32) -> Config {
        Config {
            domain: Name::from_str("example.com.").expect("static test domain is valid"),
            resolvers,
            record_type: RecordType::A,
            timeout: Duration::from_millis(2000),
            rounds,
            json: true,
        }
    }

    fn resolver(octets: [u8; 4]) -> SocketAddr {
        SocketAddr::from((octets, 53))
    }

    fn success(ms: u64, answers: Vec<IpAddr>, min_ttl: u32) -> QueryOutcome {
        QueryOutcome::Success {
            latency: Duration::from_millis(ms),
            answers,
            min_ttl,
        }
    }

    fn round(round: u32, results: Vec<(SocketAddr, QueryOutcome)>) -> RoundResults {
        RoundResults {
            round,
            results: results
                .into_iter()
                .map(|(resolver, outcome)| ResolverResult { resolver, outcome })
                .collect(),
        }
    }

    fn render(config: &Config, rounds: &[RoundResults]) -> Value {
        let divergence = crate::analysis::detect_divergence(rounds);
        let json = render_json_report(config, rounds, &divergence);
        serde_json::from_str(&json).expect("rendered report is valid JSON")
    }

    #[test]
    fn success_entry_has_latency_answers_and_ttl() {
        let rounds = vec![round(
            1,
            vec![(
                resolver([1, 1, 1, 1]),
                success(12, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))], 3600),
            )],
        )];
        let report = render(&test_config(vec![resolver([1, 1, 1, 1])], 1), &rounds);
        let entry = &report["results"][0];
        assert_eq!(entry["round"], 1);
        assert_eq!(entry["resolver"], "1.1.1.1:53");
        assert_eq!(entry["status"], "success");
        assert_eq!(entry["latency_ms"], 12.0);
        assert_eq!(entry["answers"], serde_json::json!(["93.184.215.14"]));
        assert_eq!(entry["min_ttl"], 3600);
        assert!(entry.get("error").is_none(), "success carries no error");
    }

    #[test]
    fn failure_entries_map_each_error_variant_to_a_status() {
        for (error, status, message) in [
            (QueryError::Timeout, "timeout", "timeout"),
            (
                QueryError::Network("boom".to_string()),
                "network_error",
                "network error: boom",
            ),
            (
                QueryError::Protocol("bad".to_string()),
                "protocol_error",
                "protocol error: bad",
            ),
        ] {
            let rounds = vec![round(
                1,
                vec![(resolver([8, 8, 8, 8]), QueryOutcome::Failure(error))],
            )];
            let report = render(&test_config(vec![resolver([8, 8, 8, 8])], 1), &rounds);
            let entry = &report["results"][0];
            assert_eq!(entry["status"], status);
            assert_eq!(entry["error"], message);
            for field in ["latency_ms", "answers", "min_ttl"] {
                assert!(
                    entry.get(field).is_none(),
                    "failure entry must not carry {field}"
                );
            }
        }
    }

    #[test]
    fn nxdomain_entry_carries_status_and_latency_only() {
        let rounds = vec![round(
            1,
            vec![(
                resolver([1, 1, 1, 1]),
                QueryOutcome::NxDomain {
                    latency: Duration::from_millis(42),
                },
            )],
        )];
        let report = render(&test_config(vec![resolver([1, 1, 1, 1])], 1), &rounds);
        let entry = &report["results"][0];
        assert_eq!(entry["status"], "nxdomain");
        assert_eq!(entry["latency_ms"], 42.0);
        for field in ["answers", "min_ttl", "error"] {
            assert!(
                entry.get(field).is_none(),
                "nxdomain entry must not carry {field}"
            );
        }
        // The resolver answered, so it counts in the summary and fastest.
        assert_eq!(report["summary"][0]["successes"], 1);
        assert_eq!(report["fastest"]["resolver"], "1.1.1.1:53");
        // No answer sets to compare: divergence is inconclusive.
        assert_eq!(report["divergence"]["inconclusive"], true);
        assert_eq!(report["divergence"]["detected"], false);
    }

    #[test]
    fn summary_omits_latencies_when_resolver_never_succeeded() {
        let rounds = vec![
            round(
                1,
                vec![(
                    resolver([9, 9, 9, 9]),
                    QueryOutcome::Failure(QueryError::Timeout),
                )],
            ),
            round(
                2,
                vec![(
                    resolver([9, 9, 9, 9]),
                    QueryOutcome::Failure(QueryError::Timeout),
                )],
            ),
        ];
        let report = render(&test_config(vec![resolver([9, 9, 9, 9])], 2), &rounds);
        let entry = &report["summary"][0];
        assert_eq!(entry["resolver"], "9.9.9.9:53");
        assert_eq!(entry["rounds"], 2);
        assert_eq!(entry["successes"], 0);
        for field in ["min_latency_ms", "avg_latency_ms", "max_latency_ms"] {
            assert!(
                entry.get(field).is_none(),
                "summary must omit {field} without successes"
            );
        }
    }

    #[test]
    fn fastest_is_null_when_all_queries_failed() {
        let rounds = vec![round(
            1,
            vec![(
                resolver([1, 1, 1, 1]),
                QueryOutcome::Failure(QueryError::Timeout),
            )],
        )];
        let report = render(&test_config(vec![resolver([1, 1, 1, 1])], 1), &rounds);
        assert!(report["fastest"].is_null());
    }

    #[test]
    fn divergence_block_flags_outlier_and_reference_set() {
        let resolvers = vec![
            resolver([1, 1, 1, 1]),
            resolver([8, 8, 8, 8]),
            resolver([9, 9, 9, 9]),
        ];
        let rounds = vec![round(
            1,
            vec![
                (
                    resolvers[0],
                    success(10, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))], 3600),
                ),
                (
                    resolvers[1],
                    success(12, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))], 3600),
                ),
                (
                    resolvers[2],
                    success(15, vec![IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4))], 60),
                ),
            ],
        )];
        let report = render(&test_config(resolvers, 1), &rounds);
        let divergence = &report["divergence"];
        assert_eq!(divergence["detected"], true);
        assert_eq!(divergence["successful_queries"], 3);
        assert_eq!(divergence["divergent_rounds"], 1);
        assert_eq!(
            divergence["reference_answers"],
            serde_json::json!(["93.184.215.14"])
        );
        assert_eq!(
            divergence["outliers"],
            serde_json::json!([{
                "round": 1,
                "resolver": "9.9.9.9:53",
                "answers": ["1.2.3.4"]
            }])
        );
        assert_eq!(divergence["ttl_min"], 60);
        assert_eq!(divergence["ttl_max"], 3600);
    }

    #[test]
    fn divergence_omits_ttl_when_nothing_succeeded() {
        let rounds = vec![round(
            1,
            vec![(
                resolver([1, 1, 1, 1]),
                QueryOutcome::Failure(QueryError::Timeout),
            )],
        )];
        let report = render(&test_config(vec![resolver([1, 1, 1, 1])], 1), &rounds);
        let divergence = &report["divergence"];
        assert_eq!(divergence["detected"], false);
        assert_eq!(divergence["inconclusive"], true);
        assert_eq!(divergence["successful_queries"], 0);
        assert_eq!(
            divergence["reference_answers"],
            serde_json::json!(Vec::<String>::new())
        );
        for field in ["ttl_min", "ttl_max"] {
            assert!(
                divergence.get(field).is_none(),
                "divergence must omit {field} without successes"
            );
        }
    }

    #[test]
    fn report_carries_schema_version() {
        let report = render(&test_config(vec![resolver([1, 1, 1, 1])], 1), &[]);
        assert_eq!(report["version"], 1);
        assert_eq!(report["domain"], "example.com.");
        assert_eq!(report["record_type"], "A");
        assert_eq!(report["timeout_ms"], 2000);
        assert_eq!(report["rounds"], 1);
    }

    #[test]
    fn fixed_rounds_render_exact_golden_json() {
        let resolvers = vec![resolver([1, 1, 1, 1]), resolver([8, 8, 8, 8])];
        let rounds = vec![
            round(
                1,
                vec![
                    (
                        resolvers[0],
                        success(10, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))], 3600),
                    ),
                    (resolvers[1], QueryOutcome::Failure(QueryError::Timeout)),
                ],
            ),
            round(
                2,
                vec![
                    (
                        resolvers[0],
                        success(30, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))], 1800),
                    ),
                    (
                        resolvers[1],
                        QueryOutcome::Failure(QueryError::Network(
                            "failed to send query".to_string(),
                        )),
                    ),
                ],
            ),
        ];

        let expected = r#"{
  "version": 1,
  "domain": "example.com.",
  "record_type": "A",
  "timeout_ms": 2000,
  "rounds": 2,
  "results": [
    {
      "round": 1,
      "resolver": "1.1.1.1:53",
      "status": "success",
      "latency_ms": 10.0,
      "answers": [
        "93.184.215.14"
      ],
      "min_ttl": 3600
    },
    {
      "round": 1,
      "resolver": "8.8.8.8:53",
      "status": "timeout",
      "error": "timeout"
    },
    {
      "round": 2,
      "resolver": "1.1.1.1:53",
      "status": "success",
      "latency_ms": 30.0,
      "answers": [
        "93.184.215.14"
      ],
      "min_ttl": 1800
    },
    {
      "round": 2,
      "resolver": "8.8.8.8:53",
      "status": "network_error",
      "error": "network error: failed to send query"
    }
  ],
  "summary": [
    {
      "resolver": "1.1.1.1:53",
      "rounds": 2,
      "successes": 2,
      "min_latency_ms": 10.0,
      "avg_latency_ms": 20.0,
      "max_latency_ms": 30.0
    },
    {
      "resolver": "8.8.8.8:53",
      "rounds": 2,
      "successes": 0
    }
  ],
  "fastest": {
    "resolver": "1.1.1.1:53",
    "avg_latency_ms": 20.0
  },
  "divergence": {
    "detected": false,
    "inconclusive": false,
    "successful_queries": 2,
    "divergent_rounds": 0,
    "reference_answers": [
      "93.184.215.14"
    ],
    "outliers": [],
    "ttl_min": 1800,
    "ttl_max": 3600
  }
}"#;
        assert_eq!(
            render_json_report(
                &test_config(resolvers, 2),
                &rounds,
                &crate::analysis::detect_divergence(&rounds)
            ),
            expected
        );
    }

    #[tokio::test]
    async fn all_timeout_run_renders_valid_json_report() {
        // Two silent local resolvers: every query times out deterministically.
        let first = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let second = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let addrs = vec![
            first.local_addr().expect("addr"),
            second.local_addr().expect("addr"),
        ];
        let mut config = test_config(addrs.clone(), 2);
        config.timeout = Duration::from_millis(50);

        let rounds = crate::engine::race_rounds(&config).await;
        let report = render(&config, &rounds);

        assert_eq!(report["version"], 1);
        assert_eq!(report["rounds"], 2);
        let results = report["results"].as_array().expect("results is an array");
        assert_eq!(results.len(), 4, "2 rounds x 2 resolvers");
        for (index, entry) in results.iter().enumerate() {
            assert_eq!(entry["round"], (index / 2 + 1) as u64);
            assert_eq!(entry["resolver"], addrs[index % 2].to_string());
            assert_eq!(entry["status"], "timeout");
            assert_eq!(entry["error"], "timeout");
        }
        let summary = report["summary"].as_array().expect("summary is an array");
        assert_eq!(summary.len(), 2);
        assert!(summary.iter().all(|entry| entry["successes"] == 0));
        assert!(report["fastest"].is_null());
        assert_eq!(report["divergence"]["inconclusive"], true);
        assert_eq!(report["divergence"]["detected"], false);
    }
}
