use super::Store;
use crate::{
    api::{apps::ProfileLogin, logins},
    signin::oauth::{Client, SignIn},
    upstream::Speaks,
};
use anyhow::Context;
use reqwest::header::HeaderName;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, types::Json};
use time::OffsetDateTime;
use url::Url;
use utoipa::ToSchema;

#[derive(Clone)]
pub struct Login {
    pub id: i64,
    pub label: String,
    pub url: Url,
    pub note: String,
    pub credential: Credential,
    pub tools_read: bool,
    pub access_version: i32,
    pub speaks: Option<Speaks>,
}

impl Login {
    pub fn sign_in(&self) -> Option<&SignIn> {
        match &self.credential {
            Credential::SignIn(sign_in) => Some(sign_in),
            _ => None,
        }
    }

    pub fn own_client(&self) -> Option<&Client> {
        let client = self.sign_in().map(|sign_in| &sign_in.client);
        client.filter(|client| !client.registered)
    }
}

#[derive(Clone)]
pub enum Credential {
    Open,
    Key {
        header: Option<HeaderName>,
        key: SecretString,
    },
    SignIn(Box<SignIn>),
}

#[derive(Clone, Copy, Serialize, sqlx::Type, ToSchema)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum LoginProblem {
    SignIn,
    ClientId,
    NoAnswer,
    Unusable,
    OldList,
}

#[derive(Clone, Copy, Serialize, Deserialize, sqlx::Type, ToSchema)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Reason {
    ServerError,
    NothingOnLocalhost,
    ForwarderGone,
    SignInSilent,
    InvalidCertificate,
    BadAddress,
    BadAnswers,
    LeadsElsewhere,
    ListTooLong,
    ListNeedsAccess,
    RefusedList,
}

#[derive(FromRow)]
struct SavedProblem {
    problem: Option<LoginProblem>,
    reason: Option<String>,
}

impl SavedProblem {
    fn shown(self, has_a_list: bool) -> (Option<LoginProblem>, Option<Reason>) {
        use LoginProblem::{NoAnswer, OldList, SignIn, Unusable};
        use Reason::*;
        let reason = (self.reason).and_then(|name| serde_json::from_value(name.into()).ok());
        let problem = match (self.problem, reason) {
            (None, Some(ListTooLong | ListNeedsAccess)) if has_a_list => OldList,
            (None, Some(BadAnswers | LeadsElsewhere | ListTooLong | ListNeedsAccess)) => Unusable,
            (
                Some(NoAnswer),
                Some(
                    ServerError | NothingOnLocalhost | ForwarderGone | SignInSilent
                    | InvalidCertificate | BadAddress,
                ),
            ) => NoAnswer,
            (Some(SignIn), Some(RefusedList)) => SignIn,
            (problem, _) => return (problem, None),
        };
        (Some(problem), reason)
    }
}

#[derive(Clone)]
pub struct NewLogin {
    pub label: String,
    pub url: Url,
    pub note: String,
    pub credential: Credential,
    pub profiles: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum NotAdded {
    NameTaken,
    ProfileGone,
}

#[derive(FromRow)]
pub(super) struct LoginRow {
    id: i64,
    pub(super) label: String,
    url: String,
    url_encrypted: Option<Vec<u8>>,
    key_encrypted: Vec<u8>,
    key_header: Option<String>,
    sign_in_encrypted: Option<Vec<u8>>,
    tools_read: bool,
    access_version: i32,
    note: String,
    speaks: Option<Speaks>,
}

#[derive(FromRow)]
struct RowToApprove {
    id: i64,
    label: String,
    #[sqlx(flatten)]
    problem: SavedProblem,
    tools_read: bool,
    sign_in_encrypted: Option<Vec<u8>>,
}

#[derive(FromRow)]
struct ShownRow {
    #[sqlx(flatten)]
    login: LoginRow,
    #[sqlx(flatten)]
    problem: SavedProblem,
    tools_read_at: Option<OffsetDateTime>,
    tools: Vec<Json<logins::Tool>>,
}

impl Store {
    pub async fn add_login(&self, new: &NewLogin) -> anyhow::Result<Result<i64, NotAdded>> {
        let (header, key, sign_in) = match &new.credential {
            Credential::Open => (None, "", None),
            Credential::Key { header, key } => (header.as_ref(), key.expose_secret(), None),
            Credential::SignIn(sign_in) => (None, "", Some(sign_in)),
        };
        let mut change = self.pool.begin().await?;
        let id: Option<i64> = sqlx::query_scalar(
            "insert into logins (label, url, key_encrypted, key_header, note)
             values ($1, $2, '', $3, $4) on conflict (label) do nothing returning id",
        )
        .bind(&new.label)
        .bind(new.url.origin().ascii_serialization())
        .bind(header.map(HeaderName::as_str))
        .bind(&new.note)
        .fetch_optional(&mut *change)
        .await?;
        let Some(id) = id else {
            return Ok(Err(NotAdded::NameTaken));
        };
        let sign_in = sign_in.map(|sign_in| self.seal_sign_in(id, sign_in));
        sqlx::query(
            "update logins set url_encrypted = $2, key_encrypted = $3, sign_in_encrypted = $4
             where id = $1",
        )
        .bind(id)
        .bind(self.encrypt_for(id, new.url.as_str())?)
        .bind(self.encrypt_for(id, key)?)
        .bind(sign_in.transpose()?)
        .execute(&mut *change)
        .await?;
        for profile in &new.profiles {
            let is_there = Self::can_hold(profile)
                && sqlx::query_scalar("select exists (select from profiles where id = $1)")
                    .bind(profile)
                    .fetch_one(&mut *change)
                    .await?;
            if !is_there {
                return Ok(Err(NotAdded::ProfileGone));
            }
            self.put_in_profile(&mut change, profile, id).await?;
        }
        change.commit().await?;
        Ok(Ok(id))
    }

