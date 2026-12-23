//! The skill packs' rows: the list the app chose, in order, and for each
//! pack's pin the person's answer and how its fetch ended.
//!
//! An answer, a fetch and a failure belong to one pin: the pack's commit and
//! its address. A list that changes either starts that pack again with none,
//! since the person never answered for the new commit or the new host.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_kernel::store::settings::upsert_setting_in;
use helmsmith_kernel::store::{enum_from_str, enum_to_str, opt_ts, ts, Store, StoreError};
use helmsmith_protocol::skill_packs::{FetchAnswer, SkillPackChoice, SkillPackPin};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

/// Settings key that says a list was chosen: an empty list is then the
/// person's, not a list never sent.
const CHOSEN_KEY: &str = "skill_packs_chosen";

/// One pack of the list, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackRow {
    /// Its place in the list, from 0.
    pub position: i64,
    pub choice: SkillPackChoice,
    /// The person's answer for [`answered_commit`](Self::answered_commit).
    pub answer: Option<FetchAnswer>,
    pub answered_commit: Option<String>,
    /// The commit fetched, checked and renamed into its folder.
    pub fetched_commit: Option<String>,
    /// Why the last fetch of the answered commit failed, in a sentence.
    pub failure: Option<String>,
    pub fetched_at: Option<DateTime<Utc>>,
}

impl SkillPackRow {
    /// A row for `choice` at `position`, with no answer, fetch or failure.
    #[must_use]
    pub fn new(position: i64, choice: SkillPackChoice) -> SkillPackRow {
        SkillPackRow {
            position,
            choice,
            answer: None,
            answered_commit: None,
            fetched_commit: None,
            failure: None,
            fetched_at: None,
        }
    }

    /// Whether `other` is the same pin: the same pack, commit and address.
    fn same_pin(&self, other: &SkillPackPin) -> bool {
        let pin = &self.choice.pin;
        pin.pack == other.pack && pin.commit == other.commit && pin.address == other.address
    }
}

fn row_of(r: &SqliteRow) -> Result<SkillPackRow, StoreError> {
    Ok(SkillPackRow {
        position: r.try_get("position")?,
        choice: SkillPackChoice {
            pin: SkillPackPin {
                pack: r.try_get("pack")?,
                address: r.try_get("address")?,
                version: r.try_get("version")?,
                commit: r.try_get("commit_id")?,
            },
            on: r.try_get("enabled")?,
        },
        answer: r
            .try_get::<Option<String>, _>("answer")?
            .as_deref()
            .map(enum_from_str)
            .transpose()?,
        answered_commit: r.try_get("answered_commit")?,
        fetched_commit: r.try_get("fetched_commit")?,
        failure: r.try_get("failure")?,
        fetched_at: opt_ts(r, "fetched_at")?,
    })
}

/// The store's skill packs.
#[async_trait]
pub trait SkillPackRows {
    /// The list, in its order.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the read fails, [`StoreError::Corrupt`] for
    /// a row that cannot be read.
    async fn skill_pack_rows(&self) -> Result<Vec<SkillPackRow>, StoreError>;

    /// Whether a list was ever chosen, an empty one included.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] when the read fails.
    async fn skill_packs_chosen(&self) -> Result<bool, StoreError>;

    /// Replaces the list with `packs`, in their order, in one transaction,
    /// and answers the new rows. A pack whose pin is unchanged (the same
    /// commit and address) keeps its answer, fetch and failure; any other
    /// starts with none.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when a statement fails, [`StoreError::Corrupt`]
    /// for a stored row that cannot be read; nothing is changed then.
    async fn replace_skill_packs(
        &self,
        packs: &[SkillPackChoice],
    ) -> Result<Vec<SkillPackRow>, StoreError>;

    /// Records `answer` for each pin of `pins` whose row holds that very pin
    /// (its pack, commit and address), and clears its failure. A pin the list
    /// no longer holds is left out.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when a statement fails; nothing is changed then.
    async fn answer_skill_packs(
        &self,
        pins: &[SkillPackPin],
        answer: FetchAnswer,
    ) -> Result<(), StoreError>;

