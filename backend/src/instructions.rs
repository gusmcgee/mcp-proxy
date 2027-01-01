use crate::store::Login;

const CLAUDE_CODE_CUTS_AFTER: usize = 2048;

const LONGEST_NOTE: usize = 200;

const SHORTEST_CUT_THAT_STILL_MAKES_SENSE: usize = 20;

pub fn about(logins: &[Login]) -> String {
    let with_notes = (0..=LONGEST_NOTE)
        .rev()
        .map(|longest| list(logins, logins.len(), |login| line(login, longest)));
    let only_names = (0..=logins.len())
        .rev()
        .map(|count| list(logins, count, |login| login.label.clone()));
    with_notes
        .chain(only_names)
        .find(|text| text.len() <= CLAUDE_CODE_CUTS_AFTER)
        .unwrap_or_default()
}

fn list(logins: &[Login], count: usize, line: impl Fn(&Login) -> String) -> String {
    let mut text = "Every tool's name starts with the login that it uses. \
                    The logins here, with the account and the user's note if there is one:"
        .to_owned();
    for login in &logins[..count] {
        text += "\n- ";
        text += &line(login);
    }
    match logins.len() - count {
        0 => text,
        more => format!("{text}\n- and {more} more"),
    }
}

fn line(login: &Login, longest_note: usize) -> String {
    let account = login.sign_in().and_then(|it| it.account.as_ref());
    let account = account.map(|account| format!(" ({:?})", account.shown));
    let note = shortened(&login.note, longest_note).map(|note| format!(": {note}"));
    [login.label.clone()]
        .into_iter()
        .chain(account)
        .chain(note)
        .collect()
}

fn shortened(note: &str, longest: usize) -> Option<String> {
    if note.chars().count() <= longest {
        return Some(note.to_owned()).filter(|note| !note.is_empty());
    }
    let start: String = note.chars().take(longest).collect();
    (longest >= SHORTEST_CUT_THAT_STILL_MAKES_SENSE).then(|| format!("{}…", start.trim_end()))
}
