use super::{made_up::*, *};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::sleep,
};

fn with(mut page: Value, name: &str, value: Value) -> Value {
    page[name] = value;
    page
}

fn without(mut page: Value, name: &str) -> Value {
    page.as_object_mut().unwrap().remove(name);
    page
}

#[track_caller]
fn assert_unusable(found: Result<Option<AuthServer>, Wrong>, why: &str) {
    assert!(matches!(found, Err(Wrong::Unusable(_))), "{why}: {found:?}");
}

#[tokio::test]
async fn the_servers_information_is_looked_for_in_order() {
    let at = MadeUp::start().await;
    at.forget_everything();
    at.challenges(&["Bearer resource_metadata=\"/about\""]);
    assert_eq!(at.discover().await, Ok(None));
    let places = ["/about".to_owned(), at.about(), ABOUT_SERVER.to_owned()];
    assert_eq!(at.looked_at()[1..4], places);

    for place in places.iter().rev() {
        at.says(OAUTH, &at.about_sign_in());
        at.says(
            place,
            &with(at.about_server(), "scopes_supported", json!([place])),
        );
        assert_eq!(at.found().await.scopes, [place.as_str()]);
    }
    for no_information in ["<p>Hello", "[]", "{}", "{\"name\":\"made up\"}"] {
        at.answers("/about", 200, no_information);
        assert_eq!(
            at.found().await.scopes,
            [places[1].as_str()],
            "{no_information}"
        );
    }
}

#[tokio::test]
async fn the_sign_in_servers_information_is_looked_for_in_order() {
    let at = MadeUp::start().await;
    for (path, places) in [
        ("", vec![OAUTH.to_owned(), OPENID.to_owned()]),
        ("/", vec![OAUTH.to_owned(), OPENID.to_owned()]),
        (
            "/team/a",
            vec![
                format!("{OAUTH}/team/a"),
                format!("{OPENID}/team/a"),
                format!("/team/a{OPENID}"),
            ],
        ),
        (
            "//evil.example",
            vec![
                format!("{OAUTH}//evil.example"),
                format!("{OPENID}//evil.example"),
                format!("//evil.example{OPENID}"),
            ],
        ),
        (
            "/team/",
            vec![
                format!("{OAUTH}/team"),
                format!("{OPENID}/team"),
                format!("/team{OPENID}"),
            ],
        ),
    ] {
        at.be_usual();
        at.is_gone(OAUTH);
        let issuer = at.url(path);
        let about = with(at.about_server(), "authorization_servers", json!([issuer]));
        at.says(&at.about(), &about);
        assert_unusable(at.discover().await, "none of them is there");
        assert_eq!(at.looked_at()[2..], places);
        for place in places.iter().rev() {
            let page = with(at.about_sign_in(), "issuer", json!(issuer));
            at.says(place, &with(page, "token_endpoint", json!(at.url(place))));
            let found = at.found().await;
            assert_eq!(found.token.as_str(), at.url(place));
            assert_eq!(found.issuer, issuer);
        }
    }
}

#[tokio::test]
async fn a_server_can_say_it_in_every_allowed_way() {
    let at = MadeUp::start().await;
    at.is_gone(&at.about());
    let here = at.here.clone();
    at.says("/a,b", &at.about_server());
    for challenges in [
        vec![format!("Bearer resource_metadata=\"{here}/a,b\", scope=\"one two\"")],
        vec!["bearer SCOPE = \"one two\" ,resource_metadata=\"/a,b\"".to_string()],
        vec!["Basic realm=\"x\"".into(), "Bearer resource_metadata=\"a,b\", scope=\"one two\"".into()],
        vec!["Basic realm=\"a, scope=b\", Bearer scope=\"one two\", resource_metadata=\"/a,b\", DPoP scope=\"no\"".into()],
        vec!["Bearer error_description=\"5\\\" wide, scope=no\", scope=\"o\\ne two\", resource_metadata=\"/a,b\"".into()],
        vec!["Negotiate".into(), "Bearer , realm=, scope=\"one two\", resource_metadata=\"/a,b\"".into()],
        vec!["Bearer resource_metadata=\"/a,b\"".into(), "Bearer scope=\"one two\"".into()],
    ] {
        let lines: Vec<_> = challenges.iter().map(String::as_str).collect();
        at.challenges(&lines);
        assert_eq!(at.found().await.scopes, ["one", "two"], "{challenges:?}");
    }
    at.challenges(&["Bearer scope=one, resource_metadata=\"/a,b\""]);
    assert_eq!(at.found().await.scopes, ["one"]);
    at.challenges(&["Bearer scope=\"\", resource_metadata=\"/a,b\""]);
    assert_eq!(at.found().await.scopes, [""; 0]);
    for nothing_said in [
        "Basic resource_metadata=\"/a,b\"",
        "Bearer resource_metadata=\"/a,b",
        "Bearer error=\"resource_metadata=/a,b\"",
        "Bearer, Negotiate, resource_metadata=\"/a,b\"",
        "",
    ] {
        at.challenges(&[nothing_said]);
        at.asked();
        let _ = at.discover().await;
        assert!(!at.looked_at().contains(&"/a,b".into()), "{nothing_said}");
    }
}

