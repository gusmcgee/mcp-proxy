//! The tools of each login, and which of them a call goes to.

use super::{
    Store,
    logins::{Login, Row},
};
use sqlx::FromRow;
use std::collections::BTreeMap;

/// A login, and the tool that was looked for: what its server calls it, and whether it wants headers.
#[derive(FromRow)]
struct Found {
    #[sqlx(flatten)]
    login: Row,
    name: String,
    wants_headers: bool,
}

impl Store {
    /// Saves all the tools a login has now, in place of the ones it had. Leaves out names that it can't hold.
    ///
    /// Each comes with whether it wants some of its parameters repeated as headers.
    pub async fn save_tools(&self, login: i64, tools: &[(String, bool)]) -> anyhow::Result<()> {
        let mut now = BTreeMap::new();
        for (name, wants_headers) in tools.iter().filter(|(name, _)| Self::can_hold(name)) {
            *now.entry(name.as_str()).or_default() |= wants_headers;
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
        // Every listing ends up here, and the tools rarely change.
        if read && now == names.iter().map(String::as_str).zip(wants).collect() {
            return Ok(());
        }
        let (names, wants): (Vec<_>, Vec<_>) = now.into_iter().unzip();

        let mut transaction = self.pool.begin().await?;
        // This locks the login's row first, so two lists saved at once can't end up mixed.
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

    /// Which login of the profile a call to `name` goes to, what its server calls that tool, and whether the tool wants
    /// headers.
    ///
    /// Names are compared whole and never split. `a_` with the tool `x` and `a` with the tool `_x` are both `a___x`,
    /// and a name that two logins share belongs to neither.
    pub async fn find(
        &self,
        profile: &str,
        name: &str,
    ) -> anyhow::Result<Option<(Login, String, bool)>> {
        if name.contains('\0') {
            return Ok(None);
        }
        let mut rows: Vec<Found> = sqlx::query_as(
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
        let Some(Found {
            login,
            name,
            wants_headers,
        }) = rows.pop()
        else {
            return Ok(None);
        };
        if !rows.is_empty() {
            return Ok(None);
        }
        Ok(Some((self.login(login)?, name, wants_headers)))
    }

    /// The names that `find` doesn't find because several logins of the profile share them.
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
