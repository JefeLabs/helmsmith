//! Two journeys of the Flows view through the real daemon's routes: the app's `DaemonLink`
//! against this build's `helmsmithd` (a temporary home, the stand-in Claude Code, no agy or
//! Codex), with an invented repository in a temporary folder as the runtime's only one, and so
//! its META. The page is `FakePages`, whose test speaks as the page; the shell is otherwise
//! offline, and the view reads again when the window becomes active.

mod common;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::pages::FakePages;
use common::steps::{click, frame, type_into, with_window};
use common::tab_groups::TabsShell;
use common::ui::{allow_link_threads, fake_connection, open_shell_options};
use common::{daemon_bin, fake_claude, git, init_repo, TestHome};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, TestAppContext, VisualTestContext};
use helmsmith_center_host::{
    HostCall, PageMessage, PageNews, RecordingHost, TabEvent, TabKind as HostTabKind,
};
use helmsmith_client::SpawnOptions;
use helmsmith_desktop_app::app::link::{
    AgentLinkCommands as _, DaemonLink, FlowCommands, LinkConfig,
};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::TabHostFactory;
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{add_card_id, explainer_id};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_flows_desktop::views::flow_panel::{
    banner_button_id, open_flow, FLOW_PLACE_ID, FLOW_SAVE_ID,
};
use helmsmith_flows_desktop::views::flow_picker::{
    start_choice_id, FLOW_SHEET_INPUT_ID, FLOW_SHEET_OK_ID,
};
use helmsmith_flows_model::editor::{texts, BannerAction};
use helmsmith_flows_model::new_flow::{new_flow, Start};
use helmsmith_protocol::agent::AddSourceControl;
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage};
use serde_json::Value;

const WAIT: Duration = Duration::from_secs(30);
const ID: &str = "review-and-ship";

/// This build's daemon with the stand-in Claude Code and no agy or Codex.
fn config(home: &TestHome) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    *config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon")) =
        common::without_shell_keys(&SpawnOptions {
            args: vec![
                "--claude-bin".into(),
                fake_claude().into(),
                "--idle-timeout-secs".into(),
                "120".into(),
            ],
            env: Vec::new(),
        });
    config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon"))
        .args
        .extend(common::no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config
}

