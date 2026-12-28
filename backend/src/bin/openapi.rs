//! Prints the description of `/api`, which the dashboard's types are made from. It isn't part of the app.
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::dbg_macro,
        clippy::let_underscore_must_use
    )
)]

use backend::api;

fn main() -> anyhow::Result<()> {
    println!("{}", api::description().to_pretty_json()?);
    Ok(())
}
