use std::cell::RefCell;
use std::rc::Rc;

use futures::executor::block_on;
use futures::FutureExt as _;

use super::*;
use crate::atomic_file;
use helmsmith_protocol::daemon::{AGENT_WRITABLE_FOLDERS, INSTANCE_LOCK_FILE};

/// A user's home in a scratch folder, with its data folders.
struct User {
    tmp: tempfile::TempDir,
}

impl User {
    fn new() -> User {
        User {
            tmp: tempfile::tempdir().unwrap_or_else(|e| panic!("{e}")),
        }
    }

    fn folder(&self, kind: HomeKind) -> DataFolder {
        DataFolder {
            user_home: self.tmp.path().join("user"),
            kind,
        }
    }

    /// Makes `home` a runtime's home: a state database and, when `started`,
    /// a run folder with its lock file.
    fn home(&self, home: &Path, started: bool) {
        fs::create_dir_all(home).unwrap_or_else(|e| panic!("{e}"));
        fs::write(home.join(STATE_DATABASE), b"db").unwrap_or_else(|e| panic!("{e}"));
        if started {
            fs::create_dir_all(home.join(RUN_FOLDER)).unwrap_or_else(|e| panic!("{e}"));
            fs::write(home.join(RUN_FOLDER).join(INSTANCE_LOCK_FILE), b"")
                .unwrap_or_else(|e| panic!("{e}"));
        }
    }

    fn marker(&self, path: &Path, json: serde_json::Value) {
        fs::write(path, json.to_string()).unwrap_or_else(|e| panic!("{e}"));
    }

    /// `new` as a move left it: its `moved-from` names `old`.
    fn moved(&self, old: &Path, new: &Path, started: bool) {
        self.home(new, started);
        self.marker(
            &new.join(MOVED_FROM),
            serde_json::json!({"from": old, "label": "0123456789abcdef", "at": "x"}),
        );
    }
}

/// A list with one listed Workspace, `Studio`, and its id.
fn studio() -> (WorkspaceList, WorkspaceId) {
    let mut list = WorkspaceList::local_only();
    let id = list.add_local("Studio".into());
    (list, id)
}

/// The card shows the move only on an old home not moved; on a moved home
/// until Done it offers Go back and Done; otherwise nothing.
#[test]
fn the_card_shows_only_for_an_old_home_not_moved() {
    let user = User::new();
    let (list, _) = studio();
    let old = user.folder(HomeKind::OldNotMoved);
    assert_eq!(move_state(&old, &old.old_home(), &list), MoveState::Offer);
    let given = user.folder(HomeKind::Given);
    assert_eq!(
        move_state(&given, &user.tmp.path().join("given"), &list),
        MoveState::Nothing
    );
    // A new home that was never moved there.
    let new = user.folder(HomeKind::New);
    user.home(&new.new_home(), true);
    assert_eq!(move_state(&new, &new.new_home(), &list), MoveState::Nothing);

    // Moved, the old folder still there with its marker: Go back and Done.
    user.home(&new.old_home(), false);
    user.moved(&new.old_home(), &new.new_home(), true);
    user.marker(
        &new.old_home().join(MOVED_TO),
        serde_json::json!({"to": new.new_home(), "at": "x", "done": false}),
    );
    let MoveState::Moved(moved) = move_state(&new, &new.new_home(), &list) else {
        panic!("a moved home offers nothing");
    };
    assert!(moved.done_offered());
    // A `moved-from` naming another folder is not this move.
    user.marker(
        &new.new_home().join(MOVED_FROM),
        serde_json::json!({"from": user.tmp.path().join("other"), "label": "x", "at": "x"}),
    );
    assert_eq!(move_state(&new, &new.new_home(), &list), MoveState::Nothing);
    user.moved(&new.old_home(), &new.new_home(), true);

    // After Done, nothing.
    user.marker(
        &new.old_home().join(MOVED_TO),
        serde_json::json!({"to": new.new_home(), "at": "x", "done": true}),
    );
    assert_eq!(move_state(&new, &new.new_home(), &list), MoveState::Nothing);
}

