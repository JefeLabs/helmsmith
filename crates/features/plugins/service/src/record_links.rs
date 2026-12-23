//! Which of this daemon's agents and intents a stored record links to.
//!
//! A record links to an open agent when the record's `worktree` equals the
//! agent's worktree or the folder of one of its working copies, or its
//! `repository` and `branch` equal those of one of its working copies (for an
//! agent with no set, its own; the repository by the identity of its
//! `origin`, as [`helmsmith_kernel::repo_identity`] reads it). A container agent links
//! by the second only: its folder is the daemon's own. It links to every intent made
//! from it. It also links to the open agents and the intents that calls of
//! prompt-based operations made on it. A link is read when asked, never
//! stored, and has no event.
//!
//! The values come from the record's stored item, read by the manager
//! through the plugin's effective declaration ([`LinkKeys`]); this module
//! never sees a plugin. Nothing here is logged but a repository's id, and
//! nothing is read from disk but a repository's `origin`.
//!
//! The agents, intents, repositories and calls are other features' rows:
//! they are read through the [`RecordLinkSources`] the runtime gives.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_protocol::agent::{Agent, Repo, MAX_BRANCH_BYTES, MAX_REPOSITORY_BYTES};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::plugin::{RecordLinks, RecordRef};

use helmsmith_kernel::repo_identity::{
    repos_named_within, ALL_REMOTES_TIMEOUT, REMOTE_READ_TIMEOUT,
};
use helmsmith_kernel::store::StoreError;

/// What a record's links are read from: the calls of prompt-based
/// operations, the intents, the agents and the repositories, each kept by
/// the feature that owns it. The runtime gives it.
#[async_trait]
pub trait RecordLinkSources: Send + Sync {
    /// The agents (open ones) and intents of the calls made on `record`,
    /// newest first, at most `limit` of each.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn calls_on_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<(Vec<AgentId>, Vec<IntentId>), StoreError>;

    /// The ids of the intents made from `record`, in any state, newest
    /// first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn intents_from_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<Vec<IntentId>, StoreError>;

    /// Those of `ids` that have a row, newest first (the id settles two made
    /// at the same moment), at most `limit`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on read failure.
    async fn newest_intents(
        &self,
        ids: &[IntentId],
        limit: u32,
    ) -> Result<Vec<IntentId>, StoreError>;

    /// The open agents, or every agent, with their working copies.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError>;

    /// The repository `id`, when it has a row.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError>;
}

/// The most agents, and the most intents, a record links to.
pub const MAX_LINKS: usize = 20;

/// The longest worktree a record can name, in bytes.
pub const MAX_WORKTREE_BYTES: usize = 4096;

/// The values of a record's linking roles, read by the manager. `Debug` says
/// which are set, never their text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LinkKeys {
    /// The `worktree` role's value.
    pub worktree: Option<String>,
    /// The `repository` role's value.
    pub repository: Option<String>,
    /// The `branch` role's value.
    pub branch: Option<String>,
}

impl fmt::Debug for LinkKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |value: &Option<String>| if value.is_some() { "set" } else { "none" };
        write!(
            f,
            "LinkKeys {{ worktree: {}, repository: {}, branch: {} }}",
            shown(&self.worktree),
            shown(&self.repository),
            shown(&self.branch)
        )
    }
}

/// This daemon's open agents and the intents `record` links to, each list
/// newest first and at most [`MAX_LINKS`] long, read from `sources`.
///
/// # Errors
///
/// [`StoreError`] when the calls of operations made on the record, the
/// agents, a repository or the intents cannot be read.
pub async fn links(
    sources: &dyn RecordLinkSources,
    record: &RecordRef,
    keys: &LinkKeys,
) -> Result<RecordLinks, StoreError> {
    let limit = u32::try_from(MAX_LINKS).unwrap_or(u32::MAX);
    let (called, made) = sources.calls_on_record(record, limit).await?;
    let agents = agent_links(
        sources,
        keys,
        &called,
        REMOTE_READ_TIMEOUT,
        ALL_REMOTES_TIMEOUT,
    )
    .await?;
    let from_record = sources.intents_from_record(record, limit).await?;
    let intents = newest_intents(sources, from_record, made).await?;
    Ok(RecordLinks { agents, intents })
}

/// The intents made from the record and those its operations' calls made,
/// newest first (the id settles two made at the same moment), without
/// repeats, at most [`MAX_LINKS`], read by id and time alone. With no call's
/// intent, `from_record` as it is.
async fn newest_intents(
    sources: &dyn RecordLinkSources,
    from_record: Vec<IntentId>,
    made: Vec<IntentId>,
) -> Result<Vec<IntentId>, StoreError> {
    if made.is_empty() {
        return Ok(from_record);
    }
    let ids: Vec<IntentId> = from_record
        .into_iter()
        .chain(made)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let limit = u32::try_from(MAX_LINKS).unwrap_or(u32::MAX);
    sources.newest_intents(&ids, limit).await
}

