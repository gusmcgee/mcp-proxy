use super::{App, Problem, Refusal, Shared};
use crate::store::calls::{News, SavedCall};
use axum::{
    Json,
    extract::{Query, State},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use time::{OffsetDateTime, format_description::well_known::Rfc3339, serde::rfc3339};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

const CALLS_AT_ONCE: usize = 100;

#[derive(Default, Deserialize)]
struct Wanted {
    #[serde(default)]
    only_problems: bool,
    before: Option<i64>,
}

#[derive(Deserialize)]
struct Seen {
    since: Option<String>,
}

#[derive(Serialize, ToSchema)]
struct Calls {
    calls: Vec<SavedCall>,
    has_older: bool,
    missing: u64,
    #[serde(with = "rfc3339::option")]
    #[schema(required)]
    newest_end: Option<OffsetDateTime>,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(calls))
        .routes(routes!(news))
}

#[utoipa::path(get, path = "/api/calls", responses((status = OK, body = Calls), (status = "default", body = Refusal)))]
async fn calls(State(app): Shared, Query(wanted): Query<Wanted>) -> Result<Json<Calls>, Problem> {
    let newest_end = app.store.news_of_calls(None).await?.newest_end;
    let one_more = CALLS_AT_ONCE + 1;
    let mut calls = (app.store)
        .ended_calls(wanted.only_problems, wanted.before, one_more)
        .await?;
    let has_older = calls.len() == one_more;
    calls.truncate(CALLS_AT_ONCE);
    Ok(Json(Calls {
        calls,
        has_older,
        missing: app.calls.missing(),
        newest_end,
    }))
}

#[utoipa::path(get, path = "/api/calls/news", responses((status = OK, body = News), (status = "default", body = Refusal)))]
async fn news(State(app): Shared, Query(seen): Query<Seen>) -> Result<Json<News>, Problem> {
    let since = (seen.since).and_then(|end| OffsetDateTime::parse(&end, &Rfc3339).ok());
    Ok(Json(app.store.news_of_calls(since).await?))
}
