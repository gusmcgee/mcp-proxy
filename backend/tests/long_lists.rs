use crate::common;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use common::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

const LONGEST: usize = 2 * 1024 * 1024;
const MOST_PAGES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sent {
    AsJson,
    AsEvent,
    WithoutAnEnd,
}

#[derive(Clone, Debug)]
struct List {
    sent: Sent,
    pages: usize,
    page: usize,
    besides_tools: usize,
}

impl List {
    fn may_have_broken_off(&self) -> bool {
        self.sent == Sent::AsEvent && self.page + self.besides_tools > LONGEST
    }
}

#[derive(Clone)]
struct Server {
    url: String,
    list: Arc<Mutex<List>>,
    pages_asked: Arc<Mutex<Vec<usize>>>,
    calls: Arc<Mutex<usize>>,
}

const SHORT: List = List {
    sent: Sent::AsJson,
    pages: 1,
    page: 1000,
    besides_tools: 0,
};

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            url: format!("http://{}:{port}/mcp", outside()),
            list: Arc::new(Mutex::new(SHORT)),
            pages_asked: Arc::default(),
            calls: Arc::default(),
        };
        let router = Router::new()
            .route("/mcp", post(Self::answer))
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    fn set(&self, list: &List) {
        *self.list.lock().unwrap() = list.clone();
        self.pages_asked.lock().unwrap().clear();
    }

    fn last_page_asked(&self) -> usize {
        *self.pages_asked.lock().unwrap().iter().max().unwrap()
    }

    async fn answer(State(server): State<Self>, Json(message): Json<Value>) -> Response {
        let list = server.list.lock().unwrap().clone();
        let method = message["method"].as_str().unwrap_or_default();
        let result = match method {
            "server/discover" => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
                "resultType": "complete",
            }),
            "tools/list" => {
                let cursor = message["params"]["cursor"].as_str();
                let number = cursor.map_or(0, |cursor| cursor.parse().unwrap());
                server.pages_asked.lock().unwrap().push(number);
                page(&list, number)
            }
            "tools/call" => {
                *server.calls.lock().unwrap() += 1;
                json!({ "content": [], "resultType": "complete" })
            }
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
        let events = [("content-type", "text/event-stream")];
        match list.sent {
            Sent::AsEvent if method == "tools/list" => {
                (events, format!("data: {answer}\n\n")).into_response()
            }
            Sent::WithoutAnEnd if method == "tools/list" => (events, "data: ").into_response(),
            _ => Json(answer).into_response(),
        }
    }
}

fn page(list: &List, number: usize) -> Value {
    let name = if number == 0 {
        "send".into()
    } else {
        format!("more_{number}")
    };
    let text = json!({ "type": "string", "x-mcp-header": "Text" });
    let mut tool = json!({
        "name": name,
        "description": "",
        "inputSchema": { "type": "object", "properties": { "text": text } },
        "annotations": { "readOnlyHint": true },
    });
    let filling = list.page.saturating_sub(tool.to_string().len());
    tool["description"] = json!("x".repeat(filling));
    let unknown = "x".repeat(list.besides_tools);
    let mut page = json!({ "tools": [tool], "resultType": "complete", "unknown": unknown });
    if number + 1 < list.pages {
        page["nextCursor"] = json!((number + 1).to_string());
    }
    page
}

const ROOM_FOR_THE_REST_OF_AN_ANSWER: usize = 10_000;

fn just_fits(sent: Sent, pages: usize) -> List {
    let page = (LONGEST - ROOM_FOR_THE_REST_OF_AN_ANSWER) / pages;
    List {
        sent,
        pages,
        page,
        ..SHORT
    }
}

fn just_too_long(sent: Sent, pages: usize) -> List {
    let page = LONGEST / pages + 1;
    List {
        sent,
        pages,
        page,
        ..SHORT
    }
}

const NOT_REACHED: &str = "This server can't be reached. Check the address, that the server is running, \
                           and that its list of tools isn't longer than 2 MB.";

fn login_not_reached(proxy: &Proxy) -> String {
    format!(
        "The server of the login \"work\" can't be reached. The login works again when its server does, \
         unless the server's list of tools is longer than 2 MB. Its state is in the dashboard, at {}/logins.",
        proxy.dashboard()
    )
}

const IN_BOTH_WAYS: [Sent; 2] = [Sent::AsJson, Sent::AsEvent];

fn too_long_lists() -> Vec<List> {
    let full = IN_BOTH_WAYS
        .into_iter()
        .flat_map(|sent| [1, 5].map(|pages| just_too_long(sent, pages)));
    let with_little_in_it = IN_BOTH_WAYS.map(|sent| List {
        sent,
        besides_tools: LONGEST,
        ..SHORT
    });
    let much_too_long = List {
        pages: 1000,
        page: LONGEST / 4,
        ..SHORT
    };
    let too_many_pages = List {
        pages: MOST_PAGES + 1,
        ..SHORT
    };
    let others = with_little_in_it
        .into_iter()
        .chain([much_too_long, too_many_pages]);
    full.chain(others).collect()
}

