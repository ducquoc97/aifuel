//! Multiple Claude Code and Codex CLI logins per machine: register them,
//! see each one's quota, switch the default login, or run several side by
//! side. Separate from Routes/gateway and from `aifuel instance`.

pub mod api;
mod auto;
pub mod cli;
#[cfg(target_os = "linux")]
mod codex_daemon;
mod copilot;
mod fsutil;
mod last_usage;
mod ops;
pub mod quota;
mod resolve;
mod run;
mod spec;
mod store;
mod switch;
#[cfg(test)]
mod tests;

pub use spec::Provider;
pub use store::{Account, Store};
pub use switch::{switch, switch_offline_confirmed};
