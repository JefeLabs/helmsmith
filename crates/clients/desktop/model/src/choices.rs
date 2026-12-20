//! What a screen starts with or keeps, read from the daemon's lists: the
//! repository the create screen starts with, the programs whose agents
//! rows keep their sign-in in Secrets, whether a new agent gets a working
//! copy of each repository, and how long its create is waited for.

use std::time::Duration;

use helmsmith_client::LONG_OP_TOTAL_TIMEOUT;
use helmsmith_protocol::agent::{AgentProgram, Isolation, Repo, CONTAINER_CLONE_TIMEOUT};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::sandbox::{SandboxChoice, SandboxKind};
use helmsmith_protocol::sign_ins::{SignInChoice, SignInKind, SignInsOverview};

/// The repository the create screen starts with: `last_used` while it still
/// exists, else the oldest.
pub fn default_repo(repos: &[Repo], last_used: Option<RepoId>) -> Option<RepoId> {
    last_used
        .filter(|id| repos.iter().any(|repo| repo.id == *id))
        .or_else(|| {
            repos
                .iter()
                .min_by_key(|repo| repo.created_at)
                .map(|r| r.id)
        })
}

/// The programs whose agents rows have the choice `secrets`: the ones whose
/// removal of a variable holds the program.
pub fn kept_programs(overview: &SignInsOverview) -> Vec<AgentProgram> {
    overview
        .sign_ins
        .iter()
        .filter(|row| row.kind == SignInKind::Agents)
        .filter_map(|row| {
            let agents = row.agents.as_ref()?;
            (agents.choice == SignInChoice::Secrets)
                .then_some(row.program)
                .flatten()
        })
        .collect()
}

/// Whether a new agent gets a working copy of each repository, as the daemon decides it: its
/// repository has source control, the isolation (`isolation`, else the default; a stored default
/// of `folder` read as `worktree`, a chosen `folder` not) is a worktree, and the defaults are
/// loaded. A sandbox does not change it: a worktree agent in Strands Box or Docker Sandboxes
/// gets the set too.
pub fn gets_a_set(
    isolation: Option<Isolation>,
    has_source_control: bool,
    defaults: Option<&AgentDefaults>,
) -> bool {
    let Some(defaults) = defaults else {
        return false;
    };
    let worktree = match isolation {
        Some(chosen) => chosen == Isolation::Worktree,
        None => defaults.isolation.default != Isolation::Container,
    };
    has_source_control && worktree
}

/// How long the app waits for a create in a container and for a Deliver: the daemon's
/// clone, and a minute more (a push has less).
pub const CONTAINER_COMMAND_TIMEOUT: Duration =
    CONTAINER_CLONE_TIMEOUT.saturating_add(Duration::from_secs(60));

/// How long the app waits for a create in Docker Sandboxes: its create (a first image pull),
/// the git calls and the stop, and the repository's lock.
pub const SANDBOX_CREATE_TIMEOUT: Duration = Duration::from_secs(600);

/// How long a create allows each working copy of its set: as long as the daemon allows each
/// copy's checkout (its `CHECKOUT_TIMEOUT`), since it makes the copies one after another.
pub const SET_COPY_TIMEOUT: Duration = Duration::from_secs(600);

/// How long a create of a chat agent is waited for: `CONTAINER_COMMAND_TIMEOUT` when the agent
/// will be in a container; when it gets a set ([`gets_a_set`], with or without a sandbox: the
/// daemon makes every copy before it answers), `copies` × [`SET_COPY_TIMEOUT`] and a minute
/// more, capped at the client's `LONG_OP_TOTAL_TIMEOUT`, which cuts every create, unless
/// `command_timeout` is longer, and never less than `SANDBOX_CREATE_TIMEOUT` in Docker
/// Sandboxes; `SANDBOX_CREATE_TIMEOUT` when it will be in Docker Sandboxes with no set; else
/// `command_timeout`. Never less than `command_timeout`. `copies` is `new_set_copies` of the
/// shown runtime's repositories; below 1 it counts as 1.
///
/// Before the defaults load, a create of a repository with source control waits as for a set
/// unless what it chose rules one out (a container or a folder): the daemon may make one under
/// its own worktree default, and the wait is only a ceiling. [`gets_a_set`] itself stays false
/// then, so nothing says a set is made before the defaults are known.
pub fn create_wait_placed(
    isolation: Option<Isolation>,
    sandbox: Option<SandboxChoice>,
    has_source_control: bool,
    copies: usize,
    defaults: Option<&AgentDefaults>,
    command_timeout: Duration,
) -> Duration {
    let in_container = has_source_control
        && match isolation {
            Some(chosen) => chosen == Isolation::Container,
            None => defaults.is_some_and(|d| d.isolation.default == Isolation::Container),
        };
    let in_docker_sandboxes = match sandbox {
        Some(chosen) => chosen == SandboxChoice::DockerSandboxes,
        None => defaults
            .is_some_and(|d| d.isolation.sandbox.default == Some(SandboxKind::DockerSandboxes)),
    };
    let may_get_a_set = defaults.is_none()
        && has_source_control
        && isolation.is_none_or(|chosen| chosen == Isolation::Worktree);
    if in_container {
        CONTAINER_COMMAND_TIMEOUT.max(command_timeout)
    } else if may_get_a_set || gets_a_set(isolation, has_source_control, defaults) {
        let set = SET_COPY_TIMEOUT
            .saturating_mul(u32::try_from(copies.max(1)).unwrap_or(u32::MAX))
            .saturating_add(Duration::from_secs(60))
            .min(LONG_OP_TOTAL_TIMEOUT)
            .max(command_timeout);
        if in_docker_sandboxes {
            set.max(SANDBOX_CREATE_TIMEOUT)
        } else {
            set
        }
    } else if in_docker_sandboxes {
        SANDBOX_CREATE_TIMEOUT.max(command_timeout)
    } else {
        command_timeout
    }
}