/// Every Workspace's folder that holds a state database is paired, listed
/// or not, both sides from `workspace_folder`; a folder with no database
/// is left alone. The arguments hold every path, inside the user's home.
#[test]
fn the_plan_pairs_every_workspace_home_and_names_it() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::OldNotMoved);
    let removed = WorkspaceId::random();
    let empty = WorkspaceId::random();
    user.home(&folder.old_home(), true);
    user.home(&workspace_folder(&folder.old_home(), &id), true);
    user.home(&workspace_folder(&folder.old_home(), &removed), false);
    fs::create_dir_all(workspace_folder(&folder.old_home(), &empty))
        .unwrap_or_else(|e| panic!("{e}"));

    let plan = plan_to_move(&folder, &list);
    assert!(plan.from == folder.old_home() && plan.to == folder.new_home());
    let mut names: Vec<HomeName> = plan.nested.iter().map(|home| home.name.clone()).collect();
    names.sort_by_key(HomeName::in_sentence);
    assert_eq!(
        names,
        [HomeName::Workspace("Studio".into()), HomeName::Removed]
    );
    for home in &plan.nested {
        let id = home
            .old
            .file_name()
            .and_then(|name| WorkspaceId::parse(name.to_str()?))
            .unwrap_or_else(|| panic!("a pair is not a Workspace's folder"));
        assert!(home.old == workspace_folder(&folder.old_home(), &id));
        assert!(home.new == workspace_folder(&folder.new_home(), &id));
    }
    let args = plan.args(MoveMode::Run);
    assert_eq!(args[..2], ["move-home", "--run"]);
    assert_eq!(args.iter().filter(|arg| *arg == "--home-pair").count(), 2);
    let user_home = user.tmp.path().to_string_lossy().into_owned();
    for arg in args.iter().filter_map(|arg| arg.to_str()) {
        if arg.contains('/') {
            assert!(
                arg.split('=').all(|path| path.starts_with(&user_home)),
                "an argument outside the user's home"
            );
        }
    }
    assert!(
        !format!("{plan:?}").contains(&user_home),
        "Debug prints a path"
    );
}

/// The check's lines name agents by name and homes by the name the app
/// knows them by; no sentence holds a path or an id; the app's own running
/// daemons do not keep the move from being pressed.
#[test]
fn blockers_are_listed_by_agent_name_not_path() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::OldNotMoved);
    user.home(&workspace_folder(&folder.old_home(), &id), true);
    let plan = plan_to_move(&folder, &list);
    let agent = "0e6f5c1a-1b2c-4d3e-8f90-a1b2c3d4e5f6";
    let lines = [
        serde_json::json!({"blocker": "open_working_copy", "agent": agent, "name": "fix-login",
            "home": folder.old_home()}),
        serde_json::json!({"blocker": "open_container", "agent": agent, "name": "build-image",
            "home": workspace_folder(&folder.old_home(), &id)}),
        serde_json::json!({"blocker": "open_sandbox", "agent": agent, "name": "try-it",
            "home": folder.old_home()}),
        serde_json::json!({"blocker": "daemon_running", "home": folder.old_home()}),
        serde_json::json!({"blocker": "daemon_running",
            "home": workspace_folder(&folder.old_home(), &id)}),
        serde_json::json!({"blocker": "home_not_in_plan",
            "home": folder.old_home().join("stash").join("n2")}),
    ]
    .map(|line| line.to_string())
    .join("\n");
    let blockers = read_check(&lines, &plan)
        .unwrap_or_else(|e| panic!("{e}"))
        .blockers;
    assert_eq!(
        blockers,
        [
            Blocker::WorkingCopy("fix-login".into()),
            Blocker::Container("build-image".into()),
            Blocker::Sandbox("try-it".into()),
            Blocker::DaemonRunning(HomeName::BuiltIn("Main".into())),
            Blocker::DaemonRunning(HomeName::Workspace("Studio".into())),
            Blocker::UnknownHome,
        ]
    );
    let user_home = user.tmp.path().to_string_lossy().into_owned();
    for blocker in &blockers {
        let sentence = blocker.sentence();
        assert!(
            !sentence.contains(&user_home) && !sentence.contains(agent),
            "a sentence names a path or an id"
        );
    }
    assert!(blockers[0].sentence().starts_with("fix-login "));
    assert_eq!(
        blockers[3].sentence(),
        "The daemon of Main's runtime on this computer is running. Move my data stops it first."
    );
    assert_eq!(
        blockers[4].sentence(),
        "The daemon of Studio's runtime on this computer is running. Move my data stops it first."
    );
    assert_eq!(
        Blocker::DaemonRunning(HomeName::Removed).sentence(),
        "The daemon of a removed Workspace is running. Move my data stops it first."
    );
    let stopping: Vec<bool> = blockers.iter().map(Blocker::stops_the_move).collect();
    assert_eq!(stopping, [true, true, true, false, false, true]);
    let incomplete = serde_json::json!({"blocker": "incomplete_home",
        "home": folder.old_home().join("stash").join("half")})
    .to_string();
    let checked = read_check(&incomplete, &plan).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(checked.blockers, [Blocker::IncompleteHome]);
    assert!(checked.holds(), "an incomplete home does not hold the move");
    assert_eq!(
        Blocker::IncompleteHome.sentence(),
        "A folder inside the old data folder looks like a runtime's data but is incomplete, \
         so the move stops. Move it out, then press Check again."
    );
    assert!(read_check("not a line", &plan).is_err());
    assert_eq!(
        read_check("", &plan).map(|checked| checked.blockers),
        Ok(vec![])
    );
}

