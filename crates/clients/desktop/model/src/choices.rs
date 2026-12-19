//! What a screen starts with or keeps, read from the daemon's lists: the
//! repository the create screen starts with, the programs whose agents
//! rows keep their sign-in in Secrets, and whether a new agent gets a
//! working copy of each repository.

use helmsmith_protocol::agent::{AgentProgram, Isolation, Repo};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::AgentDefaults;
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
