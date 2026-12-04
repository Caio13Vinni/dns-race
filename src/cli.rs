//! CLI argument parsing and validation.
//!
//! All external input is parsed and validated here, at the boundary.
//! Downstream code receives a [`Config`] with trusted, typed values.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::str::FromStr;
use std::time::Duration;

use clap::Parser;
use hickory_proto::rr::{Name, RecordType};

const DEFAULT_PORT: u16 = 53;
const DEFAULT_TIMEOUT_MS: u64 = 2000;
const DEFAULT_ROUNDS: u32 = 1;

/// Validated configuration consumed by the rest of the application.
#[derive(Debug, Clone)]
pub struct Config {
    pub domain: Name,
    pub resolvers: Vec<SocketAddr>,
    pub record_type: RecordType,
    pub timeout: Duration,
    pub rounds: u32,
    pub json: bool,
}

#[derive(Parser, Debug)]
#[command(
    name = "dns-race",
    version,
    about = "Race DNS resolvers and find the fastest one"
)]
struct Args {
    /// Domain name to query
    #[arg(value_parser = parse_domain)]
    domain: Name,

    /// Comma-separated resolvers as IP or IP:port (IPv4 and IPv6)
    #[arg(short, long, value_name = "LIST", value_delimiter = ',', value_parser = parse_resolver)]
    resolvers: Option<Vec<SocketAddr>>,

    /// Record type to query
    #[arg(long, value_name = "TYPE", default_value = "a", value_parser = parse_record_type)]
    record_type: RecordType,

    /// Per-query timeout in milliseconds
    #[arg(long, value_name = "MS", default_value_t = DEFAULT_TIMEOUT_MS, value_parser = clap::value_parser!(u64).range(1..))]
    timeout: u64,

    /// Number of benchmark rounds to run sequentially
    #[arg(long, value_name = "N", default_value_t = DEFAULT_ROUNDS, value_parser = clap::value_parser!(u32).range(1..))]
    rounds: u32,

    /// Print the report as JSON on stdout instead of the terminal report
    #[arg(long)]
    json: bool,
}

/// Parses the command line into a validated [`Config`].
///
/// Invalid input is rejected by clap with a usage error (exit code 2).
/// Duplicate resolvers are removed, keeping the first occurrence, so repeated
/// entries cannot bias statistics or the divergence reference.
pub fn parse_config() -> Config {
    let args = Args::parse();
    Config {
        domain: args.domain,
        resolvers: dedup_resolvers(args.resolvers.unwrap_or_else(default_resolvers)),
        record_type: args.record_type,
        timeout: Duration::from_millis(args.timeout),
        rounds: args.rounds,
        json: args.json,
    }
}

/// Removes duplicate resolvers, preserving the order of first occurrence.
fn dedup_resolvers(resolvers: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let mut seen = std::collections::HashSet::with_capacity(resolvers.len());
    resolvers
        .into_iter()
        .filter(|addr| seen.insert(*addr))
        .collect()
}

/// Parses and validates a domain name, normalizing it to an absolute (FQDN) name.
fn parse_domain(input: &str) -> Result<Name, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("domain must not be empty".to_string());
    }
    let fqdn = if trimmed.ends_with('.') {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    };
    let name = Name::from_str(&fqdn).map_err(|e| format!("invalid domain '{input}': {e}"))?;
    if name.is_root() {
        return Err(format!(
            "invalid domain '{input}': at least one label is required"
        ));
    }
    Ok(name)
}

/// Parses a single resolver entry as `IP` or `IP:port`.
///
/// Only numeric IPs are accepted (no hostnames). Missing ports default to 53.
/// Comma-separated lists are split by clap's `value_delimiter` before each
/// entry reaches this parser.
fn parse_resolver(entry: &str) -> Result<SocketAddr, String> {
    let entry = entry.trim();
    if entry.is_empty() {
        return Err("empty resolver entry".to_string());
    }
    if let Ok(addr) = SocketAddr::from_str(entry) {
        return Ok(addr);
    }
    let ip = IpAddr::from_str(entry).map_err(|_| {
        format!("invalid resolver '{entry}': expected IP or IP:port (numeric IPs only)")
    })?;
    Ok(SocketAddr::new(ip, DEFAULT_PORT))
}

/// Parses a record type. Only A and AAAA are supported for now.
fn parse_record_type(input: &str) -> Result<RecordType, String> {
    match input.to_ascii_lowercase().as_str() {
        "a" => Ok(RecordType::A),
        "aaaa" => Ok(RecordType::AAAA),
        other => Err(format!(
            "unsupported record type '{other}': expected 'a' or 'aaaa'"
        )),
    }
}

