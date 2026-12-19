//! No test, build script or tool finds the repository by climbing from its
//! own crate's folder: a crate that moves deeper would break each such path.
//! They ask `repo_root()` (or a build script's or tool's own `repo_root`)
//! and join a path from the root instead.

use std::fs;
use std::path::{Path, PathBuf};

/// This file, whose sample lines would otherwise be listed.
const SELF: &str = "tools/test-support/tests/no_climbs.rs";

/// One statement of a source file: the line it starts on, its code with
/// every string literal left out, those literals with their lines, the
/// depth of braces it sits at, and the lowest depth the file went back to
/// since the statement before it started.
struct Statement {
    line: usize,
    code: String,
    strings: Vec<(usize, String)>,
    depth: usize,
    low: usize,
}

/// Splits Rust source into statements at `;`, `{` and `}`, outside string
/// and character literals and comments.
struct Lexer {
    chars: Vec<char>,
    at: usize,
    line: usize,
    depth: usize,
    low: usize,
    current: Option<Statement>,
    done: Vec<Statement>,
}

impl Lexer {
    fn new(text: &str) -> Self {
        Lexer {
            chars: text.chars().collect(),
            at: 0,
            line: 1,
            depth: 0,
            low: 0,
            current: None,
            done: Vec::new(),
        }
    }

    fn char_at(&self, at: usize) -> Option<char> {
        self.chars.get(at).copied()
    }

    fn statement(&mut self) -> &mut Statement {
        let (line, depth, low) = (self.line, self.depth, self.low);
        if self.current.is_none() {
            self.low = self.depth;
        }
        self.current.get_or_insert_with(|| Statement {
            line,
            code: String::new(),
            strings: Vec::new(),
            depth,
            low,
        })
    }

    /// Ends the statement at a `;`, `{` or `}` and follows the depth.
    fn end(&mut self, c: char) {
        self.flush();
        match c {
            '{' => self.depth += 1,
            '}' => {
                self.depth = self.depth.saturating_sub(1);
                self.low = self.low.min(self.depth);
            }
            _ => {}
        }
        self.skip(1);
    }

    fn flush(&mut self) {
        if let Some(statement) = self.current.take() {
            self.done.push(statement);
        }
    }

    /// Moves past `count` characters, counting the lines they end.
    fn skip(&mut self, count: usize) {
        let end = (self.at + count).min(self.chars.len());
        self.line += self.chars[self.at..end]
            .iter()
            .filter(|c| **c == '\n')
            .count();
        self.at = end;
    }

    /// Moves to just past the next `end` (or to the end of the text).
    fn skip_past(&mut self, end: &str) {
        let end: Vec<char> = end.chars().collect();
        let found = (self.at..self.chars.len())
            .find(|i| self.chars[*i..].starts_with(&end))
            .map_or(self.chars.len(), |i| i + end.len());
        self.skip(found - self.at);
    }

    fn follows_a_name(&self) -> bool {
        self.at > 0
            && self
                .char_at(self.at - 1)
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    }

    /// The opening of a raw string at `at` (`r"`, `r#"`, `br"`): how many
    /// characters it takes and how many `#` close it.
    fn raw_opening(&self) -> Option<(usize, usize)> {
        if self.follows_a_name() {
            return None;
        }
        let mut i = self.at;
        if self.char_at(i) == Some('b') {
            i += 1;
        }
        if self.char_at(i) != Some('r') {
            return None;
        }
        i += 1;
        let hashes = (i..).take_while(|j| self.char_at(*j) == Some('#')).count();
        (self.char_at(i + hashes) == Some('"')).then_some((i + hashes + 1 - self.at, hashes))
    }

    fn raw_string(&mut self, opening: usize, hashes: usize) {
        let line = self.line;
        self.statement();
        self.skip(opening);
        let close = format!("\"{}", "#".repeat(hashes));
        let start = self.at;
        self.skip_past(&close);
        let end = self.at.saturating_sub(close.len()).max(start);
        let text: String = self.chars[start..end].iter().collect();
        self.statement().strings.push((line, text));
    }

