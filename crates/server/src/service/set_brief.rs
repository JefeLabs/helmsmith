//! What an agent with a folder of working copies is told of them: the set
//! as its brief names it, and the system-prompt appends of a chat agent's
//! set, on this computer or in a sandbox.

use helmsmith_protocol::agent::MAX_SET_COPIES;
use helmsmith_protocol::intent::{name_text, CopyLine};

use crate::sandbox::SANDBOX_REPOS;

/// The sandbox sentence's first two sentences.
pub const SANDBOX_REFUSALS: &str = "You run in a sandbox: some commands and hosts are refused. When one is, say so and go on another way; do not retry it.";

/// The closing sentence of a sandboxed agent with a set.
pub const SANDBOX_SET_COMMIT: &str = "In each repository you change, commit your work on its branch. Do not push and do not open a pull request: the owner does that from their computer.";

/// `{others}`: each copy of `set` after the primary as `{name} at /home/agent/repos/{name}
/// (branch {branch}, from {base})`, joined by `, `, its name as [`name_text`] writes it.
pub(crate) fn sandbox_others(set: &SetBrief) -> String {
    let others: Vec<String> = set
        .copies
        .iter()
        .skip(1)
        .map(|c| {
            let name = name_text(&c.name);
            format!(
                "{name} at {SANDBOX_REPOS}/{name} (branch {}, from {})",
                c.branch, c.base
            )
        })
        .collect();
    others.join(", ")
}

/// `{meta_sentence}`: META's sentence with its leading space, `who` the one it names as
/// asking ("the intent", "the person"), or nothing when the set has no META.
pub(crate) fn meta_sentence(set: &SetBrief, who: &str) -> String {
    set.meta.as_ref().map_or_else(String::new, |meta| {
        let meta = name_text(meta);
        format!(" `{meta}` is this runtime's META repository: it holds intents and feedback. Change it only when {who} asks you to.")
    })
}

/// The system-prompt append of a chat agent of Docker Sandboxes that works in `set`, its
/// primary's clone at `repository` in the sandbox, with how many repositories have no copy in
/// it.
#[must_use]
pub fn sandbox_session_append(repository: &str, set: &SetBrief) -> String {
    let others = sandbox_others(set);
    let meta = meta_sentence(set, "the person");
    let left_out = left_out_of_session(set);
    format!("You work in {repository} (in its sandbox), a copy of your own repository made for you. The sandbox also holds a copy of each other repository with source control on this runtime: {others}. Each is on a branch of its own, copied back to the owner's computer after each turn.{meta} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder.{left_out} {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}")
}

/// The working copies of an agent's folder, as its brief names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetBrief {
    /// The copies in the set's order, the primary first: never empty, since
    /// a set always holds its primary.
    pub copies: Vec<CopyLine>,
    /// META's copy name when it is in the set and is not the primary.
    pub meta: Option<String>,
    /// How many of the runtime's repositories a session's folder has no
    /// copy of, past [`MAX_SET_COPIES`].
    pub left_out: usize,
    /// The copy names of the repositories left out of a Strands Box set because their git
    /// setup cannot be shared into a box; empty for every other set.
    pub unshared: Vec<String>,
}

impl SetBrief {
    /// `{list}`: each copy as `{name} (branch {branch}, from {base})`,
    /// joined by `, `, its name as [`name_text`] writes it.
    pub(crate) fn list(&self) -> String {
        let copies: Vec<String> = self
            .copies
            .iter()
            .map(|c| {
                format!(
                    "{} (branch {}, from {})",
                    name_text(&c.name),
                    c.branch,
                    c.base
                )
            })
            .collect();
        copies.join(", ")
    }

    /// The primary copy's name.
    pub(crate) fn primary(&self) -> Option<&str> {
        self.copies.first().map(|c| c.name.as_str())
    }

    /// `{primary}`: the primary copy's name as [`name_text`] writes it.
    pub(crate) fn primary_text(&self) -> String {
        name_text(self.primary().unwrap_or_default())
    }
}

/// The system-prompt append of a session's agent that works in `set`, with
/// how many repositories have no copy in it.
#[must_use]
pub fn session_append(set: &SetBrief) -> String {
    let meta = meta_sentence(set, "the person");
    let left_out = left_out_of_session(set);
    format!(
        "You start in `{primary}`, the working copy of your own repository. Its parent folder holds a working copy of each repository with source control on this runtime, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: {list}.{meta} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder.{left_out}",
        primary = set.primary_text(),
        list = set.list()
    )
}

/// ` {name} was left out: …` for each repository left out of a Strands Box set
/// ([`SetBrief::unshared`]), each name as [`name_text`] writes it; empty when none is.
pub(crate) fn unshared_sentences(set: &SetBrief) -> String {
    set.unshared
        .iter()
        .map(|name| {
            let name = name_text(name);
            format!(" {name} was left out: its git setup (sparse checkout or reftable refs) cannot be shared into a box.")
        })
        .collect()
}

/// The system-prompt append of a Strands Box chat agent that works in `set`, with how many
/// repositories have no copy in it: its program runs in the folder that holds the copies, so
/// each one is at `<name>/`.
#[must_use]
pub fn box_session_append(set: &SetBrief) -> String {
    let list = set.list();
    let meta = meta_sentence(set, "the person");
    let left_out = left_out_of_session(set);
    let unshared = unshared_sentences(set);
    format!("You work in a folder that holds a working copy of each repository with source control on this runtime, so each one is at `<name>/` from here. Each is a git worktree on a branch of its own: {list}.{meta} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder.{left_out}{unshared} {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}")
}

/// What a session's append says of the runtime's repositories with no copy in `set`, with its
/// leading space; nothing when there are none.
fn left_out_of_session(set: &SetBrief) -> String {
    match set.left_out {
        0 => String::new(),
        1 => format!(" 1 other repository of this runtime has no working copy here: a folder holds at most {MAX_SET_COPIES}."),
        n => format!(" {n} other repositories of this runtime have no working copy here: a folder holds at most {MAX_SET_COPIES}."),
    }
}