fn default_resolvers() -> Vec<SocketAddr> {
    [
        IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
        IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)),
    ]
    .into_iter()
    .map(|ip| SocketAddr::new(ip, DEFAULT_PORT))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_accepts_valid_names() {
        for input in [
            "example.com",
            "example.com.",
            "a.b.co",
            "xn--nxasmq6b.example",
            // Underscores are valid in DNS names (e.g. _dmarc.example.com).
            "_dmarc.example.com",
        ] {
            let name = parse_domain(input).unwrap_or_else(|e| panic!("{input} rejected: {e}"));
            assert!(name.is_fqdn(), "{input} was not normalized to FQDN");
        }
    }

    #[test]
    fn domain_rejects_invalid_names() {
        let long_label = format!("{}.com", "a".repeat(64));
        for input in ["", "   ", ".", "exa mple.com", "example..com", &long_label] {
            assert!(parse_domain(input).is_err(), "{input} should be rejected");
        }
    }

    #[test]
    fn resolver_parses_ipv4_with_default_port() {
        let parsed = parse_resolver("1.1.1.1").expect("valid resolver");
        assert_eq!(parsed, SocketAddr::from(([1, 1, 1, 1], 53)));
    }

    #[test]
    fn resolver_parses_ipv4_with_custom_port() {
        let parsed = parse_resolver("1.1.1.1:5353").expect("valid resolver");
        assert_eq!(parsed, SocketAddr::from(([1, 1, 1, 1], 5353)));
    }

    #[test]
    fn resolver_parses_ipv6() {
        let parsed = parse_resolver("2606:4700:4700::1111").expect("valid resolver");
        assert_eq!(parsed.port(), 53);
        assert!(parsed.is_ipv6());

        let parsed = parse_resolver("[2606:4700:4700::1111]:5353").expect("valid resolver");
        assert_eq!(parsed.port(), 5353);
    }

    #[test]
    fn resolver_rejects_invalid_entries() {
        for input in [
            "",
            "   ",
            "not-an-ip",
            "1.1.1.1:99999",
            "1.1.1.1:abc",
            "example.com",
        ] {
            assert!(parse_resolver(input).is_err(), "{input} should be rejected");
        }
    }

    #[test]
    fn resolver_list_parses_comma_separated_entries() {
        let args = Args::try_parse_from([
            "dns-race",
            "example.com",
            "-r",
            "1.1.1.1, 8.8.8.8:5353, ::1",
        ])
        .expect("valid resolver list");
        let resolvers = args.resolvers.expect("resolvers present");
        assert_eq!(resolvers.len(), 3);
        assert_eq!(resolvers[0], SocketAddr::from(([1, 1, 1, 1], 53)));
        assert_eq!(resolvers[1], SocketAddr::from(([8, 8, 8, 8], 5353)));
        assert_eq!(resolvers[2].port(), 53);
    }

    #[test]
    fn resolver_list_rejects_empty_entries() {
        for input in ["1.1.1.1,,8.8.8.8", "1.1.1.1,", ",1.1.1.1", ""] {
            assert!(
                Args::try_parse_from(["dns-race", "example.com", "-r", input]).is_err(),
                "{input} should be rejected"
            );
        }
    }

    #[test]
    fn duplicate_resolvers_are_removed_keeping_first_occurrence() {
        let deduped = dedup_resolvers(vec![
            SocketAddr::from(([1, 1, 1, 1], 53)),
            SocketAddr::from(([8, 8, 8, 8], 53)),
            SocketAddr::from(([1, 1, 1, 1], 53)),
            SocketAddr::from(([1, 1, 1, 1], 5353)),
        ]);
        assert_eq!(
            deduped,
            vec![
                SocketAddr::from(([1, 1, 1, 1], 53)),
                SocketAddr::from(([8, 8, 8, 8], 53)),
                SocketAddr::from(([1, 1, 1, 1], 5353)),
            ],
            "same IP with a different port is a different resolver"
        );
    }

    #[test]
    fn record_type_parses_a_and_aaaa() {
        assert_eq!(parse_record_type("a"), Ok(RecordType::A));
        assert_eq!(parse_record_type("A"), Ok(RecordType::A));
        assert_eq!(parse_record_type("aaaa"), Ok(RecordType::AAAA));
        assert_eq!(parse_record_type("AAAA"), Ok(RecordType::AAAA));
    }

    #[test]
    fn record_type_rejects_unsupported() {
        for input in ["", "mx", "txt", "cname"] {
            assert!(
                parse_record_type(input).is_err(),
                "{input} should be rejected"
            );
        }
    }

    #[test]
    fn args_parse_end_to_end() {
        let args = Args::try_parse_from([
            "dns-race",
            "example.com",
            "-r",
            "1.1.1.1,8.8.8.8:5353",
            "--record-type",
            "aaaa",
            "--timeout",
            "500",
        ])
        .expect("valid arguments parse");
        assert_eq!(args.resolvers.as_ref().map(Vec::len), Some(2));
        assert_eq!(args.record_type, RecordType::AAAA);
        assert_eq!(args.timeout, 500);
    }

    #[test]
    fn args_reject_invalid_input_with_usage_error() {
        let err = Args::try_parse_from(["dns-race", "example.com", "-r", "not-an-ip"])
            .expect_err("invalid resolver is rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn rounds_default_is_one() {
        let args = Args::try_parse_from(["dns-race", "example.com"]).expect("valid arguments");
        assert_eq!(args.rounds, 1);
    }

    #[test]
    fn rounds_parses_positive_values() {
        let args = Args::try_parse_from(["dns-race", "example.com", "--rounds", "5"])
            .expect("valid rounds value");
        assert_eq!(args.rounds, 5);
    }

    #[test]
    fn rounds_rejects_zero_and_non_numeric() {
        for input in ["0", "abc"] {
            assert!(
                Args::try_parse_from(["dns-race", "example.com", "--rounds", input]).is_err(),
                "{input} should be rejected"
            );
        }
    }

    #[test]
    fn json_flag_defaults_to_false() {
        let args = Args::try_parse_from(["dns-race", "example.com"]).expect("valid arguments");
        assert!(!args.json);
    }

    #[test]
    fn json_flag_parses() {
        let args =
            Args::try_parse_from(["dns-race", "example.com", "--json"]).expect("valid arguments");
        assert!(args.json);
    }

    #[test]
    fn defaults_match_documented_interface() {
        let resolvers = default_resolvers();
        assert_eq!(resolvers.len(), 3);
        assert!(resolvers.iter().all(|addr| addr.port() == 53));
        assert_eq!(DEFAULT_TIMEOUT_MS, 2000);
        assert_eq!(DEFAULT_ROUNDS, 1);
    }
}