    fn string(&mut self, opening: usize) {
        let line = self.line;
        self.statement();
        self.skip(opening);
        let mut text = String::new();
        while let Some(c) = self.char_at(self.at) {
            match c {
                '"' => break,
                '\\' => {
                    text.extend(self.chars[self.at..(self.at + 2).min(self.chars.len())].iter());
                    self.skip(2);
                }
                _ => {
                    text.push(c);
                    self.skip(1);
                }
            }
        }
        self.skip(1);
        self.statement().strings.push((line, text));
    }

    /// A character literal is passed over; a lifetime's `'` is code.
    fn quote(&mut self) {
        if self.char_at(self.at + 1) == Some('\\') {
            // Past the opening quote, the backslash and the escaped character
            // (itself a quote in `'\''`), then to the closing quote.
            self.at += 3;
            self.skip_past("'");
        } else if self.char_at(self.at + 2) == Some('\'') {
            self.skip(3);
        } else {
            self.statement().code.push('\'');
            self.skip(1);
        }
    }

    fn step(&mut self, c: char) {
        if matches!(c, 'r' | 'b') {
            if let Some((opening, hashes)) = self.raw_opening() {
                self.raw_string(opening, hashes);
                return;
            }
        }
        let next = self.char_at(self.at + 1);
        match (c, next) {
            ('/', Some('/')) => self.skip_past("\n"),
            ('/', Some('*')) => self.skip_past("*/"),
            ('"', _) => self.string(1),
            ('b', Some('"')) if !self.follows_a_name() => self.string(2),
            ('\'', _) => self.quote(),
            (';' | '{' | '}', _) => self.end(c),
            _ if c.is_whitespace() => {
                if let Some(statement) = self.current.as_mut() {
                    statement.code.push(' ');
                }
                self.skip(1);
            }
            _ => {
                self.statement().code.push(c);
                self.skip(1);
            }
        }
    }

    fn statements(mut self) -> Vec<Statement> {
        while let Some(c) = self.char_at(self.at) {
            self.step(c);
        }
        self.flush();
        self.done
    }
}

/// The names in `code` (identifiers and keywords), in order.
fn names(code: &str) -> Vec<&str> {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|name| !name.is_empty())
        .collect()
}

/// The variables a `let` (or `if let`) binds: the lower-case names between
/// `let` and the first `=`.
fn bound(code: &str) -> Vec<String> {
    let Some((_, after)) = code.split_once("let ") else {
        return Vec::new();
    };
    let pattern = after.split('=').next().unwrap_or("");
    names(pattern)
        .into_iter()
        .filter(|name| *name != "mut" && *name != "ref")
        .filter(|name| name.starts_with(|c: char| c.is_lowercase() || c == '_'))
        .map(str::to_owned)
        .collect()
}

