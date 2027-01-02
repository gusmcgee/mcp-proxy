use super::*;
use serde_json::json;

fn sign_in(
    issuer: &str,
    subject: Option<&str>,
    client: &str,
    only_pairwise: Option<bool>,
) -> SignIn {
    let account = |subject| json!({ "issuer": issuer, "subject": subject, "shown": client });
    let mut saved = json!({
        "server": {
            "issuer": issuer, "authorize": issuer, "token": issuer, "resource": issuer, "scopes": [], "also": [],
            "sends_issuer": true, "prompts": [], "needs_secret": false, "secret_in": "Form",
        },
        "client": { "issuer": issuer, "id": client, "registered": true },
        "asked": { "scopes": [], "more": [], "extra": [] },
        "tokens": { "access": "made-up-key", "ends_at": null },
        "account": subject.map(account),
    });
    if let Some(only_pairwise) = only_pairwise {
        saved["server"]["only_pairwise"] = only_pairwise.into();
    }
    serde_json::from_value(saved).unwrap()
}

#[test]
fn accounts_are_told_apart_only_by_numbers_of_one_kind() {
    use SameAccount::{CantTell, No, Yes};
    let (a, b) = ("https://a.example", "https://b.example");
    let (one, two) = (Some("1"), Some("2"));
    let (public, pairwise, saved_before) = (Some(false), Some(true), None);
    for (old, new, same) in [
        ((a, one, "app", public), (a, one, "app", public), Yes),
        ((a, one, "app", public), (a, one, "new", public), Yes),
        ((a, one, "app", public), (a, two, "app", public), No),
        ((a, one, "app", public), (a, two, "new", public), No),
        ((a, one, "app", saved_before), (a, two, "new", public), No),
        ((a, one, "app", public), (b, one, "app", public), CantTell),
        ((a, one, "app", public), (b, two, "app", public), CantTell),
        (
            (a, one, "app", public),
            ("https://a.example/", one, "app", public),
            CantTell,
        ),
        ((a, one, "app", pairwise), (a, one, "new", pairwise), Yes),
        ((a, one, "app", pairwise), (a, two, "app", pairwise), No),
        (
            (a, one, "app", pairwise),
            (a, two, "new", pairwise),
            CantTell,
        ),
        (
            (a, one, "app", saved_before),
            (a, two, "new", pairwise),
            CantTell,
        ),
        ((a, None, "app", public), (a, one, "app", public), CantTell),
        ((a, None, "app", public), (a, None, "app", public), CantTell),
    ] {
        let [first, second] = [old, new]
            .map(|(issuer, subject, client, only)| sign_in(issuer, subject, client, only));
        assert_eq!(is_same(&first, &second), same, "{old:?}, {new:?}");
        assert_eq!(is_same(&second, &first), same, "{new:?}, {old:?}");
    }
}

#[test]
fn a_server_is_its_whole_address() {
    let server = "https://a.example/mail/mcp?tenant=1";
    for (other, same) in [
        (server, true),
        ("https://a.example:443/mail/mcp/?tenant=1", true),
        ("https://b.example/mail/mcp?tenant=1", false),
        ("http://a.example/mail/mcp?tenant=1", false),
        ("https://a.example/notes/mcp?tenant=1", false),
        ("https://a.example/mail/mcp?tenant=2", false),
        ("https://a.example/mail/mcp", false),
    ] {
        let [one, other] = [server, other].map(|url| Url::parse(url).unwrap());
        assert_eq!(is_same_server(&one, &other), same, "{other}");
    }
}