/// The daemon running, connected, with the invented repository `repo` as its only one.
fn daemon_with_meta(home: &TestHome, repo: &Path) -> DaemonLink {
    init_repo(repo);
    git(repo, &["config", "user.name", "Test Person"]);
    git(repo, &["config", "user.email", "person@example.com"]);
    let (link, mut rx) = DaemonLink::start(config(home)).unwrap_or_else(|e| panic!("{e}"));
    let start = Instant::now();
    loop {
        match rx.try_recv() {
            Ok(Action::ConnectionChanged(Connection::Connected)) => break,
            Ok(_) => {}
            Err(_) if start.elapsed() > WAIT => panic!("the daemon did not connect"),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    futures::executor::block_on(link.add_repo(repo, AddSourceControl::Git))
        .unwrap_or_else(|e| panic!("the repository: {e}"));
    // The link runs for as long as its actions are taken: a thread takes them.
    std::thread::spawn(move || while rx.blocking_recv().is_some() {});
    link
}

struct Journey {
    shell: TabsShell,
    host: Rc<RefCell<RecordingHost>>,
    pages: FakePages,
}

impl Journey {
    fn open(cx: &mut TestAppContext, link: DaemonLink, folder: &Path) -> Journey {
        allow_link_threads(cx);
        let pages = FakePages::installed(cx);
        let shared = SharedHost::new(RecordingHost::default());
        let host = shared.handle();
        let tab_host: TabHostFactory =
            Box::new(move |_| Box::new(shared) as Box<dyn helmsmith_center_host::CenterTabHost>);
        let commands: Rc<dyn FlowCommands> = Rc::new(link);
        let runtime = helmsmith_desktop_app::app::workspaces::RuntimeId::parse(
            "4f1c2a6e-8b1d-4c3e-9a7f-2d5e6b7c8a90",
        )
        .unwrap_or_else(|| panic!("a runtime id"));
        let options = ShellOptions {
            connection_info: Some(fake_connection()),
            flow_commands: Some(commands),
            flow_files: Some(helmsmith_desktop_app::app::flows_keep::FlowFiles::new(
                folder, &runtime,
            )),
            tab_host: Some(tab_host),
            ..Default::default()
        };
        let (window, shell) = open_shell_options(cx, options, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let journey = Journey {
            shell: TabsShell {
                window,
                shell,
                state,
            },
            host,
            pages,
        };
        journey.shell.dispatch(
            cx,
            Action::Snapshot {
                agents: Vec::new(),
                repos: Vec::new(),
                latest_seq: 1,
            },
        );
        journey
            .shell
            .dispatch(cx, Action::ConnectionChanged(Connection::Connected));
        journey
    }

    /// Lets the link's answers in until `done` holds.
    fn until(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&Journey, &mut TestAppContext) -> bool,
    ) {
        let start = Instant::now();
        loop {
            frame(cx, self.shell.window);
            if done(self, cx) {
                return;
            }
            if start.elapsed() > WAIT {
                let view = self.texts_in(cx, "flow-view");
                panic!("timed out waiting for {what}: the view says {view:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn page(&self) -> HostTabKind {
        self.host
            .borrow()
            .calls()
            .iter()
            .rev()
            .find_map(|call| match call {
                HostCall::Open { spec, .. } => Some(spec.kind.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a page"))
    }

    fn told(&self) -> Vec<FlowPageEvent> {
        self.host
            .borrow()
            .calls()
            .iter()
            .filter_map(|call| match call {
                HostCall::PushEvent {
                    event: TabEvent::Flow(event),
                    ..
                } => Some(event.clone()),
                _ => None,
            })
            .collect()
    }

    fn say(&self, cx: &mut TestAppContext, news: PageNews) {
        let kind = self.page();
        cx.update(|cx| self.pages.say(&kind, news, cx));
        frame(cx, self.shell.window);
    }

    fn opened(&self) -> Option<(u64, Value)> {
        self.told().into_iter().rev().find_map(|event| match event {
            FlowPageEvent::Open { round, flow, .. } => Some((round, flow)),
            _ => None,
        })
    }

    fn last_ask(&self) -> Option<u64> {
        self.told().into_iter().rev().find_map(|event| match event {
            FlowPageEvent::Ask { ask, .. } => Some(ask),
            _ => None,
        })
    }

    /// Save pressed, the page answering with `flow`.
    fn save(&self, cx: &mut TestAppContext, flow: Value) {
        let before = self.last_ask();
        click(cx, self.shell.window, FLOW_SAVE_ID);
        let ask = self.last_ask();
        assert_ne!(ask, before, "Save asks the page");
        let round = self.opened().map_or(1, |(round, _)| round);
        self.say(
            cx,
            PageNews::Said(PageMessage::Flow(FlowPageMessage::Flow {
                round,
                flow,
                ask,
                unapplied: false,
            })),
        );
    }

    fn texts_in(&self, cx: &mut TestAppContext, id: &'static str) -> Vec<String> {
        let id = ElementId::Name(id.into());
        with_window(cx, self.shell.window, |window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|text| text.path().contains(&id))
                .map(|text| text.text().to_owned())
                .collect()
        })
    }

    /// The window becomes active again: the view reads again.
    fn come_back(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.shell.window.into(), cx).deactivate_window();
        with_window(cx, self.shell.window, |window, _| window.activate_window());
        frame(cx, self.shell.window);
    }
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default()
}

/// The flow with the description `text`: a change of the file, made elsewhere.
fn described(flow: &Value, text: &str) -> Value {
    let mut flow = flow.clone();
    if let Some(object) = flow.as_object_mut() {
        object.insert("description".into(), text.into());
    }
    flow
}

/// The flow with the implementer's role `role`: an edit in the page.
fn with_role(flow: &Value, role: &str) -> Value {
    let mut flow = flow.clone();
    if let Some(agent) = flow
        .pointer_mut("/nodes/1/config/agent")
        .and_then(Value::as_object_mut)
    {
        agent.insert("role".into(), role.into());
    }
    flow
}

/// git in `repo` with the index file `index`, its output trimmed.
fn git_with_index(repo: &Path, index: &Path, args: &[&str], input: Option<&[u8]>) -> String {
    use std::io::Write as _;
    let mut child = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(repo)
        .env("GIT_INDEX_FILE", index)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("git: {e}"));
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(input)
            .unwrap_or_else(|e| panic!("git's input: {e}"));
    }
    let out = child
        .wait_with_output()
        .unwrap_or_else(|e| panic!("git: {e}"));
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Commits `flow` as the branch's file with git's plumbing: no checkout is touched, the
/// person's or the daemon's.
fn commit_on_branch(repo: &Path, scratch: &Path, flow: &Value, message: &str) {
    let index = scratch.join(format!("index-{}", message.replace(' ', "-")));
    let branch = format!("refs/heads/flows/{ID}");
    let bytes = serde_json::to_vec_pretty(flow).unwrap_or_default();
    let blob = git_with_index(
        repo,
        &index,
        &["hash-object", "-w", "--stdin"],
        Some(&bytes),
    );
    let parent = git_with_index(repo, &index, &["rev-parse", &branch], None);
    git_with_index(repo, &index, &["read-tree", &parent], None);
    let cacheinfo = format!("100644,{blob},flows/{ID}.flow.json");
    git_with_index(
        repo,
        &index,
        &["update-index", "--add", "--cacheinfo", &cacheinfo],
        None,
    );
    let tree = git_with_index(repo, &index, &["write-tree"], None);
    let commit = git_with_index(
        repo,
        &index,
        &["commit-tree", &tree, "-p", &parent, "-m", message],
        None,
    );
    git_with_index(repo, &index, &["update-ref", &branch, &commit], None);
}

#[gpui_kit::test]
fn make_save_change_elsewhere_and_keep(cx: &mut TestAppContext) {
    let home = TestHome::new();
    let repo = home.scratch().join("shop-meta");
    let link = daemon_with_meta(&home, &repo);
    let folder = home.scratch().join("workspace");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    let j = Journey::open(cx, link, &folder);
    click(
        cx,
        j.shell.window,
        ElementId::Name("full-view-flows".into()),
    );
    j.until(cx, "the list", |j, cx| {
        with_window(cx, j.shell.window, |window, _| {
            window.try_find(explainer_id("flows")).is_some()
        })
    });

    // New flow from Implement and review.
    click(cx, j.shell.window, add_card_id("flows"));
    click(
        cx,
        j.shell.window,
        start_choice_id(Start::ImplementAndReview),
    );
    type_into(cx, j.shell.window, FLOW_SHEET_INPUT_ID, ID);
    click(cx, j.shell.window, FLOW_SHEET_OK_ID);
    j.until(cx, "its page", |j, _| {
        j.host
            .borrow()
            .calls()
            .iter()
            .any(|c| matches!(c, HostCall::Open { .. }))
    });
    j.say(cx, PageNews::Said(PageMessage::Ready));
    let made = new_flow(ID, Start::ImplementAndReview);
    j.until(cx, "the flow drawn", |j, _| j.opened().is_some());
    assert_eq!(j.opened().map(|(_, flow)| flow), Some(made.clone()));

    // Save: the branch flows/review-and-ship holds that one file, in the order written.
    j.save(cx, made.clone());
    let branch_place = format!("flows/{ID} · Not merged");
    j.until(cx, "the save", |j, cx| {
        j.texts_in(cx, FLOW_PLACE_ID) == [branch_place.clone()]
    });
    let file = format!("flows/{ID}:flows/{ID}.flow.json");
    let saved: Value = serde_json::from_str(&git(&repo, &["show", &file]))
        .unwrap_or_else(|e| panic!("the saved file: {e}"));
    assert_eq!(saved, made);
    assert_eq!(keys(&saved), keys(&made), "the keys in the order written");
    let changed = git(
        &repo,
        &["diff", "--name-only", "main", &format!("flows/{ID}")],
    );
    assert_eq!(changed, format!("flows/{ID}.flow.json"), "that one file");
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "",
        "the checkout is untouched"
    );
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");

    // Edit in the page; another version is committed on the branch with git.
    let mine = with_role(&made, "Builder");
    let round = j.opened().map_or(1, |(round, _)| round);
    j.say(
        cx,
        PageNews::Said(PageMessage::Flow(FlowPageMessage::Flow {
            round,
            flow: mine.clone(),
            ask: None,
            unapplied: false,
        })),
    );
    let theirs = described(&made, "Changed elsewhere.");
    commit_on_branch(&repo, home.scratch(), &theirs, "another version");
    let other = git(&repo, &["rev-parse", &format!("flows/{ID}")]);
    j.come_back(cx);
    j.until(cx, "both versions", |j, cx| {
        j.texts_in(cx, "flow-banner")
            .contains(&texts::CONFLICT.to_owned())
    });
    assert!(j
        .told()
        .iter()
        .any(|e| matches!(e, FlowPageEvent::Compare { .. })));

    // Keep mine, Save: the branch's tip holds mine, on top of the other commit.
    click(cx, j.shell.window, banner_button_id(BannerAction::KeepMine));
    j.save(cx, mine.clone());
    j.until(cx, "the second save", |_, _| {
        git(&repo, &["rev-parse", &format!("flows/{ID}~1")]) == other
    });
    let tip: Value = serde_json::from_str(&git(&repo, &["show", &file]))
        .unwrap_or_else(|e| panic!("the tip's file: {e}"));
    assert_eq!(tip, mine);
}

#[gpui_kit::test]
fn an_invalid_file_is_replaced_only_after_the_question(cx: &mut TestAppContext) {
    let home = TestHome::new();
    let repo = home.scratch().join("shop-meta");
    let link = daemon_with_meta(&home, &repo);
    git(&repo, &["branch", &format!("flows/{ID}")]);
    let broken = serde_json::json!({ "id": ID, "nodes": "not a list" });
    commit_on_branch(&repo, home.scratch(), &broken, "a file flow-spec refuses");
    let folder = home.scratch().join("workspace");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    let j = Journey::open(cx, link, &folder);
    click(
        cx,
        j.shell.window,
        ElementId::Name("full-view-flows".into()),
    );
    let services = j
        .shell
        .shell
        .read_with(cx, |shell, _| shell.services().clone());
    cx.update(|cx| open_flow(ID, &services, cx));
    j.until(cx, "its page", |j, _| {
        j.host
            .borrow()
            .calls()
            .iter()
            .any(|c| matches!(c, HostCall::Open { .. }))
    });
    j.say(cx, PageNews::Said(PageMessage::Ready));
    j.until(cx, "the flow drawn, with its problem", |j, cx| {
        j.opened().is_some() && !j.texts_in(cx, "flow-problem").is_empty()
    });

    let fixed = new_flow(ID, Start::Empty);
    let round = j.opened().map_or(1, |(round, _)| round);
    j.say(
        cx,
        PageNews::Said(PageMessage::Flow(FlowPageMessage::Flow {
            round,
            flow: fixed.clone(),
            ask: None,
            unapplied: false,
        })),
    );
    let before = git(&repo, &["rev-parse", &format!("flows/{ID}")]);
    j.save(cx, fixed.clone());
    j.until(cx, "the question", |j, cx| {
        j.texts_in(cx, "flow-banner")
            .iter()
            .any(|text| text.ends_with(texts::REPLACE_LOST))
    });
    assert_eq!(
        git(&repo, &["rev-parse", &format!("flows/{ID}")]),
        before,
        "nothing is saved before the answer"
    );
    click(cx, j.shell.window, banner_button_id(BannerAction::Replace));
    j.until(cx, "the replacement", |_, _| {
        git(&repo, &["rev-parse", &format!("flows/{ID}")]) != before
    });
    let file = format!("flows/{ID}:flows/{ID}.flow.json");
    let saved: Value = serde_json::from_str(&git(&repo, &["show", &file]))
        .unwrap_or_else(|e| panic!("the saved file: {e}"));
    assert_eq!(saved, fixed);
}