#[tokio::test]
async fn what_the_information_says_is_kept() {
    let at = MadeUp::start().await;
    let plain = at.found().await;
    let expected = AuthServer {
        issuer: at.here.clone(),
        authorize: url(&at.url("/authorize")),
        token: url(&at.url("/token")),
        register: Some(url(&at.url("/register"))),
        userinfo: None,
        resource: at.url(&at.mcp),
        scopes: vec![at.own("read"), at.own("send")],
        also: vec![],
        help: None,
        sends_issuer: false,
        prompts: vec![],
        needs_secret: false,
        secret_in: SecretIn::Header,
        answered_at_home: false,
        only_pairwise: false,
    };
    assert_eq!(plain, expected);

    let mut page = without(at.about_sign_in(), "registration_endpoint");
    for (name, value) in [
        ("userinfo_endpoint", json!(at.url("/who"))),
        (
            "scopes_supported",
            json!(["email", "offline_access", "openid", "admin"]),
        ),
        ("service_documentation", json!(at.url("/help"))),
        (
            "authorization_response_iss_parameter_supported",
            json!(true),
        ),
        ("prompt_values_supported", json!(["none", "select_account"])),
        (
            "token_endpoint_auth_methods_supported",
            json!(["client_secret_post"]),
        ),
    ] {
        page[name] = value;
    }
    at.says(OAUTH, &page);
    let expected = AuthServer {
        register: None,
        userinfo: Some(url(&at.url("/who"))),
        also: ["openid", "email", "offline_access"].map(Into::into).into(),
        help: Some(url(&at.url("/help"))),
        sends_issuer: true,
        prompts: vec!["select_account".into()],
        needs_secret: true,
        secret_in: SecretIn::Form,
        ..expected
    };
    assert_eq!(at.found().await, expected);
}

#[tokio::test]
async fn a_secret_goes_where_the_server_wants_it() {
    let at = MadeUp::start().await;
    for (ways, needs_secret, secret_in) in [
        (
            json!(["client_secret_post", "client_secret_basic"]),
            true,
            SecretIn::Either,
        ),
        (json!(["client_secret_basic"]), true, SecretIn::Header),
        (json!(["none", "client_secret_post"]), false, SecretIn::Form),
        (json!(["private_key_jwt"]), true, SecretIn::Header),
    ] {
        let page = with(
            at.about_sign_in(),
            "token_endpoint_auth_methods_supported",
            ways,
        );
        at.says(OAUTH, &page);
        let found = at.found().await;
        assert_eq!(
            (found.needs_secret, found.secret_in),
            (needs_secret, secret_in),
            "{page}"
        );
    }
}

#[tokio::test]
async fn numbers_are_for_one_client_id_only_if_the_server_has_no_others() {
    let at = MadeUp::start().await;
    for (kinds, only_pairwise) in [
        (json!(["pairwise"]), true),
        (json!(["pairwise", "public"]), false),
        (json!(["public"]), false),
        (json!([]), false),
        (json!(null), false),
    ] {
        let page = with(at.about_sign_in(), "subject_types_supported", kinds);
        at.says(OAUTH, &page);
        assert_eq!(at.found().await.only_pairwise, only_pairwise, "{page}");
    }
}

#[tokio::test]
async fn only_openid_knows_an_email_address() {
    let at = MadeUp::start().await;
    let page = with(
        at.about_sign_in(),
        "scopes_supported",
        json!(["email", "offline_access"]),
    );
    at.says(OAUTH, &page);
    assert_eq!(at.found().await.also, ["offline_access"]);
}

