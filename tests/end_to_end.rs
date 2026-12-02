//! End-to-end tests: spawn the real `dns-race` binary against mock DNS
//! resolvers on loopback UDP sockets and assert on exit codes and output.
//!
//! No external network access is required: every "resolver" is a local mock.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_proto::rr::rdata::{A, AAAA};
use hickory_proto::rr::{RData, Record};

/// How the mock resolver answers incoming queries.
enum Behavior {
    /// Respond NOERROR with one record per IP, all sharing the TTL.
    Answers { ips: Vec<IpAddr>, ttl: u32 },
    /// Respond NXDOMAIN (valid negative response).
    NxDomain,
}

/// A mock DNS resolver bound to a loopback UDP socket.
struct MockResolver {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MockResolver {
    fn start(behavior: Behavior) -> Self {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind mock resolver");
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("set read timeout");
        let addr = socket.local_addr().expect("mock local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);

        let thread = std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while !thread_stop.load(Ordering::Relaxed) {
                match socket.recv_from(&mut buffer) {
                    Ok((len, peer)) => {
                        if let Some(response) = build_response(&buffer[..len], &behavior) {
                            let _ = socket.send_to(&response, peer);
                        }
                    }
                    // Read timeout: loop around and re-check the stop flag.
                    Err(err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            || err.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => break,
                }
            }
        });

        MockResolver {
            addr,
            stop,
            thread: Some(thread),
        }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for MockResolver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn build_response(query: &[u8], behavior: &Behavior) -> Option<Vec<u8>> {
    let request = Message::from_vec(query).ok()?;
    let mut response = Message::new(request.metadata.id, MessageType::Response, OpCode::Query);
    response.metadata.recursion_available = true;

    match behavior {
        Behavior::Answers { ips, ttl } => {
            let name = request.queries.first()?.name().clone();
            for ip in ips {
                let rdata = match ip {
                    IpAddr::V4(v4) => RData::A(A(*v4)),
                    IpAddr::V6(v6) => RData::AAAA(AAAA(*v6)),
                };
                response
                    .answers
                    .push(Record::from_rdata(name.clone(), *ttl, rdata));
            }
        }
        Behavior::NxDomain => {
            response.metadata.response_code = ResponseCode::NXDomain;
        }
    }
    response.to_vec().ok()
}

fn dns_race(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dns-race"))
        .args(args)
        .output()
        .expect("failed to spawn dns-race binary")
}

fn args(domain: &str, extra: &[&str]) -> Vec<String> {
    std::iter::once(domain.to_string())
        .chain(extra.iter().map(|s| s.to_string()))
        .collect()
}

fn exit_code(output: &Output) -> i32 {
    output.status.code().expect("exit code available")
}

fn stdout_json(output: &Output) -> serde_json::Value {
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("stdout is valid JSON: {e}\n{stdout}"))
}

const TEST_DOMAIN: &str = "example.com";
/// Documentation range (RFC 5737): guaranteed not to collide with real hosts.
const TEST_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));
const OTHER_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 99));
const TEST_IP_V6: IpAddr = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1));

// --- Usage errors (exit 2) ---

#[test]
fn missing_domain_is_a_usage_error() {
    let output = dns_race(&[]);
    assert_eq!(exit_code(&output), 2);
}

#[test]
fn invalid_resolver_is_a_usage_error() {
    let output = dns_race(&args(TEST_DOMAIN, &["-r", "not-an-ip"]));
    assert_eq!(exit_code(&output), 2);
}

#[test]
fn unsupported_record_type_is_a_usage_error() {
    let output = dns_race(&args(TEST_DOMAIN, &["--record-type", "mx"]));
    assert_eq!(exit_code(&output), 2);
}

// --- Total failure (exit 1) ---

#[test]
fn unreachable_resolvers_exit_1() {
    // A bound socket that never reads: queries are buffered and never
    // answered, so the query can only fail via the timeout.
    let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind silent socket");
    let addr = silent.local_addr().expect("silent local addr").to_string();

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &addr, "--timeout", "150"]));
    assert_eq!(exit_code(&output), 1);
}

// --- Success paths (exit 0) ---

#[test]
fn single_resolver_success_exits_0() {
    let mock = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 60,
    });
    let addr = mock.addr().to_string();

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &addr]));
    assert_eq!(exit_code(&output), 0);
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("203.0.113.7"), "answer printed: {stdout}");
    assert!(
        stdout.contains("Fastest resolver"),
        "verdict printed: {stdout}"
    );
}

