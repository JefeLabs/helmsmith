//! The affected check's test run without cargo test: which executables the
//! one build made for each package, which of them a check runs, and the
//! environment each is given, as `cargo test` gives it. Nothing here runs
//! cargo, git or a test executable.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use affected::{
    alone_runs, chosen_tests, config_env, dylib_search_path, packages_from_metadata, read_build,
    test_environment, workspace_from_metadata, Built, PackageEnv, RunEnv, SoloTest, TestExecutable,
    TestRun, TestSelection, TestTarget, Workspace, DYLIB_VAR, PREBUILT_BINS_VAR,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn fixture(name: &str) -> String {
    let path = Path::new(FIXTURES).join(name);
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading the fixture {name}: {e}"))
}

fn repo() -> Workspace {
    workspace_from_metadata(&fixture("repo-metadata.json"), Path::new("/path/to/repo"))
        .unwrap_or_else(|e| panic!("reading the repository's metadata: {e}"))
}

fn exe(package: &str, kind: &str, name: &str, path: &str) -> TestExecutable {
    TestExecutable {
        package: package.to_owned(),
        kind: kind.to_owned(),
        name: name.to_owned(),
        path: PathBuf::from(path),
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn each_test_executable_of_the_build_is_given_to_its_package() {
    // Recorded `cargo test --workspace --no-run
    // --message-format=json-render-diagnostics` lines, paths cut to
    // /path/to/repo: `affected`'s five test targets (lib, bin and three
    // `tests/*`), `helmsmith-ssh-options`' lib, the libraries and the
    // binary built for use (not tests), a build script's line and the end.
    let built = read_build(
        &fixture("build-artifacts.jsonl"),
        &repo(),
        Path::new("/path/to/repo"),
    )
    .unwrap_or_else(|e| panic!("reading the build's output: {e}"));
    let out =
        |package: &str, file: &str| format!("/path/to/repo/target/debug/build/{package}/{file}");
    assert_eq!(
        built.tests,
        [
            exe(
                "affected",
                "lib",
                "affected",
                &out("affected", "1bac3a7775170d38/out/affected-1bac3a7775170d38")
            ),
            exe(
                "affected",
                "bin",
                "affected",
                &out("affected", "08f28e4b2d3618af/out/affected-08f28e4b2d3618af")
            ),
            exe(
                "affected",
                "test",
                "run",
                &out("affected", "4b9ae89ee7b3def2/out/run-4b9ae89ee7b3def2")
            ),
            exe(
                "affected",
                "test",
                "run_end_to_end",
                &out(
                    "affected",
                    "0c97234e87a68554/out/run_end_to_end-0c97234e87a68554"
                )
            ),
            exe(
                "affected",
                "test",
                "set",
                &out("affected", "1ce4f20a582b531f/out/set-1ce4f20a582b531f")
            ),
            exe(
                "helmsmith-ssh-options",
                "lib",
                "helmsmith_ssh_options",
                &out(
                    "helmsmith-ssh-options",
                    "2b21fa07868ecb6f/out/helmsmith_ssh_options-2b21fa07868ecb6f"
                )
            ),
        ]
    );
    // The binary built for use is what an integration test runs
    // (`CARGO_BIN_EXE_<name>`); it is no test.
    assert_eq!(
        built.bins,
        BTreeMap::from([(
            "affected".to_owned(),
            vec![(
                "affected".to_owned(),
                PathBuf::from("/path/to/repo/target/debug/affected")
            )]
        )])
    );
    assert!(built.native_dirs.is_empty());
}

#[test]
fn a_build_script_s_native_folders_are_kept_without_their_kind() {
    let json = r#"{"reason":"build-script-executed","package_id":"path+file:///path/to/repo/crates/protocol#helmsmith-protocol@0.1.0","linked_libs":[],"linked_paths":["native=/path/to/repo/target/debug/build/x/out/lib","/path/to/elsewhere"],"cfgs":[],"env":[],"out_dir":"/path/to/repo/target/debug/build/x/out"}"#;
    let built = read_build(json, &repo(), Path::new("/path/to/repo"))
        .unwrap_or_else(|e| panic!("reading the build's output: {e}"));
    assert_eq!(
        built.native_dirs,
        [
            PathBuf::from("/path/to/repo/target/debug/build/x/out/lib"),
            PathBuf::from("/path/to/elsewhere")
        ]
    );
}

#[test]
fn a_build_output_that_is_not_cargo_s_json_is_refused() {
    assert!(read_build("Compiling affected\n", &repo(), Path::new("/path/to/repo")).is_err());
}

fn shop_built() -> Built {
    Built {
        tests: vec![
            exe("shop-app", "lib", "shop_app", "/t/shop_app-1"),
            exe("shop-app", "test", "flow", "/t/flow-2"),
            exe("shop-model", "lib", "shop_model", "/t/shop_model-3"),
            exe("shop-model", "test", "vocabulary", "/t/vocabulary-4"),
            exe("shop-fake", "lib", "shop_fake", "/t/shop_fake-5"),
            exe("shop-fake", "test", "wiring", "/t/wiring-6"),
        ],
        bins: BTreeMap::new(),
        native_dirs: Vec::new(),
    }
}

#[test]
fn a_selected_package_runs_every_executable_and_an_always_target_only_its_own() {
    let selection = TestSelection {
        packages: BTreeSet::from(["shop-app".to_owned()]),
        always: vec![
            TestTarget {
                package: "shop-model".to_owned(),
                test: Some("vocabulary".to_owned()),
                filters: strings(&["no_old_words"]),
            },
            TestTarget {
                package: "shop-fake".to_owned(),
                test: None,
                filters: Vec::new(),
            },
        ],
    };
    let built = shop_built();
    let chosen = chosen_tests(&selection, &built);
    let run = |index: usize, filters: &[&str]| TestRun {
        executable: built.tests[index].clone(),
        filters: strings(filters),
    };
    assert_eq!(
        chosen.runs,
        [
            run(0, &[]),
            run(1, &[]),
            run(3, &["no_old_words"]),
            run(4, &[]),
            run(5, &[])
        ]
    );
    assert!(chosen.missing.is_empty(), "{:?}", chosen.missing);
}

#[test]
fn a_selected_package_or_an_always_target_the_build_did_not_make_is_missing() {
    // Fail closed: a target the check meant to run and cannot find is a
    // failure of the run, never a skip.
    let selection = TestSelection {
        packages: BTreeSet::from(["shop-cli".to_owned()]),
        always: vec![TestTarget {
            package: "shop-model".to_owned(),
            test: Some("gone".to_owned()),
            filters: Vec::new(),
        }],
    };
    let chosen = chosen_tests(&selection, &shop_built());
    assert!(chosen.runs.is_empty());
    assert_eq!(
        chosen.missing,
        [
            "shop-cli: the build made no test executable",
            "shop-model --test gone: the build made no such test executable"
        ]
    );
}

fn solo(package: &str, test: &str) -> SoloTest {
    SoloTest {
        package: package.to_owned(),
        test: test.to_owned(),
    }
}

#[test]
fn a_run_whose_executable_solo_names_runs_alone_with_or_without_filters() {
    let built = shop_built();
    let run = |index: usize, filters: &[&str]| TestRun {
        executable: built.tests[index].clone(),
        filters: strings(filters),
    };
    let runs = [
        run(0, &[]),
        run(1, &[]),
        run(1, &["one_flow"]),
        run(3, &["no_old_words"]),
    ];
    // A solo entry names a `--test` target, never a library of that name.
    let solo_list = [solo("shop-app", "flow"), solo("shop-model", "vocabulary")];
    let alone = alone_runs(&solo_list, &built, &runs)
        .unwrap_or_else(|e| panic!("every solo entry is built: {e}"));
    assert_eq!(alone, [false, true, true, true]);
    // An entry the build made but this run did not choose is no error.
    let alone = alone_runs(&[solo("shop-fake", "wiring")], &built, &runs)
        .unwrap_or_else(|e| panic!("shop-fake's wiring is built: {e}"));
    assert_eq!(alone, [false; 4]);
}

#[test]
fn a_solo_entry_the_build_made_no_executable_for_is_an_error() {
    let built = shop_built();
    // A library's name, a test of another package, and a test that is
    // gone: each would let its test run beside others unnoticed.
    for (entry, said) in [
        (solo("shop-app", "shop_app"), "shop-app --test shop_app"),
        (solo("shop-model", "flow"), "shop-model --test flow"),
        (solo("shop-app", "gone"), "shop-app --test gone"),
    ] {
        let error = alone_runs(&[solo("shop-app", "flow"), entry], &built, &[])
            .err()
            .unwrap_or_else(|| panic!("{said} is no test executable of the build"));
        assert_eq!(
            error.to_string(),
            format!("the config's solo names {said}, and the build made no such test executable")
        );
    }
}

fn shop_app_env() -> PackageEnv {
    let json = r#"{"workspace_root": "/path/to/shop", "target_directory": "/path/to/shop/target", "packages": [
        {"name": "shop-app", "version": "1.2.3-beta.1+build.5", "authors": ["Ann", "Bo"],
         "description": "The shop's app.", "homepage": null, "repository": null,
         "license": "MIT", "license_file": null, "rust_version": "1.80", "readme": "README.md",
         "manifest_path": "/path/to/shop/crates/shop-app/Cargo.toml",
         "dependencies": [], "features": {}}
    ]}"#;
    let mut packages =
        packages_from_metadata(json).unwrap_or_else(|e| panic!("reading the metadata: {e}"));
    packages
        .remove("shop-app")
        .unwrap_or_else(|| panic!("no shop-app in {packages:?}"))
}

