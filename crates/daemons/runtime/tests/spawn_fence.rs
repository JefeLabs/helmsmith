//! Every program the daemon starts goes through the kernel's fence
//! (`helmsmith_kernel::process::{spawn, spawn_std}`), which keeps a terminal's PTY from
//! being made while a child starts and could inherit it.
//!
//! The guard reads the code of every crate of this repository the daemon links (as
//! `cargo metadata` resolves `helmsmith-runtime`'s normal dependencies, so a crate the daemon
//! comes to link is read from then on) and finds every start in it:
//! - `.spawn()`, `.output()`, `.exec()`, `Command::spawn(` and `spawn_command(`;
//! - `fork(`, `vfork(`, `posix_spawn` and `execv` as words of their own;
//! - and `.status()` anywhere in a file whose code names `Command`.
//!
//! Comments, strings and characters are read as blanks, and test code is not read: a file
//! of tests, and an item under `cfg(test)`, `cfg(any(test, ..))`, `cfg(all(test, ..))` or
//! `cfg(feature = "test-util")`, with the module files such an item declares. A start
//! anywhere else fails the guard, unless `ALLOWED` names its file, its words and how many
//! times, with the reason it is not a start or is safe.

use std::fs;
use std::path::{Path, PathBuf};

/// What the guard finds that is not a start through the fence, by file, words and times,
/// and why each is safe.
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
    (
        "crates/features/feedback/service/src/lib.rs",
        ".status()",
        1,
        "an error's HTTP status",
    ),
    (
        "crates/features/programs/service/src/lib.rs",
        ".status()",
        4,
        "the programs service's own status",
    ),
    (
        "crates/features/secrets/service/src/lib.rs",
        ".status()",
        1,
        "a secrets file's status",
    ),
];

/// The words of a start, found wherever they are written.
const STARTS: [&str; 5] = [
    ".spawn()",
    ".output()",
    ".exec()",
    "Command::spawn(",
    "spawn_command(",
];
/// The words of a start, found only as words of their own (`fork(`, not `vfork(` or
/// `a_fork(`).
const WORD_STARTS: [&str; 4] = ["fork(", "vfork(", "posix_spawn", "execv"];
/// Found only in a file whose code names `Command`: elsewhere it is a refusal's, an
/// answer's or a service's.
const COMMAND_STATUS: &str = ".status()";

/// The folders, from `root`, of this repository's crates that the daemon links: the
/// daemon's own crate and every crate its normal dependencies reach, with the features a
/// build of the daemon turns on, as `cargo tree` resolves them (`cargo metadata` would add
/// what the tests' features turn on).
fn linked_crates(root: &Path) -> Vec<String> {
    linked_packages(root)
        .into_iter()
        .map(|(_, folder)| folder)
        .collect()
}

/// [`linked_crates`], each with its package's name.
fn linked_packages(root: &Path) -> Vec<(String, String)> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["tree", "-p", "helmsmith-runtime", "--edges", "normal"])
        .args(["--prefix", "none", "--format", "{p}", "--offline"])
        .current_dir(root)
        .output()
        .unwrap_or_else(|e| panic!("cargo tree did not start: {e}"));
    assert!(out.status.success(), "cargo tree failed");
    let root = format!("{}/", root.to_string_lossy().replace('\\', "/"));
    let mut crates: Vec<(String, String)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let name = line.split(' ').next()?.to_owned();
            // `name v0.1.0 (/path/to/crate)` for a crate of a path; `(*)` marks one seen.
            let folder = line
                .split_once(" (")?
                .1
                .split(')')
                .next()?
                .replace('\\', "/");
            let rel = folder.strip_prefix(&root)?;
            Some((name, format!("{rel}/")))
        })
        .collect();
    crates.sort();
    crates.dedup();
    crates
}

