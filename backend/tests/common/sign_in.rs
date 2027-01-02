use super::*;

pub const SERVER_PASSWORD: &str = "made-up-key-password";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Who {
    IdToken,
    Userinfo,
    Nobody,
}

#[derive(Clone, Copy, Debug)]
pub struct Habits {
    pub apps_register_themselves: bool,
    pub who: Who,
    pub renewal_works_once: bool,
    pub sends_issuer: bool,
    pub can_ask_for_the_account: bool,
    pub anyone_lists_tools: bool,
    pub scope_for_send: Option<&'static str>,
    pub gives_secrets: bool,
    pub only_registered_scopes: bool,
    pub refuses_to_register_scope: Option<&'static str>,
    pub asks: bool,
}

impl Default for Habits {
    fn default() -> Self {
        Self {
            apps_register_themselves: true,
            who: Who::IdToken,
            renewal_works_once: true,
            sends_issuer: true,
            can_ask_for_the_account: true,
            anyone_lists_tools: false,
            scope_for_send: None,
            gives_secrets: false,
            only_registered_scopes: false,
            refuses_to_register_scope: None,
            asks: false,
        }
    }
}

impl Habits {
    fn setting(self, mcp: &str, pages: &str) -> Value {
        json!({
            "mcp": format!("http://{mcp}/mcp"),
            "pages": format!("http://{pages}"),
            "password": SERVER_PASSWORD,
            "appsRegisterThemselves": self.apps_register_themselves,
            "who": format!("{:?}", self.who),
            "renewalWorksOnce": self.renewal_works_once,
            "sendsIssuer": self.sends_issuer,
            "canAskForTheAccount": self.can_ask_for_the_account,
            "anyoneListsTools": self.anyone_lists_tools,
            "scopeForSend": self.scope_for_send,
            "givesSecrets": self.gives_secrets,
            "onlyRegisteredScopes": self.only_registered_scopes,
            "refusesToRegisterScope": self.refuses_to_register_scope,
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Visit {
    pub path: String,
    pub grant: Option<String>,
}

pub struct SignInServer {
    pub mcp: TestServer,
    pub pages: String,
    _network: Option<Network>,
}

struct Network(String);

impl Drop for Network {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["network", "rm", &self.0])
            .output();
    }
}

impl SignInServer {
    pub async fn start(habits: Habits) -> Self {
        Self::start_with(habits, json!({ "asks": habits.asks })).await
    }

    pub async fn start_with(habits: Habits, settings: Value) -> Self {
        let host = outside().to_string();
        let (mcp, pages) = (port_that_stays_free(), port_that_stays_free());
        let setting = habits.setting(&format!("{host}:{mcp}"), &format!("{host}:{pages}"));
        let start = json!({
            "address": host,
            "port": mcp,
            "accounts": {},
            "settings": settings,
            "signIn": { "port": pages, "setting": setting },
        });
        Self {
            mcp: TestServer::started(start),
            pages: format!("http://{host}:{pages}"),
            _network: None,
        }
    }

    pub async fn on_the_internet(habits: Habits) -> Self {
        // Docker refuses a subnet that another network has.
        let (network, host) = wait_for("The network", async || {
            let part = format!("11.{}.{}", fastrand::u8(..), fastrand::u8(..));
            let subnet = format!("--subnet={part}.0/24");
            let name = format!("elsewhere-{part}");
            let done = Command::new("docker")
                .args(["network", "create", &subnet, &name])
                .output()
                .unwrap();
            let made = done.status.success();
            made.then(|| (Network(name), format!("{part}.2")))
        })
        .await;
        let (mcp, pages) = (format!("{host}:8000"), format!("{host}:8001"));
        let container = Container::start(&[
            &format!("--network={}", network.0),
            &format!("--ip={host}"),
            &format!("--env=SIGN_IN={}", habits.setting(&mcp, &pages)),
            &TEST_SERVERS,
        ]);
        Self {
            mcp: TestServer::started_alone(container, mcp).await,
            pages: format!("http://{pages}"),
            _network: Some(network),
        }
    }

    pub fn url(&self) -> String {
        self.mcp.url()
    }

    pub async fn calls(&self) -> Vec<Request> {
        self.mcp.calls().await
    }

    pub async fn visits(&self) -> Vec<Visit> {
        self.mcp.read("visits").await
    }

    pub async fn renewals(&self) -> usize {
        let visits = self.visits().await;
        let renewals = visits
            .iter()
            .filter(|visit| visit.grant.as_deref() == Some("refresh_token"));
        renewals.count()
    }

    pub async fn enter_app_by_hand(&self, callback: &str) -> (String, String) {
        self.enter_app("made-by-hand", callback).await
    }

    pub async fn enter_app(&self, id: &str, callback: &str) -> (String, String) {
        let app = (id.to_owned(), key_of("client-secret"));
        let entered = json!({ "id": app.0, "secret": app.1, "callback": callback });
        self.mcp.set("enter-app", &entered).await;
        app
    }

    pub async fn change_client_secret(&self, id: &str) -> String {
        let secret = key_of("another-client-secret");
        let change = json!({ "id": id, "secret": secret });
        self.mcp.set("change-client-secret", &change).await;
        secret
    }

    pub async fn name_accounts_anew(&self) {
        self.mcp.set("name-accounts-anew", &json!(null)).await;
    }

    pub async fn wait(&self, seconds: u64) {
        self.mcp.set("wait", &json!(seconds)).await;
    }

    pub async fn end_access(&self, account: &str) {
        self.mcp.set("end", &json!(account)).await;
    }

    pub async fn refuse_any_access(&self, refuse: bool) {
        self.mcp.set("refuse", &json!(refuse)).await;
    }

    pub async fn hold_renewals(&self) {
        self.mcp.set("hold", &json!(true)).await;
    }

    pub async fn release_renewals(&self) {
        self.mcp.set("hold", &json!(false)).await;
    }

    pub async fn lie(&self, lie: Value) {
        self.mcp.set("lie", &lie).await;
    }
}
