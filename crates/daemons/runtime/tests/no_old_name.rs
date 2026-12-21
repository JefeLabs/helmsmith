//! The product's name before the rename, and its name before that, appear
//! nowhere in product code (`crates/**/src`), the web pages (`web/`) or the
//! guides (`docs/*.md`), but where an old name is still read on purpose:
//! a fallback a person may have set, a folder, a label, a program or a file
//! an older build left, and the plugin contract's frozen package. Those
//! are named below, each by its file and its exact words, and each must
//! still be found there. `docs/superpowers/` is history and is not read.

use std::path::{Path, PathBuf};

/// The name before the rename, in any case.
const OLD_NAME: &str = "smithagents";
/// The name before that, never used.
const OLDER_NAME: &str = "singularity";

/// Where the old name may still be written: a file, from the repository's
/// folder, and the exact words it may be written in there. Every other
/// spelling in that file fails, and so does an entry whose words are no
/// longer found.
const ALLOWED: &[(&str, &[&str])] = &[
    // The daemon's program and process before the rename
    // (`OLD_DAEMON_PROGRAM`): an older daemon is recognised and stopped,
    // here and on another machine.
    ("crates/client/src/ensure.rs", &["smithagentsd"]),
    (
        "crates/clients/desktop/model/src/workspace_vm.rs",
        &["smithagentsd"],
    ),
    (
        "crates/clients/desktop/shell/src/link.rs",
        &["smithagentsd", "~/.smithagents"],
    ),
    (
        "crates/daemons/runtime/src/remote_ops.rs",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/check.rs",
        &["smithagentsd", ".smithagents"],
    ),
    ("crates/providers/runtime/ssh/src/ops.rs", &["smithagentsd"]),
    (
        "crates/providers/runtime/ssh/src/scripts/activate.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/check.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/copy_unpack.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/legacy_log.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/legacy_stop.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/machine.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/start.sh",
        &["smithagentsd"],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/tools_bootstrap.sh",
        &["smithagentsd"],
    ),
    // The machine script's markers before the rename, which its reader
    // refuses (a test of it).
    (
        "crates/providers/runtime/ssh/src/machine.rs",
        &["smithagents_", ".smithagents"],
    ),
    (
        "crates/providers/runtime/ssh/src/error.rs",
        &[".smithagents"],
    ),
    // The old home (`OLD_HOME_FOLDER`, `SMITHAGENTS_HOME`), its resolver and
    // the move's old paths; the version line of an older daemon.
    (
        "crates/protocol/src/daemon.rs",
        &[
            ".smithagents",
            "smithagentsd",
            "SMITHAGENTS_HOME",
            "\"smithagents 0.1.0 protocol 24\"",
            "\"smithagents\"",
        ],
    ),
    (
        "crates/daemons/runtime/src/move_home.rs",
        &[".smithagents", "smithagents.db", "smithagents-cache.db"],
    ),
    (
        "crates/daemons/runtime/src/main.rs",
        &[
            "SMITHAGENTS_HOME",
            "~/.smithagents",
            "SMITHAGENTS_POLISH_MODEL",
        ],
    ),
    (
        "crates/clients/desktop/model/src/data_folder.rs",
        &["SmithAgents.app", "smithagents.db", "~/.smithagents"],
    ),
    // `DEFAULT_REMOTE_HOME`'s readers: a remote runtime saved before the
    // rename keeps its home.
    (
        "crates/clients/desktop/model/src/workspaces.rs",
        &[".smithagents"],
    ),
    (
        "crates/features/workspaces/desktop/src/views/workspaces/form.rs",
        &["~/.smithagents"],
    ),
    // The database files' names, kept.
    (
        "crates/kernel/src/paths.rs",
        &["SMITHAGENTS_HOME", "smithagents.db", "smithagents-cache.db"],
    ),
    ("crates/kernel/src/store/mod.rs", &["\"smithagents\""]),
    // The variables' names before the rename, read as fallbacks, and the
    // prefix every one of them has, which stays the daemon's own.
    ("crates/protocol/src/env.rs", &["SMITHAGENTS_"]),
    (
        "crates/clients/desktop/app/src/main.rs",
        &["SMITHAGENTS_LOG"],
    ),
    (
        "crates/clients/desktop/shell/src/tabs.rs",
        &["SMITHAGENTS_WEB_ORIGIN"],
    ),
    (
        "crates/features/intents/service/src/intent_polish.rs",
        &["SMITHAGENTS_POLISH_MODEL"],
    ),
    (
        "crates/features/secrets/service/src/lib.rs",
        &["SMITHAGENTS_SECRET", "smithagents_secret"],
    ),
    (
        "crates/features/secrets/service/src/file.rs",
        &["SMITHAGENTS_*", "SMITHAGENTS_HOME"],
    ),
    (
        "crates/kernel/src/child_env.rs",
        &[
            "SMITHAGENTS_SECRET",
            "smithagents_secret",
            "SMITHAGENTS_HOME",
            "SMITHAGENTS_*",
            "\"SMITHAGENTS_\"",
            ".smithagents",
        ],
    ),
    ("crates/kernel/src/git/credential.rs", &["\"SMITHAGENTS_\""]),
    (
        "crates/contracts/plugin-protocol/src/manifest.rs",
        &["SMITHAGENTS_"],
    ),
    (
        "crates/contracts/providers/src/secret/agent_env.rs",
        &["SMITHAGENTS_"],
    ),
    (
        "crates/providers/context/host/src/commands.rs",
        &["SMITHAGENTS_"],
    ),
    (
        "crates/providers/context/host/src/secrets.rs",
        &["SMITHAGENTS_"],
    ),
    (
        "crates/features/feedback/service/src/github.rs",
        &["SMITHAGENTS_*"],
    ),
    (
        "crates/features/plugins/service/src/agents.rs",
        &["SMITHAGENTS_TOKEN"],
    ),
    (
        "crates/features/plugins/service/src/isolation.rs",
        &["SMITHAGENTS_HOME"],
    ),
    (
        "crates/features/plugins/service/src/manager.rs",
        &["SMITHAGENTS_*"],
    ),
    (
        "crates/features/plugins/service/src/manager/actions/command.rs",
        &["SMITHAGENTS_*"],
    ),
    (
        "crates/features/plugins/service/src/manager/page.rs",
        &["SMITHAGENTS_*"],
    ),
    // The container labels before the rename (`OLD_HOME_LABEL`,
    // `OLD_AGENT_LABEL`), swept and read.
    (
        "crates/contracts/providers/src/isolation/container.rs",
        &["smithagents.home", "smithagents.agent"],
    ),
    (
        "crates/features/isolation/service/src/engine/service.rs",
        &["smithagents.home"],
    ),
    // The feedback lock's reason before the rename (`OLD_LOCK_REASON`).
    (
        "crates/features/feedback/service/src/repo.rs",
        &["smithagents feedback pid"],
    ),
    // The plugin contract's frozen package, and its host bindings.
    (
        "crates/contracts/plugin-sdk/src/lib.rs",
        &["smithagents:plugin@1.0.0"],
    ),
    (
        "crates/contracts/plugin-sdk/src/wasm_guest.rs",
        &["bindings::smithagents::plugin"],
    ),
    (
        "crates/providers/context/host/src/wasm.rs",
        &["smithagents:plugin", "smithagents::plugin"],
    ),
    // The guides, which name each old name as one.
    (
        "docs/MONOREPO-MIGRATION.md",
        &[
            "~/.smithagents",
            "was SmithAgents before",
            "smithagents.db",
            "smithagents-cache.db",
            "smithagents:plugin@1.0.0",
            "SMITHAGENTS_*",
        ],
    ),
    (
        "docs/feedback.md",
        &["~/.smithagents", "entry, SmithAgents, stays"],
    ),
    (
        "docs/isolation.md",
        &[
            "smithagents.db",
            "smithagents-agent:1",
            "smithagents.home",
            "smithagents.agent",
        ],
    ),
    ("docs/limits.md", &["~/.smithagents"]),
    (
        "docs/plugins.md",
        &[
            "SMITHAGENTS_*",
            "`SMITHAGENTS_`",
            "`SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`",
            "smithagents.db",
            "smithagents-cache.db",
            "~/.smithagents",
            "smithagents:plugin@1.0.0",
            "entry, SmithAgents, stays",
        ],
    ),
    (
        "docs/workspaces.md",
        &[
            "~/.smithagents",
            "smithagentsd",
            "called SmithAgents before",
            "for SmithAgents still",
            "SmithAgents.app",
            "`SMITHAGENTS_…`",
            "`SMITHAGENTS_HOME`",
            "`SMITHAGENTS_LOG`",
            "`SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`",
            "smithagents.db",
        ],
    ),
];

