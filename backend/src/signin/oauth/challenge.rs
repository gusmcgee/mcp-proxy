use axum::http::{HeaderMap, header::WWW_AUTHENTICATE};

pub(super) fn parameter(headers: &HeaderMap, wanted: &str) -> Option<String> {
    let lines = headers.get_all(WWW_AUTHENTICATE).iter();
    lines
        .filter_map(|line| line.to_str().ok())
        .find_map(|line| {
            let mut is_bearer = false;
            parts(line).into_iter().find_map(|part| {
                let (before, value) = match part.split_once('=') {
                    Some((before, value)) => (before.trim(), value.trim()),
                    None => {
                        is_bearer = part.trim().eq_ignore_ascii_case("bearer");
                        return None;
                    }
                };
                let name = match before.split_once(char::is_whitespace) {
                    Some((scheme, name)) => {
                        is_bearer = scheme.eq_ignore_ascii_case("bearer");
                        name.trim_start()
                    }
                    None => before,
                };
                let is_wanted = is_bearer && name.eq_ignore_ascii_case(wanted);
                is_wanted.then(|| unquoted(value)).flatten()
            })
        })
}

fn parts(line: &str) -> Vec<&str> {
    let (mut quoted, mut escaped) = (false, false);
    line.split(|letter| {
        match letter {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ => {}
        }
        letter == ',' && !quoted
    })
    .filter(|part| !part.trim().is_empty())
    .collect()
}

fn unquoted(value: &str) -> Option<String> {
    let Some(inside) = value.strip_prefix('"') else {
        return Some(value.to_owned());
    };
    let mut letters = inside.chars();
    let mut text = String::new();
    loop {
        match letters.next()? {
            '"' => return Some(text),
            '\\' => text.push(letters.next()?),
            letter => text.push(letter),
        }
    }
}
