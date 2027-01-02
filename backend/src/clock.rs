use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

pub fn now() -> OffsetDateTime {
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("TEST_CLOCK") {
        return now_plus_seconds_in(file.as_ref());
    }
    OffsetDateTime::now_utc()
}

pub fn running() -> Duration {
    let running = START.elapsed();
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("TEST_RUNNING_CLOCK") {
        let seconds = seconds_in(file.as_ref()).try_into().unwrap_or(0);
        return running + Duration::from_secs(seconds);
    }
    running
}

#[cfg(debug_assertions)]
fn now_plus_seconds_in(file: &std::path::Path) -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::seconds(seconds_in(file))
}

#[cfg(debug_assertions)]
fn seconds_in(file: &std::path::Path) -> i64 {
    let seconds = std::fs::read_to_string(file).ok();
    let seconds = seconds.and_then(|text| text.trim().parse().ok());
    seconds.unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs, process};

    #[test]
    fn the_file_is_read_at_every_use() {
        let file = env::temp_dir().join(format!("mcp-trunk-clock-{}", process::id()));
        let moved = || (now_plus_seconds_in(&file) - OffsetDateTime::now_utc()).whole_seconds();
        assert!((-1..=0).contains(&moved()));
        for hours in [1, 2] {
            fs::write(&file, (hours * 3600).to_string()).unwrap();
            assert!((hours * 3600 - 2..=hours * 3600).contains(&moved()));
        }
        fs::remove_file(file).unwrap();
    }
}
