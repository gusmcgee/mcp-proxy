//! Whether a server can be added, and if not, why.

use crate::upstream::{self, Failure};
use std::net::IpAddr;
use url::{Host, Url};

/// A server that answered.
pub struct Usable {
    pub url: Url,
    /// Its tools, as `save_tools` takes them.
    pub tools: Vec<(String, bool)>,
}

/// Asks the server at this address for its tools, without any sign-in. The error is the sentence for the person.
pub async fn usable(client: &reqwest::Client, url: &str) -> Result<Usable, String> {
    let url = address(url)?;
    match upstream::tools(client, url.as_str(), None).await {
        Ok(tools) => Ok(Usable {
            url,
            tools: tools.iter().map(upstream::to_save).collect(),
        }),
        Err(failure) => Err(match failure {
            Failure::Here => LOCALHOST,
            Failure::Certificate => "This server's certificate isn't valid, so nothing was sent to it. Check the address.",
            Failure::Unreachable => "This server can't be reached. Check the address, and that the server is running.",
            Failure::SignIn => SIGN_IN,
            Failure::Moved => "This address only leads to another one, so it isn't an MCP server itself. Use the address that it leads to.",
            Failure::Unusable => "Something answers at this address, but it isn't an MCP server that can be used here. Check the end of the address, which is often /mcp.",
        }
        .to_owned()),
    }
}

const LOCALHOST: &str = "A localhost address leads to the machine that this app runs on, so it can't be used. \
                         Use one that other machines can reach.";
const SIGN_IN: &str = "This server needs a sign-in, and that can't be set up here yet.";

/// The address, if it's one that may be asked at all. Names are checked later, whenever they're looked up.
fn address(text: &str) -> Result<Url, String> {
    let url = Url::parse(text).ok();
    let url = url.filter(|url| ["http", "https"].contains(&url.scheme()));
    let Some(mut url) = url else {
        return Err("This isn't a web address. It has to start with https:// or http://.".into());
    };
    let number = match url.host() {
        Some(Host::Ipv4(number)) => Some(IpAddr::from(number)),
        Some(Host::Ipv6(number)) => Some(number.into()),
        _ => None,
    };
    if number.is_some_and(upstream::is_here) {
        return Err(LOCALHOST.into());
    }
    // They would be saved and shown like the rest of the address.
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SIGN_IN.into());
    }
    url.set_fragment(None);
    Ok(url)
}
