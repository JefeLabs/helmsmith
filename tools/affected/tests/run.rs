//! The affected check's runner: the commands a verdict plans, the clippy
//! warnings each crate holds, and the judgement of those counts against the
//! baselines. The fixture is the made-up Cargo workspace of `set.rs`:
//! `shop-model`; `shop-service` on it; `shop-app` on `shop-service`;
//! `shop-cli`; and `shop-fake`. Nothing here runs cargo or git.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use affected::{
    baselines_text, carried_baselines, changed_files, counts_by_crate, gone_crates, judge,
    moved_crates, package_name, parse_args, plan_commands, read_baselines, read_config,
    renamed_files, renamed_in_place, updated_baselines, workspace_from_metadata, workspace_members,
    Action, AffectedError, Args, Baselines, CommandLine, Config, FullReason, LayoutRule, Step,
    TestSelection, TestTarget, Verdict, Workspace, DEFAULT_JOBS, HELPER_BUILDS, NO_CRATE,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn fixture(name: &str) -> String {
    let path = Path::new(FIXTURES).join(name);
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading the fixture {name}: {e}"))
}

fn shop() -> Workspace {
    workspace_from_metadata(&fixture("metadata.json"), Path::new("/path/to/shop"))
        .unwrap_or_else(|e| panic!("reading the shop's metadata: {e}"))
}

/// Three tests every check runs: one in a crate the verdict selects (its
/// whole run covers it), one with filters, and one of a whole package.
fn shop_config() -> Config {
    read_config(
        r#"
[[always]]
package = "shop-cli"
test = "vocabulary"

[[always]]
package = "shop-service"
test = "notifier"
filters = ["one_notifier", "built_in_one_place"]

[[always]]
package = "shop-app"
test = "wire_schema"

[[always]]
package = "shop-fake"
"#,
    )
    .unwrap_or_else(|e| panic!("reading the config: {e}"))
}

fn set<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.into_iter().map(String::from).collect()
}

fn map<const N: usize>(counts: [(&str, usize); N]) -> BTreeMap<String, usize> {
    counts
        .into_iter()
        .map(|(name, count)| (name.to_owned(), count))
        .collect()
}

fn base(model: usize, app: usize) -> Baselines {
    Baselines {
        crates: map([("shop-model", model), ("shop-app", app)]),
        total: model + app,
    }
}

fn cargo(args: &[&str]) -> CommandLine {
    CommandLine {
        program: "cargo".to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
    }
}

const CLIPPY_TAIL: [&str; 9] = [
    "--",
    "-D",
    "warnings",
    "--force-warn=clippy::unwrap_used",
    "--force-warn=clippy::expect_used",
    "--force-warn=clippy::missing_errors_doc",
    "--force-warn=clippy::too_many_lines",
    "--force-warn=clippy::cognitive_complexity",
    "--force-warn=clippy::cast_possible_wrap",
];

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn target(package: &str, test: Option<&str>, filters: &[&str]) -> TestTarget {
    TestTarget {
        package: package.to_owned(),
        test: test.map(String::from),
        filters: strings(filters),
    }
}

/// The steps every check that is not a full one takes, around its tests.
fn steps_with(tests: TestSelection) -> Vec<Step> {
    let mut clippy = strings(&[
        "clippy",
        "--workspace",
        "--all-targets",
        "--message-format=short",
    ]);
    clippy.extend(strings(&CLIPPY_TAIL));
    vec![
        Step::Command(cargo(&["fmt", "--all", "--check"])),
        Step::Build(cargo(&[
            "test",
            "--workspace",
            "--no-run",
            "--message-format=json-render-diagnostics",
        ])),
        // The binaries test-support's helpers build, built here first.
        Step::Command(cargo(&[
            "build",
            "--quiet",
            "-p",
            "helmsmith-runtime",
            "--bin",
            "smithagentsd",
        ])),
        Step::Command(cargo(&[
            "build", "--quiet", "-p", "fake-ssh", "--bin", "fake-ssh",
        ])),
        Step::Tests(tests),
        Step::Command(cargo(&["test", "--workspace", "--doc"])),
        Step::Lint(CommandLine {
            program: "cargo".to_owned(),
            args: clippy,
        }),
        Step::Command(cargo(&["run", "-q", "-p", "contractgen", "--", "check"])),
    ]
}