/// The built-in Workspace is named as the list names it, as the sidebar
/// does: "Main", or the name it was given.
#[test]
fn the_built_in_workspace_is_named_as_the_list_names_it() {
    let user = User::new();
    let folder = user.folder(HomeKind::OldNotMoved);
    user.home(&folder.old_home(), true);
    let mut list = WorkspaceList::local_only();
    let running =
        serde_json::json!({"blocker": "daemon_running", "home": folder.old_home()}).to_string();
    let sentence = |list: &WorkspaceList| {
        read_check(&running, &plan_to_move(&folder, list))
            .unwrap_or_else(|e| panic!("{e}"))
            .lines()
    };
    assert_eq!(
        sentence(&list),
        ["The daemon of Main's runtime on this computer is running. Move my data stops it first."]
    );
    assert!(list.rename(&WorkspaceId::local(), "Local".into()));
    assert_eq!(
        sentence(&list),
        ["The daemon of Local's runtime on this computer is running. Move my data stops it first."]
    );

    let moved = user.folder(HomeKind::New);
    user.moved(&moved.old_home(), &moved.new_home(), false);
    let MoveState::Moved(moved) = move_state(&moved, &moved.new_home(), &list) else {
        panic!("a moved home offers nothing");
    };
    assert_eq!(moved.not_started, [HomeName::BuiltIn("Local".into())]);
    let waits = moved.done_waits().unwrap_or_default();
    assert!(waits.contains("Open Local once first"), "{waits}");
}

/// A working copy of an intent not yet resolved or of a session still open
/// holds the move, named by the intent's title or the session's agent,
/// never by path or id, with what to do; one in
/// a removed Workspace's folder leaves that folder behind, as an open
/// agent's does.
#[test]
fn live_intent_and_session_copies_are_named_and_hold_the_move() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::OldNotMoved);
    let removed = workspace_folder(&folder.old_home(), &WorkspaceId::random());
    user.home(&workspace_folder(&folder.old_home(), &id), true);
    user.home(&removed, false);
    let plan = plan_to_move(&folder, &list);
    let lines = [
        serde_json::json!({"blocker": "intent_working_copy", "title": "Old intent",
            "home": removed}),
        serde_json::json!({"blocker": "intent_working_copy", "title": "Add dark mode",
            "home": folder.old_home()}),
        serde_json::json!({"blocker": "session_working_copy", "name": "tidy-docs",
            "home": workspace_folder(&folder.old_home(), &id)}),
        serde_json::json!({"blocker": "session_working_copy", "name": "",
            "home": folder.old_home()}),
    ]
    .map(|line| line.to_string())
    .join("\n");
    let checked = read_check(&lines, &plan).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        checked.blockers,
        [
            Blocker::IntentCopy("Add dark mode".into()),
            Blocker::SessionCopy("tidy-docs".into()),
            Blocker::SessionCopy(String::new()),
        ]
    );
    assert!(
        checked.holds(),
        "a live working copy does not hold the move"
    );
    assert_eq!(
        checked.plan.left,
        [removed],
        "the removed folder is not left"
    );
    assert_eq!(
        checked.blockers[0].sentence(),
        "Add dark mode is still open with a working copy. Resolve it, then press Check again."
    );
    assert_eq!(
        checked.blockers[1].sentence(),
        "tidy-docs is still open with a working copy. Close the session, then press Check again."
    );
    assert_eq!(
        checked.blockers[2].sentence(),
        "A session is still open with a working copy. Close it, then press Check again."
    );
}

