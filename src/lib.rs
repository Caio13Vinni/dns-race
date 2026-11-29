//! dns-race: race DNS resolvers and find the fastest one.
//!
//! The library holds all the logic; the binary is thin wiring and exit codes.

pub mod analysis;
pub mod cli;
pub mod engine;
pub mod report;

pub use analysis::ResolverStats;
pub use cli::Config;
pub use engine::query::{QueryError, QueryOutcome};
pub use engine::{fastest, race, race_rounds, ResolverResult, RoundResults};
pub use report::json::render_json_report;
pub use report::{any_success, print_report, print_rounds_report};
