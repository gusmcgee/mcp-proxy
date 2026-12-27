//! Random input, so an answer can't be hard-coded to fit the examples.

mod common;

use common::{KEY, app, count, total};

#[tokio::test]
async fn any_text_is_counted() {
    let seed = fastrand::u64(..);
    println!("seed: {seed}");
    let mut random = fastrand::Rng::with_seed(seed);
    let app = app();
    let mut expected_total = 0;

    for _ in 0..200 {
        let words = random.usize(2..40);
        let mut text = String::new();
        for _ in 0..words {
            for _ in 0..random.usize(1..9) {
                text.push(random.alphanumeric());
            }
            for _ in 0..random.usize(1..4) {
                text.push(random.choice([' ', '\t', '\n']).unwrap());
            }
        }
        expected_total += words;
        assert_eq!(
            count(&app, &text).await,
            format!("{words} words"),
            "{text:?}"
        );
    }

    let (_, answer) = total(&app, Some(KEY)).await;
    assert_eq!(answer, expected_total.to_string());
}
