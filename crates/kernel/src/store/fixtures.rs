//! The rows the store's tests and the feature stores' tests build: plain
//! values of the protocol's types, stored by no one.

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{
    Agent, AgentCopy, AgentProgram, AgentState, Isolation, Repo, SourceControl,
};
use helmsmith_protocol::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use helmsmith_protocol::intent::{
    Answer, Content, Intent, IntentKind, IntentState, IntentVersion, Item, ItemStatus, Phase,
    Question, QuestionOption, Seed, SeedSource, VersionAuthor,
};
use helmsmith_protocol::limits::TurnUsage;
use helmsmith_protocol::palette::palette;

use super::parse_ts;

pub fn git(default_branch: &str) -> SourceControl {
    SourceControl::Git {
        default_branch: default_branch.into(),
    }
}

pub fn repo(path: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(git("main")),
        created_at: Utc::now(),
    }
}

pub fn agent(repo_id: RepoId, name: &str) -> Agent {
    Agent {
        id: AgentId::new(),
        name: name.into(),
        color: palette()[0],
        repo_id,
        worktree_path: format!("/tmp/wt/{name}").into(),
        branch: Some(format!("agent/{name}")),
        harness_session_id: Some("sess".into()),
        state: AgentState::Working,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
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

/// `agent` as the store reads it back: with the one working copy the store fills for an
/// agent with no set, of `repo`, counted against `intent_base` (its intent's base branch),
/// else the repository's default branch; no base for a plain repository.
pub fn expected_copies(agent: &Agent, repo: &Repo, intent_base: Option<&str>) -> Agent {
    let base = repo
        .default_branch()
        .map(|default| intent_base.unwrap_or(default).to_owned());
    Agent {
        working_copies: vec![AgentCopy {
            repo_id: repo.id,
            name: crate::paths::repo_folder_name(&repo.path),
            branch: agent.branch.clone(),
            base,
        }],
        ..agent.clone()
    }
}

pub fn content(title: &str) -> Content {
    Content {
        title: title.into(),
        kind: IntentKind::Bug,
        current_behavior: "broken".into(),
        questions: vec![Question {
            id: QuestionId::new(),
            text: "which?".into(),
            options: vec![QuestionOption {
                id: "a".into(),
                label: "A".into(),
            }],
            answer: Answer::Option {
                option_id: "a".into(),
            },
        }],
        preconditions: vec![],
        criteria: vec![Item {
            id: ItemId::new(),
            text: "works".into(),
            status: ItemStatus::Accepted,
            edited: true,
            intent_ref: None,
            fixed: false,
        }],
        stories: vec![],
        depends_on: vec![],
    }
}

pub fn intent(repo_id: RepoId, slug: &str) -> Intent {
    let now = Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id,
        more_repo_ids: Vec::new(),
        slug: slug.into(),
        state: IntentState::Draft,
        phase: Phase::Polishing { pass: 1 },
        seed: Seed {
            kind: None,
            source: SeedSource::Text,
            text: "seed".into(),
        },
        content: content(slug),
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: Some("boom".into()),
        base_branch: None,
        origin: None,
        program: None,
        flow_run_id: None,
        parent_intent_id: None,
        group_id: None,
        role: None,
        references: vec![],
        skills: vec![],
    }
}

pub fn version(i: &Intent, v: u32) -> IntentVersion {
    IntentVersion {
        intent_id: i.id,
        version: v,
        author: VersionAuthor::Seed,
        content: i.content.clone(),
        at: Utc::now(),
    }
}

pub fn t(s: &str) -> DateTime<Utc> {
    parse_ts(s).unwrap_or_else(|e| panic!("a test time {s:?} does not parse: {e}"))
}

pub fn usage(input: u64, output: u64, cw: u64, cr: u64, cost: Option<f64>) -> TurnUsage {
    TurnUsage {
        input_tokens: input,
        output_tokens: output,
        cache_creation_tokens: cw,
        cache_read_tokens: cr,
        cost_usd: cost,
    }
}
