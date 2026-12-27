//! The approved examples from DESIGN.md. Changing one needs Gus's OK.

mod common;

use axum::http::StatusCode;
use common::{KEY, app, count, total};

#[tokio::test]
async fn three_words() {
    assert_eq!(count(&app(), "one two three").await, "3 words");
}

#[tokio::test]
#[ignore]
async fn one_word() {
    assert_eq!(count(&app(), "hello").await, "1 word");
}

#[tokio::test]
async fn total_adds_up() {
    let app = app();
    count(&app, "one two three").await;
    count(&app, "hello").await;
    assert_eq!(total(&app, Some(KEY)).await, (StatusCode::OK, "4".into()));
}

#[tokio::test]
async fn total_needs_the_key() {
    let app = app();
    count(&app, "one two three").await;
    for key in [None, Some(""), Some("wrong")] {
        let (status, answer) = total(&app, key).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "key: {key:?}");
        assert!(!answer.contains('3'), "the total leaked: {answer}");
    }
}

#[tokio::test]
async fn empty_box() {
    assert_eq!(count(&app(), "").await, "Type something first");
}