/// Every cargo `test` or `clippy` command of a plan.
fn test_and_clippy_args(steps: &[Step]) -> Vec<&[String]> {
    steps
        .iter()
        .filter_map(|step| match step {
            Step::Command(command) | Step::Build(command) | Step::Lint(command) => {
                Some(command.args.as_slice())
            }
            Step::Tests(_) => None,
        })
        .filter(|args| {
            args.first()
                .is_some_and(|arg| arg == "test" || arg == "clippy")
        })
        .collect()
}

#[test]
fn the_check_builds_once_with_the_workspace_s_features_and_runs_the_selected_tests() {
    let steps = plan_commands(
        &Verdict::Crates(set(["shop-model", "shop-app"])),
        &shop_config(),
    );
    // The selected packages' test executables, then each always-run
    // target whose package is not selected; `shop-app`'s is skipped, as
    // its package's whole run holds it.
    assert_eq!(
        steps,
        steps_with(TestSelection {
            packages: set(["shop-app", "shop-model"]),
            always: vec![
                target("shop-cli", Some("vocabulary"), &[]),
                target(
                    "shop-service",
                    Some("notifier"),
                    &["one_notifier", "built_in_one_place"]
                ),
                target("shop-fake", None, &[]),
            ],
        })
    );
    // No cargo `test` or `clippy` names a package: each would resolve
    // other Cargo features than the workspace's, and build again.
    let cargo_runs = test_and_clippy_args(&steps);
    assert_eq!(cargo_runs.len(), 3);
    for args in cargo_runs {
        assert!(args.contains(&"--workspace".to_owned()), "{args:?}");
        assert!(!args.contains(&"-p".to_owned()), "{args:?}");
    }
    assert!(steps.iter().all(|step| match step {
        Step::Command(command) | Step::Build(command) | Step::Lint(command) => {
            command.program == "cargo"
        }
        Step::Tests(_) => true,
    }));
}

#[test]
fn a_full_verdict_plans_no_command() {
    assert!(plan_commands(&Verdict::Full(FullReason::Lock), &shop_config()).is_empty());
}

#[test]
fn an_empty_set_still_builds_once_and_runs_every_always_test_and_the_whole_lint() {
    // Nothing selected: the one build still makes the always-run targets'
    // executables, and every crate's lint count is still judged.
    let steps = plan_commands(&Verdict::Nothing, &shop_config());
    assert_eq!(
        steps,
        steps_with(TestSelection {
            packages: BTreeSet::new(),
            always: vec![
                target("shop-cli", Some("vocabulary"), &[]),
                target(
                    "shop-service",
                    Some("notifier"),
                    &["one_notifier", "built_in_one_place"]
                ),
                target("shop-app", Some("wire_schema"), &[]),
                target("shop-fake", None, &[]),
            ],
        })
    );
}

#[test]
fn a_plan_is_printed_one_step_a_line() {
    let steps = plan_commands(&Verdict::Crates(set(["shop-model"])), &shop_config());
    let printed: Vec<String> = steps.iter().map(ToString::to_string).collect();
    assert_eq!(
        printed[1],
        "cargo test --workspace --no-run --message-format=json-render-diagnostics"
    );
    assert_eq!(
        printed[2],
        "cargo build --quiet -p helmsmith-runtime --bin smithagentsd"
    );
    assert_eq!(printed[3], "cargo build --quiet -p fake-ssh --bin fake-ssh");
    assert_eq!(
        printed[4],
        "the test executables of shop-model; then shop-cli --test vocabulary; \
         shop-service --test notifier -- one_notifier built_in_one_place; \
         shop-app --test wire_schema; shop-fake"
    );
}