/// Every file under `dir`, at any depth, in a stable order, leaving out the
/// folders named in `skip`.
fn files_under(dir: &Path, skip: &[&str], out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("a folder cannot be read: {e}"))
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()
        .unwrap_or_else(|e| panic!("a folder's entry cannot be read: {e}"));
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if !skip.contains(&name) {
                files_under(&path, skip, out);
            }
        } else {
            out.push(path);
        }
    }
}

/// The files the guard reads under `root`, by root, each root's list
/// sorted: every file in a `src` folder of `crates/`, every file of `web/`
/// but its installed packages and its build, and the guides `docs/*.md`.
fn read_set(root: &Path) -> Vec<(&'static str, Vec<PathBuf>)> {
    let mut crates = Vec::new();
    let mut all = Vec::new();
    files_under(&root.join("crates"), &["target"], &mut all);
    for path in all {
        let inside = path.strip_prefix(root).unwrap_or(&path);
        if inside.components().any(|part| part.as_os_str() == "src") {
            crates.push(path);
        }
    }
    let mut web = Vec::new();
    files_under(&root.join("web"), &["node_modules", "dist"], &mut web);
    let mut docs: Vec<PathBuf> = std::fs::read_dir(root.join("docs"))
        .unwrap_or_else(|e| panic!("the guides' folder cannot be read: {e}"))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    docs.sort();
    vec![("crates/**/src", crates), ("web", web), ("docs/*.md", docs)]
}