/// A removed Workspace's folder with open agents is left in the old
/// folder (`--leave`), and its agents do not hold the move; one with none
/// moves with the rest. The card and the report say so, with no path.
#[test]
fn a_removed_workspace_s_folder_with_open_agents_is_left_behind() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::OldNotMoved);
    let removed = WorkspaceId::random();
    let (studio_home, removed_home) = (
        workspace_folder(&folder.old_home(), &id),
        workspace_folder(&folder.old_home(), &removed),
    );
    user.home(&folder.old_home(), true);
    user.home(&studio_home, true);
    user.home(&removed_home, false);
    let plan = plan_to_move(&folder, &list);
    let agent = "0e6f5c1a-1b2c-4d3e-8f90-a1b2c3d4e5f6";

    // No open agent there: the removed Workspace's folder moves.
    let checked = read_check("", &plan).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(checked.plan.nested.len(), 2);
    assert!(checked.plan.left.is_empty() && !checked.holds());
    assert!(!checked.plan.args(MoveMode::Run).contains(&"--leave".into()));

    // The daemon's lines come first; a folder left behind is not stopped,
    // so its running daemon is not said to be.
    let lines = [
        serde_json::json!({"blocker": "daemon_running", "home": removed_home}),
        serde_json::json!({"blocker": "open_working_copy", "agent": agent, "name": "old-fix",
            "home": removed_home}),
        serde_json::json!({"blocker": "open_sandbox", "agent": agent, "name": "old-try",
            "home": removed_home}),
        serde_json::json!({"blocker": "open_container", "agent": agent, "name": "build-image",
            "home": studio_home}),
    ]
    .map(|line| line.to_string())
    .join("\n");
    let checked = read_check(&lines, &plan).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        checked.blockers,
        [Blocker::Container("build-image".into())],
        "an agent of a removed Workspace's folder holds the move"
    );
    assert!(checked.plan.left == [removed_home.clone()]);
    assert!(checked
        .plan
        .nested
        .iter()
        .all(|home| home.old != removed_home));
    let args = checked.plan.args(MoveMode::Run);
    let at = args
        .iter()
        .position(|arg| arg == "--leave")
        .unwrap_or_else(|| panic!("no --leave"));
    assert!(args[at + 1] == removed_home.as_os_str());
    let said = checked.lines();
    assert_eq!(said.last().map(String::as_str), Some(LEFT_BEHIND));
    let user_home = user.tmp.path().to_string_lossy().into_owned();
    assert!(
        said.iter().all(|line| !line.contains(&user_home)),
        "a line names a path"
    );
    assert!(!format!("{:?}", checked.plan).contains(&user_home));

    let report = read_report(
        &serde_json::json!({"copied_files": 3, "databases": [], "rewritten": [],
            "listed": [], "kept_in_place": [], "left_behind": [removed_home],
            "steps_left": false})
        .to_string(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(report.lines().iter().any(|line| line == LEFT_BEHIND));
}

/// Done waits for the built-in Workspace's home and each listed one's to
/// have started once, never for a removed Workspace's, which nothing
/// starts again.
#[test]
fn a_removed_workspace_s_folder_never_holds_back_done() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::New);
    let (old, new) = (folder.old_home(), folder.new_home());
    let removed = WorkspaceId::random();
    user.home(&old, false);
    user.moved(&old, &new, true);
    for (each, started) in [(&id, true), (&removed, false)] {
        user.home(&workspace_folder(&old, each), false);
        user.moved(
            &workspace_folder(&old, each),
            &workspace_folder(&new, each),
            started,
        );
        user.marker(
            &workspace_folder(&old, each).join(MOVED_TO),
            serde_json::json!({"to": workspace_folder(&new, each), "at": "x"}),
        );
    }
    user.marker(
        &old.join(MOVED_TO),
        serde_json::json!({"to": new, "at": "x"}),
    );
    let MoveState::Moved(moved) = move_state(&folder, &new, &list) else {
        panic!("a moved home offers nothing");
    };
    assert_eq!(moved.plan.nested.len(), 2);
    assert!(
        moved.not_started.is_empty(),
        "a removed Workspace is waited for"
    );
    assert!(moved.done_offered() && moved.done_waits().is_none());
}

/// What the recording steps were asked, in order.
#[derive(Clone, Default)]
struct Recorded {
    calls: Rc<RefCell<Vec<String>>>,
    app_home: Option<PathBuf>,
    report: String,
}