    pub async fn change_login(
        &self,
        login: &Login,
        note: Option<&str>,
        url: Option<&Url>,
        key: Option<&SecretString>,
        key_header: Option<&HeaderName>,
    ) -> anyhow::Result<Option<i32>> {
        let has_new_access = url.is_some() || key.is_some();
        let url = url.map(|url| self.encrypt_for(login.id, url.as_str()));
        let key = key.map(|key| self.encrypt_for(login.id, key.expose_secret()));
        let access_version = sqlx::query_scalar(
            "update logins
             set note = coalesce($2, note), url_encrypted = coalesce($3, url_encrypted),
                 key_encrypted = coalesce($4, key_encrypted), key_header = coalesce($7, key_header),
                 problem = case when $6 then null else problem end,
                 reason = case when $6 then null else reason end,
                 access_version = access_version + $6::integer
             where id = $1 and (access_version = $5 or not $6)
             returning access_version",
        )
        .bind(login.id)
        .bind(note)
        .bind(url.transpose()?)
        .bind(key.transpose()?)
        .bind(login.access_version)
        .bind(has_new_access)
        .bind(key_header.map(HeaderName::as_str))
        .fetch_optional(&self.pool)
        .await?;
        Ok(access_version)
    }

    pub async fn report_problem(
        &self,
        login: &Login,
        problem: LoginProblem,
        reason: Option<Reason>,
    ) -> anyhow::Result<()> {
        let known_to_every_version = match problem {
            LoginProblem::Unusable | LoginProblem::OldList => None,
            _ => Some(problem),
        };
        sqlx::query(
            "update logins set problem = $3, reason = $4
             where id = $1 and access_version = $2
               and (problem, reason) is distinct from ($3, $4)
               and (problem is null or problem = 'no_answer' 
                    or ($3 in ('sign_in', 'client_id') and $4 is distinct from 'refused_list'))",
        )
        .bind(login.id)
        .bind(login.access_version)
        .bind(known_to_every_version)
        .bind(reason)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn report_working_call(&self, login: &Login) -> anyhow::Result<()> {
        sqlx::query(
            "update logins set problem = null, reason = null
             where id = $1 and access_version = $2 and problem is not null",
        )
        .bind(login.id)
        .bind(login.access_version)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_login(&self, id: i64) -> anyhow::Result<bool> {
        let deleted = sqlx::query("delete from logins where id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(deleted.rows_affected() == 1)
    }

    pub async fn saved_login(&self, id: i64) -> anyhow::Result<Option<Login>> {
        let row: Option<LoginRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, key_header, sign_in_encrypted,
                    tools_read_at is not null as tools_read, access_version, note, speaks
             from logins where id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| self.login(row)).transpose()
    }

    pub async fn every_login(&self) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<LoginRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, key_header, sign_in_encrypted,
                    tools_read_at is not null as tools_read, access_version, note, speaks
             from logins order by label",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    pub async fn logins(&self, profile: &str) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<LoginRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, key_header, sign_in_encrypted,
                    tools_read_at is not null as tools_read, access_version, note, speaks
             from logins join profile_logins on login_id = id
             where profile_id = $1 order by label",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    pub async fn logins_to_approve(&self, profile: &str) -> anyhow::Result<Vec<ProfileLogin>> {
        let rows: Vec<RowToApprove> = sqlx::query_as(
            "select id, label, problem, reason, tools_read_at is not null as tools_read,
                    sign_in_encrypted
             from logins join profile_logins on login_id = id
             where profile_id = $1 order by coalesce(problem, reason) is null, label",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        let show = |row: RowToApprove| {
            let sign_in = (row.sign_in_encrypted).map(|sealed| self.open_sign_in(row.id, &sealed));
            let account = sign_in.transpose()?.and_then(|sign_in| sign_in.account);
            Ok(ProfileLogin {
                name: row.label,
                account: account.map(|account| account.shown),
                problem: row.problem.shown(row.tools_read).0,
            })
        };
        rows.into_iter().map(show).collect()
    }

    pub async fn logins_not_listed_between(
        &self,
        profile: Option<&str>,
        start: OffsetDateTime,
        end: OffsetDateTime,
    ) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<LoginRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, key_header, sign_in_encrypted,
                    tools_read_at is not null as tools_read, access_version, note, speaks
             from logins
             where (tools_read_at between $2 and $3) is not true
               and ($1 is null or id in (select login_id from profile_logins where profile_id = $1))",
        )
        .bind(profile)
        .bind(start)
        .bind(end)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    pub async fn shown_logins(&self, only: Option<i64>) -> anyhow::Result<Vec<logins::Login>> {
        let rows: Vec<ShownRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, key_header, sign_in_encrypted,
                    tools_read_at is not null as tools_read, access_version, note, speaks, problem, reason,
                    tools_read_at,
               array(select jsonb_build_object(
                       'name', name,
                       'description', coalesce(definition ->> 'description', ''),
                       'effect', effect)
                     from tools where login_id = id and listed order by name) as tools
             from logins where $1 is null or id = $1 order by label",
        )
        .bind(only)
        .fetch_all(&self.pool)
        .await?;
        let show = |row: ShownRow| {
            let login = self.login(row.login)?;
            let account = login.sign_in().and_then(|sign_in| sign_in.account.as_ref());
            let (problem, reason) = row.problem.shown(login.tools_read);
            Ok(logins::Login {
                id: login.id,
                server: login.url.origin().ascii_serialization(),
                kind: match login.credential {
                    Credential::Key { .. } => logins::Kind::Key,
                    Credential::SignIn(_) => logins::Kind::SignIn,
                    Credential::Open if login.url.query().is_some() => logins::Kind::Address,
                    Credential::Open => logins::Kind::Open,
                },
                account: account.map(|account| account.shown.clone()),
                own_client: login.own_client().is_some(),
                permissions: login.sign_in().map(SignIn::permissions).unwrap_or_default(),
                name: login.label,
                note: login.note,
                problem,
                reason,
                tools_from: row.tools_read_at,
                tools: row.tools.into_iter().map(|Json(tool)| tool).collect(),
            })
        };
        rows.into_iter().map(show).collect()
    }