#[tokio::test]
async fn the_page_is_told_what_to_ask_the_person() {
    let at = MadeUp::start().await;
    for (prompts, scopes, asked) in [
        (
            json!(["select_account", "consent"]),
            json!(["offline_access"]),
            vec!["select_account", "consent"],
        ),
        (
            json!(["select_account", "consent"]),
            json!(["openid"]),
            vec!["select_account"],
        ),
        (json!(["login"]), json!(["offline_access"]), vec![]),
        (json!(null), json!(["offline_access"]), vec!["consent"]),
        (json!(null), json!(null), vec![]),
    ] {
        let page = with(at.about_sign_in(), "prompt_values_supported", prompts);
        at.says(OAUTH, &with(page, "scopes_supported", scopes));
        assert_eq!(at.found().await.prompts, asked);
    }
}

#[tokio::test]
async fn help_opens_only_where_a_sign_in_page_may() {
    let at = MadeUp::start().await;
    let about = at.about();
    for (of_sign_in, of_server, help) in [
        (
            json!("https://203.0.113.1/a"),
            json!("https://203.0.113.1/b"),
            Some("https://203.0.113.1/a"),
        ),
        (
            json!(null),
            json!("https://203.0.113.1/b"),
            Some("https://203.0.113.1/b"),
        ),
        (
            json!("javascript:alert(1)"),
            json!("https://203.0.113.1/b"),
            Some("https://203.0.113.1/b"),
        ),
        (
            json!("http://example.com/a"),
            json!("file:///etc/passwd"),
            None,
        ),
        (
            json!("https://nowhere.invalid/a"),
            json!("https://203.0.113.1/b"),
            Some("https://203.0.113.1/b"),
        ),
        (json!(null), json!("https://nowhere.invalid/b"), None),
    ] {
        at.says(
            OAUTH,
            &with(at.about_sign_in(), "service_documentation", of_sign_in),
        );
        at.says(
            &about,
            &with(at.about_server(), "resource_documentation", of_server),
        );
        assert_eq!(at.found().await.help.as_ref().map(Url::as_str), help);
    }
}

#[tokio::test]
async fn only_a_server_that_says_so_has_a_sign_in() {
    let at = MadeUp::start().await;
    let about = at.about();
    at.answers(&at.mcp, 200, "{}");
    assert_eq!(
        at.found().await.issuer,
        at.here,
        "its tools are listed to anyone"
    );

    at.is_gone(&about);
    assert_eq!(
        at.discover().await,
        Ok(None),
        "the other pages of this host have a sign-in"
    );
    at.answers(&at.mcp, 403, "");
    assert_eq!(at.discover().await, Ok(None), "it refuses everybody");
    at.challenges(&["Bearer"]);
    let found = at.found().await;
    assert_eq!(found.issuer, at.here, "the sign-in of older servers");
    assert_eq!(found.scopes, [""; 0]);
    at.says(OAUTH, &without(at.about_sign_in(), "issuer"));
    assert_unusable(at.discover().await, "it doesn't say whose sign-in it is");

    at.is_gone(OAUTH);
    assert_eq!(at.discover().await, Ok(None), "it needs a key");
    for greeting in ["<p>Hello", "[]", "{\"message\":\"Hello\"}"] {
        for path in [&about, ABOUT_SERVER, OAUTH, OPENID] {
            at.answers(path, 200, greeting);
        }
        assert_eq!(at.discover().await, Ok(None), "{greeting}");
    }

    at.says(&about, &without(at.about_server(), "authorization_servers"));
    at.says(OAUTH, &at.about_sign_in());
    assert_eq!(at.found().await.scopes, [at.own("read"), at.own("send")]);
}

#[tokio::test]
async fn it_asks_for_something_that_needs_access() {
    let at = MadeUp::start().await;
    at.found().await;
    let asked = at.asked().remove(0);
    let question: Value = serde_json::from_str(&asked.body).unwrap();
    assert_eq!(
        (asked.path.as_str(), &question["method"]),
        (at.mcp.as_str(), &json!("tools/list"))
    );
    assert_eq!(
        asked.headers["accept"],
        "application/json, text/event-stream"
    );
    assert!(!asked.headers.contains_key("authorization"));
}