#[tokio::test]
async fn a_list_is_read_up_to_its_limit_and_refused_above() {
    let server = Server::start().await;
    let proxy = Proxy::start_with(&json!({ "logins": [], "profiles": [] })).await;
    let me = proxy.signed_in().await;
    let check = async || {
        let body = json!({ "url": server.url });
        me.api("POST", "/api/logins/check", &body).await
    };
    let as_many_pages_as_allowed = just_fits(Sent::AsJson, MOST_PAGES);
    for list in IN_BOTH_WAYS
        .into_iter()
        .flat_map(|sent| [1, 5].map(|pages| just_fits(sent, pages)))
        .chain([as_many_pages_as_allowed])
    {
        server.set(&list);
        let checked = check().await;
        assert_eq!(checked.status, 200, "{list:?}: {checked:?}");
        assert_eq!(server.last_page_asked(), list.pages - 1, "{list:?}");
    }
    for list in too_long_lists() {
        server.set(&list);
        let checked = check().await;
        assert_eq!(checked.status, 422, "{list:?}: {checked:?}");
        let why = if list.may_have_broken_off() {
            NOT_REACHED
        } else {
            "This server's list of tools is too long to be used here. \
             It can have up to 2 MB on 64 pages. Check if the server can offer fewer tools."
        };
        assert_eq!(checked.message["error"], why, "{list:?}");
        let read = server.last_page_asked() + 1;
        let enough_to_know = (LONGEST / list.page + 1).min(MOST_PAGES);
        assert!(read <= enough_to_know, "{list:?}: {read}");
    }
}

#[tokio::test]
async fn the_saved_list_stays_when_the_new_one_is_too_long() {
    let server = Server::start().await;
    let login = json!({ "label": "work", "url": server.url, "key": key_of("work") });
    let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    assert_eq!(proxy.tools().await, ["work__send"]);
    let saved = Proxy::list_tools(&proxy.url(), APP_KEY).await.message;

    let too_long = format!(
        "The login \"work\" didn't work, because its server's list of tools is too long. \
         It can have up to 2 MB on 64 pages. Its state is in the dashboard, at {}/logins.",
        proxy.dashboard()
    );
    let too_long_or_broken_off = login_not_reached(&proxy);
    for list in &too_long_lists() {
        server.set(list);
        let why = if list.may_have_broken_off() {
            &too_long_or_broken_off
        } else {
            &too_long
        };
        let times_refused = || proxy.logs().matches(why).count();
        let before = times_refused();
        proxy.wait(61);
        Proxy::list_tools(&proxy.url(), APP_KEY).await;
        wait_for("The refusal", async || {
            (times_refused() > before).then_some(())
        })
        .await;
        if list.may_have_broken_off() {
            let no_answer = "exists (select from logins where problem = 'no_answer')";
            wait_for("The problem", async || proxy.holds(no_answer).then_some(())).await;
        }
        let list_now = Proxy::list_tools(&proxy.url(), APP_KEY).await.message;
        assert_eq!(list_now, saved, "{list:?}");
    }

    let call = proxy.call(&Call::new("work", "send", "hello")).await;
    assert_eq!(call.message["error"]["message"], too_long, "{call:?}");
    assert_eq!(*server.calls.lock().unwrap(), 0);

    server.set(&SHORT);
    let call = proxy.call(&Call::new("work", "send", "hello")).await;
    assert!(call.worked(), "{call:?}");
}

#[tokio::test]
async fn a_server_that_cuts_off_its_list_cant_be_reached() {
    let server = Server::start().await;
    let login = json!({ "label": "work", "url": server.url, "key": key_of("work") });
    let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    assert_eq!(proxy.tools().await, ["work__send"]);

    server.set(&List {
        sent: Sent::WithoutAnEnd,
        ..SHORT
    });
    let call = proxy.call(&Call::new("work", "send", "hello")).await;
    let message = &call.message["error"]["message"];
    assert_eq!(message, &login_not_reached(&proxy), "{call:?}");
    assert!(proxy.holds("exists (select from logins where problem = 'no_answer')"));
    let body = json!({ "url": server.url });
    let me = proxy.signed_in().await;
    let checked = me.api("POST", "/api/logins/check", &body).await;
    assert_eq!(checked.message["error"], NOT_REACHED, "{checked:?}");
    assert_eq!(*server.calls.lock().unwrap(), 0);

    server.set(&SHORT);
    let call = proxy.call(&Call::new("work", "send", "hello")).await;
    assert!(call.worked(), "{call:?}");
}