/// The agents part of [`links`]: the open agents the keys name, and those
/// of `called` (the agents its operations' calls made) that are open, with
/// the remote reads' limits given (for this module's own test of the time
/// limits).
async fn agent_links(
    sources: &dyn RecordLinkSources,
    keys: &LinkKeys,
    called: &[AgentId],
    limit: Duration,
    overall: Duration,
) -> Result<Vec<AgentId>, StoreError> {
    let worktree = keys.worktree.as_deref().and_then(worktree_key);
    let by_branch = branch_key(keys);
    // With no linking value and no call's agent the agents are not read.
    if worktree.is_none() && by_branch.is_none() && called.is_empty() {
        return Ok(Vec::new());
    }
    let open = sources.list_agents(false).await?;
    let branch = by_branch.as_ref().map(|(_, branch)| *branch);
    let named = match &by_branch {
        Some((repository, branch)) => {
            repositories_named(sources, &open, repository, branch, limit, overall).await?
        }
        None => BTreeSet::new(),
    };
    let mut linked: Vec<&Agent> = open
        .iter()
        .filter(|agent| {
            // A call's agent links whatever its folder. A container agent's
            // folder is the daemon's own, never a record's: by the keys, it
            // links by repository and branch only.
            called.contains(&agent.id)
                || (works_on_host(agent) && worktree.is_some_and(|w| on_worktree(agent, w)))
                || branch.is_some_and(|branch| on_branch(agent, branch, &named))
        })
        .collect();
    // Newest first; the id settles two made at the same moment.
    linked.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    linked.truncate(MAX_LINKS);
    Ok(linked.into_iter().map(|agent| agent.id).collect())
}

/// The record's worktree as it is compared: absolute, at most
/// [`MAX_WORKTREE_BYTES`] long, one trailing `/` taken off. Never resolved on
/// disk.
fn worktree_key(worktree: &str) -> Option<&str> {
    if worktree.len() > MAX_WORKTREE_BYTES || !worktree.starts_with('/') {
        return None;
    }
    let trimmed = worktree.strip_suffix('/').unwrap_or(worktree);
    (!trimmed.is_empty()).then_some(trimmed)
}

/// The record's repository (in lower case and nothing else) and its branch,
/// when it names both.
fn branch_key(keys: &LinkKeys) -> Option<(String, &str)> {
    let repository = keys.repository.as_deref()?;
    let branch = keys.branch.as_deref()?;
    if repository.is_empty()
        || repository.len() > MAX_REPOSITORY_BYTES
        || branch.is_empty()
        || branch.len() > MAX_BRANCH_BYTES
    {
        return None;
    }
    Some((repository.to_lowercase(), branch))
}

/// Whether `agent` works in a folder of the daemon's own host, so that its
/// `worktree_path` can be compared with a record's folder. A container agent
/// does not, and neither does a Docker Sandboxes worktree agent: the agent
/// itself answers.
fn works_on_host(agent: &Agent) -> bool {
    agent.works_on_host()
}

/// The repository and branch pairs `agent` works on: each working copy's for
/// an agent with a set; its row's own for any other (its one copy is built
/// from that row, and is none when the repository's row cannot be read).
fn branch_pairs(agent: &Agent) -> impl Iterator<Item = (RepoId, Option<&str>)> {
    let row = (!agent.has_set).then_some((agent.repo_id, agent.branch.as_deref()));
    let copies = agent
        .working_copies
        .iter()
        .filter(|_| agent.has_set)
        .map(|copy| (copy.repo_id, copy.branch.as_deref()));
    row.into_iter().chain(copies)
}

/// Whether `agent` works on `branch` in one of the repositories `named`.
fn on_branch(agent: &Agent, branch: &str, named: &BTreeSet<RepoId>) -> bool {
    branch_pairs(agent).any(|(repo_id, on)| on == Some(branch) && named.contains(&repo_id))
}

/// Whether `agent` works in the folder `worktree` (already as compared): its
/// own folder, or the folder of one of its working copies.
fn on_worktree(agent: &Agent, worktree: &str) -> bool {
    let same = |folder: &Path| {
        folder
            .to_str()
            .is_some_and(|path| path.strip_suffix('/').unwrap_or(path) == worktree)
    };
    same(&agent.worktree_path) || agent.copy_folders().iter().any(|folder| same(folder))
}

