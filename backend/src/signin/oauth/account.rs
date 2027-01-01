use super::{Once, Said, Wrong, allowed, ask, text, texts};
use crate::{clock, upstream::Clients};
use axum::http::header::AUTHORIZATION;
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const LONGEST_NAME: usize = 100;
const NO_NAME: &str = "an account without a name";
const SECONDS_BETWEEN_CLOCKS: f64 = 60.0;
const CANT_BE_TRUSTED: Wrong = Wrong::Unusable(
    "What this server says about the account that signed in can't be trusted, so nothing was saved.",
);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Account {
    pub issuer: String,
    pub subject: String,
    pub shown: String,
}

pub(super) async fn who_signed_in(
    clients: &Clients,
    server: &Url,
    once: &Once,
    answer: &Value,
    access: &str,
) -> Result<Option<Account>, Wrong> {
    let claims = match &answer["id_token"] {
        Value::Null => &Value::Null,
        token => &checked(once, token).ok_or(CANT_BE_TRUSTED)?,
    };
    let known = account(once, claims);
    let address = match &once.server.userinfo {
        Some(address) if once.asks_who() && text(claims, "email").is_none() => address,
        _ => return Ok(known),
    };
    let request = allowed(clients, server, once.server.answered_at_home, address)
        .await?
        .get(address.clone())
        .header(AUTHORIZATION, format!("Bearer {access}"));
    let said = ask(request).await.map(|Said { status, page, .. }| {
        let has_email = text(&page, "email").is_some();
        (
            has_email,
            account(once, &page).filter(|_| status.is_success()),
        )
    });
    match (known, said) {
        (None, said) => Ok(said?.1),
        (Some(known), Ok((true, Some(said)))) if said.subject == known.subject => Ok(Some(said)),
        (known, _) => Ok(known),
    }
}

fn checked(once: &Once, token: &Value) -> Option<Value> {
    let claims = BASE64.decode(token.as_str()?.split('.').nth(1)?).ok()?;
    let claims: Value = serde_json::from_slice(&claims).ok()?;
    let id = &once.client.id;
    let is_only_for_us = claims["aud"] == *id || texts(&claims, "aud") == [id.as_str()];
    let is_for_us = match &claims["azp"] {
        Value::Null => is_only_for_us,
        given_to => given_to == id && (is_only_for_us || texts(&claims, "aud").contains(id)),
    };
    let was_asked_for = match &claims["nonce"] {
        Value::Null => !once.asks_who(),
        nonce => *nonce == once.nonce,
    };
    let now = clock::now().unix_timestamp() as f64;
    let is_still_good = claims["exp"].as_f64()? > now - SECONDS_BETWEEN_CLOCKS;
    let is_from_there = claims["iss"] == once.server.issuer && text(&claims, "sub").is_some();
    (is_for_us && was_asked_for && is_still_good && is_from_there).then_some(claims)
}

fn account(once: &Once, claims: &Value) -> Option<Account> {
    let subject = text(claims, "sub")?;
    let names = ["email", "preferred_username", "name", "sub"].into_iter();
    let shown = names
        .filter_map(|name| text(claims, name).map(safe_to_show))
        .find(|name| !name.is_empty());
    Some(Account {
        issuer: once.server.issuer.clone(),
        subject: subject.to_owned(),
        shown: shown.unwrap_or_else(|| NO_NAME.into()),
    })
}

fn safe_to_show(name: &str) -> String {
    let is_hidden = |letter: &char| {
        let unseen = [
            '\u{ad}'..='\u{ad}',
            '\u{61c}'..='\u{61c}',
            '\u{115f}'..='\u{1160}',
            '\u{180e}'..='\u{180e}',
            '\u{200b}'..='\u{200f}',
            '\u{2028}'..='\u{202e}',
            '\u{2060}'..='\u{206f}',
            '\u{2800}'..='\u{2800}',
            '\u{3164}'..='\u{3164}',
            '\u{feff}'..='\u{feff}',
            '\u{ffa0}'..='\u{ffa0}',
            '\u{fff9}'..='\u{fffb}',
            '\u{e0000}'..='\u{e0fff}',
        ];
        letter.is_control() || unseen.iter().any(|some| some.contains(letter))
    };
    let shown: String = name.chars().filter(|letter| !is_hidden(letter)).collect();
    shown.trim().chars().take(LONGEST_NAME).collect()
}