#[tokio::test]
async fn a_missing_answer_is_not_a_missing_sign_in() {
    let at = MadeUp::start().await;
    let about = at.about();
    for path in [&at.mcp, &about, OAUTH] {
        for status in [408, 425, 429, 500, 503] {
            at.be_usual();
            at.answers(path, status, "{}");
            assert_eq!(at.discover().await, Err(Wrong::NoAnswer), "{path} {status}");
        }
    }
    for status in [400, 403, 410, 201] {
        at.be_usual();
        at.answers(&at.mcp, status, "");
        assert_eq!(at.found().await.issuer, at.here);
        at.answers(OAUTH, status, &at.about_sign_in().to_string());
        assert_unusable(at.discover().await, "that's no answer with information");
    }

    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = format!("http://localhost:{}", closed.local_addr().unwrap().port());
    drop(closed);
    let server = url(&gone);
    assert_eq!(discover(&at.clients, &server).await, Err(Wrong::NoAnswer));
    at.be_usual();
    at.says(
        &about,
        &with(
            at.about_server(),
            "authorization_servers",
            json!([gone, at.here]),
        ),
    );
    assert_eq!(at.discover().await, Err(Wrong::NoAnswer));

    at.be_usual();
    let page = json!("https://nowhere.invalid/authorize");
    at.says(
        OAUTH,
        &with(at.about_sign_in(), "authorization_endpoint", page),
    );
    at.says(OPENID, &at.about_sign_in());
    assert_eq!(
        at.discover().await,
        Err(Wrong::NoAnswer),
        "the name can't be looked up"
    );
}

async fn breaks_off(answer: String, then: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut caller, _) = listener.accept().await.unwrap();
            let answer = answer.clone();
            tokio::spawn(async move {
                let _ = caller.read(&mut [0; 4096]).await;
                let _ = caller.write_all(answer.as_bytes()).await;
                sleep(then).await;
            });
        }
    });
    format!("http://localhost:{port}/")
}

#[tokio::test]
async fn half_an_answer_is_no_answer() {
    let at = MadeUp::start().await;
    let page = at.about_server().to_string();
    let length = page.len() + 1;
    let half = format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n{page}");
    let half = breaks_off(half, Duration::ZERO).await;
    at.challenges(&[&format!("Bearer resource_metadata=\"{half}\"")]);
    assert_eq!(at.discover().await, Err(Wrong::NoAnswer));
}

#[tokio::test]
async fn a_server_that_stalls_gives_no_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = format!(
        "http://localhost:{}/",
        listener.local_addr().unwrap().port()
    );
    let at = MadeUp::start().await;
    at.challenges(&[&format!("Bearer resource_metadata=\"{silent}\"")]);
    let unfinished = "HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\n{".to_owned();
    let unfinished = breaks_off(unfinished, Duration::from_secs(60)).await;
    let also_at = MadeUp::start().await;
    also_at.challenges(&[&format!("Bearer resource_metadata=\"{unfinished}\"")]);
    let start = Instant::now();
    let silent = url(&silent);
    let answers = tokio::join!(
        discover(&at.clients, &silent),
        at.discover(),
        also_at.discover()
    );
    let none = || Err(Wrong::NoAnswer);
    assert_eq!(answers, (none(), none(), none()));
    assert_eq!(start.elapsed().as_secs(), 10);
}

#[tokio::test]
async fn information_for_another_server_is_refused() {
    let at = MadeUp::start().await;
    let about = at.about();
    for other in [
        at.url(&format!("{}-evil", at.mcp)),
        at.url(&at.mcp.to_uppercase()),
        at.url(&format!("{}/deeper", at.mcp)),
        at.url(&format!("{}#part", at.mcp)),
        at.url("/mc"),
        at.here.replace("http:", "https:"),
        format!("http://localhost{}", at.mcp),
        format!("http://127.0.0.1{}", at.mcp),
        at.here.replace("http://localhost", "https://127.0.0.1"),
        at.here.replace("localhost", "127.0.0.2"),
        format!("https://example.com{}", at.mcp),
        "mcp".into(),
        String::new(),
    ] {
        at.says(&about, &with(at.about_server(), "resource", json!(other)));
        assert_unusable(at.discover().await, &other);
    }
    at.says(&about, &without(at.about_server(), "resource"));
    assert_unusable(at.discover().await, "no resource");
    at.challenges(&["Bearer resource_metadata=\"/about\""]);
    at.says(
        "/about",
        &with(
            at.about_server(),
            "resource",
            json!(format!("https://example.com{}", at.mcp)),
        ),
    );
    at.says(&about, &at.about_server());
    assert_unusable(at.discover().await, "the one it named itself");
}

