use super::{
    AuthServer, LONGEST_WAIT, Said, SecretIn, Wrong, allowed, ask, challenge::parameter,
    is_only_for_now, texts,
};
use crate::upstream::{Clients, is_localhost};
use axum::http::{
    HeaderMap, StatusCode,
    header::{ACCEPT, CONTENT_TYPE},
};
use serde_json::{Value, json};
use url::Url;

const MOST_SIGN_IN_SERVERS: usize = 10;

const NOT_THIS_SERVER: Wrong =
    Wrong::Unusable("This server's sign-in information belongs to another server.");
const NO_SIGN_IN_SERVER: Wrong = Wrong::Unusable(
    "This server names a sign-in page, but what it says about that page can't be used.",
);
const NOT_THIS_SIGN_IN: Wrong =
    Wrong::Unusable("The sign-in information that this server names belongs to another one.");
const NO_PKCE: Wrong = Wrong::Unusable(
    "This server's sign-in can't protect itself against a stolen code (PKCE), so it isn't safe to use.",
);

pub async fn discover(clients: &Clients, server: &Url) -> Result<Option<AuthServer>, Wrong> {
    let (refusal, answered_at_home) = refusal(clients, server).await?;
    let said = |name| {
        refusal
            .as_ref()
            .and_then(|headers| parameter(headers, name))
    };
    let named = said("resource_metadata");
    let about = about_server(clients, server, answered_at_home, named).await?;
    let (about, answered_at_home) = match about {
        Some(about) => (Some(about.said), about.answered_at_home),
        None => (None, answered_at_home),
    };
    let own_address = on_the_same_host(server, server.path());
    let own_origin = own_address.origin().ascii_serialization();
    let found = match &about {
        Some(about) => match texts(about, "authorization_servers") {
            issuers if issuers.is_empty() => {
                usable(clients, server, answered_at_home, &own_origin, about).await?
            }
            issuers => {
                Some(first_usable(clients, server, answered_at_home, &issuers, about).await?)
            }
        },
        None if refusal.is_some() => {
            usable(clients, server, answered_at_home, &own_origin, &Value::Null).await?
        }
        None => None,
    };
    let about = about.unwrap_or_default();
    let resource = about["resource"].as_str().unwrap_or(own_address.as_str());
    let scopes = match said("scope") {
        Some(scopes) => scopes.split_whitespace().map(Into::into).collect(),
        None => texts(&about, "scopes_supported"),
    };
    Ok(found.map(|found| AuthServer {
        resource: resource.to_owned(),
        scopes,
        ..found
    }))
}

async fn refusal(clients: &Clients, server: &Url) -> Result<(Option<HeaderMap>, bool), Wrong> {
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let request = clients
        .for_server(server)
        .map_err(|_| Wrong::NoAnswer)?
        .post(server.clone())
        .header(ACCEPT, "application/json, text/event-stream")
        .header(CONTENT_TYPE, "application/json")
        .timeout(LONGEST_WAIT)
        .body(list.to_string());
    let answer = request.send().await.map_err(|_| Wrong::NoAnswer)?;
    let refusal = match answer.status() {
        status if is_only_for_now(status) => return Err(Wrong::NoAnswer),
        StatusCode::UNAUTHORIZED => Some(answer.headers().clone()),
        _ => None,
    };
    Ok((refusal, clients.is_at_home(answer.remote_addr())))
}

async fn about_server(
    clients: &Clients,
    server: &Url,
    answered_at_home: bool,
    named: Option<String>,
) -> Result<Option<Page>, Wrong> {
    let named = named.and_then(|address| server.join(&address).ok());
    let place = "/.well-known/oauth-protected-resource";
    let path = server.path().trim_end_matches('/');
    let usual = [format!("{place}{path}"), place.to_owned()];
    let usual = usual.iter().map(|place| on_the_same_host(server, place));
    for address in named.into_iter().chain(usual) {
        let Some(page) = look_at(clients, server, answered_at_home, &address).await? else {
            continue;
        };
        let said = &page.said;
        if said["resource"].is_null() && said["authorization_servers"].is_null() {
            continue;
        }
        let resource = said["resource"]
            .as_str()
            .and_then(|text| Url::parse(text).ok());
        let is_this_server = resource.is_some_and(|resource| is_part_of(server, &resource));
        return if is_this_server {
            Ok(Some(page))
        } else {
            Err(NOT_THIS_SERVER)
        };
    }
    Ok(None)
}

