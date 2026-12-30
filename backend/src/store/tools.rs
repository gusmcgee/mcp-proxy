use super::{
    Store,
    logins::{Login, LoginRow},
};
use sqlx::FromRow;
use std::collections::BTreeMap;

pub struct SavedTool {
    pub name: String,
    pub wants_headers: bool,
}

pub struct Route {
    pub login: Login,
    pub name_on_server: String,
    pub wants_headers: bool,
}

#[derive(FromRow)]
struct FoundRow {
    #[sqlx(flatten)]
    login: LoginRow,
    name: String,
    wants_headers: bool,
}

impl Store {
    pub async fn replace_tools(&self, login: i64, tools: &[SavedTool]) -> anyhow::Result<()> {
        let mut now = BTreeMap::new();
        for tool in tools.iter().filter(|tool| Self::can_hold(&tool.name)) {
            *now.entry(tool.name.as_str()).or_default() |= tool.wants_headers;
        }
        let (read, names, wants): (bool, Vec<String>, Vec<bool>) = sqlx::query_as(
            "select tools_read,
                    array(select name from tools where login_id = id order by name),
                    array(select wants_headers from tools where login_id = id order by name)
             from logins where id = $1",
        )
        .bind(login)
        .fetch_one(&self.pool)
        .await?;
        let unchanged = read && now == names.iter().map(String::as_str).zip(wants).collect();
        if unchanged {
            return Ok(());
        }
        let (names, wants): (Vec<_>, Vec<_>) = now.into_iter().unzip();

        let mut transaction = self.pool.begin().await?;
        sqlx::query("update logins set tools_read = true where id = $1")
            .bind(login)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("delete from tools where login_id = $1")
            .bind(login)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "insert into tools (login_id, name, wants_headers)
             select $1, * from unnest($2::text[], $3::boolean[])",
        )
        .bind(login)
        .bind(names)
        .bind(wants)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn find(&self, profile: &str, name: &str) -> anyhow::Result<Option<Route>> {
        if name.contains('\0') {
            return Ok(None);
        }
        let mut rows: Vec<FoundRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, tools_read, name, wants_headers
             from logins
             join profile_logins on profile_logins.login_id = id
             join tools on tools.login_id = id
             where profile_id = $1 and label || '__' || name = $2",
        )
        .bind(profile)
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        let only = rows.pop().filter(|_| rows.is_empty());
        only.map(|row| {
            Ok(Route {
                login: self.login(row.login)?,
                name_on_server: row.name,
                wants_headers: row.wants_headers,
            })
        })
        .transpose()
    }

    pub async fn shared_names(&self, profile: &str) -> anyhow::Result<Vec<String>> {
        let names = sqlx::query_scalar(
            "select label || '__' || name from logins
             join profile_logins on profile_logins.login_id = id
             join tools on tools.login_id = id
             where profile_id = $1 group by 1 having count(*) > 1",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        Ok(names)
    }
}