/// Whether `rel` is a crate's source file and not a file of tests.
fn is_source(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or_default();
    rel.contains("/src/")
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

/// `text` with every comment, string and character read as blanks, its lines kept: what is
/// left is code.
fn masked(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        if c == '/' && next == Some('/') {
            while at < chars.len() && chars[at] != '\n' {
                out.push(' ');
                at += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while at < chars.len() {
                if chars[at] == '/' && chars.get(at + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    at += 2;
                } else if chars[at] == '*' && chars.get(at + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    at += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[at]));
                    at += 1;
                }
            }
        } else if c == 'r'
            && matches!(next, Some('"' | '#'))
            && !is_word(chars.get(at.wrapping_sub(1)))
        {
            // A raw string: `r"..."` or `r#"..."#`.
            let mut hashes = 0;
            let mut look = at + 1;
            while chars.get(look) == Some(&'#') {
                hashes += 1;
                look += 1;
            }
            if chars.get(look) != Some(&'"') {
                out.push(c);
                at += 1;
                continue;
            }
            let end: String = std::iter::once('"')
                .chain("#".repeat(hashes).chars())
                .collect();
            let rest: String = chars[look + 1..].iter().collect();
            let length = rest.find(&end).map_or(rest.len(), |i| i + end.len());
            let taken = look + 1 - at + rest[..length].chars().count();
            for k in 0..taken {
                out.push(blank(chars[at + k]));
            }
            at += taken;
        } else if c == '"' {
            out.push(' ');
            at += 1;
            while at < chars.len() && chars[at] != '"' {
                if chars[at] == '\\' {
                    out.push(' ');
                    at += 1;
                }
                if at < chars.len() {
                    out.push(blank(chars[at]));
                    at += 1;
                }
            }
            out.push(' ');
            at += 1;
        } else if c == '\'' {
            // A character, `'x'` or `'\n'`; else a lifetime, left as it is.
            let close = if next == Some('\\') {
                (at + 3..(at + 12).min(chars.len())).find(|&i| chars[i] == '\'')
            } else {
                (chars.get(at + 2) == Some(&'\'')).then_some(at + 2)
            };
            match close {
                Some(close) => {
                    for _ in at..=close {
                        out.push(' ');
                    }
                    at = close + 1;
                }
                None => {
                    out.push(c);
                    at += 1;
                }
            }
        } else {
            out.push(c);
            at += 1;
        }
    }
    out
}

fn is_word(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || *c == '_')
}

/// Whether `line` puts the next item under test code alone.
fn is_test_only(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("#[cfg(test)]")
        || line.starts_with("#[cfg(all(test")
        || line.starts_with("#[cfg(any(test")
        || line.starts_with("#[cfg(feature = \"test-util\")]")
}

/// The lines of masked `code` that are not test code: each item under a test-only attribute
/// (read in `text`, whose `code` it is) is left out, to the end of its braces, or of its line
/// when it has none.
fn code_lines<'c>(text: &str, code: &'c str) -> Vec<(usize, &'c str)> {
    let written: Vec<&str> = text.lines().collect();
    let lines: Vec<&str> = code.lines().collect();
    let mut kept = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if !written.get(at).is_some_and(|line| is_test_only(line)) {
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

/// The files of the modules `file` declares under a test-only attribute (`mod name;`), as
/// Rust finds them: beside a `lib.rs`, `main.rs` or `mod.rs`, else in the folder named after
/// the file.
fn test_module_files(file: &Path, text: &str) -> Vec<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new(""));
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let base = if matches!(stem, "lib" | "main" | "mod") {
        dir.to_path_buf()
    } else {
        dir.join(stem)
    };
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
        .flat_map(|name| {
            [
                base.join(format!("{name}.rs")),
                base.join(&name).join("mod.rs"),
            ]
        })
        .collect()
}

/// Every start in `line` of code: its words, once for each time.
fn starts_in(line: &str, commands: bool) -> Vec<&'static str> {
    let mut found = Vec::new();
    for words in STARTS {
        found.extend(line.matches(words).map(|_| words));
    }
    for words in WORD_STARTS {
        for (at, _) in line.match_indices(words) {
            if !is_word(line[..at].chars().last().as_ref()) {
                found.push(words);
            }
        }
    }
    if commands {
        found.extend(line.matches(COMMAND_STATUS).map(|_| COMMAND_STATUS));
    }
    found
}

