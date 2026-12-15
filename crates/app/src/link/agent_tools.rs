//! The reads the app sends to the daemon about an agent's folder: one folder of it, and what
//! the agent's branch changes. Nothing here logs: a folder's names and paths are the
//! person's own.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::ClientError;
use smithagents_core::agent_files::{
    AgentChanges, ChangedFile, ChangesListing, CopyState, FolderListing,
};
use smithagents_core::ids::AgentId;

use super::{DaemonLink, LinkError};

/// The reads of an agent's folder. [`DaemonLink`] is the production implementation;
/// headless tests inject a fake through `ShellOptions::agent_tool_commands`. The futures are
/// `'static` and need not be `Send`, as for [`HostCommands`](super::HostCommands).
pub trait AgentToolCommands {
    /// `GET /v1/agents/{id}/files`: the folder at `path`, relative to the agent's folder and
    /// separated by `/`; empty for the agent's folder itself.
    fn files(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>>;
    /// `GET /v1/agents/{id}/changes`: what the agent's branch changes since its base.
    fn changes(&self, agent: AgentId)
        -> LocalBoxFuture<'static, Result<ChangesListing, LinkError>>;
}

/// The daemon's answer of each working copy's changes, as the one listing the Changed files
/// panel reads: one copy's is that copy's listing; several are one listing, each copy's paths
/// (a rename's old path too) after its name and `/`, in the copies' order, `base` the first
/// copy's, `git` if any copy's is, and `truncated` if any copy's is.
///
/// # Errors
///
/// The refusal the daemon answered for a folder read past its time (504
/// `agent_files_timeout`) when a copy's read timed out, for a folder that is gone (400
/// `invalid_path`) when a copy's folder is gone, and for a folder git could not read (500
/// `git_error`) when a copy is unreadable: the first such copy's.
pub fn fold_changes(answer: AgentChanges) -> Result<ChangesListing, LinkError> {
    if let Some(refusal) = answer.copies.iter().find_map(|copy| not_read(copy.state)) {
        return Err(refusal);
    }
    let several = answer.copies.len() > 1;
    let mut folded = ChangesListing {
        base: answer.copies.first().and_then(|copy| copy.base.clone()),
        ..ChangesListing::plain()
    };
    for copy in answer.copies {
        folded.git |= copy.git;
        folded.truncated |= copy.truncated;
        let name = copy.name;
        let under = |path: String| {
            if several {
                format!("{name}/{path}")
            } else {
                path
            }
        };
        folded
            .files
            .extend(copy.files.into_iter().map(|file| ChangedFile {
                path: under(file.path),
                from: file.from.map(under),
                ..file
            }));
    }
    Ok(folded)
}

/// The refusal the daemon answered for its one folder in `state`, before it read each working
/// copy (for a copy git could not read, its 500 `git_error` with a fixed sentence); `None` for
/// a copy that was read.
fn not_read(state: CopyState) -> Option<LinkError> {
    let (status, code, message) = match state {
        CopyState::Read => return None,
        CopyState::TimedOut => (
            504,
            "agent_files_timeout",
            "reading the agent's folder took too long",
        ),
        CopyState::Gone => (
            400,
            "invalid_path",
            "a path is relative to the agent's folder, separated by /, and stays inside it",
        ),
        CopyState::Unreadable => (500, "git_error", "This working copy could not be read."),
    };
    Some(LinkError::Client(ClientError::Api {
        status,
        code: code.to_owned(),
        message: message.to_owned(),
    }))
}

impl AgentToolCommands for DaemonLink {
    fn files(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.agent_files(agent, &path).await?) })
            .boxed_local()
    }

    fn changes(
        &self,
        agent: AgentId,
    ) -> LocalBoxFuture<'static, Result<ChangesListing, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { fold_changes(c.agent_changes(agent).await?) })
            .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::agent_files::{ChangeStatus, CopyChanges};
    use smithagents_core::ids::RepoId;

    use super::*;
    use CopyState::Read;

    fn answer(copies: Vec<CopyChanges>) -> AgentChanges {
        AgentChanges { copies }
    }

    /// A copy named `name`, read as `state`, on `main`, with each of `paths` modified.
    fn copy(name: &str, state: CopyState, paths: &[&str]) -> CopyChanges {
        CopyChanges {
            name: name.into(),
            repo_id: RepoId::new(),
            git: true,
            base: Some("main".into()),
            files: paths
                .iter()
                .map(|path| ChangedFile {
                    path: (*path).into(),
                    status: ChangeStatus::Modified,
                    from: None,
                    added: Some(1),
                    removed: Some(0),
                    binary: false,
                })
                .collect(),
            truncated: false,
            state,
        }
    }

    fn paths(listing: &ChangesListing) -> Vec<&str> {
        listing.files.iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn one_copy_folds_to_today_s_listing() {
        let folded =
            fold_changes(answer(vec![copy("shop-web", CopyState::Read, &["a.txt"])])).unwrap();
        assert_eq!(paths(&folded), ["a.txt"]);
        assert_eq!(folded.base.as_deref(), Some("main"));
    }

    #[test]
    fn several_copies_fold_with_their_names_before_their_paths() {
        let folded = fold_changes(answer(vec![
            copy("shop-web", Read, &["a.txt"]),
            copy("shop-api", Read, &["b.rs"]),
        ]))
        .unwrap();
        assert_eq!(paths(&folded), ["shop-web/a.txt", "shop-api/b.rs"]);
    }

    #[test]
    fn a_fold_prefixes_a_rename_s_old_path_and_has_git_if_any_copy_has() {
        let mut api = copy("shop-api", Read, &["b.rs"]);
        api.files[0].from = Some("a.rs".into());
        let folded = fold_changes(answer(vec![
            CopyChanges {
                git: false,
                ..copy("notes", Read, &[])
            },
            api,
        ]))
        .unwrap();
        assert!(folded.git);
        assert_eq!(folded.files[0].from.as_deref(), Some("shop-api/a.rs"));
    }

    #[test]
    fn a_copy_not_read_fails_as_today_s_route_did() {
        let slow = fold_changes(answer(vec![copy("shop-web", CopyState::TimedOut, &[])]));
        assert!(
            matches!(&slow, Err(LinkError::Client(ClientError::Api { status: 504, code, .. })) if code == "agent_files_timeout"),
            "{slow:?}"
        );
        let gone = fold_changes(answer(vec![copy("shop-web", CopyState::Gone, &[])]));
        assert!(
            matches!(&gone, Err(LinkError::Client(ClientError::Api { status: 400, code, .. })) if code == "invalid_path"),
            "{gone:?}"
        );
        let unreadable = fold_changes(answer(vec![
            copy("shop-web", Read, &["a.txt"]),
            copy("shop-api", CopyState::Unreadable, &[]),
        ]));
        assert!(
            matches!(&unreadable, Err(LinkError::Client(ClientError::Api { status: 500, code, message }))
                if code == "git_error" && message == "This working copy could not be read."),
            "{unreadable:?}"
        );
    }
}
