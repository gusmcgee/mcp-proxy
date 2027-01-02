use super::{asker, labeled, still_allowed};
use crate::{
    api::App,
    calls::Answers,
    signin::access::Access,
    store::Login,
    upstream::{ASKS, Connection, Question, cancel},
};
use rmcp::{
    RoleServer,
    model::{ClientResult, CustomRequest, ElicitResult, ElicitationAction, ServerRequest},
    service::RequestContext,
};
use serde_json::Value;
use std::sync::Arc;

pub struct AsksForServer<'a> {
    pub app: &'a Arc<App>,
    pub connection: &'a Arc<Connection>,
    pub login: &'a Login,
    pub asker: &'a str,
    pub context: &'a RequestContext<RoleServer>,
}

impl AsksForServer<'_> {
    pub async fn ask(&self, question: Question) {
        let asked_by_one_of = question.asked_by_one_of.clone();
        let (mut form, mut shown) = question.show();
        let message = form["message"].as_str().unwrap_or_default();
        form["message"] = labeled(message, self.login).into();
        tokio::select! {
            biased;
            () = shown.is_taken_back() => (),
            answer = self.answer_that_counts(form, &asked_by_one_of) => shown.answer(answer),
        }
    }

    async fn answer_that_counts(&self, form: Value, asked_by_one_of: &[String]) -> ElicitResult {
        let question = ServerRequest::CustomRequest(CustomRequest::new(ASKS, Some(form)));
        let answer = self.context.peer.send_request(question).await;
        self.renew_access().await;
        let Ok(ClientResult::ElicitResult(answer)) = answer else {
            return cancel();
        };
        if answer.action == ElicitationAction::Accept {
            for tool in asked_by_one_of {
                if !self.is_still_allowed(tool).await {
                    return cancel();
                }
            }
        }
        answer
    }

    async fn renew_access(&self) {
        if let Ok(Some(login)) = self.app.store.saved_login(self.login.id).await
            && let Ok(access) = Access::of(self.app, login).await
            && asker(access.login()) == self.asker
        {
            self.connection.use_renewed_access(access.login());
        }
    }

    async fn is_still_allowed(&self, tool: &str) -> bool {
        let (app, login, context) = (self.app, self.login, self.context);
        let now = still_allowed(app, login, tool, context, Answers::default()).await;
        now.is_ok_and(|now| asker(&now) == self.asker)
    }
}
