use super::super::{Browser, PageError, SERVER_PASSWORD, SignInServer};
use serde_json::json;

impl Browser {
    pub(super) fn check(&mut self, url: &str, next: &str) -> Option<PageError> {
        self.fill("Server URL", url);
        self.press("Check");
        let error = self.tell(json!({ "do": "offers", "name": next }));
        error.as_str().map(str::to_owned)
    }

    fn describe(&mut self, name: &str, profile: &str) {
        self.fill("Name", name);
        self.tell(json!({ "do": "tick", "name": profile }));
    }

    pub fn add_key(
        &mut self,
        url: &str,
        key: &str,
        name: &str,
        profile: &str,
    ) -> Option<PageError> {
        self.go("/new-login");
        if let Some(error) = self.check(url, "Key") {
            return Some(error);
        }
        self.fill("Key", key);
        self.describe(name, profile);
        self.leave_by("Add login")
    }

    pub fn try_to_sign_in(&mut self, url: &str, name: &str, profile: &str) -> Option<PageError> {
        self.go("/new-login");
        if let Some(error) = self.check(url, "Name") {
            return Some(error);
        }
        self.describe(name, profile);
        self.leave_by("Sign in")
    }

    pub fn start_sign_in(&mut self, url: &str, name: &str, profile: &str) {
        let error = self.try_to_sign_in(url, name, profile);
        assert_eq!(error, None, "{url}");
    }

    pub fn sign_in_to(&mut self, server: &SignInServer, account: &str, profile: &str) {
        self.sign_in_as(server, account, account, profile);
    }

    pub fn sign_in_as(&mut self, server: &SignInServer, account: &str, login: &str, profile: &str) {
        self.start_sign_in(&server.url(), login, profile);
        self.pick_account(account);
        self.see(&format!("{account}@example.com"));
        self.keep_login();
    }

    pub fn callback_to_enter(&mut self, url: &str) -> String {
        self.go("/new-login");
        assert_eq!(self.check(url, "Client ID"), None);
        let text = self.text();
        let own = self.dashboard();
        let callback = text.split_whitespace().find(|word| word.starts_with(&own));
        callback.expect("no address to enter").to_owned()
    }

    pub fn start_with_client(&mut self, id: &str, secret: &str, name: &str, profile: &str) {
        self.fill("Client ID", id);
        self.fill("Client secret", secret);
        self.describe(name, profile);
        assert_eq!(self.leave_by("Sign in"), None);
    }

    pub fn keep_login(&mut self) {
        assert_eq!(self.leave_by("Keep"), None);
    }

    pub fn error_instead_of_keep(&mut self) -> Option<PageError> {
        let error = self.tell(json!({ "do": "offers", "name": "Keep" }));
        error.as_str().map(str::to_owned)
    }

    pub fn logins(&mut self) -> String {
        self.go("/logins");
        self.see("New login");
        self.tell(json!({ "do": "loaded" }));
        self.text()
    }

    pub fn login(&mut self, name: &str) -> String {
        self.go("/logins");
        self.tell(json!({ "do": "see", "section": name, "value": name }));
        let text = self.tell(json!({ "do": "text", "section": name }));
        text.as_str().unwrap().to_owned()
    }

    pub fn sign_in_again(&mut self, login: &str) {
        let ended = self.login(login).contains("Needs sign-in");
        let way = if ended { "press" } else { "pick" };
        self.tell(json!({ "do": way, "section": login, "name": "Sign in again" }));
        self.see("Test server");
    }

    pub fn start_to_sign_in_again(&mut self, login: &str) {
        self.go("/logins");
        self.tell(json!({ "do": "pick", "section": login, "name": "Sign in again" }));
    }

    pub fn change_permissions(&mut self, login: &str, permissions: &str) {
        self.go("/logins");
        self.tell(json!({ "do": "pick", "section": login, "name": "Change permissions" }));
        self.fill("Permissions", permissions);
        assert_eq!(self.leave_by("Sign in"), None);
    }

    pub fn change_client(&mut self, login: &str, id: &str, secret: &str) {
        self.go("/logins");
        self.tell(json!({ "do": "pick", "section": login, "name": "Change client ID" }));
        self.fill("Client ID", id);
        self.fill("Client secret", secret);
        assert_eq!(self.leave_by("Sign in"), None);
    }

    pub fn leave_it_as_it_was(&mut self) {
        self.tell(json!({ "do": "follow", "name": "Cancel" }));
        self.back_at_the_logins();
    }

    pub fn back_at_the_logins(&mut self) {
        self.see("New login");
    }

    pub fn delete_login(&mut self, login: &str) {
        self.go("/logins");
        self.tell(json!({ "do": "pick", "section": login, "name": "Delete" }));
        self.press("Delete login");
        self.tell(json!({ "do": "gone", "value": login }));
    }

    pub fn pick_account(&mut self, account: &str) {
        self.fill("Password", SERVER_PASSWORD);
        assert_eq!(self.leave_by(&format!("Sign in as {account}")), None);
    }

    pub fn say_no(&mut self) {
        assert_eq!(self.leave_by("Say no"), None);
    }

    pub fn sign_out_at(&mut self, server: &SignInServer) {
        self.go(&format!("{}/sign-out", server.pages));
        self.see("Signed out");
    }
}
