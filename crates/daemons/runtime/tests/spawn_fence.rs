//! Every program the daemon starts goes through the kernel's fence
//! (`helmsmith_kernel::process::{spawn, spawn_std}`), which keeps a terminal's PTY from
//! being made while a child starts and could inherit it.
//!
//! The guard reads the daemon's own code (the kernel, the protocol, the contracts, the
//! features' services, the agent, context and isolation providers, and the daemon) and finds
//! every start: `.spawn()` and `.output()` with no arguments, `spawn_command(`, and, in a
//! file whose code names `Command`, `.status()` at the start of a line (a command built over
//! several lines) or of a command's name (`cmd`, `command`); any other `.status()` is a
//! refusal's, an answer's or a service's. Test code is not read: a file of tests, and an item under `cfg(test)`
//! or `cfg(feature = "test-util")`. A start anywhere else fails the guard, unless `ALLOWED`
//! names its file, its words and how many times, with the reason it is safe.

use std::fs;
use std::path::{Path, PathBuf};

/// The starts that are not through the fence, by file, words and times, and why each is
/// safe.
const ALLOWED: &[(&str, &str, usize, &str)] = &[
    (
        "crates/kernel/src/process.rs",
        ".spawn()",
        2,
        "the fence itself",
    ),
    (
        "crates/features/terminals/service/src/session.rs",
        "spawn_command(",
        1,
        "a terminal's shell, under the fence's `starting`; it closes every descriptor past \
         its standard ones before its program runs",
    ),
    (
        "crates/daemons/runtime/src/remote_ops.rs",
        ".spawn()",
        4,
        "a remote subcommand of the daemon's program (status, stop, start), which ends \
         before any terminal could be made in its process",
    ),
    (
        "crates/daemons/runtime/src/remote_ops.rs",
        ".output()",
        2,
        "the same subcommands",
    ),
];

const STARTS: [&str; 4] = [".spawn()", ".output()", ".status()", "spawn_command("];

/// Whether `rel` is a source file of the daemon's own code.
fn is_daemon_source(rel: &str) -> bool {
    let daemon = [
        "crates/contracts/",
        "crates/daemons/",
        "crates/kernel/",
        "crates/protocol/",
        "crates/providers/agent/",
        "crates/providers/context/",
        "crates/providers/isolation/",
    ]
    .iter()
    .any(|root| rel.starts_with(root))
        || (rel.starts_with("crates/features/") && rel.contains("/service/"));
    let name = rel.rsplit('/').next().unwrap_or_default();
    daemon
        && rel.contains("/src/")
        && rel.ends_with(".rs")
        && !rel.contains("/tests/")
        && name != "tests.rs"
        && !name.ends_with("_tests.rs")
}

fn files_under(dir: &Path, into: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            files_under(&path, into);
        } else {
            into.push(path);
        }
    }
}

/// Whether the `.status()` of `line` is a command's.
fn starts_a_command(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with(".status()")
        || ["cmd", "command", "c"].iter().any(|name| {
            line.contains(&format!("{name}.status()")) && !line.contains("code.status()")
        })
}

/// Whether `line` puts the next item under test code alone.
fn is_test_only(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("#[cfg(test)]")
        || line.starts_with("#[cfg(all(test")
        || line.starts_with("#[cfg(any(test")
        || line.starts_with("#[cfg(feature = \"test-util\")]")
}

/// The lines of `text` that are not test code: each item under a test-only attribute is
/// left out, to the end of its braces, or of its line when it has none.
fn code_lines(text: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if !is_test_only(lines[at]) {
            kept.push((at + 1, lines[at]));
            at += 1;
            continue;
        }
        at += 1;
        while at < lines.len() && lines[at].trim_start().starts_with("#[") {
            at += 1;
        }
        let mut depth: i64 = 0;
        let mut opened = false;
        while at < lines.len() {
            let line = lines[at];
            for c in line.chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            at += 1;
            if (opened && depth <= 0) || (!opened && line.trim_end().ends_with(';')) {
                break;
            }
        }
    }
    kept
}

