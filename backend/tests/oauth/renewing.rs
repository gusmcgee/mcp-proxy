use super::{
    made_up::*,
    signing_in::{client_at, form, tokens},
    *,
};
use backend::signin::oauth::{Account, Asked as Wanted, SignIn, Tokens, renew};
use secrecy::ExposeSecret;
use time::OffsetDateTime;

async fn sign_in(at: &MadeUp) -> SignIn {
    let mut server = at.found().await;
    server.resource = at.here.clone();
    at.asked();
    SignIn {
        server,
        client: client_at(at, None),
        asked: Wanted {
            scopes: vec!["read".into()],
            more: vec!["send".into()],
            untried: vec![],
            extra: vec![("access_type".into(), "offline".into())],
        },
        tokens: Tokens {
            access: at.key("old").into(),
            refresh: Some(at.key("renewal").into()),
            ends_at: Some(OffsetDateTime::UNIX_EPOCH),
        },
        account: Some(Account {
            issuer: at.here.clone(),
            subject: "1".into(),
            shown: "work@example.com".into(),
        }),
    }
}

#[tokio::test]
async fn a_renewal_keeps_what_the_answer_leaves_out() {
    let at = MadeUp::start().await;
    let now = sign_in(&at).await;
    for (new, kept) in [
        (None, at.key("renewal")),
        (Some(String::new()), at.key("renewal")),
        (Some(at.key("next")), at.key("next")),
    ] {
        let mut page = tokens(&at);
        page["refresh_token"] = new.into();
        page["error"] = "".into();
        at.says("/token", &page);
        let renewed = renew(&at.clients, &at.server(), &now).await.unwrap().tokens;
        assert_eq!(renewed.access.expose_secret(), at.key("access"));
        assert_eq!(renewed.refresh.unwrap().expose_secret(), kept);
        assert_eq!(renewed.ends_at, None);
        let asked = at.asked();
        assert_eq!(asked.len(), 1);
        let expected = [
            ("grant_type", "refresh_token"),
            ("refresh_token", &at.key("renewal")),
            ("client_id", &at.own("app")),
            ("resource", &at.here),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(form(&asked[0]), expected.into());
    }
}

#[tokio::test]
async fn a_server_that_is_down_doesnt_end_a_login() {
    let at = MadeUp::start().await;
    let mut now = sign_in(&at).await;
    for (status, page, wrong) in [
        (500, "{\"error\":\"invalid_grant\"}", Wrong::NoAnswer),
        (503, "<p>Maintenance", Wrong::NoAnswer),
        (429, "{\"error\":\"invalid_grant\"}", Wrong::NoAnswer),
        (
            400,
            "{\"error\":\"temporarily_unavailable\"}",
            Wrong::NoAnswer,
        ),
        (400, "{\"error\":\"server_error\"}", Wrong::NoAnswer),
        (400, "{\"error\":\"invalid_grant\"}", Wrong::Ended),
        (200, "{\"error\":\"bad_refresh_token\"}", Wrong::Ended),
        (400, "{\"error\":\"unauthorized_client\"}", Wrong::Ended),
        (403, "<p>No", Wrong::Ended),
        (
            400,
            "{\"access_token\":\"x\",\"token_type\":\"Bearer\"}",
            Wrong::Ended,
        ),
        (
            200,
            "{\"access_token\":\"x\",\"token_type\":\"Bearer\",\"error\":\"invalid_grant\"}",
            Wrong::Ended,
        ),
        (404, "", Wrong::NoAnswer),
        (307, "", Wrong::NoAnswer),
        (200, "<p>Hello", Wrong::NoAnswer),
        (200, "[]", Wrong::NoAnswer),
        (200, "{\"ok\":false}", Wrong::Ended),
        (404, "{\"error\":\"invalid_grant\"}", Wrong::Ended),
        (400, "", Wrong::Ended),
        (401, "", Wrong::Ended),
        (
            200,
            "{\"error\":\"temporarily_unavailable\"}",
            Wrong::NoAnswer,
        ),
        (200, "{\"error\":\"server_error\"}", Wrong::NoAnswer),
        (200, "{\"error\":\"internal_error\"}", Wrong::NoAnswer),
        (200, "{\"error\":\"fatal_error\"}", Wrong::NoAnswer),
        (200, "{\"error\":\"service_unavailable\"}", Wrong::NoAnswer),
        (200, "{\"error\":\"ratelimited\"}", Wrong::NoAnswer),
        (401, "{\"error\":\"invalid_client\"}", Wrong::ClientId),
        (400, "{\"error\":\"invalid_client\"}", Wrong::ClientId),
    ] {
        at.answers("/token", status, page);
        for registered in [false, true] {
            now.client.registered = registered;
            let found = renew(&at.clients, &at.server(), &now).await.unwrap_err();
            let can_register_again = registered && wrong == Wrong::ClientId;
            let expected = if can_register_again {
                &Wrong::Ended
            } else {
                &wrong
            };
            assert_eq!(&found, expected, "{status} {page}");
        }
    }
    at.asked();
    now.tokens.refresh = None;
    let found = renew(&at.clients, &at.server(), &now).await;
    assert_eq!(found.unwrap_err(), Wrong::Ended);
    assert!(at.asked().is_empty());
}

#[tokio::test]
async fn a_renewal_finds_where_the_same_sign_in_moved() {
    let at = MadeUp::start().await;
    let old = sign_in(&at).await;
    let location = at.url("/redirected");
    let mut about = at.about_sign_in();
    about["token_endpoint"] = at.url("/moved").into();
    about["scopes_supported"] = json!(["openid"]);
    at.says(OAUTH, &about);
    at.says("/moved", &tokens(&at));
    for status in [404, 405, 410, 301, 307, 308] {
        at.answers_with("/token", status, &[(LOCATION, &location)], "");
        let mut now = old.clone();
        for first_asked in ["/token", "/moved"] {
            let renewed = renew(&at.clients, &at.server(), &now).await.unwrap();
            renewed.replaces_the_old_in(&mut now);
            let looked_at = at.looked_at();
            assert_eq!(looked_at[0], first_asked, "{status}");
            assert_eq!(looked_at.last().unwrap(), "/moved", "{status}");
            let asked = looked_at.iter().filter(|path| *path == first_asked);
            assert_eq!(asked.count(), 1, "{status}");
            assert!(!looked_at.contains(&"/redirected".into()), "{status}");
        }
        assert_eq!(now.tokens.access.expose_secret(), at.key("access"));
        let expected = AuthServer {
            token: url(&at.url("/moved")),
            ..old.server.clone()
        };
        assert_eq!(now.server, expected);
    }
}

#[tokio::test]
async fn a_renewal_looks_elsewhere_only_if_the_address_is_wrong() {
    let at = MadeUp::start().await;
    let now = sign_in(&at).await;
    let mut about = at.about_sign_in();
    about["token_endpoint"] = at.url("/moved").into();
    at.says("/moved", &tokens(&at));
    for (status, publishes, expected) in [
        (503, &about, Wrong::NoAnswer),
        (429, &about, Wrong::NoAnswer),
        (200, &about, Wrong::NoAnswer),
        (400, &about, Wrong::Ended),
        (404, &at.about_sign_in(), Wrong::NoAnswer),
        (404, &json!({}), Wrong::NoAnswer),
    ] {
        at.says(OAUTH, publishes);
        at.answers("/token", status, "");
        at.asked();
        let renewed = renew(&at.clients, &at.server(), &now).await;
        assert_eq!(renewed.unwrap_err(), expected, "{status}");
        let looked_at = at.looked_at();
        let asked = looked_at.iter().filter(|path| *path == "/token");
        assert_eq!(asked.count(), 1, "{status}");
        assert!(!looked_at.contains(&"/moved".into()), "{status}");
        assert_eq!(looked_at.len() > 1, status == 404, "{looked_at:?}");
    }
}

#[tokio::test]
async fn another_sign_in_server_never_gets_the_old_ones_renewal() {
    let at = MadeUp::start().await;
    let now = sign_in(&at).await;
    at.answers("/token", 404, "");
    let mut server = at.about_server();
    server["authorization_servers"] = json!([at.url("/other")]);
    at.says(&at.about(), &server);
    let mut other = at.about_sign_in();
    other["issuer"] = at.url("/other").into();
    for token in ["/other/token", "/token"] {
        other["token_endpoint"] = at.url(token).into();
        at.says(&format!("{OAUTH}/other"), &other);
        at.says("/other/token", &tokens(&at));
        at.asked();
        let renewed = renew(&at.clients, &at.server(), &now).await;
        assert_eq!(renewed.unwrap_err(), Wrong::Ended, "{token}");
        let sent = at.asked().into_iter();
        let sent: Vec<_> = sent
            .filter(|asked| asked.body.contains(&at.key("renewal")))
            .map(|asked| asked.path)
            .collect();
        assert_eq!(sent, ["/token"]);
    }
}

#[tokio::test]
async fn a_saved_sign_in_is_whole_and_says_no_secrets() {
    let at = MadeUp::start().await;
    let mut now = sign_in(&at).await;
    now.client.secret = Some(at.key("secret").into());
    let saved = serde_json::to_string(&now).unwrap();
    let back: SignIn = serde_json::from_str(&saved).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), saved);
    assert_eq!((&back.server, &back.account), (&now.server, &now.account));
    assert_eq!(back.tokens.ends_at, now.tokens.ends_at);
    assert_eq!(back.tokens.access.expose_secret(), at.key("old"));
    assert_eq!(
        back.tokens.refresh.as_ref().unwrap().expose_secret(),
        at.key("renewal")
    );
    assert_eq!(
        back.client.secret.as_ref().unwrap().expose_secret(),
        at.key("secret")
    );
    assert_eq!(format!("{back:?}").matches("made-up-key").count(), 0);
}

#[tokio::test]
async fn what_an_older_sign_in_asked_for_counts_as_given() {
    let at = MadeUp::start().await;
    let mut saved = serde_json::to_value(sign_in(&at).await).unwrap();
    let asked = saved["asked"].as_object_mut().unwrap();
    asked.remove("untried").unwrap();
    let server = saved["server"].as_object_mut().unwrap();
    server.remove("answered_at_home").unwrap();
    let read: SignIn = serde_json::from_value(saved).unwrap();
    assert_eq!(read.asked.more, ["send"]);
    assert_eq!(read.asked.untried, [""; 0]);
    assert!(!read.server.answered_at_home);
}