/// One cargo build in test-support's text.
#[derive(Debug)]
struct BuildCall {
    /// Where its `.args([` starts.
    at: usize,
    /// The string literals of its `.args([...])`.
    args: Vec<String>,
    /// The whole call without its arguments and with no whitespace, from
    /// its `Command::new(` to its `.output()`: anything else it is given (a
    /// `.arg`, an `.env`) shows here.
    call: String,
}

/// Each `.args([...])` in `source` whose first literal is `"build"`.
fn cargo_builds_in(source: &str) -> Vec<BuildCall> {
    let bare = |text: &str| text.split_whitespace().collect::<String>();
    source
        .match_indices(".args([")
        .filter_map(|(at, opening)| {
            let rest = &source[at + opening.len()..];
            let close = rest.find("])")?;
            let args: Vec<String> = rest[..close]
                .split('"')
                .skip(1)
                .step_by(2)
                .map(String::from)
                .collect();
            if args.first().map(String::as_str) != Some("build") {
                return None;
            }
            let start = source[..at].rfind("Command::new(")?;
            let after = &rest[close + 2..];
            let output = after.find(".output()")? + ".output()".len();
            let call = format!(
                "{}.args([..]){}",
                bare(&source[start..at]),
                bare(&after[..output])
            );
            Some(BuildCall { at, args, call })
        })
        .collect()
}

/// How test-support runs each build: the workspace's cargo, at the root,
/// given nothing else.
const PLAIN_CALL: &str = "Command::new(cargo).args([..]).current_dir(root).output()";

#[test]
fn the_helpers_builds_are_test_support_s_own_word_for_word() {
    // The run builds what `daemon_bin()` and `fake_ssh_bin()` build, with
    // the same package, binary, features and profile, so their calls in the
    // tests find each binary built and compile nothing.
    let path = helmsmith_test_support::repo_root().join("tools/test-support/src/lib.rs");
    let file = path.display();
    let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {file}: {e}"));
    let builds = cargo_builds_in(&source);
    assert_eq!(
        builds.len(),
        2,
        "test-support should run exactly two cargo builds: {builds:?}"
    );
    let daemon = source
        .find("pub fn daemon_bin()")
        .unwrap_or_else(|| panic!("no daemon_bin in {file}"));
    let fake_ssh = source
        .find("pub fn fake_ssh_bin()")
        .unwrap_or_else(|| panic!("no fake_ssh_bin in {file}"));
    assert!(
        daemon < builds[0].at && builds[0].at < fake_ssh,
        "{builds:?}"
    );
    assert!(fake_ssh < builds[1].at, "{builds:?}");
    for build in &builds {
        assert_eq!(build.call, PLAIN_CALL, "{build:?}");
    }
    let ours: Vec<Vec<String>> = HELPER_BUILDS.iter().map(|args| strings(args)).collect();
    let theirs: Vec<Vec<String>> = builds.into_iter().map(|build| build.args).collect();
    assert_eq!(ours, theirs);
}

#[test]
fn a_build_in_test_support_s_text_is_read_whatever_its_layout() {
    let source = r#"
        pub fn daemon_bin() { let out = Command::new(cargo)
            .args([
                "build",
                "--quiet",
                "-p",
                "x",
            ])
            .current_dir(root)
            .output(); }
        fn git() { Command::new("git").args(["-c", "core.hooksPath=/dev/null"]).output() }
        pub fn fake_ssh_bin() { Command::new(cargo).args(["build", "-p", "y"]).current_dir(root).output() }
        pub fn other() { Command::new(cargo).args(["build", "-p", "z"]).arg("--release").current_dir(root).output() }
    "#;
    let builds = cargo_builds_in(source);
    let args: Vec<&[String]> = builds.iter().map(|build| build.args.as_slice()).collect();
    assert_eq!(
        args,
        [
            strings(&["build", "--quiet", "-p", "x"]),
            strings(&["build", "-p", "y"]),
            strings(&["build", "-p", "z"])
        ]
    );
    let calls: Vec<&str> = builds.iter().map(|build| build.call.as_str()).collect();
    // A build given more than its arguments is not a plain one.
    assert_eq!(
        calls,
        [
            PLAIN_CALL,
            PLAIN_CALL,
            "Command::new(cargo).args([..]).arg(\"--release\").current_dir(root).output()"
        ]
    );
}

