//! The active agent's tools as a model: their order and names on the rail, when each is
//! bright, or muted with the sentence that says why, when a shown panel reads the agent's
//! folder again, and the Files panel's tree as lines.

mod common;

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use common::intents::intent;
use common::ui::agent;
use helmsmith_desktop_app::app::agent_tools_vm::{
    against_line, change_counts, change_mark, changed_files_title, changes_count, changes_view,
    child_path, copy_folder_names, copy_heading, copy_note, is_copy_folder, tool_light, tree_lines,
    turn_ended, AgentTool, ChangesView, FolderRead, ReadCue, ReadWatch, Seen, ToolLight,
    ToolSubject, TreeLine, COPY_FOLDER, COPY_GONE, COPY_TIMED_OUT, COPY_UNREADABLE, FLOW_STEP,
    NO_AGENT, NO_CHANGES, NO_INTENT, NO_SOURCE_CONTROL, READ_FAILED, UNAVAILABLE,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_protocol::agent::{Agent, AgentCopy, AgentState, Isolation, Repo, SourceControl};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, EntryKind, FolderEntry,
    FolderListing,
};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::{IntentState, Phase};
use helmsmith_protocol::sandbox::{AgentSandbox, SandboxKind};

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
    tool_light(
        tool,
        Some(&ToolSubject {
            agent,
            repo,
            intent_known,
            flow_step: false,
        }),
    )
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
fn the_tools_are_intent_files_changed_files_and_terminal_in_that_order() {
    assert_eq!(
        AgentTool::ALL,
        [
            AgentTool::Intent,
            AgentTool::Files,
            AgentTool::ChangedFiles,
            AgentTool::Terminal
        ]
    );
    let labels: Vec<&str> = AgentTool::ALL.iter().map(|tool| tool.label()).collect();
    assert_eq!(labels, ["Intent", "Files", "Changed files", "Terminal"]);
    let names: Vec<&str> = AgentTool::ALL
        .iter()
        .map(|tool| RailEntry::Agent(*tool).as_str())
        .collect();
    assert_eq!(
        names,
        ["agent_intent", "files", "changed_files", "terminal"]
    );
    let tabs: Vec<bool> = AgentTool::ALL
        .iter()
        .map(|tool| tool.opens_a_tab())
        .collect();
    assert_eq!(
        tabs,
        [false, false, false, true],
        "only Terminal opens a tab"
    );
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
        assert_eq!(
            tool_light(tool, None),
            ToolLight::Muted(NO_AGENT),
            "{tool:?}"
        );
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
fn a_strands_box_agent_with_a_set_gets_its_panels() {
    let set = Agent {
        has_set: true,
        ..sandboxed("Mars", Isolation::Worktree, SandboxKind::StrandsBox)
    };
    assert!(set.folder_is_readable());
    let repo = repo_of(&set, true);
    for tool in [AgentTool::Files, AgentTool::ChangedFiles] {
        assert_eq!(
            light(tool, &set, Some(&repo), false),
            ToolLight::Bright,
            "{tool:?}"
        );
    }
    // Every other sandboxed agent keeps its panels muted.
    let alone = Agent {
        has_set: false,
        ..set.clone()
    };
    let docker = Agent {
        has_set: true,
        ..sandboxed("Venus", Isolation::Worktree, SandboxKind::DockerSandboxes)
    };
    let in_place = Agent {
        has_set: true,
        ..sandboxed("Ceres", Isolation::Folder, SandboxKind::StrandsBox)
    };
    for agent in [&alone, &docker, &in_place] {
        assert!(!agent.folder_is_readable(), "{}", agent.name);
        assert_eq!(
            light(AgentTool::Files, agent, Some(&repo), false),
            ToolLight::Muted(UNAVAILABLE),
            "{}",
            agent.name
        );
    }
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

/// A shown panel whose tool is bright, on `agent`, `turns` of whose turns have ended, before
/// the app first connected.
fn seen(agent: AgentId, turns: u64) -> Seen {
    Seen {
        shown: true,
        applies: true,
        agent: Some(agent),
        turns_ended: turns,
        connects: 0,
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
fn each_return_of_the_connection_reads_again() {
    let mercury = AgentId::new();
    let read = |cleared| ReadCue::Read { cleared };
    // Mercury, `turns` of its turns ended, the app connected `connects` times.
    let at = |turns, connects| Seen {
        connects,
        ..seen(mercury, turns)
    };
    let hidden = |now: Seen| Seen {
        shown: false,
        ..now
    };
    let steps = [
        ("shown while connecting", at(0, 0), read(true)),
        ("connected", at(0, 1), read(false)),
        ("still connected", at(0, 1), ReadCue::Nothing),
        (
            "lost and back before the panel is told",
            at(0, 2),
            read(false),
        ),
        ("back twice more", at(0, 4), read(false)),
        ("back as a turn ends", at(1, 5), read(false)),
        ("hidden", hidden(at(1, 5)), ReadCue::Drop),
        ("back while hidden", hidden(at(1, 6)), ReadCue::Nothing),
        ("shown again", at(1, 6), read(false)),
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
fn a_working_copy_s_folder_is_a_root_folder_named_as_one_of_the_set() {
    let copies = vec!["shop-web".to_owned(), "shop-api".to_owned()];
    assert!(is_copy_folder(
        &copies,
        &entry("shop-web", EntryKind::Folder, 0, false)
    ));
    assert!(!is_copy_folder(
        &copies,
        &entry("notes", EntryKind::Folder, 0, false)
    ));
    assert!(!is_copy_folder(
        &copies,
        &entry("shop-web", EntryKind::File, 0, false)
    ));
    assert!(
        !is_copy_folder(&copies, &entry("shop-web", EntryKind::Folder, 1, false)),
        "below the root"
    );
    assert!(!is_copy_folder(&copies, &TreeLine::Cut { depth: 0 }));
    assert_eq!(COPY_FOLDER, "Working copy");
}

/// A working copy `name`, on an agent branch against `main`: a copy of Earth's set, or the
/// one entry of Venus, which has no set.
fn agent_copy(name: &str) -> AgentCopy {
    AgentCopy {
        repo_id: RepoId::new(),
        name: name.into(),
        branch: Some("agent/0a1b2c3d".into()),
        base: Some("main".into()),
    }
}

#[test]
fn an_agent_without_a_set_has_no_copy_folders() {
    // The daemon gives an agent with no set one entry built from its row, named as its
    // repository's folder.
    let alone = Agent {
        working_copies: vec![agent_copy("shop-web")],
        has_set: false,
        ..agent("Venus")
    };
    assert_eq!(copy_folder_names(&alone), Vec::<String>::new());
    let earth = Agent {
        working_copies: vec![agent_copy("shop-web"), agent_copy("shop-api")],
        has_set: true,
        ..agent("Earth")
    };
    assert_eq!(copy_folder_names(&earth), ["shop-web", "shop-api"]);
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

/// The working copy `name`, of a repository under Git, counted against `main`, in `state`,
/// with `files`.
fn copy(name: &str, state: CopyState, files: Vec<ChangedFile>) -> CopyChanges {
    CopyChanges {
        name: name.into(),
        repo_id: RepoId::new(),
        git: true,
        base: Some("main".into()),
        files,
        truncated: false,
        state,
        note: None,
    }
}

/// A file changed at `path`, one line added.
fn file(path: &str) -> ChangedFile {
    change(path, ChangeStatus::Modified, Some((1, 0)), false)
}

#[test]
fn a_copy_s_heading_names_it_and_its_base() {
    assert_eq!(
        copy_heading("shop-web", Some("main")),
        "shop-web \u{b7} Against main"
    );
    assert_eq!(copy_heading("shop-web", None), "shop-web");
}

/// The daemon's sentence for a copy whose repository includes settings by condition.
const CONDITIONAL: &str = "This repository's git settings include other settings by condition, \
     so Helmsmith does not read it in an agent's copy.";

#[test]
fn an_unreadable_copy_with_the_daemon_s_note_shows_the_note() {
    let noted = CopyChanges {
        note: Some(CONDITIONAL.to_owned()),
        ..copy("shop-api", CopyState::Unreadable, vec![])
    };
    assert_eq!(copy_note(&noted), Some(CONDITIONAL));
    // A note is shown only for an unreadable copy.
    let read = CopyChanges {
        note: Some(CONDITIONAL.to_owned()),
        ..copy("shop-api", CopyState::Read, vec![])
    };
    assert_eq!(copy_note(&read), Some(NO_CHANGES));
    // An agent with no set draws the note as its one line.
    let one = AgentChanges {
        copies: vec![noted.clone()],
    };
    assert_eq!(changes_view(&one, false), ChangesView::Line(CONDITIONAL));
    let without = AgentChanges {
        copies: vec![copy("shop-api", CopyState::Unreadable, vec![])],
    };
    assert_eq!(
        changes_view(&without, false),
        ChangesView::Line(READ_FAILED)
    );
}

#[test]
fn a_copy_says_why_it_draws_no_rows() {
    assert_eq!(
        copy_note(&copy("shop-web", CopyState::TimedOut, vec![])),
        Some(COPY_TIMED_OUT)
    );
    assert_eq!(
        copy_note(&copy("shop-web", CopyState::Gone, vec![])),
        Some(COPY_GONE)
    );
    assert_eq!(
        copy_note(&copy("shop-web", CopyState::Unreadable, vec![])),
        Some(COPY_UNREADABLE)
    );
    let plain = CopyChanges {
        git: false,
        base: None,
        ..copy("notes", CopyState::Read, vec![])
    };
    assert_eq!(copy_note(&plain), Some(NO_SOURCE_CONTROL));
    for (state, note) in [
        (CopyState::TimedOut, COPY_TIMED_OUT),
        (CopyState::Gone, COPY_GONE),
        (CopyState::Unreadable, COPY_UNREADABLE),
    ] {
        let not_read_plain = CopyChanges {
            git: false,
            base: None,
            ..copy("notes", state, vec![])
        };
        assert_eq!(
            copy_note(&not_read_plain),
            Some(note),
            "the state's line comes before the source control's: {state:?}"
        );
    }
    assert_eq!(
        copy_note(&copy("shop-api", CopyState::Read, vec![])),
        Some(NO_CHANGES)
    );
    assert_eq!(
        copy_note(&copy("shop-api", CopyState::Read, vec![file("a.rs")])),
        None
    );
    assert_eq!(
        COPY_TIMED_OUT,
        "Took too long to read. Press ↻ to try again."
    );
    assert_eq!(COPY_GONE, "This working copy is no longer on disk.");
    assert_eq!(COPY_UNREADABLE, "This working copy could not be read.");
}

#[test]
fn an_agent_with_a_set_draws_a_section_per_copy_and_one_without_draws_as_before() {
    let two = AgentChanges {
        copies: vec![
            copy("shop-web", CopyState::Read, vec![file("a.rs")]),
            copy("shop-api", CopyState::TimedOut, vec![]),
        ],
    };
    assert_eq!(changes_view(&two, true), ChangesView::Sections(&two.copies));
    let first_timed_out = AgentChanges {
        copies: vec![
            copy("shop-api", CopyState::TimedOut, vec![]),
            copy("shop-web", CopyState::Read, vec![file("a.rs")]),
        ],
    };
    assert_eq!(
        changes_view(&first_timed_out, true),
        ChangesView::Sections(&first_timed_out.copies),
        "a set's first copy not read hides none of the others"
    );
    let one = AgentChanges {
        copies: vec![copy("shop-web", CopyState::Read, vec![file("a.rs")])],
    };
    assert_eq!(changes_view(&one, false), ChangesView::One(&one.copies[0]));
    assert_eq!(
        changes_view(&one, true),
        ChangesView::Sections(&one.copies),
        "a set of one is a set"
    );
    for state in [CopyState::TimedOut, CopyState::Gone, CopyState::Unreadable] {
        let failed = AgentChanges {
            copies: vec![copy("shop-web", state, vec![])],
        };
        assert_eq!(
            changes_view(&failed, false),
            ChangesView::Line(READ_FAILED),
            "{state:?}"
        );
    }
    let plain = AgentChanges {
        copies: vec![CopyChanges {
            git: false,
            base: None,
            ..copy("notes", CopyState::Read, vec![])
        }],
    };
    assert_eq!(
        changes_view(&plain, false),
        ChangesView::Line(NO_SOURCE_CONTROL)
    );
    let none = AgentChanges { copies: vec![] };
    assert_eq!(changes_view(&none, false), ChangesView::Line(NO_CHANGES));
    assert_eq!(changes_view(&none, true), ChangesView::Line(NO_CHANGES));
}

#[test]
fn the_title_counts_the_files_of_every_copy_drawn() {
    let answer = AgentChanges {
        copies: vec![
            copy(
                "shop-web",
                CopyState::Read,
                vec![file("a.rs"), file("b.rs")],
            ),
            copy("shop-api", CopyState::Read, vec![file("c.rs")]),
            copy("shop-meta", CopyState::TimedOut, vec![file("d.rs")]),
        ],
    };
    assert_eq!(changes_count(&answer), 3);
    assert_eq!(
        changed_files_title(Some(changes_count(&answer))),
        "Changed files 3"
    );
    assert_eq!(changes_count(&AgentChanges { copies: vec![] }), 0);
    for state in [CopyState::TimedOut, CopyState::Gone, CopyState::Unreadable] {
        let one_read = AgentChanges {
            copies: vec![
                copy("shop-web", CopyState::Read, vec![file("a.rs")]),
                copy("shop-api", state, vec![file("b.rs"), file("c.rs")]),
            ],
        };
        assert_eq!(changes_count(&one_read), 1, "{state:?} is not counted");
    }
}

#[test]
fn the_title_counts_only_the_files_drawn() {
    let plain = CopyChanges {
        git: false,
        base: None,
        ..copy("notes", CopyState::Read, vec![file("n.md"), file("o.md")])
    };
    assert_eq!(copy_note(&plain), Some(NO_SOURCE_CONTROL), "no rows drawn");
    let answer = AgentChanges {
        copies: vec![
            copy("shop-web", CopyState::Read, vec![file("a.rs")]),
            plain.clone(),
        ],
    };
    assert_eq!(
        changes_count(&answer),
        1,
        "a copy without source control draws none of its files"
    );
    let alone = AgentChanges {
        copies: vec![plain],
    };
    assert_eq!(
        changes_view(&alone, false),
        ChangesView::Line(NO_SOURCE_CONTROL)
    );
    assert_eq!(changes_count(&alone), 0);
}

/// `agent`'s Terminal light, `flow_step` as given.
fn terminal_light(agent: &Agent, flow_step: bool) -> ToolLight {
    tool_light(
        AgentTool::Terminal,
        Some(&ToolSubject {
            agent,
            repo: None,
            intent_known: false,
            flow_step,
        }),
    )
}

#[test]
fn terminal_is_bright_unless_the_agent_is_in_a_container_or_a_sandbox() {
    assert_eq!(terminal_light(&agent("Mercury"), false), ToolLight::Bright);
    let container = Agent {
        isolation: Isolation::Container,
        ..agent("Venus")
    };
    assert_eq!(
        terminal_light(&container, false),
        ToolLight::Muted(UNAVAILABLE)
    );
    let boxed = Agent {
        has_set: true,
        ..sandboxed("Mars", Isolation::Worktree, SandboxKind::StrandsBox)
    };
    assert_eq!(terminal_light(&boxed, false), ToolLight::Muted(UNAVAILABLE));
    assert_eq!(
        tool_light(AgentTool::Terminal, None),
        ToolLight::Muted(NO_AGENT)
    );
}

#[test]
fn terminal_is_muted_for_a_flow_run_s_step_agent() {
    assert_eq!(
        terminal_light(&agent("Mercury"), true),
        ToolLight::Muted(FLOW_STEP)
    );
    let container = Agent {
        isolation: Isolation::Container,
        ..agent("Venus")
    };
    assert_eq!(
        terminal_light(&container, true),
        ToolLight::Muted(UNAVAILABLE),
        "the container's sentence comes first"
    );
}