/// Every start in the daemon's code under `root`: `(file, words, line)`; and how many files
/// were read.
fn starts(
    root: &Path,
    is_read: impl Fn(&str) -> bool,
) -> (Vec<(String, &'static str, usize)>, usize) {
    let mut files = Vec::new();
    files_under(&root.join("crates"), &mut files);
    files.retain(|file| file.extension().is_some_and(|e| e == "rs"));
    let codes: Vec<(PathBuf, String, String)> = files
        .into_iter()
        .map(|file| {
            let text = fs::read_to_string(&file).unwrap_or_default();
            let code = masked(&text);
            (file, text, code)
        })
        .collect();
    let tests: Vec<PathBuf> = codes
        .iter()
        .flat_map(|(file, text, _)| test_module_files(file, text))
        .collect();
    let mut found = Vec::new();
    let mut read = 0;
    for (file, text, code) in &codes {
        let rel = file
            .strip_prefix(root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !is_read(&rel) || tests.contains(file) {
            continue;
        }
        read += 1;
        let lines = code_lines(text, code);
        let commands = lines.iter().any(|(_, line)| line.contains("Command"));
        for (number, line) in lines {
            for words in starts_in(line, commands) {
                found.push((rel.clone(), words, number));
            }
        }
    }
    (found, read)
}

/// What `found` holds that `ALLOWED` does not allow, and each allowed count not met.
fn refused(found: &[(String, &'static str, usize)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for (file, words, line) in found {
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
    wrong
}

#[test]
fn every_program_the_daemon_starts_goes_through_the_fence() {
    let root = helmsmith_test_support::repo_root();
    let crates = linked_crates(root);
    let read_it = |rel: &str| is_source(rel) && crates.iter().any(|c| rel.starts_with(c.as_str()));
    let (found, read) = starts(root, read_it);
    assert!(
        read > 300,
        "only {read} files of the daemon's code were read"
    );
    let wrong = refused(&found);
    assert!(
        wrong.is_empty(),
        "a program started outside `helmsmith_kernel::process::spawn` (start it there, or \
         name it in ALLOWED with why it is safe):\n{}",
        wrong.join("\n")
    );
}

/// The control: the reader finds each form of a start in code, and leaves out comments,
/// strings, characters and test code.
#[test]
fn the_guard_finds_every_start_and_skips_what_is_not_code() {
    let text = "use std::process::Command;\n\
        fn go(c: &mut Command) {\n    c.spawn();\n}\n\
        fn one_line() { let _ = Command::new(\"x\").arg(\"y\").status(); }\n\
        fn other() { probe.status(); Command::spawn(&mut c); x.exec(); }\n\
        fn raw() { unsafe { libc::fork(); nix::unistd::vfork(); posix_spawn(); execvp(); } }\n\
        fn not_these() { a_fork(); work.spawn_fork(); }\n\
        // c.spawn() in a comment\n\
        fn quoted() { let _ = \"c.output()\"; let _ = r#\"c.spawn()\"#; let brace = '{'; }\n\
        #[cfg(test)]\nmod tests {\n    fn t() {\n        let b = '}';\n        x.output();\n    }\n}\n\
        #[cfg(feature = \"test-util\")]\npub fn helper() -> u8 { y.output(); 1 }\n\
        fn after() { z.output(); }\n";
    let code = masked(text);
    let lines = code_lines(text, &code);
    let commands = lines.iter().any(|(_, line)| line.contains("Command"));
    let mut found: Vec<&str> = lines
        .iter()
        .flat_map(|(_, line)| starts_in(line, commands))
        .collect();
    found.sort_unstable();
    let mut want = vec![
        ".spawn()",
        ".status()",
        ".status()",
        "Command::spawn(",
        ".exec()",
        "fork(",
        "vfork(",
        "posix_spawn",
        "execv",
        ".output()",
    ];
    want.sort_unstable();
    assert_eq!(found, want);
    assert!(is_source("crates/features/agents/service/src/agents.rs"));
    assert!(!is_source("crates/kernel/src/git/tests.rs"));
    assert!(!is_source("crates/kernel/tests/home_entries.rs"));
}

/// The crates read are the daemon's, as cargo links it, and none of the app's. They are named
/// by their packages: another crate's folder named here would be a read of it.
#[test]
fn the_crates_read_are_those_the_daemon_links() {
    let linked = linked_packages(helmsmith_test_support::repo_root());
    let is_read = |name: &str| linked.iter().any(|(read, _)| read == name);
    for name in [
        "helmsmith-runtime",
        "helmsmith-kernel",
        "helmsmith-terminals-service",
        "helmsmith-isolation-strands-box",
    ] {
        assert!(is_read(name), "{name} is not read");
    }
    for name in [
        "helmsmith-client",
        "helmsmith-desktop-app",
        "helmsmith-test-support",
    ] {
        assert!(!is_read(name), "{name} is read");
    }
}

/// A module a file declares under `cfg(test)` is found where Rust finds it.
#[test]
fn a_test_module_is_found_where_rust_finds_it() {
    let declared = "#[cfg(test)]\nmod check;\n";
    let beside = test_module_files(Path::new("/r/src/engine/mod.rs"), declared);
    assert_eq!(beside[0], Path::new("/r/src/engine/check.rs"));
    let under = test_module_files(Path::new("/r/src/engine.rs"), declared);
    assert_eq!(under[0], Path::new("/r/src/engine/check.rs"));
    let lib = test_module_files(Path::new("/r/src/lib.rs"), declared);
    assert_eq!(lib[0], Path::new("/r/src/check.rs"));
    let file = test_module_files(Path::new("/r/src/run.rs"), declared);
    assert_eq!(file[0], Path::new("/r/src/run/check.rs"));
}
