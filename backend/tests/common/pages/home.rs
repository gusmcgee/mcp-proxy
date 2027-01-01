use super::super::Browser;
use serde_json::json;

const TOOLS_HAVE_SWITCHES: bool = false;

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

    pub fn turn_on(&mut self, profile: &str, login: &str, tool: &str) {
        if TOOLS_HAVE_SWITCHES {
            self.switch(profile, login, tool, "on");
        }
    }

    pub fn turn_off(&mut self, profile: &str, login: &str, tool: &str) {
        self.switch(profile, login, tool, "off");
    }

    fn switch(&mut self, profile: &str, login: &str, tool: &str, to: &str) {
        let name = format!("{login}__{tool}");
        self.go("/");
        self.open_login(profile, login);
        self.tell(json!({ "do": "switch", "section": profile, "name": name, "value": to }));
    }

    fn open_login(&mut self, profile: &str, login: &str) {
        self.open_profile(profile);
        self.tell(json!({ "do": "press", "section": profile, "name": login }));
    }

    pub fn switches(&mut self, profile: &str, login: &str) -> Vec<(String, bool)> {
        self.go("/");
        self.open_login(profile, login);
        let found = self.tell(json!({ "do": "switches", "section": profile, "name": login }));
        let found: Vec<(String, bool)> = serde_json::from_value(found).unwrap();
        let own = found.into_iter().filter_map(|(name, on)| {
            let tool = name.strip_prefix(&format!("{login}__"))?;
            Some((tool.to_owned(), on))
        });
        own.collect()
    }

    pub fn add_login(&mut self, profile: &str, login: &str) {
        self.go("/");
        self.see_in(profile, "/p/");
        self.press("Add logins");
        self.tell(json!({ "do": "tick", "name": login }));
        self.press("Add 1 login");
        self.tell(json!({ "do": "gone", "value": "Add 1 login" }));
        self.see_in(profile, login);
    }

    pub fn take_out(&mut self, profile: &str, login: &str) {
        self.go("/");
        self.see_in(profile, login);
        let out = "Take out of this profile";
        self.tell(json!({ "do": "pick", "section": profile, "item": login, "name": out }));
        self.press("Take out");
        self.tell(json!({ "do": "gone", "section": profile, "value": login }));
        self.see_in(profile, "/p/");
    }

    pub fn remove_app(&mut self, profile: &str, app: &str) {
        self.open_profile(profile);
        self.tell(json!({ "do": "pick", "section": profile, "item": app, "name": "Remove" }));
        self.press("Remove");
        self.tell(json!({ "do": "gone", "section": profile, "value": app }));
    }
}