fn as_map(env: Vec<(String, OsString)>) -> BTreeMap<String, OsString> {
    let count = env.len();
    let map: BTreeMap<String, OsString> = env.into_iter().collect();
    assert_eq!(map.len(), count, "a variable is set twice");
    map
}

#[test]
fn a_test_executable_gets_what_cargo_test_sets_at_run_time() {
    let shared = RunEnv {
        cargo: OsString::from("/path/to/toolchain/bin/cargo"),
        dylib_path: OsString::from("/path/to/shop/target/debug"),
        config: vec![(
            "SMITHAGENTS_NO_PROGRAM_LOOKUP".to_owned(),
            OsString::from("1"),
        )],
        prebuilt_bins: None,
    };
    let bins = [(
        "shop".to_owned(),
        PathBuf::from("/path/to/shop/target/debug/shop"),
    )];
    let flow = exe("shop-app", "test", "flow", "/t/flow-2");
    let env = as_map(test_environment(&shop_app_env(), &flow, &bins, &shared));
    let expected: BTreeMap<String, OsString> = [
        ("CARGO", "/path/to/toolchain/bin/cargo"),
        ("CARGO_MANIFEST_DIR", "/path/to/shop/crates/shop-app"),
        (
            "CARGO_MANIFEST_PATH",
            "/path/to/shop/crates/shop-app/Cargo.toml",
        ),
        ("CARGO_PKG_AUTHORS", "Ann:Bo"),
        ("CARGO_PKG_DESCRIPTION", "The shop's app."),
        ("CARGO_PKG_HOMEPAGE", ""),
        ("CARGO_PKG_LICENSE", "MIT"),
        ("CARGO_PKG_LICENSE_FILE", ""),
        ("CARGO_PKG_NAME", "shop-app"),
        ("CARGO_PKG_README", "README.md"),
        ("CARGO_PKG_REPOSITORY", ""),
        ("CARGO_PKG_RUST_VERSION", "1.80"),
        ("CARGO_PKG_VERSION", "1.2.3-beta.1+build.5"),
        ("CARGO_PKG_VERSION_MAJOR", "1"),
        ("CARGO_PKG_VERSION_MINOR", "2"),
        ("CARGO_PKG_VERSION_PATCH", "3"),
        ("CARGO_PKG_VERSION_PRE", "beta.1"),
        (DYLIB_VAR, "/path/to/shop/target/debug"),
        ("CARGO_BIN_EXE_shop", "/path/to/shop/target/debug/shop"),
        ("SMITHAGENTS_NO_PROGRAM_LOOKUP", "1"),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), OsString::from(value)))
    .collect();
    assert_eq!(env, expected);

    // A unit test gets no `CARGO_BIN_EXE_*`: cargo sets those for
    // integration tests alone. And nothing cargo sets only while it
    // compiles (`CARGO_CRATE_NAME`, `CARGO_PRIMARY_PACKAGE`,
    // `CARGO_TARGET_TMPDIR`) is set at run time.
    let unit = exe("shop-app", "lib", "shop_app", "/t/shop_app-1");
    let env = as_map(test_environment(&shop_app_env(), &unit, &bins, &shared));
    assert!(!env.contains_key("CARGO_BIN_EXE_shop"));
    for compile_time in [
        "CARGO_CRATE_NAME",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_TARGET_TMPDIR",
    ] {
        assert!(!env.contains_key(compile_time), "{compile_time}");
    }
    assert_eq!(env.len(), expected.len() - 1);
}