#[tokio::test]
async fn the_resource_is_used_as_published() {
    let at = MadeUp::start().await;
    let about = at.about();
    let upper = at
        .url(&at.mcp)
        .replace("http://localhost", "HTTP://LocalHost");
    for resource in [
        at.here.clone(),
        at.url("/"),
        at.url(&format!("{}/", at.mcp)),
        upper,
        at.url(&format!("{}?team=a", at.mcp)),
        at.here.replace("localhost", "127.0.0.1"),
        at.url(&at.mcp).replace("localhost", "[::1]"),
    ] {
        at.says(
            &about,
            &with(at.about_server(), "resource", json!(resource)),
        );
        assert_eq!(at.found().await.resource, resource);
    }

    at.is_gone(&about);
    let with_a_key = &format!("{}?key={}", at.mcp, at.key("url"));
    at.answers(with_a_key, 401, "");
    let server = url(&at.url(with_a_key));
    let found = discover(&at.clients, &server).await.unwrap().unwrap();
    assert_eq!(found.resource, at.url(&at.mcp));
    let login = format!("http://{}:{}@", at.own("name"), at.key("password"));
    let server = url(&at.url(&at.mcp).replace("http://", &login));
    let found = discover(&at.clients, &server).await.unwrap().unwrap();
    assert_eq!(found.resource, at.url(&at.mcp));
}

#[tokio::test]
async fn a_sign_in_that_cant_be_trusted_is_refused() {
    let at = MadeUp::start().await;
    let usual = at.about_sign_in();
    for (name, wrong) in [
        ("issuer", json!("https://example.com")),
        ("issuer", json!(at.here.to_uppercase())),
        ("issuer", json!(at.url("/team"))),
        ("issuer", json!(null)),
        ("code_challenge_methods_supported", json!(["plain"])),
        ("code_challenge_methods_supported", json!(null)),
        ("response_types_supported", json!(["token"])),
        ("authorization_endpoint", json!("javascript:alert(1)//")),
        ("authorization_endpoint", json!("file:///etc/passwd")),
        (
            "authorization_endpoint",
            json!("http://example.com/authorize"),
        ),
        ("authorization_endpoint", json!("/authorize")),
        ("authorization_endpoint", json!(null)),
        ("token_endpoint", json!("http://example.com/token")),
        ("token_endpoint", json!("https://169.254.169.254/token")),
        ("token_endpoint", json!(null)),
        (
            "registration_endpoint",
            json!("http://example.com/register"),
        ),
        ("userinfo_endpoint", json!("http://example.com/who")),
    ] {
        let page = with(usual.clone(), name, wrong);
        at.says(OAUTH, &page);
        assert_unusable(at.discover().await, &page.to_string());
    }
    at.says(OPENID, &usual);
    assert_eq!(
        at.found().await.issuer,
        at.here,
        "the other place has a good one"
    );
}

#[tokio::test]
async fn the_reason_is_named_when_a_stolen_code_could_be_used() {
    let at = MadeUp::start().await;
    let page = without(at.about_sign_in(), "code_challenge_methods_supported");
    at.says(OAUTH, &page);
    let Err(Wrong::Unusable(why)) = at.discover().await else {
        panic!("it was accepted");
    };
    assert!(why.contains("PKCE"), "{why}");
}

#[tokio::test]
async fn only_a_host_may_end_with_a_slash_or_not() {
    let at = MadeUp::start().await;
    let about = at.about();
    for (asked_for, said, same) in [
        ("", "/", true),
        ("/", "", true),
        ("/team", "/team/", false),
        ("/team/", "/team", false),
        ("/team", "/%74eam", false),
    ] {
        let servers = json!([at.url(asked_for)]);
        at.says(
            &about,
            &with(at.about_server(), "authorization_servers", servers),
        );
        let place = format!("{OAUTH}{}", asked_for.trim_end_matches('/'));
        at.says(
            &place,
            &with(at.about_sign_in(), "issuer", json!(at.url(said))),
        );
        let found = at.discover().await;
        assert_eq!(found.is_ok(), same, "{asked_for} {said}");
        if let Ok(found) = found {
            assert_eq!(
                found.unwrap().issuer,
                at.url(said),
                "the one to compare with later"
            );
        }
    }
}

