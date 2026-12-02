# Contributing to dns-race

Thank you for your interest in contributing! Please read these guidelines before opening a Pull Request.

## Ground rules

- The project owner (**@Caio13Vinni**) is the only person who reviews, approves, and merges Pull Requests.
- Never commit directly to `main` or `develop` — both are protected branches.
- Keep PRs small, focused, and easy to review. Do not mix independent changes in a single PR.
- Do not implement features that are not part of the current development phase without prior discussion (open an issue first).

## Development flow

1. Open an issue describing the bug or feature (or pick an existing one).
2. Fork the repository, or create a branch from **`develop`** (the default branch) if you have write access:
   ```bash
   git checkout develop
   git pull origin develop
   git checkout -b feat/my-change    # or fix/, chore/, docs/
   ```
3. Implement only the agreed scope.
4. Run the required checks (see below).
5. Review your own diff for accidental changes.
6. Open a Pull Request targeting **`develop`**, filling in the PR template completely.
7. Wait for the owner's review. Address feedback with new commits on the same branch.

Releases and merges to `main` are done exclusively by the owner, after the changes are validated on `develop`.

## Development phases

The project is developed in phases, each requiring owner approval before the next starts:

1. **Linux** (current) — core features and tests, Linux only.
2. **Windows** — adaptation and validation.
3. **macOS** — adaptation and validation.
4. **Cross-platform distribution** — CI/CD and releases.

Changes specific to Windows or macOS are out of scope during the Linux phase, except where needed to keep the architecture portable.

## Required checks

Before opening a PR, run and paste the real results in the PR description:

```bash
cargo fmt --check
cargo clippy -- -D warnings
cargo test
cargo build
```

Never claim that checks passed if you did not run them. If a check cannot be run, explain exactly why.

## Code style

- Idiomatic, safe Rust with `Result` and `?` for error propagation.
- Avoid `unwrap()` and `expect()` on paths that can fail during normal execution.
- Small functions with clear responsibilities.
- No new dependencies without a clear benefit — check first whether the existing stack (Tokio, Clap, Hickory Proto) covers it.
- Preserve CLI and output compatibility whenever possible.

## Testing

Add or update tests for behavior changes: argument validation, resolver parsing, response normalization, IP set comparison, divergence detection, TTL calculation, timeouts, malformed DNS responses, JSON serialization, and exit codes.

Unit tests live inside each module (`#[cfg(test)]`). End-to-end tests live in `tests/end_to_end.rs`: they spawn the compiled binary against mock DNS resolvers on loopback UDP sockets and assert on exit codes and output, with no external network access required.

## Commit messages

Use conventional commits, e.g. `feat: add --rounds flag`, `fix: handle NXDOMAIN responses`, `docs: update CLI reference`.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
