//! The dashboard's password and its sessions, used as the dashboard's pages use them.

mod common;

use axum::{
    Router,
    http::{HeaderMap, header::HOST},
};
use common::*;
use serde_json::{Value, json};
use std::{collections::HashSet, process::Command, thread};
use tokio::{net::TcpListener, sync::mpsc};

const DAY: i64 = 24 * 60 * 60;

async fn start() -> Proxy {
    Proxy::start_with(&json!({ "logins": [], "profiles": [] })).await
}

async fn state(proxy: &Proxy) -> Value {
    let reply = proxy.api("GET", "/api/state", &Value::Null).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    reply.message["state"].clone()
}

/// The status and the sentence of an attempt that has to be refused.
fn refusal(attempt: Result<Session, Reply>) -> (u16, String) {
    let reply = attempt.err().expect("it wasn't refused");
    let sentence = reply.message["error"].as_str().unwrap().to_owned();
    assert!(!reply.text.contains(PASSWORD), "{reply:?}");
    (reply.status.as_u16(), sentence)
}

/// How a text looks where bytes are shown as hex.
fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test]
async fn a_code_works_once() {
    let proxy = start().await;
    let code = proxy.code();
    assert_eq!(code.len(), 20, "{code}");
    assert_eq!(state(&proxy).await, "first_visit");
    assert_eq!(refusal(proxy.sign_in(PASSWORD).await).0, 403);

    let last = if code.ends_with('a') { "b" } else { "a" };
    for wrong in [
        "",
        "a wrong code",
        "\0",
        &code[1..],
        &(code[..19].to_owned() + last),
    ] {
        assert_eq!(refusal(proxy.set_password(wrong, PASSWORD).await).0, 403);
    }
    // These don't use it up. What counts is characters, not bytes.
    for short in ["", "1234567", "äöüäöüä"] {
        assert_eq!(refusal(proxy.set_password(&code, short).await).0, 422);
    }
    assert_eq!(state(&proxy).await, "first_visit");

    let me = proxy.set_password(&code, "äöüäöüäö").await.unwrap();
    assert!(me.works().await);
    assert_eq!(state(&proxy).await, "signed_out");
    let again = proxy.set_password(&code, PASSWORD).await;
    assert_eq!(refusal(again).0, 403);
    assert!(proxy.sign_in("äöüäöüäö").await.is_ok());
}

#[tokio::test]
async fn a_code_works_once_even_at_the_same_time() {
    let proxy = start().await;
    let code = proxy.code();
    let passwords: Vec<_> = (0..20).map(|at| format!("{PASSWORD}{at}")).collect();
    let attempts = passwords
        .iter()
        .map(|password| proxy.set_password(&code, password));
    let done = futures_util::future::join_all(attempts).await;

    let mut won = Vec::new();
    for (attempt, password) in done.into_iter().zip(&passwords) {
        match attempt {
            Ok(session) => won.push((session, password)),
            refused => assert_eq!(refusal(refused).0, 403),
        }
    }
    assert_eq!(won.len(), 1);
    assert!(won[0].0.works().await);
    assert!(proxy.sign_in(won[0].1).await.is_ok());
}

#[tokio::test]
async fn a_restart_makes_a_new_code() {
    let mut proxy = start().await;
    let old = proxy.code();
    proxy.restart().await;
    let new = proxy.code();
    assert_ne!(old, new);
    let (status, sentence) = refusal(proxy.set_password(&old, PASSWORD).await);
    assert_eq!(status, 403);
    assert!(sentence.contains("start the app again"), "{sentence}");
    let me = proxy.set_password(&new, PASSWORD).await.unwrap();

    proxy.restart().await;
    assert_eq!(proxy.code(), new, "it logged another code");
    assert_eq!(state(&proxy).await, "signed_out");
    assert!(me.works().await);
}

#[tokio::test]
async fn only_the_password_opens_it() {
    let proxy = start().await;
    proxy.signed_in().await;
    let mut random = random();
    let letters: Vec<_> = PASSWORD.chars().collect();
    for _ in 0..50 {
        let guess = loop {
            let mut guess = letters.clone();
            let at = random.usize(..guess.len());
            match random.u8(..4) {
                0 => guess[at] = random.alphanumeric(),
                1 => guess.insert(at, random.alphanumeric()),
                2 => _ = guess.remove(at),
                _ => guess.truncate(at),
            }
            if guess != letters {
                break String::from_iter(guess);
            }
        };
        proxy.wait(60);
        assert_eq!(refusal(proxy.sign_in(&guess).await).0, 403, "{guess}");
    }
    proxy.wait(60);
    assert!(proxy.sign_in(PASSWORD).await.unwrap().works().await);
}