impl Recorded {
    fn push(&self, call: String) {
        self.calls.borrow_mut().push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl MoveSteps for Recorded {
    fn released(&self) -> bool {
        self.app_home
            .as_deref()
            .is_some_and(atomic_file::is_released)
    }

    fn release(&self) -> LocalBoxFuture<'static, ()> {
        self.push("release".into());
        if let Some(home) = &self.app_home {
            atomic_file::release_home(home);
        }
        async {}.boxed_local()
    }

    fn stop_daemon(&self, home: PathBuf) -> LocalBoxFuture<'static, Result<(), String>> {
        let name = home
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.push(format!("stop {name}"));
        async { Ok(()) }.boxed_local()
    }

    fn run(&self, args: Vec<OsString>) -> LocalBoxFuture<'static, Result<String, String>> {
        self.push(format!("run {}", args[1].to_string_lossy()));
        let report = self.report.clone();
        async move { Ok(report) }.boxed_local()
    }
}

/// Move my data lets go of the app's links and saves first, stops the
/// daemon of each old home (the built-in runtime's, then each
/// Workspace's), and only then runs the move; after it, nothing is saved
/// under the old folder.
#[test]
fn move_my_data_stops_the_local_daemons_before_it_runs_the_move() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::OldNotMoved);
    user.home(&folder.old_home(), true);
    user.home(&workspace_folder(&folder.old_home(), &id), true);
    let settings = b"{\"theme\":\"smith-light\"}";
    fs::write(folder.old_home().join("app-settings.json"), settings)
        .unwrap_or_else(|e| panic!("{e}"));
    let steps = Recorded {
        app_home: Some(folder.old_home()),
        report: serde_json::json!({"copied_files": 12, "databases": [{}, {}], "rewritten":
            [{"count": 2}, {"count": 1}], "listed": [], "kept_in_place": [{}], "steps_left": false})
        .to_string(),
        ..Recorded::default()
    };
    let plan = plan_to_move(&folder, &list);
    let report = block_on(move_my_data(&steps, &plan)).unwrap_or_else(|e| panic!("{}", e.why));
    assert_eq!(
        steps.calls(),
        [
            "release".to_owned(),
            format!("stop {OLD_HOME_FOLDER}"),
            format!("stop {}", id.as_str()),
            "run --run".to_owned(),
        ]
    );
    assert_eq!(
        report,
        MoveReport {
            copied_files: 12,
            databases: 2,
            rewritten: 3,
            listed: 0,
            kept_in_place: 1,
            left_behind: 0,
            other_tools: 0,
            steps_left: false,
        }
    );
    // Nothing is saved under the old folder any more; another folder is.
    let saved = atomic_file::write_private(&folder.old_home(), "app-settings.json", b"{}");
    assert_eq!(
        saved.map_err(|e| e.kind()),
        Err(std::io::ErrorKind::PermissionDenied)
    );
    let made = atomic_file::create_private_dir(&folder.old_home().join("app-workspaces").join("x"));
    assert!(made.is_err(), "a folder was made under the old folder");
    assert_eq!(
        fs::read(folder.old_home().join("app-settings.json"))
            .ok()
            .as_deref(),
        Some(&settings[..])
    );
    atomic_file::write_private(user.tmp.path(), "other.json", b"{}")
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A daemon that does not stop ends the press before the move runs.
#[test]
fn a_daemon_that_does_not_stop_ends_the_press_before_the_move() {
    struct Stuck(Recorded);
    impl MoveSteps for Stuck {
        fn released(&self) -> bool {
            self.0.released()
        }
        fn release(&self) -> LocalBoxFuture<'static, ()> {
            self.0.release()
        }
        fn stop_daemon(&self, home: PathBuf) -> LocalBoxFuture<'static, Result<(), String>> {
            drop(self.0.stop_daemon(home));
            async { Err("The daemon on this home did not stop. Quit it and try again.".into()) }
                .boxed_local()
        }
        fn run(&self, args: Vec<OsString>) -> LocalBoxFuture<'static, Result<String, String>> {
            self.0.run(args)
        }
    }
    let user = User::new();
    let folder = user.folder(HomeKind::OldNotMoved);
    let steps = Stuck(Recorded::default());
    let plan = plan_to_move(&folder, &WorkspaceList::local_only());
    assert!(block_on(move_my_data(&steps, &plan)).is_err());
    assert_eq!(
        steps.0.calls(),
        ["release".to_owned(), format!("stop {OLD_HOME_FOLDER}")]
    );
}

