//! The active agent's tools as a model: their order and names on the rail, and when each is
//! bright, or muted with the sentence that says why.

mod common;

use chrono::Utc;
use common::intents::intent;
use common::ui::agent;
use smithagents_app::agent_tools_vm::{
    AgentTool, ToolLight, ToolSubject, NO_AGENT, NO_INTENT, NO_SOURCE_CONTROL, UNAVAILABLE,
};
use smithagents_app::views::rail::RailEntry;
use smithagents_core::agent::{Agent, Isolation, Repo, SourceControl};
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::sandbox::{AgentSandbox, SandboxKind};

/// `agent`'s repository: under Git on `main`, or a plain folder.
fn repo_of(agent: &Agent, git: bool) -> Repo {
    Repo {
        id: agent.repo_id,
        path: "/path/to/alpha".into(),
        source_control: git.then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    }
}

/// `tool`'s light for `agent` as the active agent.
fn light(tool: AgentTool, agent: &Agent, repo: Option<&Repo>, intent_known: bool) -> ToolLight {
    tool.light(Some(&ToolSubject {
        agent,
        repo,
        intent_known,
    }))
}

fn sandboxed(name: &str, isolation: Isolation, provider: SandboxKind) -> Agent {
    Agent {
        isolation,
        sandbox: Some(AgentSandbox {
            provider,
            policy: None,
        }),
        ..agent(name)
    }
}

#[test]
fn the_tools_are_intent_files_and_changed_files_in_that_order() {
    assert_eq!(
        AgentTool::ALL,
        [AgentTool::Intent, AgentTool::Files, AgentTool::ChangedFiles]
    );
    let labels: Vec<&str> = AgentTool::ALL.iter().map(|tool| tool.label()).collect();
    assert_eq!(labels, ["Intent", "Files", "Changed files"]);
    let names: Vec<&str> = AgentTool::ALL
        .iter()
        .map(|tool| RailEntry::Agent(*tool).as_str())
        .collect();
    assert_eq!(names, ["agent_intent", "files", "changed_files"]);
    for tool in AgentTool::ALL {
        let entry = RailEntry::Agent(tool);
        assert_eq!(RailEntry::parse(entry.as_str()), Some(entry), "{tool:?}");
        assert_eq!(entry.label(), tool.label());
    }
    assert_eq!(
        RailEntry::ALL,
        [RailEntry::Settings, RailEntry::Feedback, RailEntry::Intents]
    );
}

#[test]
fn with_no_active_agent_every_tool_is_muted_with_one_sentence() {
    for tool in AgentTool::ALL {
        assert_eq!(tool.light(None), ToolLight::Muted(NO_AGENT), "{tool:?}");
    }
}

#[test]
fn files_and_changed_files_are_muted_in_a_container_or_any_sandbox() {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let container = Agent {
        isolation: Isolation::Container,
        intent_id: Some(zoom.id),
        ..agent("Mercury")
    };
    let docker = sandboxed("Venus", Isolation::Worktree, SandboxKind::DockerSandboxes);
    let strands = sandboxed("Mars", Isolation::Folder, SandboxKind::StrandsBox);
    for agent in [&container, &docker, &strands] {
        let repo = repo_of(agent, true);
        for tool in [AgentTool::Files, AgentTool::ChangedFiles] {
            assert_eq!(
                light(tool, agent, Some(&repo), false),
                ToolLight::Muted(UNAVAILABLE),
                "{} {tool:?}",
                agent.name
            );
        }
    }
    let plain = repo_of(&container, false);
    assert_eq!(
        light(AgentTool::ChangedFiles, &container, Some(&plain), false),
        ToolLight::Muted(UNAVAILABLE),
        "a container comes before source control"
    );
    // The intent is the app's own: a container agent's lights it.
    assert_eq!(
        light(AgentTool::Intent, &container, Some(&plain), true),
        ToolLight::Bright
    );
}

#[test]
fn changed_files_is_muted_without_source_control() {
    let mercury = Agent {
        isolation: Isolation::Folder,
        branch: None,
        ..agent("Mercury")
    };
    let plain = repo_of(&mercury, false);
    for repo in [Some(&plain), None] {
        let known = repo.is_some();
        assert_eq!(
            light(AgentTool::Files, &mercury, repo, false),
            ToolLight::Bright,
            "repository known: {known}"
        );
        assert_eq!(
            light(AgentTool::ChangedFiles, &mercury, repo, false),
            ToolLight::Muted(NO_SOURCE_CONTROL),
            "repository known: {known}"
        );
    }
    let git = repo_of(&mercury, true);
    assert_eq!(
        light(AgentTool::ChangedFiles, &mercury, Some(&git), false),
        ToolLight::Bright
    );
}

#[test]
fn intent_is_bright_only_while_the_app_knows_the_agent_s_intent() {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let idle = agent("Mercury");
    let working = Agent {
        intent_id: Some(zoom.id),
        ..agent("Mercury")
    };
    let repo = repo_of(&working, true);
    assert_eq!(
        light(AgentTool::Intent, &idle, Some(&repo), true),
        ToolLight::Muted(NO_INTENT),
        "no intent"
    );
    assert_eq!(
        light(AgentTool::Intent, &working, Some(&repo), false),
        ToolLight::Muted(NO_INTENT),
        "an intent the app does not know"
    );
    assert_eq!(
        light(AgentTool::Intent, &working, Some(&repo), true),
        ToolLight::Bright
    );
}