#[tokio::test]
async fn a_sign_in_server_may_call_this_computer_by_another_name() {
    let at = MadeUp::start().await;
    let about = at.about();
    let [number, longer_number, other_port, other_number, elsewhere] = [
        at.here.replace("localhost", "127.0.0.1"),
        at.here.replace("localhost", "[::1]"),
        "http://127.0.0.1".to_owned(),
        at.here.replace("localhost", "127.0.0.2"),
        at.here.replace("localhost", "example.com"),
    ];
    for (asked_for, said, same) in [
        ("", number.clone(), true),
        ("", format!("{number}/"), true),
        ("/team", format!("{longer_number}/team"), true),
        ("/team", format!("{number}/team/"), false),
        ("/team", format!("{number}/other"), false),
        ("", format!("{number}/?team"), false),
        ("", number.replace("http:", "https:"), false),
        ("", other_port, false),
        ("", other_number, false),
        ("", elsewhere, false),
    ] {
        let servers = json!([at.url(asked_for)]);
        at.says(
            &about,
            &with(at.about_server(), "authorization_servers", servers),
        );
        let place = format!("{OAUTH}{asked_for}");
        at.says(&place, &with(at.about_sign_in(), "issuer", json!(said)));
        let found = at.discover().await;
        assert_eq!(found.is_ok(), same, "{asked_for} {said}: {found:?}");
        if let Ok(found) = found {
            assert_eq!(found.unwrap().issuer, said, "the one to compare with later");
        }
    }
}

#[tokio::test]
async fn nothing_is_asked_where_the_server_may_not_lead() {
    let at = MadeUp::start().await;
    let about = at.about();
    for issuer in [
        "http://example.com",
        "https://169.254.169.254",
        "ftp://localhost",
        "nonsense",
    ] {
        at.says(
            &about,
            &with(at.about_server(), "authorization_servers", json!([issuer])),
        );
        assert_unusable(at.discover().await, issuer);
    }
    for suffix in ["?team=a", "#team"] {
        let issuer = at.url(suffix);
        at.says(
            &about,
            &with(at.about_server(), "authorization_servers", json!([issuer])),
        );
        at.says(OAUTH, &with(at.about_sign_in(), "issuer", json!(issuer)));
        assert_unusable(at.discover().await, &issuer);
    }
    at.be_usual();
    at.challenges(&["Bearer resource_metadata=\"http://example.com/about\""]);
    assert_unusable(at.discover().await, "the address in the header");
}

#[tokio::test]
async fn the_first_sign_in_server_that_works_is_used() {
    let at = MadeUp::start().await;
    let about = at.about();
    let (gone, good) = (at.url("/gone"), at.url("/good"));
    let servers = json!([gone, good, at.here]);
    at.says(
        &about,
        &with(at.about_server(), "authorization_servers", servers),
    );
    at.says(
        &format!("{OAUTH}/good"),
        &with(at.about_sign_in(), "issuer", json!(good)),
    );
    assert_eq!(at.found().await.issuer, good);

    at.says(
        &about,
        &with(at.about_server(), "authorization_servers", json!([gone])),
    );
    assert_unusable(
        at.discover().await,
        "the host's own sign-in isn't the one it named",
    );
}

#[tokio::test]
async fn a_server_cant_have_the_proxy_ask_everywhere() {
    let at = MadeUp::start().await;
    let name = |number| at.url(&format!("/{number}"));
    for (last, is_asked) in [(9, true), (10, false)] {
        let servers: Vec<_> = (0..1000).map(name).collect();
        at.says(
            &at.about(),
            &with(at.about_server(), "authorization_servers", json!(servers)),
        );
        at.says(
            &format!("{OAUTH}/{last}"),
            &with(at.about_sign_in(), "issuer", json!(name(last))),
        );
        assert_eq!(at.discover().await.is_ok(), is_asked, "{last}");
        at.is_gone(&format!("{OAUTH}/{last}"));
    }
}

#[tokio::test]
async fn huge_and_moved_information_is_not_used() {
    let at = MadeUp::start().await;
    let size = 1024 * 1024;
    let padded = |more: usize| {
        let page = at.about_sign_in().to_string();
        let padding = " ".repeat(size + more - page.len());
        page + &padding
    };
    at.answers(OAUTH, 200, &padded(0));
    assert_eq!(at.found().await.issuer, at.here);
    at.answers(OAUTH, 200, &padded(1));
    assert_unusable(at.discover().await, "too long");

    let moved = [(axum::http::header::LOCATION, "/moved")];
    at.answers_with(OAUTH, 307, &moved, "");
    at.says("/moved", &at.about_sign_in());
    assert_unusable(at.discover().await, "moved");
}
