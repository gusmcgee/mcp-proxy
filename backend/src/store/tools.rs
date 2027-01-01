use super::{
    Store,
    logins::{Login, LoginRow},
};
use crate::clock;
use anyhow::Context;
use rmcp::model::Tool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgTransaction, types::Json};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use utoipa::ToSchema;

pub struct Route {
    pub login: Login,
    pub name_on_server: String,
    pub wants_headers: bool,
    pub listed_at: Option<OffsetDateTime>,
}

pub enum Found {
    Route(Box<Route>),
    Off { login: String },
    Unknown,
}

#[derive(FromRow)]
struct FoundRow {
    #[sqlx(flatten)]
    login: LoginRow,
    name: String,
    wants_headers: bool,
    switched_on: bool,
    tools_read_at: Option<OffsetDateTime>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Read,
    Change,
    Delete,
}

impl Effect {
    fn of(tool: &Tool) -> Self {
        let says = tool.annotations.as_ref();
        if says.is_some_and(|it| it.read_only_hint == Some(true)) {
            Self::Read
        } else if says.is_some_and(|it| it.destructive_hint == Some(false)) {
            Self::Change
        } else {
            Self::Delete
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Change => "change",
            Self::Delete => "delete",
        }
    }
}

pub struct Listed {
    definition: Value,
    wants_headers: bool,
    pub effect: Effect,
}

impl Listed {
    pub fn description(&self) -> &str {
        self.definition["description"].as_str().unwrap_or_default()
    }
}

impl Store {
    pub fn listed(tools: &[Tool]) -> anyhow::Result<BTreeMap<&str, Listed>> {
        let mut listed = BTreeMap::new();
        for tool in tools.iter().filter(|tool| Self::can_hold(&tool.name)) {
            let definition = serde_json::to_value(tool)?;
            if holds_a_zero(&definition) {
                continue;
            }
            let wants_headers = mentions_headers(&definition["inputSchema"]);
            let effect = Effect::of(tool);
            listed
                .entry(&*tool.name)
                .and_modify(|same_name: &mut Listed| {
                    same_name.wants_headers |= wants_headers;
                    same_name.effect = same_name.effect.max(effect);
                })
                .or_insert(Listed {
                    definition,
                    wants_headers,
                    effect,
                });
        }
        Ok(listed)
    }

    pub async fn save_tools(
        &self,
        login: i64,
        access_version: i32,
        tools: &[Tool],
    ) -> anyhow::Result<()> {
        let mut names = Vec::new();
        let mut definitions = Vec::new();
        let mut wants = Vec::new();
        let mut effects = Vec::new();
        for (name, tool) in Self::listed(tools)? {
            names.push(name);
            definitions.push(tool.definition);
            wants.push(tool.wants_headers);
            effects.push(tool.effect.name());
        }

        let mut change = self.pool.begin().await?;
        lock_switches(&mut change, login).await?;
        let saved = sqlx::query(
            "update logins
             set tools_read = true, tools_read_at = $2, problem = nullif(problem, 'no_answer')
             where id = $1 and access_version = $3",
        )
        .bind(login)
        .bind(clock::now())
        .bind(access_version)
        .execute(&mut *change)
        .await?;
        if saved.rows_affected() == 0 {
            return Ok(());
        }
        sqlx::query(
            "delete from tool_switches using unnest($2::text[], $3::text[]) as now (name, effect)
             where login_id = $1 and tool = now.name and was_read_only and now.effect <> 'read'",
        )
        .bind(login)
        .bind(&names)
        .bind(&effects)
        .execute(&mut *change)
        .await?;
        sqlx::query(
            "update tool_switches set was_read_only = true
             from unnest($2::text[], $3::text[]) as now (name, effect)
             where login_id = $1 and tool = now.name and not was_read_only and now.effect = 'read'",
        )
        .bind(login)
        .bind(&names)
        .bind(&effects)
        .execute(&mut *change)
        .await?;
        sqlx::query(
            "update tools set listed = false where login_id = $1 and listed and name <> all($2)",
        )
        .bind(login)
        .bind(&names)
        .execute(&mut *change)
        .await?;
        sqlx::query(
            "insert into tools (login_id, name, effect, definition, wants_headers)
             select $1, * from unnest($2::text[], $3::text[], $4::jsonb[], $5::boolean[])
             on conflict (login_id, name) do update
               set effect = excluded.effect, definition = excluded.definition,
                   wants_headers = excluded.wants_headers, listed = true
               where (tools.effect, tools.definition, tools.wants_headers, tools.listed)
                 is distinct from (excluded.effect, excluded.definition, excluded.wants_headers, true)",
        )
        .bind(login)
        .bind(&names)
        .bind(&effects)
        .bind(definitions)
        .bind(wants)
        .execute(&mut *change)
        .await?;
        switch_on_what_reads(&mut change, login).await?;
        change.commit().await?;
        Ok(())
    }

    pub async fn put_in_profile(
        &self,
        change: &mut PgTransaction<'_>,
        profile: &str,
        login: i64,
    ) -> anyhow::Result<()> {
        let has_a_list = lock_switches(change, login).await?;
        let has_a_list = has_a_list.context("the login is gone")?;
        sqlx::query(
            "insert into profile_logins (profile_id, login_id) values ($1, $2)
             on conflict do nothing",
        )
        .bind(profile)
        .bind(login)
        .execute(&mut **change)
        .await?;
        if has_a_list {
            switch_on_what_reads(change, login).await?;
        }
        Ok(())
    }