#[test]
fn json_report_is_valid_and_complete() {
    let mock = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 60,
    });
    let addr = mock.addr().to_string();

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &addr, "--json"]));
    assert_eq!(exit_code(&output), 0);

    let json = stdout_json(&output);
    assert_eq!(json["version"], 1);
    assert_eq!(json["domain"], "example.com.");
    assert_eq!(json["record_type"], "A");
    let results = json["results"].as_array().expect("results array");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["status"], "success");
    assert_eq!(results[0]["resolver"], addr);
    assert_eq!(results[0]["answers"], serde_json::json!(["203.0.113.7"]));
    assert_eq!(results[0]["min_ttl"], 60);
    assert_eq!(json["fastest"]["resolver"], addr);
    assert_eq!(json["divergence"]["detected"], false);
    // A single answering resolver is not enough data to compare, so the
    // verdict is inconclusive (detected=false then means "not enough data").
    assert_eq!(json["divergence"]["inconclusive"], true);
}

#[test]
fn aaaa_queries_return_ipv6_answers() {
    let mock = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP_V6],
        ttl: 120,
    });
    let addr = mock.addr().to_string();

    let output = dns_race(&args(
        TEST_DOMAIN,
        &["-r", &addr, "--record-type", "aaaa", "--json"],
    ));
    assert_eq!(exit_code(&output), 0);
    let json = stdout_json(&output);
    assert_eq!(json["record_type"], "AAAA");
    assert_eq!(
        json["results"][0]["answers"],
        serde_json::json!(["2001:db8::1"])
    );
}

#[test]
fn nxdomain_is_a_valid_negative_response() {
    let mock = MockResolver::start(Behavior::NxDomain);
    let addr = mock.addr().to_string();

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &addr, "--json"]));
    // NXDOMAIN counts as a successful answer, not a failure.
    assert_eq!(exit_code(&output), 0);
    let json = stdout_json(&output);
    assert_eq!(json["results"][0]["status"], "nxdomain");
}

#[test]
fn duplicate_resolvers_are_deduplicated() {
    let mock = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 60,
    });
    let addr = mock.addr().to_string();
    let list = format!("{addr},{addr}");

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &list, "--json"]));
    assert_eq!(exit_code(&output), 0);
    let json = stdout_json(&output);
    assert_eq!(
        json["results"].as_array().expect("results array").len(),
        1,
        "duplicate resolver entries must be deduplicated"
    );
}

// --- Rounds ---

#[test]
fn multiple_rounds_repeat_each_resolver() {
    let mock = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 60,
    });
    let addr = mock.addr().to_string();

    let output = dns_race(&args(
        TEST_DOMAIN,
        &["-r", &addr, "--rounds", "2", "--json"],
    ));
    assert_eq!(exit_code(&output), 0);
    let json = stdout_json(&output);
    assert_eq!(json["rounds"], 2);
    assert_eq!(
        json["results"].as_array().expect("results array").len(),
        2,
        "one result per resolver per round"
    );
    assert_eq!(json["summary"][0]["rounds"], 2);
    assert_eq!(json["summary"][0]["successes"], 2);
}

// --- Divergence (exit 3) ---

#[test]
fn agreeing_resolvers_report_no_divergence() {
    let first = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 60,
    });
    let second = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 300,
    });
    let list = format!("{},{}", first.addr(), second.addr());

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &list, "--json"]));
    assert_eq!(exit_code(&output), 0);
    let json = stdout_json(&output);
    assert_eq!(json["divergence"]["detected"], false);
    assert_eq!(json["divergence"]["inconclusive"], false);
}

#[test]
fn divergent_resolvers_exit_3() {
    let reference = MockResolver::start(Behavior::Answers {
        ips: vec![TEST_IP],
        ttl: 60,
    });
    let outlier = MockResolver::start(Behavior::Answers {
        ips: vec![OTHER_IP],
        ttl: 60,
    });
    let list = format!("{},{}", reference.addr(), outlier.addr());

    let output = dns_race(&args(TEST_DOMAIN, &["-r", &list, "--json"]));
    assert_eq!(exit_code(&output), 3);
    let json = stdout_json(&output);
    assert_eq!(json["divergence"]["detected"], true);
}
