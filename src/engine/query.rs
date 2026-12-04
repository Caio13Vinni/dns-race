//! DNS codec and single-query engine.
//!
//! Builds a DNS query packet with hickory-proto, sends it over UDP to one
//! resolver, applies a per-query timeout, and parses the response.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use hickory_proto::op::{Message, MessageType, OpCode, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use tokio::net::UdpSocket;

const RECV_BUFFER_SIZE: usize = 4096;

/// Result of a single DNS query against one resolver.
#[derive(Debug)]
pub enum QueryOutcome {
    Success {
        latency: Duration,
        answers: Vec<IpAddr>,
        min_ttl: u32,
    },
    /// Valid negative response (RFC 9520): the name does not exist. This is
    /// not an error — the resolver answered correctly, so the latency counts.
    NxDomain {
        latency: Duration,
    },
    Failure(QueryError),
}

/// Classified failure of a single DNS query.
#[derive(Debug)]
pub enum QueryError {
    /// No response arrived within the configured timeout.
    Timeout,
    /// A socket or I/O error (bind, send, receive).
    Network(String),
    /// The response was malformed, mismatched, or carried a non-NOERROR rcode
    /// other than NXDOMAIN (which is a valid negative response).
    Protocol(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::Timeout => write!(f, "timeout"),
            QueryError::Network(msg) => write!(f, "network error: {msg}"),
            QueryError::Protocol(msg) => write!(f, "protocol error: {msg}"),
        }
    }
}

impl std::error::Error for QueryError {}

/// Runs one DNS query against `resolver` and measures its latency.
///
/// Never panics and never propagates errors: every failure is classified
/// into a [`QueryError`] variant inside the returned [`QueryOutcome`].
pub async fn query_once(
    domain: &Name,
    record_type: RecordType,
    resolver: SocketAddr,
    timeout: Duration,
) -> QueryOutcome {
    match tokio::time::timeout(timeout, exchange(domain, record_type, resolver)).await {
        Ok(Ok(success)) => success,
        Ok(Err(err)) => QueryOutcome::Failure(err),
        Err(_) => QueryOutcome::Failure(QueryError::Timeout),
    }
}

/// Performs the UDP exchange, returning either a success outcome or a
/// non-timeout error (timeout is applied by the caller).
async fn exchange(
    domain: &Name,
    record_type: RecordType,
    resolver: SocketAddr,
) -> Result<QueryOutcome, QueryError> {
    let request = build_query(domain, record_type);
    let packet = request
        .to_vec()
        .map_err(|e| QueryError::Protocol(format!("failed to encode query: {e}")))?;

    let bind_addr = if resolver.is_ipv4() {
        SocketAddr::from(([0, 0, 0, 0], 0))
    } else {
        SocketAddr::from(([0u16; 8], 0))
    };
    let socket = UdpSocket::bind(bind_addr)
        .await
        .map_err(|e| QueryError::Network(format!("failed to bind UDP socket: {e}")))?;
    socket
        .connect(resolver)
        .await
        .map_err(|e| QueryError::Network(format!("failed to connect to {resolver}: {e}")))?;

    let started = Instant::now();
    socket
        .send(&packet)
        .await
        .map_err(|e| QueryError::Network(format!("failed to send query to {resolver}: {e}")))?;

    let mut buffer = vec![0u8; RECV_BUFFER_SIZE];
    let len = socket
        .recv(&mut buffer)
        .await
        .map_err(|e| QueryError::Network(format!("failed to receive from {resolver}: {e}")))?;
    let latency = started.elapsed();

    let response = Message::from_vec(&buffer[..len])
        .map_err(|e| QueryError::Protocol(format!("malformed response: {e}")))?;
    parse_response(&request, &response, record_type).map(|parsed| match parsed {
        ParsedResponse::Answers { answers, min_ttl } => QueryOutcome::Success {
            latency,
            answers,
            min_ttl,
        },
        ParsedResponse::NxDomain => QueryOutcome::NxDomain { latency },
    })
}

fn build_query(domain: &Name, record_type: RecordType) -> Message {
    let mut message = Message::new(rand::random(), MessageType::Query, OpCode::Query);
    message.metadata.recursion_desired = true;
    message.add_query(Query::query(domain.clone(), record_type));
    message
}

/// Valid response content extracted from a DNS reply.
#[derive(Debug)]
enum ParsedResponse {
    Answers {
        answers: Vec<IpAddr>,
        min_ttl: u32,
    },
    /// The resolver authoritatively reported the name does not exist.
    NxDomain,
}