    /// Records how the fetch of `pin` ended: fetched at `Ok`'s time, or
    /// failed with `Err`'s sentence. Written only on that very pin (its pack,
    /// commit and address); answers whether it was.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the statement fails.
    async fn end_skill_pack_fetch(
        &self,
        pin: &SkillPackPin,
        end: Result<DateTime<Utc>, String>,
    ) -> Result<bool, StoreError>;
}

#[async_trait]
impl SkillPackRows for Store {
    async fn skill_pack_rows(&self) -> Result<Vec<SkillPackRow>, StoreError> {
        let rows = sqlx::query("SELECT * FROM skill_packs ORDER BY position")
            .fetch_all(self.reader())
            .await?;
        rows.iter().map(row_of).collect()
    }

    async fn skill_packs_chosen(&self) -> Result<bool, StoreError> {
        Ok(self.get_setting::<bool>(CHOSEN_KEY).await?.unwrap_or(false))
    }

    async fn replace_skill_packs(
        &self,
        packs: &[SkillPackChoice],
    ) -> Result<Vec<SkillPackRow>, StoreError> {
        let mut tx = self.begin_write().await?;
        let old = sqlx::query("SELECT * FROM skill_packs")
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(row_of)
            .collect::<Result<Vec<_>, _>>()?;
        let new: Vec<SkillPackRow> = (0_i64..)
            .zip(packs)
            .map(|(position, choice)| {
                let kept = old.iter().find(|row| row.same_pin(&choice.pin));
                SkillPackRow {
                    position,
                    choice: choice.clone(),
                    ..kept
                        .cloned()
                        .unwrap_or_else(|| SkillPackRow::new(position, choice.clone()))
                }
            })
            .collect();
        sqlx::query("DELETE FROM skill_packs")
            .execute(&mut *tx)
            .await?;
        for row in &new {
            insert(&mut tx, row).await?;
        }
        upsert_setting_in(&mut tx, CHOSEN_KEY, "true".to_owned()).await?;
        tx.commit().await?;
        Ok(new)
    }

