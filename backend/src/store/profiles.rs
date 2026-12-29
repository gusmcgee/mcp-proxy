//! Profiles with a name, and servers that need no sign-in.

use super::{Store, logins::origin};
use anyhow::Context;

pub struct Profile {
    pub id: String,
    pub name: String,
    /// The name of each, and its URL without the path and what follows, which can hold a key.
    pub servers: Vec<(String, String)>,
}

impl Store {
    /// Whether a login or server can have this name. Postgres refuses the others too.
    pub fn is_label(name: &str) -> bool {
        let allowed = |it: u8| matches!(it, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
        (1..=16).contains(&name.len()) && name.bytes().all(allowed) && !name.contains("__")
    }

    /// Adds a profile with a random ID, unless the name is taken.
    pub async fn make_profile(&self, name: &str) -> anyhow::Result<Option<Profile>> {
        let id = random_id()?;
        let added = sqlx::query(
            "insert into profiles (id, name) values ($1, $2) on conflict (name) do nothing",
        )
        .bind(&id)
        .bind(name)
        .execute(&self.pool)
        .await?;
        Ok((added.rows_affected() == 1).then(|| Profile {
            id,
            name: name.to_owned(),
            servers: Vec::new(),
        }))
    }

    /// All profiles, by name.
    pub async fn profiles(&self) -> anyhow::Result<Vec<Profile>> {
        self.read_profiles(None).await
    }

    pub async fn profile(&self, id: &str) -> anyhow::Result<Option<Profile>> {
        if !Self::can_hold(id) {
            return Ok(None);
        }
        Ok(self.read_profiles(Some(id)).await?.pop())
    }

    async fn read_profiles(&self, only: Option<&str>) -> anyhow::Result<Vec<Profile>> {
        let rows: Vec<(String, String, Vec<String>, Vec<String>)> = sqlx::query_as(
            "select profiles.id, coalesce(name, profiles.id) as shown,
               array_remove(array_agg(label order by label), null),
               array_remove(array_agg(url order by label), null)
             from profiles
             left join profile_logins on profile_id = profiles.id
             left join logins on login_id = logins.id
             where $1 is null or profiles.id = $1
             group by profiles.id order by shown",
        )
        .bind(only)
        .fetch_all(&self.pool)
        .await?;
        let profiles = rows.into_iter().map(|(id, name, labels, urls)| Profile {
            id,
            name,
            servers: labels
                .into_iter()
                .zip(urls.iter().map(|url| origin(url)))
                .collect(),
        });
        Ok(profiles.collect())
    }

    /// Adds a server that needs no sign-in to a profile, unless the name is taken. Returns the ID of its login.
    pub async fn add_server(
        &self,
        profile: &str,
        name: &str,
        url: &str,
    ) -> anyhow::Result<Option<i64>> {
        let mut transaction = self.pool.begin().await?;
        // Both are encrypted for this one id, so the row has to exist first.
        let login: Option<i64> = sqlx::query_scalar(
            "insert into logins (label, url, key_encrypted) values ($1, $2, '')
             on conflict (label) do nothing returning id",
        )
        .bind(name)
        .bind(origin(url))
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(login) = login else {
            return Ok(None);
        };
        sqlx::query("update logins set url_encrypted = $2, key_encrypted = $3 where id = $1")
            .bind(login)
            .bind(self.encrypt(login, url)?)
            .bind(self.encrypt(login, "")?)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("insert into profile_logins (profile_id, login_id) values ($1, $2)")
            .bind(profile)
            .bind(login)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(Some(login))
    }
}

/// 22 letters and digits, which nobody can guess.
fn random_id() -> anyhow::Result<String> {
    let characters = ('0'..='9').chain('A'..='Z').chain('a'..='z');
    let characters: Vec<_> = characters.collect();
    let random = || {
        let number = getrandom::u64().context("the system gives no random numbers")?;
        Ok(characters[(number % characters.len() as u64) as usize])
    };
    std::iter::repeat_with(random).take(22).collect()
}