    pub async fn switch(
        &self,
        profile: &str,
        login: i64,
        on: &[String],
        off: &[String],
    ) -> anyhow::Result<bool> {
        let mut texts = on.iter().chain(off).map(String::as_str).chain([profile]);
        if !texts.all(Self::can_hold) {
            return Ok(false);
        }
        let mut change = self.pool.begin().await?;
        let can_switch: Option<bool> = sqlx::query_scalar(
            "select $3::text[] <@ array(select name from tools where login_id = id and listed)
             from logins join profile_logins on login_id = id
             where profile_id = $1 and id = $2 for update of logins",
        )
        .bind(profile)
        .bind(login)
        .bind(on)
        .fetch_optional(&mut *change)
        .await?;
        if can_switch != Some(true) {
            return Ok(false);
        }
        sqlx::query(
            "insert into tool_switches (profile_id, login_id, tool, was_read_only)
             select $1, $2, name, effect = 'read' from tools
             where login_id = $2 and name = any($3) on conflict do nothing",
        )
        .bind(profile)
        .bind(login)
        .bind(on)
        .execute(&mut *change)
        .await?;
        sqlx::query(
            "delete from tool_switches where profile_id = $1 and login_id = $2 and tool = any($3)",
        )
        .bind(profile)
        .bind(login)
        .bind(off)
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(true)
    }

    pub async fn switch_on_before_any_list(
        &self,
        profile: &str,
        label: &str,
        tools: &[String],
    ) -> anyhow::Result<()> {
        sqlx::query(
            "insert into tool_switches (profile_id, login_id, tool, was_read_only)
             select $1, id, unnest($3::text[]), false from logins where label = $2",
        )
        .bind(profile)
        .bind(label)
        .bind(tools)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn find(&self, profile: &str, name: &str) -> anyhow::Result<Found> {
        Ok(match self.find_row(profile, name).await? {
            Some(row) if row.switched_on => Found::Route(Box::new(self.route(row)?)),
            Some(row) => Found::Off {
                login: row.login.label,
            },
            None => Found::Unknown,
        })
    }

    async fn find_row(&self, profile: &str, name: &str) -> anyhow::Result<Option<FoundRow>> {
        if name.contains('\0') {
            return Ok(None);
        }
        let mut rows: Vec<FoundRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, key_header, sign_in_encrypted,
                    tools_read_at is not null as tools_read, access_version, tools_read_at, name, wants_headers,
                    tool is not null as switched_on
             from logins
             join profile_logins on profile_logins.login_id = id
             join tools on tools.login_id = id
             left join tool_switches on tool_switches.profile_id = profile_logins.profile_id
               and tool_switches.login_id = id and tool = name
             where profile_logins.profile_id = $1 and listed and label || '__' || name = $2",
        )
        .bind(profile)
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.pop().filter(|_| rows.is_empty()))
    }

    fn route(&self, row: FoundRow) -> anyhow::Result<Route> {
        Ok(Route {
            login: self.login(row.login)?,
            name_on_server: row.name,
            wants_headers: row.wants_headers,
            listed_at: row.tools_read_at,
        })
    }

    pub async fn offered(&self, profile: &str) -> anyhow::Result<Vec<Tool>> {
        let tools: Vec<(String, Json<Tool>)> = sqlx::query_as(
            "select shown, definition from (
               select label, name, label || '__' || name as shown, definition, tool,
                      count(*) over (partition by label || '__' || name) as logins_with_it
               from logins
               join profile_logins on profile_logins.login_id = id
               join tools on tools.login_id = id
               left join tool_switches on tool_switches.profile_id = profile_logins.profile_id
                 and tool_switches.login_id = id and tool = name
               where profile_logins.profile_id = $1 and listed
             ) as of_this_profile
             where tool is not null and definition is not null and logins_with_it = 1
             order by label, name",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        let named = tools.into_iter().map(|(shown, Json(mut tool))| {
            tool.name = shown.into();
            tool
        });
        Ok(named.collect())
    }

    pub async fn can_change(&self, profile: &str) -> anyhow::Result<Vec<String>> {
        let names = sqlx::query_scalar(
            "select distinct label || '__' || name as shown from logins
             join tools on tools.login_id = id
             join tool_switches on tool_switches.login_id = id and tool = name
             where profile_id = $1 and listed and effect <> 'read' order by shown",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        Ok(names)
    }
}

async fn lock_switches(change: &mut PgTransaction<'_>, login: i64) -> anyhow::Result<Option<bool>> {
    let has_a_list =
        sqlx::query_scalar("select tools_read_at is not null from logins where id = $1 for update")
            .bind(login)
            .fetch_optional(&mut **change)
            .await?;
    Ok(has_a_list)
}

async fn switch_on_what_reads(change: &mut PgTransaction<'_>, login: i64) -> anyhow::Result<()> {
    sqlx::query(
        "insert into tool_switches (profile_id, login_id, tool, was_read_only)
         select profile_id, login_id, name, true from profile_logins join tools using (login_id)
         where login_id = $1 and not started and effect = 'read' and listed
         on conflict do nothing",
    )
    .bind(login)
    .execute(&mut **change)
    .await?;
    sqlx::query("update profile_logins set started = true where login_id = $1 and not started")
        .bind(login)
        .execute(&mut **change)
        .await?;
    Ok(())
}

fn holds_a_zero(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(parts) => parts.iter().any(holds_a_zero),
        Value::Object(parts) => parts
            .iter()
            .any(|(name, part)| name.contains('\0') || holds_a_zero(part)),
        _ => false,
    }
}

fn mentions_headers(schema: &Value) -> bool {
    match schema {
        Value::Object(parts) => {
            parts.contains_key("x-mcp-header") || parts.values().any(mentions_headers)
        }
        Value::Array(parts) => parts.iter().any(mentions_headers),
        _ => false,
    }
}
