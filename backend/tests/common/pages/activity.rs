use super::super::Browser;
use serde_json::json;

impl Browser {
    pub fn in_the_menu(&mut self, page: &str) -> String {
        self.tell(json!({ "do": "loaded" }));
        let link = self.tell(json!({ "do": "menu", "name": page }));
        let words: Vec<_> = link.as_str().unwrap().split_whitespace().collect();
        words.join(" ")
    }

    pub fn calls_with_a_problem(&mut self) -> Vec<String> {
        self.go("/activity");
        self.calls_shown()
    }

    pub fn all_calls(&mut self) -> Vec<String> {
        self.go("/activity");
        self.press("All calls");
        self.calls_shown()
    }

    fn calls_shown(&mut self) -> Vec<String> {
        self.see("All calls");
        self.tell(json!({ "do": "loaded" }));
        serde_json::from_value(self.tell(json!({ "do": "calls" }))).unwrap()
    }
}