/// The ids of the repositories the agents work on `branch` in whose `origin`
/// names `repository`. Each repository is read once.
async fn repositories_named(
    sources: &dyn RecordLinkSources,
    agents: &[Agent],
    repository: &str,
    branch: &str,
    limit: Duration,
    overall: Duration,
) -> Result<BTreeSet<RepoId>, StoreError> {
    let candidates: BTreeSet<RepoId> = agents
        .iter()
        .flat_map(branch_pairs)
        .filter(|(_, on)| *on == Some(branch))
        .map(|(repo_id, _)| repo_id)
        .collect();
    let mut repos = Vec::with_capacity(candidates.len());
    for id in candidates {
        if let Some(repo) = sources.get_repo(id).await? {
            repos.push(repo);
        }
    }
    Ok(repos_named_within(repos, repository, limit, overall).await)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Instant;

    use async_trait::async_trait;
    use chrono::Utc;
    use helmsmith_protocol::agent::{AgentProgram, AgentState, Isolation, Repo, SourceControl};
    use helmsmith_protocol::palette::palette;
    use tempfile::TempDir;

    use super::*;

    /// The agents, repositories, intents and calls a record's links are read
    /// from, kept in memory: the store's rows of the features that own them.
    #[derive(Default)]
    struct Sources {
        /// Every agent, open or closed, oldest first.
        agents: Vec<Agent>,
        repos: Vec<Repo>,
        /// The agents and intents of the calls made on the record.
        called: (Vec<AgentId>, Vec<IntentId>),
        /// The intents made from the record.
        from_record: Vec<IntentId>,
        /// Every intent that has a row, newest first.
        newest: Vec<IntentId>,
    }

    #[async_trait]
    impl RecordLinkSources for Sources {
        async fn calls_on_record(
            &self,
            _: &RecordRef,
            _: u32,
        ) -> Result<(Vec<AgentId>, Vec<IntentId>), StoreError> {
            Ok(self.called.clone())
        }

        async fn intents_from_record(
            &self,
            _: &RecordRef,
            _: u32,
        ) -> Result<Vec<IntentId>, StoreError> {
            Ok(self.from_record.clone())
        }

        async fn newest_intents(
            &self,
            ids: &[IntentId],
            limit: u32,
        ) -> Result<Vec<IntentId>, StoreError> {
            let limit = usize::try_from(limit).unwrap_or(usize::MAX);
            let newest = self.newest.iter().filter(|id| ids.contains(id));
            Ok(newest.take(limit).copied().collect())
        }

        async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError> {
            let listed = self
                .agents
                .iter()
                .filter(|a| include_closed || a.closed_at.is_none());
            Ok(listed.cloned().collect())
        }

        async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError> {
            Ok(self.repos.iter().find(|repo| repo.id == id).cloned())
        }
    }

    #[tokio::test]
    async fn the_links_are_read_through_the_sources_they_are_given() {
        let repo_id = RepoId::new();
        let open = agent_at(repo_id, Path::new("/path/to/open"), Some("knob"));
        let closed = Agent {
            closed_at: Some(Utc::now()),
            ..agent_at(repo_id, Path::new("/path/to/closed"), Some("knob"))
        };
        let (made, from_record, other) = (IntentId::new(), IntentId::new(), IntentId::new());
        let sources = Sources {
            agents: vec![open.clone(), closed.clone()],
            called: (vec![open.id, closed.id], vec![made]),
            from_record: vec![from_record],
            newest: vec![other, from_record, made],
            ..Sources::default()
        };
        let record = RecordRef {
            plugin_id: "tracker".into(),
            resource: "issue".into(),
            id: "#8".into(),
        };

        let found = links(&sources, &record, &LinkKeys::default())
            .await
            .unwrap_or_else(|e| panic!("links: {e}"));

        assert_eq!(found.agents, [open.id], "a closed call's agent is not open");
        assert_eq!(found.intents, [from_record, made]);
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A git repository at `<tmp>/<name>` with one commit and `origin` at
    /// `remote` when there is one (a made-up address, never fetched from).
    fn repo_dir(tmp: &TempDir, name: &str, remote: Option<&str>) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        if let Some(remote) = remote {
            git(&dir, &["remote", "add", "origin", remote]);
        }
        dir
    }

    fn add(sources: &mut Sources, dir: PathBuf) -> Repo {
        let repo = Repo {
            id: RepoId::new(),
            path: dir,
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: Utc::now(),
        };
        sources.repos.push(repo.clone());
        repo
    }

    fn agent_at(repo_id: RepoId, worktree: &Path, branch: Option<&str>) -> Agent {
        Agent {
            id: AgentId::new(),
            name: "agent".into(),
            color: palette()[0],
            repo_id,
            worktree_path: worktree.to_path_buf(),
            branch: branch.map(Into::into),
            harness_session_id: None,
            state: AgentState::Working,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: if branch.is_none() {
                Isolation::Folder
            } else {
                Isolation::Worktree
            },
            delivery: None,
            sandbox: None,
            model: None,
            effort: None,
            work_session_id: None,
            working_copies: Vec::new(),
            has_set: false,
            in_cli: None,
            role: None,
        }
    }

    #[test]
    fn an_agent_without_a_set_works_on_its_row_s_branch_whatever_its_copies() {
        // Its copies, built from its row, are none when its repository's row cannot be read.
        let repo_id = RepoId::new();
        let agent = agent_at(repo_id, Path::new("/path/to/wt"), Some("knob"));
        assert!(agent.working_copies.is_empty() && !agent.has_set);

        let pairs: Vec<(RepoId, Option<&str>)> = branch_pairs(&agent).collect();

        assert_eq!(pairs, [(repo_id, Some("knob"))]);
    }

    #[test]
    fn the_debug_of_link_keys_says_which_are_set_and_never_their_text() {
        let keys = LinkKeys {
            worktree: Some("/path/to/sekrit".into()),
            repository: None,
            branch: Some("sekrit-branch".into()),
        };
        let shown = format!("{keys:?}");
        assert_eq!(
            shown,
            "LinkKeys { worktree: set, repository: none, branch: set }"
        );
        assert!(!shown.contains("sekrit"));
    }

    #[tokio::test]
    async fn a_repository_whose_remote_does_not_answer_is_skipped_by_the_links() {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let mut sources = Sources::default();
        // git opens the included file to read it, and a pipe nobody writes
        // to holds it there.
        let fifo = tmp.path().join("never-written");
        let made = Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap_or_else(|e| panic!("mkfifo: {e}"));
        assert!(made.success());
        let stuck = repo_dir(&tmp, "stuck", None);
        std::fs::OpenOptions::new()
            .append(true)
            .open(stuck.join(".git/config"))
            .and_then(|mut config| {
                config.write_all(format!("[include]\n\tpath = {}\n", fifo.display()).as_bytes())
            })
            .unwrap_or_else(|e| panic!("config: {e}"));
        let stuck = add(&mut sources, stuck);
        let widgets = repo_dir(&tmp, "widgets", Some("https://github.com/octo-org/widgets"));
        let widgets = add(&mut sources, widgets);
        let wt = tmp.path().join("wt");
        let on_stuck = agent_at(stuck.id, &wt.join("on-stuck"), Some("knob"));
        let on_knob = agent_at(widgets.id, &wt.join("on-knob"), Some("knob"));
        sources.agents.extend([on_stuck, on_knob.clone()]);

        let keys = LinkKeys {
            worktree: None,
            repository: Some("github.com/octo-org/widgets".into()),
            branch: Some("knob".into()),
        };
        let started = Instant::now();
        // A read that does not end in its own limit fails the test by name
        // and does not hang the test binary.
        let found = tokio::time::timeout(
            Duration::from_secs(30),
            agent_links(
                &sources,
                &keys,
                &[],
                Duration::from_secs(3),
                ALL_REMOTES_TIMEOUT,
            ),
        )
        .await
        .unwrap_or_else(|_| panic!("the read of a remote that does not answer did not end"))
        .unwrap_or_else(|e| panic!("links: {e}"));
        assert_eq!(found, [on_knob.id]);
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[tokio::test]
    async fn a_sandboxed_agent_links_by_worktree_only_when_its_work_is_here() {
        use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
        let mut sources = Sources::default();
        let repo = add(&mut sources, PathBuf::from("/path/to/repo"));
        let strands = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            }),
            ..agent_at(repo.id, Path::new("/path/to/wt"), Some("knob"))
        };
        let docker = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::DockerSandboxes,
                policy: None,
            }),
            ..agent_at(repo.id, Path::new("/path/to/wt"), Some("other"))
        };
        sources.agents.extend([strands.clone(), docker]);
        let keys = LinkKeys {
            worktree: Some("/path/to/wt".into()),
            repository: None,
            branch: None,
        };
        let found = agent_links(
            &sources,
            &keys,
            &[],
            REMOTE_READ_TIMEOUT,
            ALL_REMOTES_TIMEOUT,
        )
        .await
        .unwrap_or_else(|e| panic!("links: {e}"));
        assert_eq!(
            found,
            [strands.id],
            "its worktree is here; Docker Sandboxes' is not"
        );
    }
}