#[test]
fn every_test_gets_the_run_s_folder_of_prebuilt_binaries_when_there_is_one() {
    let mut shared = RunEnv {
        cargo: OsString::from("cargo"),
        dylib_path: OsString::new(),
        config: Vec::new(),
        prebuilt_bins: Some(PathBuf::from("/path/to/shop/target/affected-bins/9-8")),
    };
    for executable in [
        exe("shop-app", "test", "flow", "/t/flow-2"),
        exe("shop-app", "lib", "shop_app", "/t/shop_app-1"),
    ] {
        let env = as_map(test_environment(&shop_app_env(), &executable, &[], &shared));
        assert_eq!(
            env.get(PREBUILT_BINS_VAR),
            Some(&OsString::from("/path/to/shop/target/affected-bins/9-8")),
            "{executable:?}"
        );
    }
    // test-support reads it under that name.
    assert_eq!(PREBUILT_BINS_VAR, helmsmith_test_support::PREBUILT_BINS_VAR);
    shared.prebuilt_bins = None;
    let flow = exe("shop-app", "test", "flow", "/t/flow-2");
    let env = as_map(test_environment(&shop_app_env(), &flow, &[], &shared));
    assert!(!env.contains_key(PREBUILT_BINS_VAR));
}

#[test]
fn the_cargo_config_s_env_reaches_each_test_unless_it_is_already_set() {
    let config = r#"
[alias]
themegen = "run -p themegen --"

[env]
KEPT_SWITCH = "1"
SET_SWITCH = "1"
FORCED = { value = "2", force = true }
FOLDER = { value = "scratch/home", relative = true }
"#;
    let already_set = |name: &str| name == "SET_SWITCH" || name == "FORCED";
    let env = config_env(config, Path::new("/path/to/repo"), already_set)
        .unwrap_or_else(|e| panic!("reading the config: {e}"));
    let env: BTreeMap<String, OsString> = env.into_iter().collect();
    assert_eq!(
        env,
        BTreeMap::from([
            (
                "FOLDER".to_owned(),
                OsString::from("/path/to/repo/scratch/home")
            ),
            ("FORCED".to_owned(), OsString::from("2")),
            ("KEPT_SWITCH".to_owned(), OsString::from("1")),
        ])
    );
    // No `[env]`: nothing.
    let none = config_env("[alias]\nx = \"run\"\n", Path::new("/r"), |_| false);
    assert!(none.is_ok_and(|env| env.is_empty()));
}

