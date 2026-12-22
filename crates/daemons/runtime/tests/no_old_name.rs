//! The product's name before the rename, and its name before that, appear
//! nowhere in product code (`crates/**/src`, `plugins/**/src`,
//! `tools/**/src`), the web pages (`web/`) or the
//! guides (`docs/*.md`), but where an old name is still read on purpose:
//! a fallback a person may have set, a folder, a label, a program or a file
//! an older build left, and the plugin contract's frozen package. Those
//! are named below, each by its file, its exact word and how many times it
//! is written there, and each must still be found so. `docs/superpowers/`
//! is history and is not read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The name before the rename, in any case.
const OLD_NAME: &str = "smithagents";
/// The name before that, never used.
const OLDER_NAME: &str = "singularity";

/// Where the old name may still be written: a file, from the repository's
/// folder, and each exact word of it ([`old_name_words`]: a literal with
/// its quotes, a name with its backticks, a path, a constant) with how many
/// times that word is written there. Any other word holding the old name
/// in that file fails, and so does one written more or fewer times.
const ALLOWED: &[(&str, &[(&str, usize)])] = &[
    // The daemon's program and process before the rename
    // (`OLD_DAEMON_PROGRAM`): an older daemon is recognised and stopped,
    // here and on another machine.
    (
        "crates/client/src/ensure.rs",
        &[("`smithagentsd`", 2), ("smithagentsd", 2)],
    ),
    (
        "crates/clients/desktop/model/src/workspace_vm.rs",
        &[("smithagentsd:", 1)],
    ),
    (
        "crates/clients/desktop/shell/src/link.rs",
        &[(r#""~/.smithagents""#, 1), ("`smithagentsd`", 1)],
    ),
    (
        "crates/daemons/runtime/src/remote_ops.rs",
        &[("`smithagentsd`", 1)],
    ),
    (
        "crates/providers/runtime/ssh/src/check.rs",
        &[
            (r#""/path/to/home/.smithagents""#, 1),
            ("/path/to/home/.smithagents", 1),
            (r#"/path/to/home/.smithagents\ndaemon"#, 1),
            ("smithagentsd", 1),
        ],
    ),
    (
        "crates/providers/runtime/ssh/src/ops.rs",
        &[(r#""smithagentsd""#, 1), ("smithagentsd:", 1)],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/activate.sh",
        &[("*/smithagentsd", 1), ("smithagentsd", 2)],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/check.sh",
        &[
            (r#""$h/bin/smithagentsd""#, 3),
            ("*/smithagentsd", 1),
            ("smithagentsd", 1),
        ],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/copy_unpack.sh",
        &[("smithagentsd", 1)],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/legacy_log.sh",
        &[(r#""$h/bin/smithagentsd""#, 3)],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/legacy_stop.sh",
        &[
            (r#""$h/bin/smithagentsd""#, 3),
            ("*/smithagentsd", 1),
            ("smithagentsd", 1),
        ],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/machine.sh",
        &[
            (r#""$h/bin/smithagentsd""#, 3),
            ("*/smithagentsd", 1),
            ("smithagentsd", 2),
        ],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/start.sh",
        &[
            (r#""$h/bin/smithagentsd""#, 3),
            ("*/smithagentsd", 1),
            ("smithagentsd", 1),
        ],
    ),
    (
        "crates/providers/runtime/ssh/src/scripts/tools_bootstrap.sh",
        &[(r#""$h_arg/bin/smithagentsd""#, 1)],
    ),
    // The test stand-ins of an older daemon and of a remote runtime's saved
    // home, which the tests above recognise and keep.
    ("tools/test-support/src/daemon.rs", &[("`smithagentsd`", 1)]),
    (
        "tools/test-support/src/remote.rs",
        &[
            (r#"".smithagents""#, 2),
            (r#""/path/to/home/.smithagents""#, 2),
            (r#""~/.smithagents""#, 2),
            ("/bin/smithagentsd", 2),
            ("`.smithagents/bin/helmsmithd`", 1),
            ("`~/.smithagents`", 7),
        ],
    ),
    // The machine script's markers before the rename, which its reader
    // refuses (a test of it).
    (
        "crates/providers/runtime/ssh/src/machine.rs",
        &[
            (r#""smithagents_""#, 5),
            (r#"/path/to/home/.smithagents\ndaemon"#, 1),
            ("smithagents_alone", 1),
        ],
    ),
    (
        "crates/providers/runtime/ssh/src/error.rs",
        &[
            ("/path/to/home/.smithagents/run:", 1),
            ("/path/to/home/.smithagents:", 1),
        ],
    ),
    // The old home (`OLD_HOME_FOLDER`, `SMITHAGENTS_HOME`), its databases'
    // kept names, its resolver and the move's old paths; the version line
    // of an older daemon.
    (
        "crates/protocol/src/daemon.rs",
        &[
            (r#"".smithagents""#, 1),
            (r#""/elsewhere/.smithagents""#, 1),
            (r#""/u/.smithagents""#, 22),
            (r#""/u/.smithagents/moved-to""#, 2),
            (r#""/x/bin/smithagentsd""#, 1),
            (r#""SMITHAGENTS_HOME""#, 1),
            (r#""smithagents""#, 1),
            (r#""smithagents-cache.db""#, 1),
            (r#""smithagents.db""#, 1),
            (r#""smithagentsd""#, 3),
            ("`SMITHAGENTS_HOME`", 1),
            ("`smithagentsd`", 1),
            ("`~/.smithagents`", 2),
            ("smithagents", 1),
            ("smithagentsd", 1),
        ],
    ),
    (
        "crates/daemons/runtime/src/move_home.rs",
        &[
            (r#""/u/./.smithagents/""#, 1),
            (r#""/u/.smithagents""#, 4),
            (r#""/u/.smithagents/backups/rename-20261218T000000Z""#, 1),
            (r#""/u/.smithagents/nested/w1""#, 2),
            (r#""/u/.smithagents/nested/w1/""#, 1),
            (r#""/u/.smithagents/plugins/other\""#, 1),
            (r#""/u/x/../.smithagents""#, 1),
            (r#""smithagents-cache.db""#, 1),
            (r#""smithagents-cache.db-shm""#, 1),
            (r#""smithagents.db""#, 2),
            (r#""smithagents.db-wal""#, 1),
            (r#""smithagents.dbx""#, 1),
            ("`~/.smithagents`", 1),
        ],
    ),
    (
        "crates/daemons/runtime/src/main.rs",
        &[
            ("`SMITHAGENTS_HOME`", 2),
            ("`SMITHAGENTS_POLISH_MODEL`", 1),
            ("`~/.smithagents`", 1),
        ],
    ),
    (
        "crates/clients/desktop/model/src/data_folder.rs",
        &[
            (r#""SmithAgents.app""#, 1),
            (r#""smithagents.db""#, 1),
            ("`~/.smithagents`", 1),
        ],
    ),
    // `DEFAULT_REMOTE_HOME`'s readers: a remote runtime saved before the
    // rename keeps its home.
    (
        "crates/clients/desktop/model/src/workspaces.rs",
        &[
            (r#""~/.smithagents""#, 2),
            ("/.smithagents", 1),
            ("`~/.smithagents`", 1),
        ],
    ),
    (
        "crates/features/workspaces/desktop/src/views/workspaces/form.rs",
        &[("`~/.smithagents`", 1)],
    ),
    // The database files' names, kept.
    (
        "crates/kernel/src/paths.rs",
        &[
            (r#""/state/smithagents-cache.db""#, 1),
            (r#""/state/smithagents.db""#, 1),
            ("/smithagents-cache.db", 1),
            ("`SMITHAGENTS_HOME`", 1),
        ],
    ),
    ("crates/kernel/src/store/mod.rs", &[(r#""smithagents""#, 1)]),
    // The variables' names before the rename, read as fallbacks, and the
    // prefix every one of them has, which stays the daemon's own.
    (
        "crates/protocol/src/env.rs",
        &[
            (r#""SMITHAGENTS_""#, 1),
            (r#""SMITHAGENTS_HOME""#, 1),
            (r#""SMITHAGENTS_LOG""#, 2),
            (r#""SMITHAGENTS_POLISH_MODEL""#, 1),
            (r#""SMITHAGENTS_SECRET_""#, 1),
            (r#""SMITHAGENTS_SECRET_MY_PLUG__API_KEY""#, 1),
            (r#""SMITHAGENTS_TEST_RENAMED_BOTH""#, 2),
            (r#""SMITHAGENTS_TEST_RENAMED_BOTH_EMPTY""#, 2),
            (r#""SMITHAGENTS_TEST_RENAMED_EMPTY""#, 2),
            (r#""SMITHAGENTS_TEST_RENAMED_NONE""#, 2),
            (r#""SMITHAGENTS_TEST_RENAMED_OLD""#, 2),
            (r#""SMITHAGENTS_WEB_ORIGIN""#, 1),
            ("SMITHAGENTS_LOG", 1),
            ("SMITHAGENTS_SECRET_", 1),
            ("`SMITHAGENTS_*`", 1),
            ("`SMITHAGENTS_NO_*`", 1),
        ],
    ),
    (
        "crates/clients/desktop/app/src/main.rs",
        &[("`SMITHAGENTS_LOG`", 1)],
    ),
    (
        "crates/clients/desktop/shell/src/tabs.rs",
        &[("`SMITHAGENTS_WEB_ORIGIN`", 1)],
    ),
    (
        "crates/features/intents/service/src/intent_polish.rs",
        &[("`SMITHAGENTS_POLISH_MODEL`", 1)],
    ),
    (
        "crates/features/secrets/service/src/lib.rs",
        &[
            (r#""SMITHAGENTS_SECRETS_NPM""#, 1),
            (r#""SMITHAGENTS_SECRET_MY_PLUG__API_KEY""#, 1),
            (r#""SMITHAGENTS_SECRET_WORK_NPM""#, 1),
            (r#""smithagents_secret_npm""#, 1),
            ("SMITHAGENTS_SECRET_", 2),
            ("`SMITHAGENTS_SECRET_…`", 1),
        ],
    ),
    (
        "crates/features/secrets/service/src/file.rs",
        &[
            ("SMITHAGENTS_*", 2),
            (r#"\nSMITHAGENTS_HOME"#, 1),
            ("agent_env.SMITHAGENTS_HOME:", 1),
        ],
    ),
    (
        "crates/kernel/src/child_env.rs",
        &[
            (r#""/path/to/home/.smithagents""#, 1),
            (r#""SMITHAGENTS_""#, 2),
            (r#""SMITHAGENTS_HOME""#, 8),
            (r#""SMITHAGENTS_SECRET""#, 2),
            (r#""SMITHAGENTS_SECRET_A1_CHILD_ENV__TOKEN""#, 1),
            (r#""SMITHAGENTS_SECRET_SET__HERE""#, 4),
            (r#""SMITHAGENTS_SECRET_SHOP__KEY""#, 1),
            (r#""SMITHAGENTS_SECRET_VAULT__TOKEN""#, 1),
            (r#""SMITHAGENTS_SECRET_X__TOKEN""#, 6),
            (r#""SMITHAGENTS_SECRET_X__Y""#, 4),
            (r#""smithagents_secret_x__token""#, 2),
            ("SMITHAGENTS_SECRET_", 2),
            ("`SMITHAGENTS_*`", 2),
            ("`SMITHAGENTS_HOME`", 2),
            ("`SMITHAGENTS_SECRET_*`", 1),
            ("`SMITHAGENTS_SECRET_`", 1),
        ],
    ),
    (
        "crates/kernel/src/git/credential.rs",
        &[(r#""SMITHAGENTS_""#, 1)],
    ),
    (
        "crates/contracts/plugin-protocol/src/manifest.rs",
        &[
            (r#""SMITHAGENTS_""#, 1),
            ("SMITHAGENTS_*", 1),
            ("`SMITHAGENTS_*`", 1),
            ("`SMITHAGENTS_`", 1),
        ],
    ),
    (
        "crates/contracts/providers/src/secret/agent_env.rs",
        &[("SMITHAGENTS_*", 1), ("`SMITHAGENTS_SECRET_…`", 1)],
    ),
    (
        "crates/providers/context/host/src/commands.rs",
        &[(r#""SMITHAGENTS_""#, 1), ("`SMITHAGENTS_*`", 5)],
    ),
    (
        "crates/providers/context/host/src/secrets.rs",
        &[
            (r#""SMITHAGENTS_EXTRA_ALLOW_K5""#, 2),
            (r#""SMITHAGENTS_GIVEN_K5""#, 2),
            (r#""SMITHAGENTS_K6_DECLARED""#, 2),
            ("`SMITHAGENTS_*`", 2),
        ],
    ),
    (
        "crates/features/feedback/service/src/github.rs",
        &[("`SMITHAGENTS_*`", 1)],
    ),
    (
        "crates/features/plugins/service/src/agents.rs",
        &[(r#""SMITHAGENTS_TOKEN""#, 1)],
    ),
    (
        "crates/features/plugins/service/src/isolation.rs",
        &[(r#""SMITHAGENTS_HOME""#, 1), ("SMITHAGENTS_HOME", 1)],
    ),
    (
        "crates/features/plugins/service/src/manager.rs",
        &[("`SMITHAGENTS_*`", 1)],
    ),
    (
        "crates/features/plugins/service/src/manager/actions/command.rs",
        &[("`SMITHAGENTS_*`", 1)],
    ),
    (
        "crates/features/plugins/service/src/manager/page.rs",
        &[("`SMITHAGENTS_*`", 1)],
    ),
    // The container labels before the rename (`OLD_HOME_LABEL`,
    // `OLD_AGENT_LABEL`), swept and read.
    (
        "crates/contracts/providers/src/isolation/container.rs",
        &[
            (r#""smithagents.agent""#, 2),
            (r#""smithagents.home""#, 2),
            ("smithagents.agent", 1),
            ("smithagents.home", 2),
        ],
    ),
    (
        "crates/features/isolation/service/src/engine/service.rs",
        &[("smithagents.home", 1)],
    ),
    // The feedback lock's reason before the rename (`OLD_LOCK_REASON`).
    (
        "crates/features/feedback/service/src/repo.rs",
        &[("smithagents", 5)],
    ),
    // The plugin contract's frozen package, and its host bindings.
    (
        "crates/contracts/plugin-sdk/src/lib.rs",
        &[("smithagents:plugin@1.0.0", 1)],
    ),
    (
        "crates/contracts/plugin-sdk/src/wasm_guest.rs",
        &[("bindings::smithagents::plugin::", 1)],
    ),
    (
        "crates/providers/context/host/src/wasm.rs",
        &[
            (r#""smithagents:plugin/host""#, 1),
            (r#""smithagents:plugin/types""#, 2),
            ("`smithagents:plugin/types`", 1),
            ("bindings::smithagents::plugin::", 1),
            ("bindings::smithagents::plugin::host::add_to_linker::", 1),
            ("bindings::smithagents::plugin::types::add_to_linker::", 1),
            ("bindings_v2::smithagents::plugin::actions", 1),
            ("bindings_v3::smithagents::plugin::", 1),
            (
                "bindings_v3::smithagents::plugin::host_v3::add_to_linker::",
                1,
            ),
            (
                "bindings_v3::smithagents::plugin::types_v3::add_to_linker::",
                1,
            ),
            ("super::bindings::smithagents::plugin::host", 1),
            ("super::bindings::smithagents::plugin::types", 2),
        ],
    ),
    // The guides, which name each old name as one.
    (
        "docs/MONOREPO-MIGRATION.md",
        &[
            ("SmithAgents", 1),
            ("`SMITHAGENTS_*`", 1),
            ("`smithagents-cache.db`", 1),
            ("`smithagents.db`", 1),
            ("`smithagents:plugin@1.0.0`", 1),
            ("`~/.smithagents`", 2),
        ],
    ),
    (
        "docs/feedback.md",
        &[("SmithAgents", 1), ("`~/.smithagents`", 1)],
    ),
    (
        "docs/isolation.md",
        &[
            ("/path/to/home/smithagents.db", 1),
            ("`smithagents-agent:1`", 1),
            ("`smithagents.agent`", 1),
            ("`smithagents.db`", 3),
            ("`smithagents.home`", 1),
            ("smithagents-agent:1", 1),
        ],
    ),
    ("docs/limits.md", &[("`~/.smithagents`", 1)]),
    (
        "docs/plugins.md",
        &[
            ("SMITHAGENTS_*", 2),
            ("SMITHAGENTS_SECRET_", 1),
            ("SmithAgents", 1),
            ("`SMITHAGENTS_*`", 5),
            ("`SMITHAGENTS_`", 3),
            ("`smithagents-cache.db`", 1),
            ("`smithagents.db`", 3),
            ("`smithagents:plugin@1.0.0`", 1),
            ("`~/.smithagents`", 3),
        ],
    ),
    (
        "docs/workspaces.md",
        &[
            ("*/smithagentsd", 2),
            ("SMITHAGENTS_SECRET_", 1),
            ("SmithAgents", 2),
            ("SmithAgents.app", 1),
            ("`SMITHAGENTS_HOME`", 1),
            ("`SMITHAGENTS_LOG`", 1),
            ("`SMITHAGENTS_…`", 1),
            ("`smithagents.db`", 1),
            ("`smithagentsd`", 2),
            ("`~/.smithagents`", 6),
            ("smithagentsd", 3),
            ("~/.smithagents", 1),
        ],
    ),
];

/// What separates the words the guard compares, besides blanks.
const SEPARATORS: &[char] = &[
    ',', ';', '(', ')', '[', ']', '{', '}', '|', '<', '>', '=', '!', '"', '\'', '`',
];
/// The separators a word keeps around it when the same one closes it.
const QUOTES: &[char] = &['"', '\'', '`'];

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
/// sorted: every file in a `src` folder of `crates/`, `plugins/` and
/// `tools/`, every file of `web/`
/// but its installed packages and its build, and the guides `docs/*.md`.
fn read_set(root: &Path) -> Vec<(&'static str, Vec<PathBuf>)> {
    let sources = |folder: &str| {
        let mut all = Vec::new();
        files_under(&root.join(folder), &["target"], &mut all);
        all.into_iter()
            .filter(|path| {
                let inside = path.strip_prefix(root).unwrap_or(path);
                inside.components().any(|part| part.as_os_str() == "src")
            })
            .collect::<Vec<PathBuf>>()
    };
    let mut web = Vec::new();
    files_under(&root.join("web"), &["node_modules", "dist"], &mut web);
    let mut docs: Vec<PathBuf> = std::fs::read_dir(root.join("docs"))
        .unwrap_or_else(|e| panic!("the guides' folder cannot be read: {e}"))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    docs.sort();
    vec![
        ("crates/**/src", sources("crates")),
        ("plugins/**/src", sources("plugins")),
        ("tools/**/src", sources("tools")),
        ("web", web),
        ("docs/*.md", docs),
    ]
}

/// The words of `line` that hold the old name, in any case: each a run of
/// characters between blanks and [`SEPARATORS`], with the quote or
/// backtick around it when the same one closes it (`"smithagentsd"`).
fn old_name_words(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let splits = |c: char| c.is_whitespace() || SEPARATORS.contains(&c);
    let mut words = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if splits(chars[at]) {
            at += 1;
            continue;
        }
        let start = at;
        while at < chars.len() && !splits(chars[at]) {
            at += 1;
        }
        let word: String = chars[start..at].iter().collect();
        if !word.to_lowercase().contains(OLD_NAME) {
            continue;
        }
        let around = (
            start.checked_sub(1).map(|i| chars[i]),
            chars.get(at).copied(),
        );
        words.push(match around {
            (Some(open), Some(close)) if open == close && QUOTES.contains(&open) => {
                format!("{open}{word}{close}")
            }
            _ => word,
        });
    }
    words
}

/// What the guard finds in `files`: each line that names the old name in a
/// word its file is not allowed, or the older name at all (`file:line`,
/// from `root`), and each allowed word written more times than allowed;
/// then each allowed word of a file read that is written fewer times.
fn findings(
    root: &Path,
    files: &[PathBuf],
    allowed: &[(&str, &[(&str, usize)])],
) -> (Vec<String>, Vec<String>) {
    let mut found = Vec::new();
    let mut stale = Vec::new();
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
        let mut written: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, line) in text.lines().enumerate() {
            if line.to_lowercase().contains(OLDER_NAME) {
                found.push(format!("{name}:{}", at + 1));
            }
            for word in old_name_words(line) {
                written.entry(word).or_default().push(at + 1);
            }
        }
        let words: &[(&str, usize)] = allowed
            .iter()
            .find(|(file, _)| *file == name)
            .map_or(&[], |(_, words)| words);
        let times = |word: &str| {
            words
                .iter()
                .find(|(allowed_word, _)| *allowed_word == word)
                .map_or(0, |(_, times)| *times)
        };
        for (word, lines) in &written {
            match times(word) {
                0 => found.extend(lines.iter().map(|line| format!("{name}:{line}"))),
                most if lines.len() > most => found.push(format!(
                    "{name}: {word} is written {} times, {most} allowed",
                    lines.len()
                )),
                _ => {}
            }
        }
        for (word, times) in words {
            let seen = written.get(*word).map_or(0, Vec::len);
            if seen < *times {
                stale.push(format!(
                    "{name}: {word} is written {seen} times, {times} allowed"
                ));
            }
        }
    }
    found.sort();
    found.dedup();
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
         the fallback in ALLOWED by its file, word and times):\n{}",
        found.join("\n")
    );
    assert!(
        stale.is_empty(),
        "allowed words written fewer times (lower or remove them in ALLOWED):\n{}",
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
    let read: Vec<PathBuf> = read_set(root)
        .into_iter()
        .flat_map(|(_, files)| files)
        .collect();
    for (file, _) in ALLOWED {
        assert!(
            read.contains(&root.join(file)),
            "ALLOWED names a file the guard does not read: {file}"
        );
    }
}

/// The control: a planted name is found, in any case; an allowed word is
/// not, as many times as allowed; one written once more, or fewer times,
/// or within a longer word, is reported; and the older name is found even
/// on a line of allowed words.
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
            "The old folder, `~/.smithagents`.\nThe Singularity app, `~/.smithagents`.\n",
        ),
        write(
            "plugins/p/src/http.rs",
            "(\"User-Agent\", \"smithagents\")\n",
        ),
        write("tools/t/src/lib.rs", "ok\n// the smithagents home\n"),
        write(
            "web/page.ts",
            "smithagents.db and SMITHAGENTS_LOG\nconst A = \"smithagentsd\";\n\
             const B = \"smithagentsd\";\nconst C = \"smithagentsd-x\";\n",
        ),
    ];
    let allowed: &[(&str, &[(&str, usize)])] = &[
        ("docs/guide.md", &[("`~/.smithagents`", 2)]),
        (
            "web/page.ts",
            &[
                ("smithagents.db", 1),
                ("SMITHAGENTS_LOG", 2),
                ("\"smithagentsd\"", 1),
            ],
        ),
    ];
    let (found, stale) = findings(root, &files, allowed);
    assert_eq!(
        found,
        [
            "crates/a/src/lib.rs:2",
            "docs/guide.md:2",
            "plugins/p/src/http.rs:1",
            "tools/t/src/lib.rs:2",
            "web/page.ts: \"smithagentsd\" is written 2 times, 1 allowed",
            "web/page.ts:4",
        ]
    );
    assert_eq!(
        stale,
        ["web/page.ts: SMITHAGENTS_LOG is written 1 times, 2 allowed"]
    );
    assert_eq!(
        old_name_words("a `SMITHAGENTS_*` b \"x\" (smithagentsd) 'smithagents.db"),
        ["`SMITHAGENTS_*`", "smithagentsd", "smithagents.db"]
    );
    let set = read_set(root);
    let counts: Vec<(&str, usize)> = set
        .iter()
        .map(|(pattern, files)| (*pattern, files.len()))
        .collect();
    assert_eq!(
        counts,
        [
            ("crates/**/src", 1),
            ("plugins/**/src", 1),
            ("tools/**/src", 1),
            ("web", 1),
            ("docs/*.md", 1)
        ]
    );
}

/// Copies each of `files` (from the repository's folder) into `root`, at
/// the same place, with `added` at its end; answers the copies.
fn planted(root: &Path, files: &[(&str, &str)]) -> Vec<PathBuf> {
    let repo = helmsmith_test_support::repo_root();
    files
        .iter()
        .map(|(file, added)| {
            let text = std::fs::read_to_string(repo.join(file))
                .unwrap_or_else(|e| panic!("an allowed file cannot be read: {e}"));
            let copy = root.join(file);
            std::fs::create_dir_all(copy.parent().unwrap_or(root))
                .unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(&copy, format!("{text}\n{added}\n")).unwrap_or_else(|e| panic!("{e}"));
            copy
        })
        .collect()
}

/// A new use of the old name in a file that is allowed some is found, by
/// the real allow-list: a new variable with the old prefix, a new path
/// under the old folder, a program named after the old daemon's, and the
/// older name on a line that holds an allowed one.
#[test]
fn a_new_use_in_an_allowed_file_is_found() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = tmp.path();
    let plants = [
        (
            "crates/protocol/src/env.rs",
            "pub const NEW: &str = \"SMITHAGENTS_BRAND_NEW\";",
        ),
        (
            "crates/clients/desktop/model/src/workspaces.rs",
            "// the extra folder, ~/.smithagents/extra",
        ),
        (
            "crates/daemons/runtime/src/remote_ops.rs",
            "const HELPER: &str = \"smithagentsd-helper\";",
        ),
        (
            "docs/limits.md",
            "Singularity kept `~/.smithagents` until the data folder is moved.",
        ),
    ];
    let files = planted(root, &plants);
    let (found, stale) = findings(root, &files, ALLOWED);
    for (file, _) in plants {
        assert!(
            found
                .iter()
                .any(|line| line.starts_with(&format!("{file}:"))),
            "the new use in {file} was not found"
        );
    }
    assert!(stale.is_empty(), "{stale:?}");
}

/// Every allowed word, written once more in its file, is found: no entry
/// lets a second use through.
#[test]
fn every_allowed_word_written_once_more_is_found() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let every = ALLOWED
        .iter()
        .flat_map(|(file, words)| words.iter().map(move |(word, _)| (*file, *word)));
    for (n, (file, word)) in every.enumerate() {
        let root = tmp.path().join(n.to_string());
        let files = planted(&root, &[(file, word)]);
        let (found, _) = findings(&root, &files, ALLOWED);
        assert!(
            !found.is_empty(),
            "{word} written once more in {file} was not found"
        );
    }
}