/// The modules declared under a test-only attribute in `text` (`mod name;`): their files are
/// test code.
fn test_modules(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    lines
        .windows(2)
        .filter(|two| is_test_only(two[0]))
        .filter_map(|two| {
            let item = two[1].trim();
            let item = item.strip_prefix("pub(crate) ").unwrap_or(item);
            let item = item.strip_prefix("pub ").unwrap_or(item);
            item.strip_prefix("mod ")?
                .strip_suffix(';')
                .map(str::to_owned)
        })
        .collect()
}

/// Every start in the daemon's code: `(file, words, line)`.
fn starts(root: &Path) -> (Vec<(String, &'static str, usize)>, usize) {
    let mut files = Vec::new();
    files_under(&root.join("crates"), &mut files);
    let mut tests: Vec<PathBuf> = Vec::new();
    for file in &files {
        if file.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(file).unwrap_or_default();
            let dir = file.parent().unwrap_or(root);
            for name in test_modules(&text) {
                tests.push(dir.join(format!("{name}.rs")));
                tests.push(dir.join(&name).join("mod.rs"));
            }
        }
    }
    let mut found = Vec::new();
    let mut read = 0;
    for file in &files {
        let rel = file
            .strip_prefix(root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !is_daemon_source(&rel) || tests.contains(file) {
            continue;
        }
        read += 1;
        let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{rel}: {e}"));
        let code = code_lines(&text);
        let commands = code.iter().any(|(_, line)| line.contains("Command"));
        for (number, line) in code {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for words in STARTS {
                if words == ".status()" && !(commands && starts_a_command(line)) {
                    continue;
                }
                for _ in line.matches(words) {
                    found.push((rel.clone(), words, number));
                }
            }
        }
    }
    (found, read)
}

#[test]
fn every_program_the_daemon_starts_goes_through_the_fence() {
    let root = helmsmith_test_support::repo_root();
    let (found, read) = starts(root);
    assert!(
        read > 300,
        "only {read} files of the daemon's code were read"
    );
    let mut wrong = Vec::new();
    for (file, words, line) in &found {
        if !ALLOWED.iter().any(|(f, w, _, _)| f == file && w == words) {
            wrong.push(format!("{file}:{line}: {words}"));
        }
    }
    for (file, words, times, _) in ALLOWED {
        let seen = found
            .iter()
            .filter(|(f, w, _)| f == file && w == words)
            .count();
        if seen != *times {
            wrong.push(format!(
                "{file}: {words} is written {seen} times, {times} allowed"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "a program started outside `helmsmith_kernel::process::spawn` (start it there, or \
         name it in ALLOWED with why it is safe):\n{}",
        wrong.join("\n")
    );
}

/// The control: the reader finds a start in code, and leaves one in test code out.
#[test]
fn the_guard_finds_a_start_and_skips_test_code() {
    let text = "fn go(c: &mut Command) {\n    c.spawn();\n}\n\
                #[cfg(test)]\nmod tests {\n    fn t() {\n        x.output();\n    }\n}\n\
                #[cfg(feature = \"test-util\")]\npub fn helper() -> u8 { y.status(); 1 }\n\
                fn after() { z.output(); }\n#[cfg(test)]\nmod more;\n";
    let code: Vec<&str> = code_lines(text).into_iter().map(|(_, l)| l).collect();
    let joined = code.join("\n");
    assert!(joined.contains("c.spawn()") && joined.contains("z.output()"));
    assert!(!joined.contains("x.output()") && !joined.contains("y.status()"));
    assert_eq!(test_modules(text), ["more"]);
    assert!(is_daemon_source(
        "crates/features/agents/service/src/agents.rs"
    ));
    assert!(!is_daemon_source("crates/features/agents/desktop/src/x.rs"));
    assert!(!is_daemon_source("crates/kernel/src/git/tests.rs"));
}