#[test]
fn a_cargo_config_env_the_check_cannot_read_is_refused() {
    let no = |_: &str| false;
    for config in [
        "[env]\nNUMBER = 5\n",
        "[env]\nNO_VALUE = { force = true }\n",
        "[env\n",
    ] {
        assert!(config_env(config, Path::new("/r"), no).is_err(), "{config}");
    }
}

#[test]
fn the_library_search_path_puts_the_build_first_as_cargo_does() {
    let profile = Path::new("/path/to/repo/target/debug");
    let native = [
        PathBuf::from("/path/to/repo/target/debug/build/x/out/lib"),
        // Outside the target folder: cargo leaves it out.
        PathBuf::from("/opt/lib"),
    ];
    let fallback = [PathBuf::from("/usr/local/lib"), PathBuf::from("/usr/lib")];
    assert_eq!(
        dylib_search_path(&native, profile, None, &fallback),
        OsString::from(
            "/path/to/repo/target/debug/build/x/out/lib:/path/to/repo/target/debug:/usr/local/lib:/usr/lib"
        )
    );
    // A value already set follows, without the folders already named; the
    // fallback is only for an empty one.
    let existing = OsString::from("/path/to/repo/target/debug:/path/to/sysroot/lib");
    assert_eq!(
        dylib_search_path(&native, profile, Some(&existing), &fallback),
        OsString::from(
            "/path/to/repo/target/debug/build/x/out/lib:/path/to/repo/target/debug:/path/to/sysroot/lib"
        )
    );
}