/// The lines of `text` that climb from the crate's own folder: in a
/// statement that starts from `CARGO_MANIFEST_DIR` (or from a variable an
/// earlier such statement of the same block bound, like `manifest`), an
/// `ancestors().nth(`, two parent steps, one parent step followed by a
/// `join` (into a sibling crate), or a string with a `..` segment.
/// `include_str!` and `include_bytes!` are left out: the compiler names them
/// when a move breaks them.
///
/// The check reads one statement at a time, so two kinds of climb are not
/// found: one made in steps across statements (`let up = manifest.parent()?;`
/// then `up.parent()` in the next), and a list of `..` paths that another
/// statement joins to the crate's folder later.
fn climbs_in(text: &str) -> Vec<usize> {
    // Each rooted variable with the depth of the block that bound it.
    let mut rooted: Vec<(String, usize)> = Vec::new();
    let mut lines = Vec::new();
    for statement in Lexer::new(text).statements() {
        rooted.retain(|(_, depth)| *depth <= statement.low);
        let flat: String = statement.code.split_whitespace().collect();
        if flat.contains("include_str!") || flat.contains("include_bytes!") {
            continue;
        }
        let from_manifest = statement
            .strings
            .iter()
            .any(|(_, s)| s == "CARGO_MANIFEST_DIR")
            || names(&statement.code)
                .iter()
                .any(|name| rooted.iter().any(|(r, _)| r == name));
        if !from_manifest {
            continue;
        }
        rooted.extend(
            bound(&statement.code)
                .into_iter()
                .map(|name| (name, statement.depth)),
        );
        let steps: Vec<usize> = flat
            .match_indices(".parent()")
            .chain(flat.match_indices("Path::parent"))
            .map(|(at, _)| at)
            .collect();
        let joined_after_a_step = steps
            .iter()
            .min()
            .is_some_and(|first| flat[*first..].contains(".join("));
        if flat.contains("ancestors().nth(") || steps.len() >= 2 || joined_after_a_step {
            lines.push(statement.line);
        }
        lines.extend(
            statement
                .strings
                .iter()
                .filter(|(_, s)| s.split('/').any(|part| part == ".."))
                .map(|(line, _)| *line),
        );
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

fn rust_files(dir: &Path, into: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => panic!("a folder of the repository could not be read: {e}"),
    };
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("a folder of the repository could not be read: {e}"))
            .path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() && name != "target" && name != "node_modules" {
            rust_files(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

/// Every climbing line under `crates`, `tools` and `plugins` of `root`, as
/// `<path from the root>:<line>`.
fn climbs(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for top in ["crates", "tools", "plugins"] {
        rust_files(&root.join(top), &mut files);
    }
    assert!(files.len() > 100, "the sources were not found");
    let mut found = Vec::new();
    for file in files {
        let relative = file.strip_prefix(root).unwrap_or(&file);
        let relative = relative.to_string_lossy();
        if relative == SELF {
            continue;
        }
        let text = fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("{relative} could not be read: {e}"));
        found.extend(
            climbs_in(&text)
                .into_iter()
                .map(|line| format!("{relative}:{line}")),
        );
    }
    found.sort();
    found
}

#[test]
fn repo_root_holds_the_cargo_lock_and_the_workspace_manifest() {
    let root = helmsmith_test_support::repo_root();
    assert!(root.join("Cargo.lock").is_file());
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("[workspace]"));
}

#[test]
fn no_test_or_tool_climbs_to_the_repository() {
    let found = climbs(helmsmith_test_support::repo_root());
    assert!(
        found.is_empty(),
        "these lines climb to the repository; use repo_root(): {found:#?}"
    );
}

#[test]
fn a_climb_to_a_sibling_crate_is_found() {
    let sample = r#"const X: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x");"#;
    assert_eq!(climbs_in(sample), [1]);
}

#[test]
fn one_parent_step_then_a_join_is_a_climb() {
    let sample =
        r#"let p = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("server");"#;
    assert_eq!(climbs_in(sample), [1]);
}

#[test]
fn an_escaped_quote_character_hides_no_string_after_it() {
    let sample = r#"let q = ['\'','"']; let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../x");"#;
    assert_eq!(climbs_in(sample), [1]);
}

#[test]
fn each_way_of_climbing_is_found() {
    let sample = r##"
const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x");
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}
fn tool() -> PathBuf {
    let tool = Path::new(env!("CARGO_MANIFEST_DIR"));
    tool.parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}
fn tokens() -> PathBuf {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    manifest.join("../../design/tokens")
}
fn fixture(name: &str) -> String {
    format!(
        "{}/../server/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    )
}
"##;
    assert_eq!(climbs_in(sample), [2, 4, 12, 19, 23]);
}

#[test]
fn test_data_and_other_paths_are_not_climbs() {
    let sample = r##"
fn data() {
    let bad = ["../../etc/passwd", "a/../b", ".."];
    symlink("../../..", b.join("plugins/a/up")).unwrap();
    let feedback_dir = own.parent().and_then(Path::parent).unwrap_or(own);
    let typed = include_str!(
        "../../contracts/plugin-protocol/tests/fixtures/typed.toml"
    );
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let lifetime: &'static str = "'";
    let quote = '"';
    let root = helmsmith_test_support::repo_root().join("crates/server/tests/fixtures");
    // Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    path
}
fn icons() {
    let path = dir.join(manifest.icon);
    for path in ["../outside.svg", "icons/../../outside.svg"] {
        check(path);
    }
}
"##;
    assert_eq!(climbs_in(sample), Vec::<usize>::new());
}