#[tokio::test]
async fn guessing_is_slowed_down() {
    let proxy = start().await;
    let me = proxy.signed_in().await;
    // The minute starts with the first wrong one, not with the backend.
    proxy.wait(100);
    // Signing in with the right one doesn't count.
    for _ in 0..6 {
        proxy.sign_in(PASSWORD).await.unwrap();
    }
    // At once, so none can slip through while another is still being checked.
    let guesses = (0..20).map(|_| proxy.sign_in("wrong"));
    let mut refused: Vec<_> = futures_util::future::join_all(guesses)
        .await
        .into_iter()
        .map(|guess| refusal(guess).0)
        .collect();
    refused.sort_unstable();
    assert_eq!(refused, [vec![403; 5], vec![429; 15]].concat());

    assert_eq!(refusal(proxy.sign_in(PASSWORD).await).0, 429);
    assert!(me.works().await);
    proxy.wait(50);
    assert_eq!(refusal(proxy.sign_in(PASSWORD).await).0, 429);
    proxy.wait(10);
    assert!(proxy.sign_in(PASSWORD).await.is_ok());

    // A computer's clock can be wrong when it starts, and set back later. Nobody has to wait for the wrong time.
    for _ in 0..5 {
        assert_eq!(refusal(proxy.sign_in("wrong").await).0, 403);
    }
    assert_eq!(refusal(proxy.sign_in(PASSWORD).await).0, 429);
    proxy.wait(-DAY);
    assert!(proxy.sign_in(PASSWORD).await.is_ok());
}

#[tokio::test]
async fn a_session_ends() {
    let mut proxy = start().await;
    let me = proxy.signed_in().await;
    let other = proxy.sign_in(PASSWORD).await.unwrap();
    assert_ne!(me.secret, other.secret);
    assert!(me.works().await && other.works().await);

    let done = other.sign_out().await;
    assert_eq!(done.status, 204, "{done:?}");
    assert!(!other.works().await);
    assert_eq!(other.sign_out().await.status, 401);

    let mut random = random();
    for at in 0..me.secret.len() {
        let mut changed = me.clone();
        let old = changed.secret[at..=at].to_owned();
        let new = loop {
            let letter = random.alphanumeric().to_string();
            if letter != old {
                break letter;
            }
        };
        changed.secret.replace_range(at..=at, &new);
        assert!(!changed.works().await, "{old} became {new} at {at}");
    }
    assert!(me.works().await);

    let unused = proxy.sign_in(PASSWORD).await.unwrap();
    for _ in 0..2 {
        proxy.wait(29 * DAY);
        assert!(me.works().await);
    }
    assert!(!unused.works().await);
    proxy.wait(30 * DAY);
    assert!(!me.works().await);

    // It's also gone from the database, once the daily cleaning has run.
    let new = proxy.sign_in(PASSWORD).await.unwrap();
    proxy.restart().await;
    wait_for("The cleaning", async || {
        let stored = proxy.stored();
        let sessions = stored.split_once("COPY public.sessions ").unwrap().1;
        let rows = sessions.split_once("\\.").unwrap().0.lines().count() - 1;
        (rows == 1).then_some(())
    })
    .await;
    assert!(new.works().await);
}

#[tokio::test]
async fn every_other_request_needs_it() {
    let proxy = start().await;
    let me = proxy.signed_in().await;
    let mut wrong = proxy.sign_in(PASSWORD).await.unwrap();
    wrong.secret.clear();
    let printed = Command::new(env!("CARGO_BIN_EXE_openapi"))
        .output()
        .unwrap();
    let description: Value = serde_json::from_slice(&printed.stdout).unwrap();

    let mut open = HashSet::new();
    for (path, methods) in description["paths"].as_object().unwrap() {
        for method in methods.as_object().unwrap().keys() {
            let method = method.to_uppercase();
            let request = format!("{method} {path}");
            let refused = proxy.api(&method, path, &Value::Null).await;
            if refused.status != 401 {
                open.insert(request);
                continue;
            }
            assert!(
                refused.message["error"].is_string(),
                "{request}: {refused:?}"
            );
            let refused = wrong.api(&method, path, &Value::Null).await;
            assert_eq!(refused.status, 401, "{request} with an empty secret");
            let refused = me.api_with_cookie(&method, path, &Value::Null).await;
            assert_eq!(refused.status, 401, "{request} with a cookie");
            // Signing out is the one that would end this.
            if request != "DELETE /api/session" {
                let reply = me.api(&method, path, &Value::Null).await;
                assert_ne!(reply.status, 401, "{request}: {reply:?}");
            }
        }
    }
    let expected = ["GET /api/state", "POST /api/password", "POST /api/session"];
    assert_eq!(open, expected.map(String::from).into());
    let state = me.api_with_cookie("GET", "/api/state", &Value::Null).await;
    assert_eq!(state.message["state"], "signed_out");
    assert!(me.works().await);
}