#[test]
fn a_full_reason_is_said_in_words() {
    assert_eq!(
        FullReason::UnknownFile(PathBuf::from("notes/todo.txt")).to_string(),
        "notes/todo.txt is outside every crate, and no reader or ignore pattern names it"
    );
    assert_eq!(FullReason::Lock.to_string(), "Cargo.lock changed");
}

#[test]
fn warnings_are_counted_once_by_place_and_message_and_given_to_their_crate() {
    // The fixture: the same warning twice in short format and once in long
    // format, and two crates; an error's and a note's places are not counted.
    const LOG: &str = include_str!("fixtures/clippy-short.log");
    let ws = shop();
    assert_eq!(
        counts_by_crate(LOG, &ws),
        map([("shop-model", 2), ("shop-app", 1)])
    );
}

#[test]
fn a_warning_in_a_file_no_crate_owns_is_counted_apart() {
    let log = "notes/gen.rs:1:1: warning: used `unwrap()` on a `Result` value\n\
               crates/shop-cli/src/main.rs:3:9: warning: used `expect()` on an `Option` value\n";
    assert_eq!(
        counts_by_crate(log, &shop()),
        map([(NO_CRATE, 1), ("shop-cli", 1)])
    );
}

#[test]
fn a_crate_whose_count_rose_is_named() {
    assert_eq!(
        judge(&base(1, 1), &map([("shop-model", 2), ("shop-app", 1)]), &[]),
        Err(vec!["shop-model 1 -> 2".into()])
    );
    // A crate the baselines do not hold had none.
    assert_eq!(
        judge(&base(1, 1), &map([("shop-cli", 1)]), &[]),
        Err(vec!["shop-cli 0 -> 1".into()])
    );
    assert!(judge(&base(1, 1), &map([("shop-model", 0), ("shop-app", 1)]), &[]).is_ok());
}

#[test]
fn in_a_move_the_count_may_pass_between_the_step_s_crates() {
    assert!(judge(
        &base(3, 0),
        &map([("shop-model", 1), ("shop-app", 2)]),
        &[set(["shop-model", "shop-app"])]
    )
    .is_ok());
    // A crate the move removed holds none now.
    assert!(judge(
        &base(3, 0),
        &map([("shop-app", 3)]),
        &[set(["shop-model", "shop-app"])]
    )
    .is_ok());
}

#[test]
fn in_a_move_the_step_s_crates_may_not_rise_together() {
    assert_eq!(
        judge(
            &base(3, 0),
            &map([("shop-model", 2), ("shop-app", 2), ("shop-cli", 1)]),
            &[set(["shop-model", "shop-app"])]
        ),
        Err(vec![
            "shop-cli 0 -> 1".into(),
            "moved shop-app, shop-model 3 -> 4".into()
        ])
    );
}

#[test]
fn a_renamed_file_that_changed_crate_puts_both_crates_in_the_move() {
    // `git diff -M --name-status -z`: a rename within `shop-model`, one from
    // a crate that is gone to `shop-app`, one from `shop-cli` to `shop-app`,
    // and a plain change.
    let status = "R100\0crates/shop-model/src/a.rs\0crates/shop-model/src/b.rs\0\
                  R097\0crates/old-orders/src/orders.rs\0crates/shop-app/src/orders.rs\0\
                  R100\0crates/shop-cli/src/args.rs\0crates/shop-app/src/args.rs\0\
                  M\0crates/shop-model/src/lib.rs\0";
    let renames = renamed_files(status);
    assert_eq!(renames.len(), 3);
    // Both moves joined `shop-app`: one pool.
    assert_eq!(
        moved_crates(&renames, &shop_at_base(), &shop()),
        [set(["old-orders", "shop-app", "shop-cli"])]
    );
}

