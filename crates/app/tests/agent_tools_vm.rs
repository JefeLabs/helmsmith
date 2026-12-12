//! The active agent's tools as a model: their order and names on the rail, when each is
//! bright, or muted with the sentence that says why, when a shown panel reads the agent's
//! folder again, and the Files panel's tree as lines.

mod common;

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use common::intents::intent;
use common::ui::agent;
use smithagents_app::agent_tools_vm::{
    against_line, change_counts, change_mark, changed_files_title, child_path, tree_lines,
    turn_ended, AgentTool, FolderRead, ReadCue, ReadWatch, Seen, ToolLight, ToolSubject, TreeLine,
    NO_AGENT, NO_INTENT, NO_SOURCE_CONTROL, UNAVAILABLE,
};
use smithagents_app::views::rail::RailEntry;
use smithagents_core::agent::{Agent, AgentState, Isolation, Repo, SourceControl};
use smithagents_core::agent_files::{
    ChangeStatus, ChangedFile, EntryKind, FolderEntry, FolderListing,
};
use smithagents_core::ids::AgentId;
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

#[test]
fn child_path_joins_with_a_slash_and_the_root_is_empty() {
    assert_eq!(child_path("", "src"), "src");
    assert_eq!(child_path("src", "api"), "src/api");
    assert_eq!(child_path("src/api", "login.rs"), "src/api/login.rs");
}

#[test]
fn turn_ended_is_leaving_working_or_quiet() {
    use AgentState::{Blocked, Done, Idle, Quiet, Working};
    for (before, after) in [(Working, Done), (Working, Idle), (Quiet, Blocked)] {
        assert!(turn_ended(before, after), "{before:?} to {after:?}");
    }
    for (before, after) in [(Working, Quiet), (Idle, Working), (Done, Done)] {
        assert!(!turn_ended(before, after), "{before:?} to {after:?}");
    }
}

/// A shown panel whose tool is bright, on `agent`, `turns` of whose turns have ended, while
/// the daemon is connected.
fn seen(agent: AgentId, turns: u64) -> Seen {
    Seen {
        shown: true,
        applies: true,
        agent: Some(agent),
        turns_ended: turns,
        connected: true,
    }
}

#[test]
fn a_read_is_owed_on_being_shown_on_another_agent_and_on_a_turn_end() {
    let (mercury, mars) = (AgentId::new(), AgentId::new());
    let read = |cleared| ReadCue::Read { cleared };
    let hidden = Seen {
        shown: false,
        ..seen(mars, 0)
    };
    let steps = [
        ("shown on Mercury", seen(mercury, 0), read(true)),
        ("the same again", seen(mercury, 0), ReadCue::Nothing),
        ("Mercury's turn ends", seen(mercury, 1), read(false)),
        (
            "two more end before the panel is told",
            seen(mercury, 3),
            read(false),
        ),
        ("Mars", seen(mars, 0), read(true)),
        ("hidden", hidden, ReadCue::Drop),
        ("shown again on Mars", seen(mars, 0), read(false)),
    ];
    let mut watch = ReadWatch::default();
    for (why, now, cue) in steps {
        assert_eq!(watch.next(now), cue, "{why}");
    }
}

#[test]
fn nothing_is_read_while_hidden_or_while_the_tool_does_not_apply() {
    let bright = seen(AgentId::new(), 0);
    let hidden = Seen {
        shown: false,
        ..bright
    };
    let muted = Seen {
        applies: false,
        ..bright
    };
    let nobody = Seen {
        agent: None,
        ..bright
    };
    for (why, now) in [("hidden", hidden), ("muted", muted), ("no agent", nobody)] {
        assert_eq!(ReadWatch::default().next(now), ReadCue::Nothing, "{why}");
    }
    let mut watch = ReadWatch::default();
    for turns in [1, 2] {
        let now = Seen {
            turns_ended: turns,
            ..hidden
        };
        assert_eq!(
            watch.next(now),
            ReadCue::Nothing,
            "{turns} ended while hidden"
        );
    }
}

#[test]
fn the_connection_coming_back_asks_for_a_retry() {
    let mercury = AgentId::new();
    let read = |cleared| ReadCue::Read { cleared };
    let away = |turns| Seen {
        connected: false,
        ..seen(mercury, turns)
    };
    let hidden = |now: Seen| Seen {
        shown: false,
        ..now
    };
    let steps = [
        ("shown while connecting", away(0), read(true)),
        ("connected", seen(mercury, 0), ReadCue::Retry),
        ("still connected", seen(mercury, 0), ReadCue::Nothing),
        ("the connection is lost", away(0), ReadCue::Nothing),
        ("still away", away(0), ReadCue::Nothing),
        ("back", seen(mercury, 0), ReadCue::Retry),
        ("lost again", away(0), ReadCue::Nothing),
        ("back as a turn ends", seen(mercury, 1), read(false)),
        ("hidden", hidden(seen(mercury, 1)), ReadCue::Drop),
        ("lost while hidden", hidden(away(1)), ReadCue::Nothing),
        (
            "back while hidden",
            hidden(seen(mercury, 1)),
            ReadCue::Nothing,
        ),
    ];
    let mut watch = ReadWatch::default();
    for (why, now, cue) in steps {
        assert_eq!(watch.next(now), cue, "{why}");
    }
}