/// Browsers send some things to every port of `localhost`, such as cookies. A program there can use what it gets.
#[tokio::test(flavor = "multi_thread")]
async fn another_program_on_localhost_gets_nothing_that_opens_it() {
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, mut told) = mpsc::unbounded_channel();
    let program = Router::new().fallback(async move |sent: HeaderMap| {
        tell.send(sent).unwrap();
        "Another program"
    });
    tokio::spawn(axum::serve(listener, program).into_future());
    me.go(&format!("http://localhost:{port}/"));
    me.see("Another program");
    let mut sent = told.recv().await.unwrap();
    sent.remove(HOST);

    let ask = async |path: &str| {
        let url = format!("{}/api/{path}", proxy.dashboard());
        let request = reqwest::Client::new().get(url).headers(sent.clone());
        request.send().await.unwrap()
    };
    assert_eq!(ask("profiles").await.status(), 401, "{sent:?}");
    let state: Value = ask("state").await.json().await.unwrap();
    assert_eq!(state["state"], "signed_out");
    me.go("/");
    me.see("Add server");
}

#[tokio::test]
async fn a_forgotten_password_can_be_set_again() {
    let proxy = Proxy::start_with(&json!({
        "logins": [],
        "profiles": [{ "id": PROFILE, "logins": [], "key": APP_KEY }],
    }))
    .await;
    let old = [
        proxy.signed_in().await,
        proxy.sign_in(PASSWORD).await.unwrap(),
    ];
    let first = proxy.code();

    let code = proxy.reset_password();
    assert_ne!(code, first);
    for session in &old {
        assert!(!session.works().await);
    }
    assert_eq!(state(&proxy).await, "first_visit");
    assert_eq!(refusal(proxy.sign_in(PASSWORD).await).0, 403);
    assert_eq!(refusal(proxy.set_password(&first, PASSWORD).await).0, 403);

    let new = "made-up-password-8";
    let me = proxy.set_password(&code, new).await.unwrap();
    assert!(me.works().await);
    assert!(!old[0].works().await);
    assert_eq!(refusal(proxy.sign_in(PASSWORD).await).0, 403);
    assert!(proxy.sign_in(new).await.is_ok());
    assert_eq!(proxy.tools().await, Vec::<String>::new());
}

/// Signs in with the right password and resets it before the session is stored. Nothing here depends on how long
/// anything takes: a trigger stops the sign-in, and it goes on when the reset is done or waits for it.
///
/// A trigger for each `statement` stops it before it looks at the password again. One for each `row` stops it after that.
async fn sign_in_during_a_reset(each: &str) -> Result<Session, Reply> {
    let proxy = start().await;
    proxy.signed_in().await;
    proxy.sql(&format!(
        "create table go_on ();
         create function stop() returns trigger language plpgsql as $$ begin
           while not exists (select from go_on) loop perform pg_sleep(0.01); end loop;
           return new;
         end $$;
         create trigger stop before insert on sessions for each {each} execute function stop()"
    ));
    let reset = async {
        let stopped = "exists (select from pg_stat_activity
            where query like 'insert into sessions%' and wait_event = 'PgSleep')";
        wait_for("Signing in", async || proxy.holds(stopped).then_some(())).await;
        thread::scope(|scope| {
            let reset = scope.spawn(|| proxy.reset_password());
            let waits = "exists (select from pg_stat_activity
                where query like 'update dashboard%' and wait_event_type = 'Lock')";
            while !reset.is_finished() && !proxy.holds(waits) {}
            proxy.sql("insert into go_on default values");
            reset.join().unwrap();
        });
    };
    let (session, ()) = tokio::join!(proxy.sign_in(PASSWORD), reset);
    if let Ok(session) = &session {
        assert!(!session.works().await, "it outlived the reset");
    }
    session
}

#[tokio::test]
async fn nobody_signs_in_past_a_reset() {
    assert_eq!(refusal(sign_in_during_a_reset("statement").await).0, 403);
}

#[tokio::test]
async fn a_reset_also_ends_a_session_that_just_starts() {
    assert!(sign_in_during_a_reset("row").await.is_ok());
}

#[tokio::test]
async fn nothing_readable_is_stored() {
    let proxy = start().await;
    let code = proxy.code();
    let me = proxy.signed_in().await;
    assert_eq!(refusal(proxy.sign_in("made-up-password-9").await).0, 403);
    let other = proxy.sign_in(PASSWORD).await.unwrap();
    assert!(me.works().await && other.works().await);

    let stored = proxy.stored();
    assert!(stored.contains("$argon2id$"), "{stored}");
    let logs = proxy.logs();
    for secret in ["made-up-password-", &me.secret, &other.secret] {
        for (place, text) in [("database", &stored), ("log", &logs)] {
            assert!(!text.contains(secret), "{secret} is in the {place}");
            assert!(!text.contains(&hex(secret)), "{secret} is in the {place}");
        }
    }
    let first = start().await;
    let stored = first.stored();
    assert!(!stored.contains(&first.code()), "{stored}");
    assert!(!stored.contains(&hex(&first.code())), "{stored}");
    assert!(!proxy.stored().contains(&code));
}