/// What the guard finds: each line that names the old name outside its
/// file's allowed words, or the older name at all (`file:line`, from
/// `root`), and each allowed word no longer found (`file: words`).
fn findings(
    root: &Path,
    files: &[PathBuf],
    allowed: &[(&str, &[&str])],
) -> (Vec<String>, Vec<String>) {
    let mut found = Vec::new();
    let mut used = vec![Vec::<bool>::new(); allowed.len()];
    for (entry, words) in allowed.iter().enumerate() {
        used[entry] = vec![false; words.1.len()];
    }
    for path in files {
        let name = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let entry = allowed.iter().position(|(file, _)| *file == name);
        for (at, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            if !lower.contains(OLD_NAME) && !lower.contains(OLDER_NAME) {
                continue;
            }
            let mut left = line.to_owned();
            if let Some(entry) = entry {
                // The longest words first, so a short one never splits a
                // longer one that holds it.
                let mut words: Vec<(usize, &str)> =
                    allowed[entry].1.iter().copied().enumerate().collect();
                words.sort_by_key(|(_, word)| std::cmp::Reverse(word.len()));
                for (index, word) in words {
                    if left.contains(word) {
                        used[entry][index] = true;
                        left = left.replace(word, "");
                    }
                }
            }
            let left = left.to_lowercase();
            if left.contains(OLD_NAME) || lower.contains(OLDER_NAME) {
                found.push(format!("{name}:{}", at + 1));
            }
        }
    }
    let mut stale = Vec::new();
    for (entry, (file, words)) in allowed.iter().enumerate() {
        for (index, word) in words.iter().enumerate() {
            if !used[entry][index] {
                stale.push(format!("{file}: {word}"));
            }
        }
    }
    (found, stale)
}

#[test]
fn no_old_name_outside_its_allowed_words() {
    let root = helmsmith_test_support::repo_root();
    let files: Vec<PathBuf> = read_set(root)
        .into_iter()
        .flat_map(|(_, files)| files)
        .collect();
    let (found, stale) = findings(root, &files, ALLOWED);
    assert!(
        found.is_empty(),
        "the old name is written outside its allowed words (rename it, or name \
         the fallback in ALLOWED by its file and words):\n{}",
        found.join("\n")
    );
    assert!(
        stale.is_empty(),
        "allowed words no longer found (remove them from ALLOWED):\n{}",
        stale.join("\n")
    );
}

/// The control: each root the guard reads holds files, so a moved folder
/// never makes the guard pass by reading nothing.
#[test]
fn every_folder_the_guard_reads_holds_files() {
    let root = helmsmith_test_support::repo_root();
    for (pattern, files) in read_set(root) {
        assert!(!files.is_empty(), "no file was found under {pattern}");
    }
    for (file, _) in ALLOWED {
        assert!(
            root.join(file).is_file(),
            "ALLOWED names a file that is not there: {file}"
        );
    }
}

/// The control: a planted name is found, in any case; an allowed one is
/// not; the older name is found even among allowed words; and an allowed
/// word no longer written is reported.
#[test]
fn a_planted_name_is_found_and_an_allowed_one_is_not() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = tmp.path();
    let write = |name: &str, text: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(root)).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("{e}"));
        path
    };
    let files = vec![
        write(
            "crates/a/src/lib.rs",
            "ok\nconst X: &str = \"SmithAgents\";\n",
        ),
        write(
            "docs/guide.md",
            "The old folder, `~/.smithagents`.\nThe Singularity app.\n",
        ),
        write("web/page.ts", "smithagents.db and SMITHAGENTS_LOG\n"),
    ];
    let allowed: &[(&str, &[&str])] = &[
        ("docs/guide.md", &["~/.smithagents", "Singularity"]),
        ("web/page.ts", &["smithagents.db", "SMITHAGENTS_HOME"]),
    ];
    let (found, stale) = findings(root, &files, allowed);
    assert_eq!(
        found,
        ["crates/a/src/lib.rs:2", "docs/guide.md:2", "web/page.ts:1"]
    );
    assert_eq!(stale, ["web/page.ts: SMITHAGENTS_HOME"]);
    let set = read_set(root);
    let counts: Vec<(&str, usize)> = set
        .iter()
        .map(|(pattern, files)| (*pattern, files.len()))
        .collect();
    assert_eq!(counts, [("crates/**/src", 1), ("web", 1), ("docs/*.md", 1)]);
}
