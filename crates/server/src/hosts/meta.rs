//! The runtime's META repository as a start reads it, while some repository
//! rows may not be readable.

use helmsmith_protocol::feedback::{effective_meta_repo, FeedbackSettings, FEEDBACK_KEY};
use helmsmith_protocol::ids::RepoId;

use crate::store::repos::ReadableRepos;
use crate::store::{Store, StoreError};

/// The runtime's META repository as [`readable_meta_repo`] reads it, while
/// some repository rows may not be readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadMeta {
    /// META, or none, whatever the rows that cannot be read hold.
    Known(Option<RepoId>),
    /// A row that cannot be read could be META.
    Unreadable,
}

/// Feedback's `meta_repo` over `read`'s repositories, past those whose rows
/// cannot be read ([`meta_past_unreadable`]).
///
/// # Errors
///
/// [`StoreError`] when the stored setting cannot be read.
pub(crate) async fn readable_meta_repo(
    store: &Store,
    read: &ReadableRepos,
) -> Result<ReadMeta, StoreError> {
    let stored: Option<FeedbackSettings> = store.get_setting(FEEDBACK_KEY).await?;
    Ok(meta_past_unreadable(
        stored.and_then(|s| s.meta_repo_id),
        read,
    ))
}

/// [`effective_meta_repo`] of `stored` over `read`'s repositories, unless a
/// row that cannot be read could change it: `stored` names that row, or no
/// stored choice holds and fewer than two of the repositories read have
/// source control, so that row could be the only one with it.
fn meta_past_unreadable(stored: Option<RepoId>, read: &ReadableRepos) -> ReadMeta {
    let mut eligible = read.repos.iter().filter(|r| !r.is_plain());
    let holds = stored.is_some_and(|id| eligible.clone().any(|r| r.id == id));
    let could_be_the_only_one = !holds && !read.unreadable.is_empty() && eligible.nth(1).is_none();
    if stored.is_some_and(|id| read.cannot_read(id)) || could_be_the_only_one {
        ReadMeta::Unreadable
    } else {
        ReadMeta::Known(effective_meta_repo(stored, &read.repos))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::Utc;
    use helmsmith_protocol::agent::{Repo, SourceControl};

    use super::*;

    fn repo(name: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: PathBuf::from(format!("/path/to/{name}")),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn meta_is_unknown_only_when_a_row_that_cannot_be_read_could_be_it() {
        let (web, docs) = (repo("shop-web"), repo("shop-docs"));
        let lost = RepoId::new();
        let read = |repos: &[&Repo], unreadable: Vec<Option<RepoId>>| ReadableRepos {
            repos: repos.iter().map(|r| (*r).clone()).collect(),
            unreadable,
        };
        let two = read(&[&web, &docs], vec![Some(lost)]);
        let one = read(&[&web], vec![Some(lost)]);

        // The stored choice is the row that cannot be read.
        assert_eq!(meta_past_unreadable(Some(lost), &two), ReadMeta::Unreadable);
        // A stored choice that is read holds, whatever the other rows hold.
        assert_eq!(
            meta_past_unreadable(Some(docs.id), &two),
            ReadMeta::Known(Some(docs.id))
        );
        assert_eq!(
            meta_past_unreadable(Some(web.id), &one),
            ReadMeta::Known(Some(web.id))
        );
        // With no choice, two read with source control: none is META, whatever that row holds.
        assert_eq!(meta_past_unreadable(None, &two), ReadMeta::Known(None));
        // One read with source control: that row could be another, or the only one.
        assert_eq!(meta_past_unreadable(None, &one), ReadMeta::Unreadable);
        assert_eq!(
            meta_past_unreadable(None, &read(&[&web], vec![None])),
            ReadMeta::Unreadable
        );
        // Every row read: as `meta_repo` reads it.
        assert_eq!(
            meta_past_unreadable(None, &read(&[&web], vec![])),
            ReadMeta::Known(Some(web.id))
        );
    }
}
