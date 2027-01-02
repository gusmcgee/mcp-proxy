#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::dbg_macro,
        clippy::print_stdout,
        clippy::let_underscore_must_use,
        clippy::mod_module_files
    )
)]

pub mod access;
pub mod api;
pub mod callers;
pub mod calls;
pub mod check;
pub mod clock;
pub mod forward;
pub mod http;
mod instructions;
mod prompts;
mod proxy;
pub mod sessions;
pub mod settings;
pub mod signin;
pub mod store;
pub mod tools;
pub mod upstream;