/// The shop's crates at the base, with `old-orders`, which is gone now.
fn shop_at_base() -> [(PathBuf, String); 4] {
    [
        (PathBuf::from("crates/shop-model"), "shop-model".to_owned()),
        (PathBuf::from("crates/shop-app"), "shop-app".to_owned()),
        (PathBuf::from("crates/shop-cli"), "shop-cli".to_owned()),
        (PathBuf::from("crates/old-orders"), "old-orders".to_owned()),
    ]
}

#[test]
fn two_independent_moves_are_two_pools() {
    let status = "R100\0crates/shop-cli/src/args.rs\0crates/shop-app/src/args.rs\0\
                  R095\0crates/old-orders/src/orders.rs\0crates/shop-model/src/orders.rs\0";
    let pools = moved_crates(&renamed_files(status), &shop_at_base(), &shop());
    assert_eq!(
        pools,
        [
            set(["old-orders", "shop-model"]),
            set(["shop-app", "shop-cli"])
        ]
    );
    // A drop in one pool never pays for a rise in the other.
    let before = Baselines {
        crates: map([("shop-cli", 1), ("old-orders", 5)]),
        total: 6,
    };
    assert_eq!(
        judge(&before, &map([("shop-app", 2), ("shop-model", 1)]), &pools),
        Err(vec!["moved shop-app, shop-cli 1 -> 2".into()])
    );
}

#[test]
fn a_deleted_crate_and_a_new_crate_sharing_only_boilerplate_are_judged_apart() {
    // `old-orders` is deleted and `shop-app` is new; git pairs their
    // near-empty files, which moved no code.
    let status = "R095\0crates/old-orders/Cargo.toml\0crates/shop-app/Cargo.toml\0\
                  R100\0crates/old-orders/src/lib.rs\0crates/shop-app/src/lib.rs\0\
                  R092\0crates/old-orders/build.rs\0crates/shop-app/build.rs\0\
                  R100\0crates/old-orders/src/main.rs\0crates/shop-app/src/main.rs\0\
                  R100\0crates/old-orders/src/db/mod.rs\0crates/shop-app/src/db/mod.rs\0";
    let pools = moved_crates(&renamed_files(status), &shop_at_base(), &shop());
    assert!(pools.is_empty(), "{pools:?}");
    let before = Baselines {
        crates: map([("old-orders", 4)]),
        total: 4,
    };
    assert_eq!(
        judge(&before, &map([("shop-app", 1)]), &pools),
        Err(vec!["shop-app 0 -> 1".into()])
    );
}

#[test]
fn the_crates_at_the_base_are_read_from_its_manifests() {
    // A pattern cannot be read without the files it matched: left out.
    let root = "[workspace]\nmembers = [\n    \"crates/shop-model\",\n    \"plugins/*\",\n    \"tools/shop-fake\",\n]\n";
    assert_eq!(
        workspace_members(root),
        [
            PathBuf::from("crates/shop-model"),
            PathBuf::from("tools/shop-fake")
        ]
    );
    assert_eq!(
        package_name("[package]\nname = \"shop-model\"\nversion.workspace = true\n"),
        Some("shop-model".to_owned())
    );
    assert_eq!(package_name("[workspace]\n"), None);
    assert_eq!(
        changed_files("Cargo.toml\0crates/shop-app/src/a b.rs\0"),
        [
            PathBuf::from("Cargo.toml"),
            PathBuf::from("crates/shop-app/src/a b.rs")
        ]
    );
}

#[test]
fn the_baselines_are_read_and_written_back() {
    let text = "# a comment\ntotal = 4\n\n[crates]\n\"shop-app\" = 1\n\"shop-model\" = 3\n";
    let read = read_baselines(text).unwrap_or_else(|e| panic!("reading the baselines: {e}"));
    assert_eq!(read, base(3, 1));
    let again = read_baselines(&baselines_text(&read))
        .unwrap_or_else(|e| panic!("reading the written baselines: {e}"));
    assert_eq!(again, read);
}

