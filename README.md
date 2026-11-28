# dns-race

![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)
![Platform: Linux](https://img.shields.io/badge/platform-Linux%20(Windows%20and%20macOS%20planned)-lightgrey.svg)
![Status: In development](https://img.shields.io/badge/status-in%20development-yellow.svg)

**A fast, lightweight, and cross-platform DNS benchmarking CLI written in Rust.** Race multiple DNS resolvers concurrently, measure query latency, compare DNS responses, and detect answer divergence.

> **Status:** The project is in early development (Phase 1 — Linux). The CLI is not functional yet. This README describes the planned interface and architecture; sections marked *planned* are subject to change.

## Overview

`dns-race` fires concurrent DNS queries at multiple resolvers, measures the latency of each response, identifies the fastest resolver, and flags divergences or anomalies in the returned records. It is built for system administrators, developers, and network professionals who need a quick, scriptable way to compare resolver behavior.

## Features

Planned for the initial release:

- Concurrent DNS queries across multiple resolvers.
- A and AAAA record types.
- Built-in default resolvers and custom resolvers (`IP` or `IP:port`).
- Configurable per-query timeout.
- Per-resolver latency measurement and fastest-resolver identification.
- Multiple benchmark rounds.
- IP set normalization and cross-resolver divergence detection.
- Minimum TTL comparison.
- Human-readable terminal output and stable JSON output.
- Exit codes suitable for scripts and CI/CD.

None of these are implemented yet — they are listed as the project scope.

## Technologies

- **Rust** — single codebase, memory-safe systems language.
- **Tokio** — asynchronous concurrency.
- **Clap** — CLI argument parsing.
- **Hickory Proto** — DNS packet construction and parsing.
- **UDP** — DNS transport.

## Installation

There are no releases yet. To build the development version from source you need a [Rust toolchain](https://rustup.rs/):

```bash
git clone https://github.com/Caio13Vinni/dns-race.git
cd dns-race
cargo build --release
```

The binary will be at `target/release/dns-race`. Note that the CLI itself is still under development (Phase 1 — Linux).

## Usage

Planned interface (subject to change until the first release):

```bash
dns-race example.com                          # query default resolvers
dns-race example.com --resolvers 1.1.1.1,8.8.8.8
dns-race example.com --record-type aaaa
dns-race example.com --rounds 5
dns-race example.com --json
dns-race github.com -r 127.0.0.1:53,1.1.1.1:53
```

### CLI reference (planned)

| Argument | Short | Description | Default |
| --- | --- | --- | --- |
| `<DOMAIN>` | | Domain name to query (positional, required). | — |
| `--resolvers <LIST>` | `-r` | Comma-separated resolvers as `IP` or `IP:port`. | Built-in defaults |
| `--record-type <TYPE>` | | Record type: `a` or `aaaa`. | `a` |
| `--rounds <N>` | | Number of benchmark rounds. | `1` |
| `--timeout <MS>` | | Per-query timeout in milliseconds. | TBD |
| `--json` | | Emit JSON output for automation. | off |

Run `dns-race --help` once the CLI is available for the authoritative reference.

## Architecture

Conceptually, the tool is organized in six layers:

1. **CLI and validation** — parses arguments; validates the domain, record types, and resolvers.
2. **Round coordinator** — manages benchmark rounds.
3. **Query engine** — runs independent queries in parallel with per-query timeouts.
4. **DNS codec** — builds DNS packets and parses responses.
5. **Aggregation and analysis** — normalizes responses, compares IP sets and TTLs, computes statistics, and detects divergence.
6. **Presentation** — human-readable terminal output or JSON for automation.

## Roadmap

Development is progressive and each phase requires maintainer approval before the next begins:

- **Phase 1 — Linux** (in progress): core functionality, concurrent queries, latency measurement, divergence detection, tests, and a stable CLI. Linux only.
- **Phase 2 — Windows**: adaptation and validation on Windows 10/11, without breaking Linux.
- **Phase 3 — macOS**: adaptation and validation, including Apple Silicon (ARM64).
- **Phase 4 — Cross-platform distribution**: CI/CD, multi-platform builds, and automated releases.

Future possibilities (not scheduled): CNAME/MX/TXT/NS/SOA records, DoH, DoT, latency percentiles (p50/p95/p99), an interactive dashboard, and continuous resolver monitoring.

## Contributing

Contributions are welcome, under the following rules:

1. Every change goes on its own branch and is submitted via Pull Request — never commit directly to `main`.
2. Keep PRs small, focused, and easy to review.
3. Run `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, and `cargo build` before opening a PR.
4. Pull Requests are reviewed, approved, and merged exclusively by the project owner.
5. See [AGENTS.md](AGENTS.md) for the full development guidelines (in Portuguese).

## License

This project is licensed under the [MIT License](LICENSE).
