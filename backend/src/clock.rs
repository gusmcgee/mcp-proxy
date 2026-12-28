//! The time. Nothing else asks for it, so tests can move it.

use time::OffsetDateTime;

pub fn now() -> OffsetDateTime {
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("TEST_CLOCK") {
        return ahead(file.as_ref());
    }
    OffsetDateTime::now_utc()
}

/// The time with as many seconds added as the file says. Without a file, that's none.
#[cfg(debug_assertions)]
fn ahead(file: &std::path::Path) -> OffsetDateTime {
    let seconds = std::fs::read_to_string(file).ok();
    let seconds = seconds.and_then(|text| text.trim().parse().ok());
    OffsetDateTime::now_utc() + time::Duration::seconds(seconds.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs, process};

    #[test]
    fn the_file_is_read_at_every_use() {
        let file = env::temp_dir().join(format!("mcp-proxy-clock-{}", process::id()));
        let moved = || (ahead(&file) - OffsetDateTime::now_utc()).whole_seconds();
        assert!((-1..=0).contains(&moved()));
        for hours in [1, 2] {
            fs::write(&file, (hours * 3600).to_string()).unwrap();
            assert!((hours * 3600 - 2..=hours * 3600).contains(&moved()));
        }
        fs::remove_file(file).unwrap();
    }
}
