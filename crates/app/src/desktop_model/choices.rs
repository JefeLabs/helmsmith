//! What a screen starts with or keeps, read from the daemon's lists: the
//! repository the create screen starts with, and the programs whose agents
//! rows keep their sign-in in Secrets.

use helmsmith_protocol::agent::{AgentProgram, Repo};
use helmsmith_protocol::ids::RepoId;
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