fn on_the_same_host(address: &Url, path: &str) -> Url {
    let mut place = address.clone();
    place.set_username("").ok();
    place.set_password(None).ok();
    place.set_path(path);
    place.set_query(None);
    place.set_fragment(None);
    place
}

fn is_part_of(server: &Url, resource: &Url) -> bool {
    let parent = resource.path().trim_end_matches('/');
    let rest = server.path().strip_prefix(parent);
    with_one_name_for_localhost(resource).origin() == with_one_name_for_localhost(server).origin()
        && resource.fragment().is_none()
        && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

async fn first_usable(
    clients: &Clients,
    server: &Url,
    answered_at_home: bool,
    issuers: &[String],
    about_server: &Value,
) -> Result<AuthServer, Wrong> {
    let mut problem = None;
    for issuer in issuers.iter().take(MOST_SIGN_IN_SERVERS) {
        match usable(clients, server, answered_at_home, issuer, about_server).await {
            Ok(Some(found)) => return Ok(found),
            Ok(None) => {}
            Err(Wrong::NoAnswer) => return Err(Wrong::NoAnswer),
            Err(wrong) => problem = problem.or(Some(wrong)),
        }
    }
    Err(problem.unwrap_or(NO_SIGN_IN_SERVER))
}

async fn usable(
    clients: &Clients,
    server: &Url,
    answered_at_home: bool,
    issuer: &str,
    about_server: &Value,
) -> Result<Option<AuthServer>, Wrong> {
    let address = Url::parse(issuer).map_err(|_| NO_SIGN_IN_SERVER)?;
    if address.query().is_some() || address.fragment().is_some() {
        return Err(NO_SIGN_IN_SERVER);
    }
    let (oauth, openid) = (
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    );
    let path = address.path().trim_end_matches('/');
    let mut places = vec![format!("{oauth}{path}"), format!("{openid}{path}")];
    if !path.is_empty() {
        places.push(format!("{path}{openid}"));
    }
    let mut problem = None;
    for place in places {
        let place = on_the_same_host(&address, &place);
        let Some(page) = look_at(clients, server, answered_at_home, &place).await? else {
            continue;
        };
        if page.said["issuer"].is_null() && page.said["token_endpoint"].is_null() {
            continue;
        }
        match read(clients, server, issuer, &page, about_server).await {
            Ok(found) => return Ok(Some(found)),
            Err(Wrong::NoAnswer) => return Err(Wrong::NoAnswer),
            Err(wrong) => problem = problem.or(Some(wrong)),
        }
    }
    problem.map_or(Ok(None), Err)
}

async fn read(
    clients: &Clients,
    server: &Url,
    asked_for: &str,
    page: &Page,
    about_server: &Value,
) -> Result<AuthServer, Wrong> {
    let Page {
        said: page,
        answered_at_home,
    } = page;
    let answered_at_home = *answered_at_home;
    let issuer = page["issuer"].as_str().ok_or(NOT_THIS_SIGN_IN)?;
    if !is_same_issuer(issuer, asked_for) {
        return Err(NOT_THIS_SIGN_IN);
    }
    let lists = |name: &str, wanted: &str| texts(page, name).iter().any(|one| one == wanted);
    if !page["response_types_supported"].is_null() && !lists("response_types_supported", "code") {
        return Err(NO_SIGN_IN_SERVER);
    }
    if !lists("code_challenge_methods_supported", "S256") {
        return Err(NO_PKCE);
    }
    let address = async |page: &Value, name: &str| {
        let Some(text) = page[name].as_str() else {
            return Ok(None);
        };
        let address = Url::parse(text).map_err(|_| NO_SIGN_IN_SERVER)?;
        allowed(clients, server, answered_at_home, &address).await?;
        Ok(Some(address))
    };
    let opened_in_browser = async |page: &Value, name: &str| match address(page, name).await? {
        Some(address) if !clients.can_look_up(&address).await => Err(Wrong::NoAnswer),
        address => Ok(address),
    };
    let help = match opened_in_browser(page, "service_documentation").await {
        Ok(Some(help)) => Some(help),
        _ => opened_in_browser(about_server, "resource_documentation")
            .await
            .unwrap_or(None),
    };
    let has_openid = lists("scopes_supported", "openid");
    let also = ["openid", "email", "offline_access"]
        .into_iter()
        .filter(|scope| lists("scopes_supported", scope) && (has_openid || *scope != "email"));
    let prompt = "prompt_values_supported";
    let can_ask_to_agree = page[prompt].is_null() || lists(prompt, "consent");
    let prompts = [
        ("select_account", lists(prompt, "select_account")),
        (
            "consent",
            can_ask_to_agree && lists("scopes_supported", "offline_access"),
        ),
    ];
    let ways_in = "token_endpoint_auth_methods_supported";
    let secret_in =
        match ["client_secret_post", "client_secret_basic"].map(|way| lists(ways_in, way)) {
            [true, true] => SecretIn::Either,
            [true, false] => SecretIn::Form,
            [false, _] => SecretIn::Header,
        };
    Ok(AuthServer {
        issuer: issuer.to_owned(),
        authorize: opened_in_browser(page, "authorization_endpoint")
            .await?
            .ok_or(NO_SIGN_IN_SERVER)?,
        token: address(page, "token_endpoint")
            .await?
            .ok_or(NO_SIGN_IN_SERVER)?,
        register: address(page, "registration_endpoint").await?,
        userinfo: address(page, "userinfo_endpoint").await?,
        resource: String::new(),
        scopes: Vec::new(),
        also: also.map(Into::into).collect(),
        help,
        sends_issuer: page["authorization_response_iss_parameter_supported"] == true,
        prompts: prompts
            .iter()
            .filter(|(_, wanted)| *wanted)
            .map(|(name, _)| (*name).into())
            .collect(),
        needs_secret: !page[ways_in].is_null() && !lists(ways_in, "none"),
        secret_in,
        answered_at_home,
        only_pairwise: texts(page, "subject_types_supported") == ["pairwise"],
    })
}

fn is_same_issuer(said: &str, asked_for: &str) -> bool {
    let addresses = [said, asked_for].map(|one| Url::parse(one).ok());
    let is_only_a_host = (addresses[0].as_ref()).is_some_and(|said| said.path() == "/");
    let [shorter, asked_shorter] = [said, asked_for].map(|one| one.trim_end_matches('/'));
    let names_localhost_differently = matches!(&addresses, [Some(said), Some(asked_for)]
        if said.host() != asked_for.host()
            && with_one_name_for_localhost(said) == with_one_name_for_localhost(asked_for));
    said == asked_for || (is_only_a_host && shorter == asked_shorter) || names_localhost_differently
}

fn with_one_name_for_localhost(address: &Url) -> Url {
    let mut address = address.clone();
    if is_localhost(&address) {
        address.set_host(Some("localhost")).ok();
    }
    address
}

struct Page {
    said: Value,
    answered_at_home: bool,
}

async fn look_at(
    clients: &Clients,
    server: &Url,
    answered_at_home: bool,
    address: &Url,
) -> Result<Option<Page>, Wrong> {
    let client = allowed(clients, server, answered_at_home, address).await?;
    let Said {
        status,
        page,
        came_from,
    } = ask(client.get(address.clone())).await?;
    let is_elsewhere = address.host() != server.host();
    Ok((status == StatusCode::OK).then_some(Page {
        said: page,
        answered_at_home: answered_at_home && (is_elsewhere || clients.is_at_home(came_from)),
    }))
}