    async fn answer_skill_packs(
        &self,
        pins: &[SkillPackPin],
        answer: FetchAnswer,
    ) -> Result<(), StoreError> {
        let word = enum_to_str(&answer)?;
        let mut tx = self.begin_write().await?;
        for pin in pins {
            sqlx::query(
                "UPDATE skill_packs SET answer = ?, answered_commit = commit_id, failure = NULL \
                 WHERE pack = ? AND commit_id = ? AND address = ?",
            )
            .bind(&word)
            .bind(&pin.pack)
            .bind(&pin.commit)
            .bind(&pin.address)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn end_skill_pack_fetch(
        &self,
        pin: &SkillPackPin,
        end: Result<DateTime<Utc>, String>,
    ) -> Result<bool, StoreError> {
        let (fetched_at, failure) = match end {
            Ok(at) => (Some(ts(at)), None),
            Err(sentence) => (None, Some(sentence)),
        };
        let done = sqlx::query(
            "UPDATE skill_packs SET fetched_commit = CASE WHEN ? IS NULL THEN commit_id END, \
             fetched_at = ?, failure = ? \
             WHERE pack = ? AND commit_id = ? AND address = ? AND answered_commit = commit_id \
             AND answer = 'fetch'",
        )
        .bind(failure.as_deref())
        .bind(fetched_at)
        .bind(failure.as_deref())
        .bind(&pin.pack)
        .bind(&pin.commit)
        .bind(&pin.address)
        .execute(self.writer())
        .await?;
        Ok(done.rows_affected() == 1)
    }
}

async fn insert(conn: &mut sqlx::SqliteConnection, row: &SkillPackRow) -> Result<(), StoreError> {
    let pin = &row.choice.pin;
    sqlx::query(
        "INSERT INTO skill_packs (pack, position, address, version, commit_id, enabled, answer, \
         answered_commit, fetched_commit, failure, fetched_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&pin.pack)
    .bind(row.position)
    .bind(&pin.address)
    .bind(&pin.version)
    .bind(&pin.commit)
    .bind(row.choice.on)
    .bind(row.answer.as_ref().map(enum_to_str).transpose()?)
    .bind(row.answered_commit.as_deref())
    .bind(row.fetched_commit.as_deref())
    .bind(row.failure.as_deref())
    .bind(row.fetched_at.map(ts))
    .execute(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn choice(pack: &str, commit_digit: char) -> SkillPackChoice {
        SkillPackChoice {
            pin: SkillPackPin {
                pack: pack.to_owned(),
                address: format!("https://git.example/shop/{pack}.git"),
                version: "1.0.0".to_owned(),
                commit: commit_digit.to_string().repeat(40),
            },
            on: true,
        }
    }

    /// Sets a row's answer and how its fetch ended, as a fetch would.
    pub(crate) async fn set_row(
        store: &Store,
        pack: &str,
        answer: Option<FetchAnswer>,
        fetched: bool,
        failure: Option<&str>,
    ) {
        sqlx::query(
            "UPDATE skill_packs SET answer = ?, answered_commit = CASE WHEN ? THEN commit_id END, \
             fetched_commit = CASE WHEN ? THEN commit_id END, failure = ?, \
             fetched_at = CASE WHEN ? THEN ? END WHERE pack = ?",
        )
        .bind(answer.as_ref().map(|a| enum_to_str(a).unwrap()))
        .bind(answer.is_some())
        .bind(fetched)
        .bind(failure)
        .bind(fetched)
        .bind(ts(Utc::now()))
        .bind(pack)
        .execute(store.writer())
        .await
        .unwrap();
    }

    async fn store() -> Store {
        Store::open_in_memory().await.unwrap()
    }

    #[tokio::test]
    async fn put_replaces_the_list_and_keeps_an_answer_only_while_its_commit_is_unchanged() {
        let store = store().await;
        assert!(!store.skill_packs_chosen().await.unwrap());
        store
            .replace_skill_packs(&[choice("a", '1'), choice("b", '2')])
            .await
            .unwrap();
        set_row(&store, "a", Some(FetchAnswer::Fetch), true, None).await;

        let rows = store
            .replace_skill_packs(&[choice("a", '1'), choice("c", '3')])
            .await
            .unwrap();
        assert_eq!(rows, store.skill_pack_rows().await.unwrap());
        let packs: Vec<_> = rows.iter().map(|r| r.choice.pin.pack.as_str()).collect();
        assert_eq!(packs, ["a", "c"]);
        assert_eq!(rows[0].answer, Some(FetchAnswer::Fetch));
        assert_eq!(rows[0].fetched_commit.as_deref(), Some(&*"1".repeat(40)));
        assert!(rows[0].fetched_at.is_some());
        assert_eq!(rows[1], SkillPackRow::new(1, choice("c", '3')));

        let rows = store
            .replace_skill_packs(&[choice("a", '4')])
            .await
            .unwrap();
        assert_eq!(rows[0], SkillPackRow::new(0, choice("a", '4')));

        store
            .replace_skill_packs(&[choice("a", '1')])
            .await
            .unwrap();
        set_row(&store, "a", Some(FetchAnswer::Fetch), true, None).await;
        let mut moved = choice("a", '1');
        moved.pin.address = "https://other.example/shop/a.git".to_owned();
        let rows = store.replace_skill_packs(&[moved.clone()]).await.unwrap();
        assert_eq!(rows[0], SkillPackRow::new(0, moved));
    }

    #[tokio::test]
    async fn an_empty_list_is_chosen_too() {
        let store = store().await;
        store.replace_skill_packs(&[]).await.unwrap();
        assert!(store.skill_packs_chosen().await.unwrap());
        assert!(store.skill_pack_rows().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn turning_a_pack_off_or_moving_it_keeps_its_answer() {
        let store = store().await;
        store
            .replace_skill_packs(&[choice("a", '1'), choice("b", '2')])
            .await
            .unwrap();
        set_row(&store, "a", Some(FetchAnswer::NotNow), false, None).await;
        let mut off = choice("a", '1');
        off.on = false;
        let rows = store
            .replace_skill_packs(&[choice("b", '2'), off])
            .await
            .unwrap();
        assert_eq!(rows[1].position, 1);
        assert!(!rows[1].choice.on);
        assert_eq!(rows[1].answer, Some(FetchAnswer::NotNow));
    }
}
