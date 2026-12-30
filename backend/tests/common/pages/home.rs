use super::super::Browser;
use serde_json::json;

impl Browser {
    pub fn make_profile(&mut self, name: &str) -> String {
        self.see("profile");
        if self.text().contains("New profile") {
            self.press("New profile");
        }
        self.fill("Profile name", name);
        self.press("Make profile");
        self.tell(json!({ "do": "see", "section": name, "value": "/p/" }));
        let text = self.profile(name);
        let url = text.split_whitespace().find(|word| word.contains("/p/"));
        url.unwrap().to_owned()
    }

    fn open_profile(&mut self, name: &str) {
        self.tell(json!({ "do": "follow", "name": name }));
    }

    pub fn add_server(&mut self, url: &str, name: &str, profile: &str) {
        self.open_profile(profile);
        self.tell(json!({ "do": "follow", "name": "Add server" }));
        self.fill("Server URL", url);
        self.fill("Name", name);
        self.press("Add server");
    }

    pub fn see_in(&mut self, profile: &str, text: &str) {
        self.open_profile(profile);
        self.tell(json!({ "do": "see", "section": profile, "value": text }));
    }

    pub fn profile(&mut self, name: &str) -> String {
        self.open_profile(name);
        let text = self.tell(json!({ "do": "text", "section": name }));
        text.as_str().unwrap().to_owned()
    }

    pub fn remove_app(&mut self, profile: &str, app: &str) {
        self.open_profile(profile);
        self.tell(json!({ "do": "pick", "section": profile, "item": app, "name": "Remove" }));
        self.press("Remove");
        self.tell(json!({ "do": "gone", "section": profile, "value": app }));
    }
}