/// Validates the response against the request and extracts the answers.
///
/// NXDOMAIN is a valid negative response, not an error. Other non-NOERROR
/// rcodes are rejected as protocol errors.
fn parse_response(
    request: &Message,
    response: &Message,
    record_type: RecordType,
) -> Result<ParsedResponse, QueryError> {
    if response.metadata.id != request.metadata.id {
        return Err(QueryError::Protocol(format!(
            "response id {} does not match query id {}",
            response.metadata.id, request.metadata.id
        )));
    }
    let rcode = response.metadata.response_code;
    match rcode {
        ResponseCode::NoError => {}
        ResponseCode::NXDomain => return Ok(ParsedResponse::NxDomain),
        _ => return Err(QueryError::Protocol(format!("server returned {rcode}"))),
    }

    let mut answers = Vec::new();
    let mut min_ttl = u32::MAX;
    for record in response
        .answers
        .iter()
        .filter(|record| record.record_type() == record_type)
    {
        let ip = match &record.data {
            RData::A(a) => IpAddr::V4(a.0),
            RData::AAAA(aaaa) => IpAddr::V6(aaaa.0),
            _ => continue,
        };
        answers.push(ip);
        min_ttl = min_ttl.min(record.ttl);
    }
    if answers.is_empty() {
        return Err(QueryError::Protocol(format!(
            "response contains no {record_type} records"
        )));
    }
    Ok(ParsedResponse::Answers { answers, min_ttl })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn test_domain() -> Name {
        Name::from_str("example.com.").expect("static test domain is valid")
    }

    #[test]
    fn query_id_is_randomized_and_flags_are_set() {
        let query = build_query(&test_domain(), RecordType::A);
        assert_eq!(query.metadata.message_type, MessageType::Query);
        assert!(query.metadata.recursion_desired);
        assert_eq!(query.queries.len(), 1);
        assert_eq!(query.queries[0].query_type(), RecordType::A);

        let other = build_query(&test_domain(), RecordType::A);
        assert_ne!(
            query.metadata.id, other.metadata.id,
            "query ids should be randomized"
        );
    }

    fn response_to(request: &Message) -> Message {
        let mut response = Message::new(request.metadata.id, MessageType::Response, OpCode::Query);
        response.metadata.recursion_available = true;
        response
    }

    #[test]
    fn nxdomain_is_a_valid_negative_response_not_a_protocol_error() {
        let request = build_query(&test_domain(), RecordType::A);
        let mut response = response_to(&request);
        response.metadata.response_code = ResponseCode::NXDomain;

        let parsed = parse_response(&request, &response, RecordType::A)
            .expect("NXDOMAIN is a valid response");
        assert!(
            matches!(parsed, ParsedResponse::NxDomain),
            "expected NxDomain, got {parsed:?}"
        );
    }

    #[test]
    fn other_rcodes_remain_protocol_errors() {
        let request = build_query(&test_domain(), RecordType::A);
        let mut response = response_to(&request);
        response.metadata.response_code = ResponseCode::ServFail;

        let err = parse_response(&request, &response, RecordType::A)
            .expect_err("SERVFAIL is a protocol error");
        assert!(
            matches!(err, QueryError::Protocol(_)),
            "expected Protocol, got {err:?}"
        );
    }

    #[tokio::test]
    async fn unanswered_query_times_out() {
        // Bind a local UDP socket that never replies. Packets sent to it are
        // silently buffered, so the query can only fail via the timeout.
        let silent = UdpSocket::bind("127.0.0.1:0").await.expect("loopback bind");
        let resolver = silent.local_addr().expect("local addr");

        let timeout = Duration::from_millis(200);
        let started = Instant::now();
        let outcome = query_once(&test_domain(), RecordType::A, resolver, timeout).await;
        let elapsed = started.elapsed();

        assert!(
            matches!(outcome, QueryOutcome::Failure(QueryError::Timeout)),
            "expected Timeout, got {outcome:?}"
        );
        assert!(elapsed >= timeout, "timed out too early: {elapsed:?}");
        assert!(
            elapsed < Duration::from_secs(2),
            "timeout took too long: {elapsed:?}"
        );
    }

    /// Requires network access to a public resolver.
    /// Run with: cargo test -- --ignored
    #[tokio::test]
    #[ignore = "requires network access to 1.1.1.1"]
    async fn live_query_against_cloudflare() {
        let resolver = SocketAddr::from(([1, 1, 1, 1], 53));
        let outcome = query_once(
            &test_domain(),
            RecordType::A,
            resolver,
            Duration::from_secs(5),
        )
        .await;
        match outcome {
            QueryOutcome::Success {
                answers, min_ttl, ..
            } => {
                assert!(!answers.is_empty());
                assert!(min_ttl > 0);
            }
            QueryOutcome::NxDomain { .. } => panic!("example.com unexpectedly NXDOMAIN"),
            QueryOutcome::Failure(err) => panic!("live query failed: {err}"),
        }
    }
}