/// A folder read with `entries`, each a name and its kind.
fn listing(entries: &[(&str, EntryKind)], truncated: bool) -> FolderListing {
    FolderListing {
        entries: entries
            .iter()
            .map(|&(name, kind)| FolderEntry {
                name: name.into(),
                kind,
                size: (kind == EntryKind::File).then_some(12),
            })
            .collect(),
        truncated,
    }
}

/// The tree's line of the entry at `path`.
fn entry(path: &str, kind: EntryKind, depth: usize, open: bool) -> TreeLine {
    TreeLine::Entry {
        path: path.into(),
        name: path.rsplit('/').next().unwrap_or(path).into(),
        kind,
        depth,
        open,
    }
}

#[test]
fn tree_lines_put_an_open_folder_s_entries_beneath_it_one_level_deeper() {
    use EntryKind::{File, Folder};
    let root = listing(&[("src", Folder), ("Cargo.toml", File)], false);
    let src = listing(&[("api", Folder), ("login.rs", File)], false);
    let mut folders = HashMap::from([
        (String::new(), FolderRead::Read(root)),
        ("src".to_owned(), FolderRead::Read(src.clone())),
    ]);
    let open = HashSet::from(["src".to_owned()]);
    let (src_line, cargo) = (
        entry("src", Folder, 0, true),
        entry("Cargo.toml", File, 0, false),
    );
    let (api, login) = (
        entry("src/api", Folder, 1, false),
        entry("src/login.rs", File, 1, false),
    );
    assert_eq!(
        tree_lines(&folders, &open),
        [src_line.clone(), api.clone(), login.clone(), cargo.clone()]
    );
    assert_eq!(
        tree_lines(&folders, &HashSet::new()),
        [entry("src", Folder, 0, false), cargo.clone()],
        "a closed folder's entries are not drawn"
    );

    let cut = FolderListing {
        truncated: true,
        ..src
    };
    folders.insert("src".into(), FolderRead::Read(cut));
    assert_eq!(
        tree_lines(&folders, &open),
        [
            src_line.clone(),
            api,
            login,
            TreeLine::Cut { depth: 1 },
            cargo.clone()
        ]
    );

    folders.insert("src".into(), FolderRead::Failed);
    assert_eq!(
        tree_lines(&folders, &open),
        [src_line, TreeLine::Failed { depth: 1 }, cargo]
    );

    folders.insert(String::new(), FolderRead::Failed);
    assert_eq!(tree_lines(&folders, &open), [TreeLine::Failed { depth: 0 }]);

    folders.insert(String::new(), FolderRead::Reading);
    assert_eq!(
        tree_lines(&folders, &open),
        [],
        "a first read draws nothing"
    );
}

#[test]
fn the_changed_files_title_shows_a_count_above_zero() {
    assert_eq!(changed_files_title(None), "Changed files");
    assert_eq!(changed_files_title(Some(0)), "Changed files");
    assert_eq!(changed_files_title(Some(3)), "Changed files 3");
    assert_eq!(changed_files_title(Some(1000)), "Changed files 1000");
}

/// A changed file at `path`, `status`, with these counts.
fn change(
    path: &str,
    status: ChangeStatus,
    counts: Option<(u64, u64)>,
    binary: bool,
) -> ChangedFile {
    ChangedFile {
        path: path.into(),
        status,
        from: None,
        added: counts.map(|(added, _)| added),
        removed: counts.map(|(_, removed)| removed),
        binary,
    }
}

#[test]
fn a_change_shows_its_mark_and_its_counts() {
    use ChangeStatus::{Added, Deleted, Modified, Renamed};
    let marks: Vec<&str> = [Added, Modified, Deleted, Renamed]
        .into_iter()
        .map(change_mark)
        .collect();
    assert_eq!(marks, ["A", "M", "D", "R"]);

    let counted = change("src/lib.rs", Modified, Some((12, 3)), false);
    assert_eq!(change_counts(&counted).as_deref(), Some("+12 \u{2212}3"));
    let binary = change("img.png", Modified, None, true);
    assert_eq!(change_counts(&binary).as_deref(), Some("binary"));
    let nested = change("sub", Added, None, false);
    assert_eq!(change_counts(&nested), None, "no counts");

    assert_eq!(against_line("main"), "Against main");
}
