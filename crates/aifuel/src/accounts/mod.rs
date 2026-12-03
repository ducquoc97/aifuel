//! Multiple Claude Code and Codex CLI logins per machine: register them,
//! see each one's quota, switch the default login, or run several side by
//! side. Separate from Routes/gateway and from `aifuel instance`.

pub mod api;
mod auto;
mod fake_quota;
pub mod cli;
mod copilot;
mod fsutil;
mod login;
mod ops;
pub mod quota;
mod refresh;
mod resolve;
mod run;
mod spec;
mod store;
mod switch;
#[cfg(test)]
mod tests;

pub use auto::spawn_background;
pub use spec::Provider;
pub use store::{Account, Store};
pub use switch::switch;