    fn open_part(&self, id: i64, label: &str, stored: &[u8]) -> anyhow::Result<SecretString> {
        self.decrypt_for(id, stored)
            .with_context(|| format!("the key of the login {label:?} can't be used"))
    }

    pub(super) fn login(&self, row: LoginRow) -> anyhow::Result<Login> {
        let url = match &row.url_encrypted {
            Some(url) => self.open_part(row.id, &row.label, url)?,
            None => row.url.into(),
        };
        let key = self.open_part(row.id, &row.label, &row.key_encrypted)?;
        let credential = if let Some(sealed) = &row.sign_in_encrypted {
            let sign_in = self.open_sign_in(row.id, sealed).with_context(|| {
                format!("the sign-in of the login {:?} can't be used", row.label)
            })?;
            Credential::SignIn(Box::new(sign_in))
        } else if key.expose_secret().is_empty() {
            Credential::Open
        } else {
            let header = row.key_header.map(|name| name.parse()).transpose()?;
            Credential::Key { header, key }
        };
        Ok(Login {
            id: row.id,
            url: Url::parse(url.expose_secret()).with_context(|| {
                format!("the address of the login {:?} can't be used", row.label)
            })?,
            credential,
            label: row.label,
            note: row.note,
            tools_read: row.tools_read,
            access_version: row.access_version,
            speaks: row.speaks,
        })
    }
}
