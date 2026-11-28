//! dns-race: race DNS resolvers and find the fastest one.
//!
//! The library holds all the logic; the binary is thin wiring and exit codes.

pub mod cli;
pub mod engine;
pub mod report;

pub use cli::Config;
pub use engine::query::{QueryError, QueryOutcome};
pub use engine::{fastest, race, ResolverResult};
pub use report::{any_success, print_report};
