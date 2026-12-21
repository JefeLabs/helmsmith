//! The move of the data folder's steps as the app runs them, against a
//! stand-in for the daemon's program: what `move-home` is given and how
//! its answers are read. No real daemon runs, and every path is in the
//! test's scratch folder.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use futures::executor::block_on;
use futures::FutureExt as _;
use helmsmith_desktop::data_folder::DaemonSteps;
use helmsmith_desktop_model::data_folder::{
    check, move_my_data, plan_to_move, Blocker, DataFolder, HomeName, MoveFailed, MoveReport,
};
use helmsmith_desktop_model::workspaces::{workspace_folder, WorkspaceList};
use helmsmith_protocol::daemon::HomeKind;

/// A stand-in daemon program at `<dir>/helmsmithd` that writes its
/// arguments, one a line, to `<dir>/args` and prints `stdout`; or, with
/// `fails`, says one line on standard error and exits 1.
fn stand_in(dir: &Path, stdout: &str, fails: bool) -> std::path::PathBuf {
    let quoted = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    let args = dir.join("args");
    let end = if fails {
        "echo 'helmsmithd move-home: the new home'\"'\"'s folder is already there' >&2\nexit 1"
            .to_owned()
    } else {
        format!("printf '%s\\n' {}", quoted(stdout))
    };
    helmsmith_test_support::shell_script(
        &dir.join("helmsmithd"),
        &format!(
            ": > {args}\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> {args}; done\n{end}",
            args = quoted(&args.to_string_lossy())
        ),
    )
}

/// A user's home in `dir` holding an old data folder, with one listed
/// Workspace's home in it.
fn old_folder(dir: &Path) -> (DataFolder, WorkspaceList) {
    let folder = DataFolder {
        user_home: dir.join("user"),
        kind: HomeKind::OldNotMoved,
    };
    let mut list = WorkspaceList::local_only();
    let id = list.add_local("Studio".into());
    let nested = workspace_folder(&folder.old_home(), &id);
    std::fs::create_dir_all(&nested).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(nested.join("smithagents.db"), b"db").unwrap_or_else(|e| panic!("{e}"));
    (folder, list)
}

/// The arguments the stand-in was given.
fn args_given(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("args"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// `--check` is run with every path given, each inside the test's folder;
/// its lines are read by name.
#[test]
fn the_check_runs_move_home_with_every_path_given() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = tmp.path();
    let (folder, list) = old_folder(dir);
    let plan = plan_to_move(&folder, &list);
    let line = serde_json::json!({"blocker": "open_working_copy",
        "agent": "0e6f5c1a-1b2c-4d3e-8f90-a1b2c3d4e5f6", "name": "fix-login",
        "home": folder.old_home()});
    let bin = stand_in(dir, &line.to_string(), false);
    let steps = DaemonSteps::new(bin, Box::new(|| async {}.boxed_local()));
    let found = block_on(check(&steps, &plan)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(found.blockers, [Blocker::WorkingCopy("fix-login".into())]);
    let args = args_given(dir);
    assert_eq!(args[..2], ["move-home", "--check"]);
    let given = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .cloned()
            .unwrap_or_default()
    };
    assert!(given("--from") == folder.old_home().to_string_lossy());
    assert!(given("--to") == folder.new_home().to_string_lossy());
    let pair = given("--home-pair");
    assert!(
        pair.split('=').all(|path| Path::new(path).starts_with(dir)) && pair.contains('='),
        "the pair is not two paths in the test's folder"
    );
    for arg in &args {
        if arg.starts_with('/') {
            assert!(
                arg.split('=').all(|path| Path::new(path).starts_with(dir)),
                "an argument outside the test's folder"
            );
        }
    }
    assert_eq!(plan.nested[0].name, HomeName::Workspace("Studio".into()));
}

/// Move my data: the app lets go first, then the move's report is read by
/// its counts; a failure is the program's one line, without its name.
#[test]
fn move_my_data_runs_the_move_and_reads_its_report_or_its_one_line() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = tmp.path();
    let (folder, list) = old_folder(dir);
    let plan = plan_to_move(&folder, &list);
    let report = serde_json::json!({"copied_files": 7, "databases": [{"home": dir}],
        "rewritten": [], "listed": [], "kept_in_place": [], "steps_left": false});
    let released = Rc::new(Cell::new(false));
    let seen = released.clone();
    let steps = DaemonSteps::new(
        stand_in(dir, &report.to_string(), false),
        Box::new(move || {
            seen.set(true);
            async {}.boxed_local()
        }),
    );
    // No daemon runs on either home: each stop has nothing to do.
    let moved = block_on(move_my_data(&steps, &plan)).unwrap_or_else(|e| panic!("{}", e.why));
    assert!(released.get(), "the app did not let go of the folder");
    assert_eq!(
        moved,
        MoveReport {
            copied_files: 7,
            databases: 1,
            ..MoveReport::default()
        }
    );
    assert_eq!(args_given(dir)[..2], ["move-home", "--run"]);

    let failing = DaemonSteps::new(stand_in(dir, "", true), Box::new(|| async {}.boxed_local()));
    assert_eq!(
        block_on(move_my_data(&failing, &plan)),
        Err(MoveFailed {
            why: "the new home's folder is already there".to_owned(),
            moved: false,
        })
    );
}