/// Go back stops the new homes' daemons, then sets them aside; Done runs
/// only `--forget-old`. Done waits for each new home to have started once
/// and for every old home's marker.
#[test]
fn go_back_stops_the_new_homes_daemons_and_done_waits_for_each_start() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::New);
    let (old, new) = (folder.old_home(), folder.new_home());
    user.home(&old, false);
    user.home(&workspace_folder(&old, &id), false);
    user.moved(&old, &new, true);
    user.moved(
        &workspace_folder(&old, &id),
        &workspace_folder(&new, &id),
        false,
    );
    user.marker(
        &old.join(MOVED_TO),
        serde_json::json!({"to": new, "at": "x"}),
    );
    let MoveState::Moved(moved) = move_state(&folder, &new, &list) else {
        panic!("a moved home offers nothing");
    };
    assert_eq!(moved.plan.nested.len(), 1);
    assert_eq!(moved.not_started, [HomeName::Workspace("Studio".into())]);
    assert!(moved.steps_left, "a Workspace home has no moved-to");
    assert!(!moved.done_offered());
    let waits = moved.done_waits().unwrap_or_default();
    assert!(waits.contains("Open Studio once first"), "{waits}");

    fs::create_dir_all(workspace_folder(&new, &id).join(RUN_FOLDER))
        .unwrap_or_else(|e| panic!("{e}"));
    user.marker(
        &workspace_folder(&old, &id).join(MOVED_TO),
        serde_json::json!({"to": workspace_folder(&new, &id), "at": "x"}),
    );
    let MoveState::Moved(moved) = move_state(&folder, &new, &list) else {
        panic!("a moved home offers nothing");
    };
    assert!(moved.done_offered() && moved.done_waits().is_none());

    let steps = Recorded::default();
    block_on(go_back(&steps, &moved)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        steps.calls(),
        [
            "release".to_owned(),
            "run --list-new-homes".to_owned(),
            "stop runtime".to_owned(),
            format!("stop {}", id.as_str()),
            "run --go-back".to_owned(),
        ]
    );
    let steps = Recorded::default();
    block_on(forget_old(&steps, &moved.plan)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(steps.calls(), ["run --forget-old"]);
}

/// Go back sets the whole new folder aside, so it first stops the daemon
/// of every home in it: the moved ones, a Workspace's made after the move
/// (no marker names it), and any other the daemon finds by what it holds.
#[test]
fn go_back_stops_every_daemon_under_the_new_folder_first() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::New);
    let (old, new) = (folder.old_home(), folder.new_home());
    user.home(&old, false);
    user.moved(&old, &new, true);
    user.home(&workspace_folder(&old, &id), false);
    user.moved(
        &workspace_folder(&old, &id),
        &workspace_folder(&new, &id),
        true,
    );
    let made_after = WorkspaceId::random();
    user.home(&workspace_folder(&new, &made_after), true);
    let found = new.join("stash").join("n2");
    user.home(&found, true);
    let steps = Recorded {
        report: [&new, &found]
            .map(|home| serde_json::json!({ "home": home }).to_string())
            .join("\n"),
        ..Recorded::default()
    };
    let MoveState::Moved(moved) = move_state(&folder, &new, &list) else {
        panic!("a moved home offers nothing");
    };
    block_on(go_back(&steps, &moved)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        steps.calls(),
        [
            "release".to_owned(),
            "run --list-new-homes".to_owned(),
            "stop runtime".to_owned(),
            format!("stop {}", id.as_str()),
            format!("stop {}", made_after.as_str()),
            "stop n2".to_owned(),
            "run --go-back".to_owned(),
        ]
    );
    let unreadable = Recorded {
        report: "not a line".to_owned(),
        ..Recorded::default()
    };
    assert!(block_on(go_back(&unreadable, &moved)).is_err());
    assert_eq!(
        unreadable.calls(),
        ["release".to_owned(), "run --list-new-homes".to_owned()],
        "a daemon was stopped, or the folder set aside, with no list"
    );
}

