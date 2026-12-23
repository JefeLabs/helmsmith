//! An intent's References as this runtime checks and gives them: the checks
//! that need this computer (the pushed secret-file patterns and the keys in
//! the home folder of the OS user the daemon runs as), and what the brief
//! says of each. Nothing here logs a path, a label or a file's text.

use std::path::{Path, PathBuf};

use helmsmith_kernel::paths::repo_folder_name;
use helmsmith_protocol::intent::{name_text, Intent};
use helmsmith_protocol::references::{reference_refusal, Reference, ReferenceAt};
use helmsmith_protocol::secret_files::is_home_secret;

use crate::brief::{Given, GivenReference};
use crate::error::{self, IntentError};
use crate::IntentService;

impl IntentService {
    /// The home folder of the OS user the daemon runs as, canonical, whose
    /// keys no Reference may name; `None`: not known, and that check is
    /// skipped (said once, here, by class).
    pub fn set_user_home(&self, home: Option<PathBuf>) {
        let home = home.map(|home| std::fs::canonicalize(&home).unwrap_or(home));
        if home.is_none() {
            tracing::warn!("no home folder is known: References to its keys are not checked");
        }
        *self
            .inner
            .user_home
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = home;
    }

    /// The home set by [`Self::set_user_home`].
    fn user_home(&self) -> Option<PathBuf> {
        self.inner
            .user_home
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The secret-file patterns pushed to this runtime, beside the defaults.
    /// None are pushed to a runtime yet.
    pub(crate) async fn secret_patterns(&self) -> Vec<String> {
        Vec::new()
    }

    /// The checks of `refs` that need this computer, after
    /// [`helmsmith_protocol::references::check_references`]: each
    /// repository is one of this runtime's; no path or file is a secret by
    /// the pushed patterns; and no file lies among the home folder's keys.
    ///
    /// # Errors
    ///
    /// `Invalid` naming the Reference's number and the rule, never its text;
    /// the store's.
    pub(crate) async fn refuse_secret_references(
        &self,
        refs: &[Reference],
    ) -> Result<(), IntentError> {
        let patterns = self.secret_patterns().await;
        let home = self.user_home();
        for (n, r) in refs.iter().enumerate() {
            let refuse = |why: &str| IntentError::Invalid(format!("Reference {}: {why}", n + 1));
            match &r.at {
                ReferenceAt::Repo { repo_id, path, .. } => {
                    if let Some(refused) = reference_refusal(path, &patterns) {
                        return Err(refuse(refused.sentence()));
                    }
                    let repo = error::named_repo(&self.inner.store, *repo_id)
                        .await?
                        .ok_or_else(|| refuse("no such repository on this runtime."))?;
                    if let Some(home) = &home {
                        if lies_among_keys(home, &repo.path, path).await {
                            return Err(refuse(
                                helmsmith_protocol::references::Refused::Secret.sentence(),
                            ));
                        }
                    }
                }
                ReferenceAt::Artifact { file, .. } => {
                    if let Some(refused) = reference_refusal(file, &patterns) {
                        return Err(refuse(refused.sentence()));
                    }
                }
            }
        }
        Ok(())
    }

    /// What `intent`'s brief says of each of its References where nothing is
    /// copied: each is listed by its repository's folder and path, or as an
    /// artifact's file, as not copied here.
    pub(crate) async fn references_not_copied(
        &self,
        intent: &Intent,
    ) -> Result<Vec<GivenReference>, IntentError> {
        let mut given = Vec::with_capacity(intent.references.len());
        for r in &intent.references {
            let why = match &r.at {
                ReferenceAt::Repo { repo_id, path, .. } => {
                    let folder = error::named_repo(&self.inner.store, *repo_id)
                        .await?
                        .map_or_else(
                            || "a repository not on this runtime".to_owned(),
                            |repo| name_text(&repo_folder_name(&repo.path)),
                        );
                    format!("{folder}: {path} (not copied here)")
                }
                ReferenceAt::Artifact { file, .. } => {
                    format!("an artifact's {file} (not copied here)")
                }
            };
            given.push(GivenReference {
                kind: r.kind,
                label: r.shown_label(),
                given: Given::NotGiven(why),
            });
        }
        Ok(given)
    }
}

/// Whether `path` of the repository at `folder` lies among the keys of
/// `home` (canonical), by the repository's canonical folder.
async fn lies_among_keys(home: &Path, folder: &Path, path: &str) -> bool {
    let folder = tokio::fs::canonicalize(folder)
        .await
        .unwrap_or_else(|_| folder.to_path_buf());
    is_home_secret(home, &folder.join(path))
}
