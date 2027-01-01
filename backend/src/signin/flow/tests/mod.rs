use super::*;

#[test]
fn an_account_is_its_sign_in_server_and_its_number_there() {
    let account = |issuer: &str, subject: &str, shown: &str| Account {
        issuer: issuer.into(),
        subject: subject.into(),
        shown: shown.into(),
    };
    let me = account("https://a.example", "1", "me");
    for (other, same) in [
        (account("https://a.example", "1", "renamed"), true),
        (account("https://b.example", "1", "me"), false),
        (account("https://a.example", "2", "me"), false),
    ] {
        assert_eq!(is_same(&me, &other), same, "{other:?}");
    }
}

#[test]
fn a_server_is_its_whole_address() {
    let server = "https://a.example/mail/mcp?tenant=1";
    for (other, same) in [
        (server, true),
        ("https://a.example:443/mail/mcp/?tenant=1", true),
        ("https://b.example/mail/mcp?tenant=1", false),
        ("http://a.example/mail/mcp?tenant=1", false),
        ("https://a.example/notes/mcp?tenant=1", false),
        ("https://a.example/mail/mcp?tenant=2", false),
        ("https://a.example/mail/mcp", false),
    ] {
        let [one, other] = [server, other].map(|url| Url::parse(url).unwrap());
        assert_eq!(is_same_server(&one, &other), same, "{other}");
    }
}
