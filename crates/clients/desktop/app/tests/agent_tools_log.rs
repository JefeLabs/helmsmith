//! What the app logs of an agent's folder and changes: counts and codes, never a name, a
//! path, a branch, the agent's name or a sentence of the daemon's, through a folder read
//! answered, two changes reads answered and a changes read refused. Headless
//! (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log line, one record of
//! whether anyone wants it, shared by every thread. The capture is the process's global
//! subscriber at TRACE, as the app sets its own. No failure message here prints the log.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::Utc;
use common::agent_tools::FakeAgentTools;
use common::intents::model_with;
use common::steps::{click, frame};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::agent_tools_vm::AgentTool;
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::views::agent_tools::CHANGED_FILES_REFRESH_ID;
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, AgentCopy, Repo, SourceControl};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, EntryKind, FolderEntry,
    FolderListing,
};
use helmsmith_protocol::ids::RepoId;

const MARK: &str = "agent-tools-log-mark-5521";

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[gpui_kit::test]
fn the_app_logs_counts_and_codes_of_an_agent_s_files_never_a_path(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));

    let repo = Repo {
        id: RepoId::new(),
        path: "/path/to/alpha".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    let names =
        ["shop-web", "shop-api", "shop-meta", "shop-docs"].map(|name| format!("{name}-{MARK}"));
    let copy_of = |name: &String| AgentCopy {
        repo_id: RepoId::new(),
        name: name.clone(),
        branch: Some(format!("agent/{MARK}")),
        base: Some(format!("{MARK}-base")),
    };
    let mercury = Agent {
        name: format!("Mercury {MARK}"),
        repo_id: repo.id,
        has_set: true,
        working_copies: names.iter().map(copy_of).collect(),
        ..agent("Mercury")
    };
    let tools = Rc::new(FakeAgentTools::default());
    let entry = FolderEntry {
        name: format!("{MARK}.rs"),
        kind: EntryKind::File,
        size: Some(12),
    };
    let folder = FolderListing {
        entries: vec![entry],
        truncated: false,
    };
    tools.answer_files(mercury.id, "", Ok(folder));
    let [first, second] = two_answers(&names);
    tools.answer_changes(mercury.id, Ok(first));
    tools.answer_changes(mercury.id, Ok(second));
    let refused = FakeAgentTools::api_error(400, "invalid_path", MARK);
    tools.answer_changes(mercury.id, Err(refused));

    let options = ShellOptions {
        model: model_with(vec![], vec![mercury.clone()], vec![repo]),
        connection_info: Some(fake_connection()),
        agent_tool_commands: Some(tools.clone()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(mercury.id), cx)
    });
    frame(cx, window);
    for tool in [AgentTool::Files, AgentTool::ChangedFiles] {
        click(cx, window, RailEntry::Agent(tool).element_id());
    }
    click(cx, window, CHANGED_FILES_REFRESH_ID);
    click(cx, window, CHANGED_FILES_REFRESH_ID);
    let calls = tools.calls().len();
    assert_eq!(calls, 4, "a folder read and three changes reads");

    let text = captured.text();
    for said in ["entries=1", "invalid_path"] {
        assert!(text.contains(said), "the log holds no {said}");
    }
    assert_each_answer_s_counts(&text);
    assert!(
        !text.lines().any(|line| line.contains(MARK)),
        "a line of the log holds a name, a path, a branch or a sentence of the daemon's"
    );
}

/// Two answers of the agent's four copies, `names`, in its order, each with its name, path
/// and base marked, so that each pair of the counts differs in one of them.
fn two_answers(names: &[String; 4]) -> [AgentChanges; 2] {
    let [web, api, meta, docs] = names.each_ref().map(String::as_str);
    let change = ChangedFile {
        path: format!("src/{MARK}.rs"),
        status: ChangeStatus::Renamed,
        from: Some(format!("src/old-{MARK}.rs")),
        added: Some(12),
        removed: Some(3),
        binary: false,
    };
    let copy = |name: &str, files, state| CopyChanges {
        name: name.to_owned(),
        repo_id: RepoId::new(),
        git: true,
        base: Some(format!("{MARK}-base")),
        files,
        truncated: false,
        state,
        note: None,
    };
    let cut = |name: &str| CopyChanges {
        truncated: true,
        ..copy(name, vec![change.clone()], CopyState::Read)
    };
    [
        AgentChanges {
            copies: vec![
                cut(web),
                copy(api, vec![], CopyState::Gone),
                copy(meta, vec![], CopyState::Gone),
                copy(docs, vec![], CopyState::Unreadable),
            ],
        },
        AgentChanges {
            copies: vec![
                cut(web),
                copy(api, vec![], CopyState::TimedOut),
                copy(meta, vec![], CopyState::TimedOut),
                copy(docs, vec![change.clone()], CopyState::Read),
            ],
        },
    ]
}

/// The log of `text` has a line for each of [`two_answers`], in order, with its counts.
fn assert_each_answer_s_counts(text: &str) {
    let reads: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("agent changes read"))
        .collect();
    assert_eq!(reads.len(), 2, "a line for each answer taken");
    let counts = [
        [
            "copies=4",
            "files=1",
            "truncated=1",
            "timed_out=0",
            "gone=2",
            "unreadable=1",
        ],
        [
            "copies=4",
            "files=2",
            "truncated=1",
            "timed_out=2",
            "gone=0",
            "unreadable=0",
        ],
    ];
    for (line, said) in reads.iter().zip(counts) {
        for said in said {
            assert!(line.contains(said), "an answer's line holds no {said}");
        }
    }
}
