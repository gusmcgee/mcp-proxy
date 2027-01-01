use crate::upstream::{self, Clients, Failure, is_localhost, nothing_on_localhost};
use rmcp::model::Tool;
use url::Url;

pub struct Usable {
    pub url: Url,
    pub tools: Vec<Tool>,
}

pub async fn usable(clients: &Clients, url: &str) -> Result<Usable, String> {
    let url = allowed_address(url)?;
    match upstream::tools(clients, url.as_str(), None).await {
        Ok(tools) => Ok(Usable { url, tools }),
        Err(failure) => Err(nothing_on_localhost(&failure, &url).unwrap_or_else(|| {
            match failure {
                Failure::LeadsToThisMachine if !clients.reach_localhost() => NO_LOCALHOST,
                Failure::LeadsToThisMachine if is_localhost(&url) => LOCALHOST_WITHOUT_HTTPS,
                Failure::LeadsToThisMachine => ONLY_LOCALHOST,
                Failure::InvalidCertificate => "This server's certificate isn't valid, so nothing was sent to it. Check the address.",
                Failure::Unreachable | Failure::BadGateway => "This server can't be reached. Check the address, and that the server is running.",
                Failure::SignIn => SIGN_IN,
                Failure::LeadsToAnotherServer => "This address only leads to another one, so it isn't an MCP server itself. Use the address that it leads to.",
                Failure::Unusable => "Something answers at this address, but it isn't an MCP server that can be used here. Check the end of the address, which is often /mcp.",
            }
            .to_owned()
        })),
    }
}

const NO_LOCALHOST: &str = "A localhost address leads to the machine that this app runs on, so it can't be used. \
                            Use one that other machines can reach.";
const LOCALHOST_WITHOUT_HTTPS: &str =
    "A server on localhost is reached without https. In the address, use http:// instead.";
const ONLY_LOCALHOST: &str = "This address only means the computer that this app runs on. Use localhost instead, \
                              such as http://localhost:3000/mcp.";
const SIGN_IN: &str = "This server needs a sign-in, and that can't be set up here yet.";

fn allowed_address(text: &str) -> Result<Url, String> {
    let url = Url::parse(text).ok();
    let url = url.filter(|url| ["http", "https"].contains(&url.scheme()));
    let Some(mut url) = url else {
        return Err("This isn't a web address. It has to start with https:// or http://.".into());
    };
    let holds_a_login = !url.username().is_empty() || url.password().is_some();
    if holds_a_login {
        return Err(SIGN_IN.into());
    }
    url.set_fragment(None);
    Ok(url)
}