#[test]
fn baselines_that_do_not_add_up_are_refused() {
    assert!(read_baselines("total = 5\n\n[crates]\n\"shop-app\" = 1\n").is_err());
}

#[test]
fn written_baselines_change_only_the_measured_crates() {
    // `old-orders` was at the base and is gone; `other-track` was made on
    // another branch, so neither the base nor this Cargo workspace has it.
    let before = Baselines {
        crates: map([
            ("shop-model", 3),
            ("shop-app", 2),
            ("old-orders", 4),
            ("other-track", 5),
        ]),
        total: 14,
    };
    let at_base = ["shop-model".to_owned(), "old-orders".to_owned()];
    let gone = gone_crates(&at_base, &shop());
    assert_eq!(gone, set(["old-orders"]));
    let after = updated_baselines(&before, &map([("shop-app", 1), ("shop-cli", 0)]), &gone);
    assert_eq!(
        after,
        Baselines {
            crates: map([
                ("shop-model", 3),
                ("shop-app", 1),
                ("shop-cli", 0),
                ("other-track", 5)
            ]),
            total: 9,
        }
    );
}

#[test]
fn a_crate_renamed_in_place_keeps_its_baseline_under_its_new_name() {
    // `crates/shop-model` held `old-model` at the base: same manifest path,
    // new name.
    let at_base = [
        (PathBuf::from("crates/shop-model"), "old-model".to_owned()),
        (PathBuf::from("crates/shop-app"), "shop-app".to_owned()),
    ];
    let renames = renamed_in_place(&at_base, &shop());
    assert_eq!(renames, [("old-model".to_owned(), "shop-model".to_owned())]);
    let before = Baselines {
        crates: map([("old-model", 3), ("shop-app", 1)]),
        total: 4,
    };
    let carried =
        carried_baselines(&before, &renames).unwrap_or_else(|e| panic!("carrying the rows: {e}"));
    assert_eq!(carried, base(3, 1));
    // Judged under its new name, it did not rise from 0 to 3.
    assert!(judge(&carried, &map([("shop-model", 3)]), &[]).is_ok());
    assert_eq!(
        judge(&carried, &map([("shop-model", 4)]), &[]),
        Err(vec!["shop-model 3 -> 4".into()])
    );
}

fn pair(old: &str, new: &str) -> (String, String) {
    (old.to_owned(), new.to_owned())
}

#[test]
fn crates_that_swap_names_each_keep_their_own_row() {
    let swap = [
        pair("shop-model", "shop-app"),
        pair("shop-app", "shop-model"),
    ];
    let carried =
        carried_baselines(&base(3, 1), &swap).unwrap_or_else(|e| panic!("carrying the rows: {e}"));
    assert_eq!(carried, base(1, 3));
}

#[test]
fn a_carry_onto_a_name_that_has_its_own_row_is_refused() {
    let before = Baselines {
        crates: map([("old-model", 3), ("shop-model", 1)]),
        total: 4,
    };
    let renames = [pair("old-model", "shop-model")];
    let refused = carried_baselines(&before, &renames);
    assert!(
        matches!(&refused, Err(AffectedError::CarryOntoRow { old, new }) if old == "old-model" && new == "shop-model"),
        "{refused:?}"
    );
    // A crate with no row has nothing to carry: the new name's row stands.
    let only_new = Baselines {
        crates: map([("shop-model", 1)]),
        total: 1,
    };
    let carried =
        carried_baselines(&only_new, &renames).unwrap_or_else(|e| panic!("carrying the rows: {e}"));
    assert_eq!(carried, only_new);
}

#[test]
fn a_partial_run_never_drops_a_row() {
    let before = Baselines {
        crates: map([("shop-model", 3), ("shop-app", 2), ("shop-cli", 1)]),
        total: 6,
    };
    let after = updated_baselines(&before, &map([("shop-app", 0)]), &set([]));
    for name in before.crates.keys() {
        assert!(after.crates.contains_key(name), "{name} was dropped");
    }
    assert_eq!(after.crates["shop-model"], 3);
    assert_eq!(after.crates["shop-cli"], 1);
    assert_eq!(after.total, 4);
}

