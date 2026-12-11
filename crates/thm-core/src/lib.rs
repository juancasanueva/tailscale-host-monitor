//! Pure-Rust core of Tailscale Host Monitor.
//!
//! A faithful port of the MIT-licensed `nixfred/omarchy-server-status`
//! backend: tailnet discovery from `tailscale status --json`, one read-only
//! SSH round trip per host refresh, and the parsers that turn the remote
//! script output into host, disk, and workload metrics. No UI dependencies.

pub mod clock;
pub mod collect;
pub mod config;
pub mod health;
pub(crate) mod js;
pub mod model;
pub mod rates;
pub mod runner;
pub mod tailnet;

pub use collect::{collect_snapshot, REMOTE_SCRIPT};
pub use model::*;
pub use tailnet::{collect_tailnet_snapshot, parse_tailnet_status};