/// Go back stops a home it is told of only when that home is in the new
/// folder, outside every folder an agent can write in, with a real run
/// folder and a lock file that is no link: a home planted by an agent is
/// never stopped.
#[cfg(unix)]
#[test]
fn go_back_never_stops_a_home_planted_where_an_agent_writes() {
    let user = User::new();
    let (list, _) = studio();
    let folder = user.folder(HomeKind::New);
    let (old, new) = (folder.old_home(), folder.new_home());
    user.home(&old, false);
    user.moved(&old, &new, true);
    let planted: Vec<PathBuf> = AGENT_WRITABLE_FOLDERS
        .iter()
        .map(|agents| new.join(agents).join("shop-web-1").join("fake"))
        .collect();
    for home in &planted {
        user.home(home, true);
    }
    let made_after = WorkspaceId::random();
    let in_agents = workspace_folder(&new.join("worktrees").join("x"), &made_after);
    user.home(&in_agents, true);
    let linked = new.join("stash").join("linked");
    user.home(&linked, false);
    fs::create_dir_all(linked.join(RUN_FOLDER)).unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink(
        user.tmp.path().join("outside"),
        linked.join(RUN_FOLDER).join(INSTANCE_LOCK_FILE),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let elsewhere = user.tmp.path().join("elsewhere");
    user.home(&elsewhere, true);
    let real = new.join("stash").join("n2");
    user.home(&real, true);
    let told: Vec<&PathBuf> = planted
        .iter()
        .chain([&in_agents, &linked, &elsewhere, &real, &new])
        .collect();
    let steps = Recorded {
        report: told
            .iter()
            .map(|home| serde_json::json!({ "home": home }).to_string())
            .collect::<Vec<_>>()
            .join("\n"),
        ..Recorded::default()
    };
    let MoveState::Moved(moved) = move_state(&folder, &new, &list) else {
        panic!("a moved home offers nothing");
    };
    block_on(go_back(&steps, &moved)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        steps.calls(),
        [
            "release".to_owned(),
            "run --list-new-homes".to_owned(),
            "stop runtime".to_owned(),
            "stop n2".to_owned(),
            "run --go-back".to_owned(),
        ],
        "a planted home was stopped"
    );
}

/// The report and a failure are said by their counts and the program's
/// sentence: no path.
#[test]
fn the_report_and_a_failure_are_said_without_a_path() {
    let report = read_report(
        &serde_json::json!({"copied_files": 3, "databases": [{"home": "/path/to/x"}],
            "rewritten": [], "listed": [{"home": "/path/to/x", "place": "notes.txt"}],
            "kept_in_place": [], "steps_left": true})
        .to_string(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let lines = report.lines().join(" ");
    assert!(!lines.contains("/path/to"), "{lines}");
    assert!(
        lines.contains("1 places still name the old folder"),
        "{lines}"
    );
    assert!(lines.contains("finishes it when it opens again"), "{lines}");
    assert!(read_report("{").is_err());
    assert_eq!(
        failure_line("helmsmithd move-home: the new home's folder is already there\n"),
        "the new home's folder is already there"
    );
    assert_eq!(
        failure_line(""),
        "The move's program ended without saying why."
    );
}

/// What the card says once a press ended follows how it really ended: a
/// Go back that did not finish leaves the new folder in use, never "set
/// aside"; a move whose program failed leaves the data in the old folder;
/// one whose program moved the data but whose report could not be read
/// says it moved.
#[test]
fn the_card_says_how_a_press_really_ended() {
    assert_eq!(after_go_back(Ok(())), (vec![], WENT_BACK_QUIT));
    let (lines, text) = after_go_back(Err("A daemon could not be stopped.".into()));
    assert_eq!(
        lines,
        ["Going back did not finish: A daemon could not be stopped."]
    );
    assert_eq!(text, STILL_NEW_QUIT);

    let (lines, text) = after_move(Ok(MoveReport::default()));
    assert_eq!((lines, text), (MoveReport::default().lines(), MOVED_QUIT));
    let (_, text) = after_move(Err(MoveFailed {
        why: "the new home's folder is already there".into(),
        moved: false,
    }));
    assert_eq!(text, STILL_OLD_QUIT);

    let unread = Recorded {
        report: "{".to_owned(),
        ..Recorded::default()
    };
    let folder = User::new().folder(HomeKind::OldNotMoved);
    let plan = plan_to_move(&folder, &WorkspaceList::local_only());
    let moved = block_on(move_my_data(&unread, &plan));
    assert_eq!(
        moved,
        Err(MoveFailed {
            why: "The move's report could not be read.".into(),
            moved: true,
        }),
        "a move whose program ended well is said not to have moved"
    );
    let (lines, text) = after_move(moved);
    assert_eq!(text, MOVED_QUIT);
    assert_eq!(lines, ["The move's report could not be read."]);
}

/// Once a press let go of the data folder, a press of the other card, left
/// on its older stage, runs nothing: no second move, no Go back or Done
/// after a move or a Go back.
#[test]
fn a_press_after_the_folder_was_let_go_of_runs_nothing() {
    let user = User::new();
    let (list, id) = studio();
    let folder = user.folder(HomeKind::OldNotMoved);
    user.home(&folder.old_home(), true);
    user.home(&workspace_folder(&folder.old_home(), &id), true);
    let steps = Recorded {
        app_home: Some(folder.old_home()),
        report: serde_json::json!({"copied_files": 1, "databases": [], "rewritten": [],
            "listed": [], "kept_in_place": []})
        .to_string(),
        ..Recorded::default()
    };
    let plan = plan_to_move(&folder, &list);
    assert!(!steps.released());
    block_on(move_my_data(&steps, &plan)).unwrap_or_else(|e| panic!("{}", e.why));
    assert!(steps.released());
    let after_first = steps.calls();

    let again = block_on(move_my_data(&steps, &plan));
    assert_eq!(
        again.map_err(|failed| failed.why),
        Err(RELEASED_QUIT.to_owned())
    );
    let moved = Moved {
        plan: plan.clone(),
        not_started: Vec::new(),
        steps_left: false,
        others: Vec::new(),
    };
    assert_eq!(
        block_on(go_back(&steps, &moved)),
        Err(RELEASED_QUIT.to_owned())
    );
    assert_eq!(
        block_on(forget_old(&steps, &plan)),
        Err(RELEASED_QUIT.to_owned())
    );
    assert_eq!(steps.calls(), after_first, "a press ran a step");
}

/// After Done the card tells the truth: other tools may use the old folder
/// too, so it is kept, and it still holds the kept sign-in folders and the
/// move's backups. It never suggests removing it.
#[test]
fn done_says_the_old_folder_is_kept_and_still_holds_the_sign_ins_and_the_backups() {
    assert_eq!(
        FORGOTTEN_TEXT,
        "Helmsmith no longer reads your old data folder for its data. Other tools may use it \
         too, so it is kept. It still holds your kept sign-in folders and the move's backups."
    );
}

/// The report says only what the kept folders do: a sign-in kept in one goes
/// on working from there; one that used no kept folder was never in the move.
#[test]
fn the_report_says_a_sign_in_kept_in_a_folder_goes_on_working() {
    let report = MoveReport {
        copied_files: 3,
        databases: 1,
        kept_in_place: 2,
        ..MoveReport::default()
    };
    assert_eq!(
        report.lines(),
        [
            "Copied 3 files, and checked 1 databases against their backups.".to_owned(),
            "Your sign-in folders stay in the old folder, so those sign-ins keep working."
                .to_owned(),
        ]
    );
}

/// Before Done the card says what Done's text says: the old folder is kept,
/// and why.
#[test]
fn the_moved_intro_agrees_with_done() {
    assert_eq!(
        MOVED_INTRO,
        "Your data was moved to the new folder. Your old data folder is kept: other tools may \
         use it too. It still holds your kept sign-in folders and the move's backups."
    );
}

/// The report says when other tools' files were left in the old folder, as
/// they are.
#[test]
fn the_report_says_other_tools_files_were_left_as_they_are() {
    let line = "Copied 3 files, and checked 1 databases against their backups.".to_owned();
    let report = |other_tools| MoveReport {
        copied_files: 3,
        databases: 1,
        other_tools,
        ..MoveReport::default()
    };
    assert_eq!(report(0).lines(), std::slice::from_ref(&line));
    assert_eq!(
        report(2).lines(),
        [
            line,
            "Other tools' files in the old folder were left as they are.".to_owned(),
        ]
    );
    let read = read_report(
        &serde_json::json!({"copied_files": 3, "databases": [], "rewritten": [], "listed": [],
            "kept_in_place": [], "other_tools": ["/path/to/a", "/path/to/b"]})
        .to_string(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read.other_tools, 2);
}

/// With nothing to offer, Settings still says Done's sentence while a
/// sign-in folder kept in the old folder is still there; once none is (each
/// moved, or never kept), only that the data is in Helmsmith's folder.
#[test]
fn settled_says_done_s_sentence_while_a_kept_sign_in_folder_is_there() {
    use helmsmith_protocol::sign_ins::KeptFolder;
    assert_eq!(
        settled_text([None, Some(KeptFolder::There)]),
        FORGOTTEN_TEXT
    );
    assert_eq!(settled_text([None, None]), NOTHING_TEXT);
    assert_eq!(settled_text([Some(KeptFolder::Gone)]), NOTHING_TEXT);
    assert_eq!(settled_text([]), NOTHING_TEXT);
}