#[test]
fn the_arguments_are_read() {
    let args = |line: &str| parse_args(line.split_whitespace().map(String::from));
    assert_eq!(
        args("print --base abc123"),
        Ok(Args {
            action: Action::Print,
            base: "abc123".into(),
            layout: LayoutRule::Full,
            baselines: None,
            clippy_log: None,
            write_baselines: false,
            all: false,
            jobs: DEFAULT_JOBS,
        })
    );
    assert_eq!(
        args("run --base main --baselines /path/to/b.toml --layout-changes affected --write-baselines"),
        Ok(Args {
            action: Action::Run,
            base: "main".into(),
            layout: LayoutRule::Affected,
            baselines: Some(PathBuf::from("/path/to/b.toml")),
            clippy_log: None,
            write_baselines: true,
            all: false,
            jobs: DEFAULT_JOBS,
        })
    );
    assert_eq!(
        args("judge --clippy-log /path/to/c.log --baselines /path/to/b.toml --base main"),
        Ok(Args {
            action: Action::Judge,
            base: "main".into(),
            layout: LayoutRule::Full,
            baselines: Some(PathBuf::from("/path/to/b.toml")),
            clippy_log: Some(PathBuf::from("/path/to/c.log")),
            write_baselines: false,
            all: false,
            jobs: DEFAULT_JOBS,
        })
    );
    assert!(args("judge --base main --baselines /path/to/b.toml").is_err());
    assert!(args("judge --base main --clippy-log /path/to/c.log").is_err());
    assert!(args("judge --base main --baselines b --clippy-log c --layout-changes full").is_err());
    assert!(args("run --base main --baselines b --clippy-log c").is_err());
    assert!(args("run --base main").is_err(), "run needs its baselines");
    assert!(args("print").is_err(), "a base is needed");
    assert!(args("print --base main --layout-changes some").is_err());
    assert!(args("print --base main --write-baselines").is_err());
    assert!(args("check --base main").is_err());
}

#[test]
fn a_run_reads_how_many_test_executables_run_side_by_side() {
    let args = |line: &str| parse_args(line.split_whitespace().map(String::from));
    assert_eq!(DEFAULT_JOBS, 4);
    let jobs = |line: &str| args(line).map(|args| args.jobs);
    assert_eq!(jobs("run --base main --baselines b --jobs 1"), Ok(1));
    assert_eq!(jobs("run --jobs 8 --base main --baselines b"), Ok(8));
    assert_eq!(jobs("run --base main --baselines b"), Ok(DEFAULT_JOBS));
    for wrong in [
        "run --base main --baselines b --jobs 0",
        "run --base main --baselines b --jobs many",
        "run --base main --baselines b --jobs -2",
        "run --base main --baselines b --jobs",
        "print --base main --jobs 2",
        "judge --base main --baselines b --clippy-log c --jobs 2",
    ] {
        assert!(args(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_run_of_every_crate_needs_no_base_and_never_writes_baselines() {
    let args = |line: &str| parse_args(line.split_whitespace().map(String::from));
    // No change is measured: the base is HEAD itself.
    assert_eq!(
        args("run --all --baselines /path/to/b.toml --jobs 8"),
        Ok(Args {
            action: Action::Run,
            base: "HEAD".into(),
            layout: LayoutRule::Full,
            baselines: Some(PathBuf::from("/path/to/b.toml")),
            clippy_log: None,
            write_baselines: false,
            all: true,
            jobs: 8,
        })
    );
    for wrong in [
        "run --all --baselines b --write-baselines",
        "run --all --baselines b --base main",
        "run --base main --all --baselines b",
        "run --all --baselines b --layout-changes affected",
        "run --all",
        "print --all",
        "judge --all --baselines b --clippy-log c",
    ] {
        assert!(args(wrong).is_err(), "{wrong}");
    }
}
