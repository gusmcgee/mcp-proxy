//! One place for MCP servers, their logins and the profiles that apps use. See docs/design.md.
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::dbg_macro,
        clippy::print_stdout,
        clippy::let_underscore_must_use
    )
)]

pub mod api;
pub mod http;
mod prompts;
mod proxy;
pub mod settings;
pub mod store;
pub mod upstream;
