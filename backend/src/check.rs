use crate::{
    settings::Addresses,
    store::Credential,
    upstream::{
        self, Clients, FORWARDER_GONE, Failure, Speaks, in_brackets, is_localhost, nothing_answers,
    },
};
use rmcp::model::Tool;
use url::Url;

pub async fn tools(
    clients: &Clients,
    url: &Url,
    credential: &Credential,
    known: Option<Speaks>,
) -> Result<(Vec<Tool>, Speaks), String> {
    let tools = upstream::tools(clients, url, credential, known).await;
    tools.map_err(|failure| why_not(clients, url, credential, &failure))
}

pub fn why_not(clients: &Clients, url: &Url, credential: &Credential, failure: &Failure) -> String {
    match failure {
        Failure::NothingOnLocalhost { port } => return nothing_answers(*port),
        Failure::ForwarderGone => FORWARDER_GONE,
        Failure::LeadsToThisMachine if !clients.reach_localhost() => NO_LOCALHOST,
        Failure::LeadsToThisMachine if is_localhost(url) => LOCALHOST_WITHOUT_HTTPS,
        Failure::LeadsToThisMachine => ONLY_LOCALHOST,
        Failure::LeadsNowhere => "This address is one that no server should have, such as 169.254.1.1, so nothing was sent to it. Use another address of the server, or localhost if it runs on this computer.",
        Failure::InvalidCertificate => "This server's certificate isn't valid, so nothing was sent to it. Check the address.",
        Failure::ServerError(status) => {
            return format!(
                "This server answers with an error of its own{}. Try again when it works.",
                in_brackets(*status)
            );
        }
        Failure::Silent => "This server didn't answer within 10 seconds. Check that it's running, then try again.",
        Failure::Unreachable => "This server can't be reached. Check the address, and that the server is running.",
        Failure::SignIn | Failure::Forbidden | Failure::NeedsMoreAccess { .. } | Failure::Refused => match credential {
            Credential::Open if url.query().is_some() => "The server refuses this address. If its key is in there, check that it's complete and still valid.",
            Credential::Open => "This server needs a sign-in, so it can't be added without one.",
            Credential::Key { .. } => "The server refuses this key. Check that it's complete and still valid.",
            Credential::SignIn(_) => "The server refuses this login's access. Sign in again.",
        },
        Failure::LeadsToAnotherServer => "This address only leads to another one, so it isn't an MCP server itself. Use the address that it leads to.",
        Failure::ListTooLong => "This server's list of tools is too long to be used here. It can have up to 2 MB on 64 pages. Check if the server can offer fewer tools.",
        Failure::SignInSilent | Failure::ClientId | Failure::Deleted | Failure::OwnProblem | Failure::Unusable => "Something answers at this address, but it isn't an MCP server that can be used here. Check the end of the address, which is often /mcp.",
    }
    .to_owned()
}

const NO_LOCALHOST: &str = "A localhost address leads to the machine that this app runs on, so it can't be used. \
                            Use one that other machines can reach.";
const LOCALHOST_WITHOUT_HTTPS: &str =
    "A server on localhost is reached without https. In the address, use http:// instead.";
const ONLY_LOCALHOST: &str = "This address only means the computer that this app runs on. Use localhost instead, \
                              such as http://localhost:3000/mcp.";

pub fn address(own: &Addresses, text: &str) -> Result<Url, String> {
    let url = Url::parse(text).ok();
    let url = url.filter(|url| ["http", "https"].contains(&url.scheme()));
    let Some(mut url) = url else {
        return Err("This isn't a web address. It has to start with https:// or http://.".into());
    };
    let holds_a_login = !url.username().is_empty() || url.password().is_some();
    if holds_a_login {
        return Err(
            "The address can't hold a name or password in front of an @. Take them out.".into(),
        );
    }
    url.set_fragment(None);
    if is_localhost(&url) {
        url.set_host(Some("localhost"))
            .map_err(|error| error.to_string())?;
    }
    if own.include(&url) {
        return Err(
            "This is the address of the proxy itself. Use the address of an MCP server.".into(),
        );
    }
    Ok(url)
}
