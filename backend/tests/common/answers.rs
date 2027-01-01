use super::wait_for;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Clone)]
pub struct Answers(Arc<Vec<AtomicUsize>>);

impl Answers {
    pub fn to_apps(number: usize) -> Self {
        Self(Arc::new((0..number).map(|_| AtomicUsize::new(0)).collect()))
    }

    pub fn count(&self, app: usize) {
        self.0[app].fetch_add(1, Ordering::Relaxed);
    }

    fn so_far(&self) -> Vec<usize> {
        let counts = self.0.iter();
        counts.map(|count| count.load(Ordering::Relaxed)).collect()
    }

    pub async fn to_all_running_calls(&self) {
        let before = self.so_far();
        wait_for("An answer to every running call", async || {
            let mut apps = self.so_far().into_iter().zip(&before);
            apps.all(|(now, before)| now > *before).then_some(())
        })
        .await;
    }
}
