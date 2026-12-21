//! What the daemon and the app write in a home, beside what `Paths` names,
//! is the home's own too ([`helmsmith_protocol::daemon::home_entry`]), so a
//! move copies it: a name joined to a home anywhere in the product's code
//! (`crates/**/src`, test code left out), written out or through a string
//! constant, and not in the list fails here.
//! The old home's folder is shared with other tools, and a name not in the
//! list is left behind as theirs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use helmsmith_protocol::daemon::{home_entry, HomeEntry};

/// What follows a home in a join: `.join("`.
const JOIN: &str = ".join(\"";

/// Whether `name`, joined to a home, and `part`, the name joined after it,
/// if any, are the home's own: the whole entry, or one of the parts of a
/// folder only part of which is.
fn is_owned(name: &str, part: Option<&str>) -> bool {
    match home_entry(name) {
        None => false,
        // What the home's database names is decided as the home is moved.
        Some(HomeEntry::Whole | HomeEntry::Named) => true,
        Some(HomeEntry::Only(parts)) => part.is_some_and(|part| parts.contains(&part)),
    }
}

/// What a home is joined with: a name written out, or a constant's name.
#[derive(Debug, PartialEq, Eq)]
enum Joined {
    /// `.join("<name>")`.
    Written(String),
    /// `.join(<NAME>)` or `.join(<path>::<NAME>)`: the constant's own name.
    Constant(String),
}

/// The string constants of `source`: `const NAME: &str = "value";`, `pub`
/// or not, and `const NAME: &str = OTHER;` where `OTHER` is one of them.
fn constants_of(source: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let mut aliases = Vec::new();
    for (at, _) in source.match_indices("const ") {
        let rest = &source[at + "const ".len()..];
        let Some((name, rest)) = rest.split_once(':') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("&str") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let name = name.trim().to_owned();
        let rest = rest.trim_start();
        if let Some(rest) = rest.strip_prefix('"') {
            if let Some((value, _)) = rest.split_once('"') {
                found.insert(name, value.to_owned());
            }
        } else if let Some((other, _)) = rest.split_once(';') {
            aliases.push((name, other.trim().to_owned()));
        }
    }
    for (name, other) in aliases {
        if let Some(value) = found.get(&other).cloned() {
            found.insert(name, value);
        }
    }
    found
}

/// The paths joined to a home in `source`, each its first name and the name
/// written after it, if any: `<…home>.join("<a>/<b>")`,
/// `<…home>.join("<a>").join("<b>")` or `<…home>.join(<A>)`, the home being
/// `home`, `self.home`, `app_home`, `home()`… The person's own home
/// (`user_home`, a name starting with `.`) and the sandbox tool's
/// (`box_home`) are not a home of ours.
fn joined_to_a_home(source: &str) -> Vec<(Joined, Option<String>)> {
    const JOIN_ANY: &str = ".join(";
    let mut found = Vec::new();
    for (at, _) in source.match_indices(JOIN_ANY) {
        let before = source[..at].trim_end();
        let before = before.strip_suffix("()").unwrap_or(before);
        let start = before
            .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
            .map_or(0, |i| i + 1);
        let receiver = &before[start..];
        let ours = receiver == "home"
            || (receiver.ends_with("_home") && !["user_home", "box_home"].contains(&receiver));
        if !ours {
            continue;
        }
        let rest = &source[at + JOIN_ANY.len()..];
        let (joined, after) = if let Some(rest) = rest.strip_prefix('"') {
            let (name, after) = rest.split_once('"').unwrap_or((rest, ""));
            if name.starts_with('.') {
                continue;
            }
            let mut names = name.splitn(3, '/');
            let first = names.next().unwrap_or_default().to_owned();
            let part = names.next().map(str::to_owned);
            (Joined::Written(first), (part, after))
        } else {
            let argument = rest.split(')').next().unwrap_or(rest);
            let name = argument.trim().rsplit("::").next().unwrap_or_default();
            let constant = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            if !constant {
                continue;
            }
            // The text after the argument's own `)`.
            let after = &rest[argument.len()..];
            (Joined::Constant(name.to_owned()), (None, after))
        };
        let (part, after) = after;
        let part = part.or_else(|| {
            after
                .strip_prefix(')')
                .map(str::trim_start)
                .and_then(|next| next.strip_prefix(JOIN))
                .and_then(|next| next.split('"').next())
                .map(str::to_owned)
        });
        found.push((joined, part));
    }
    found
}

/// The Rust files under each `src` folder of `dir`, but test files.
fn source_files(dir: &Path, in_src: bool, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() && name != "target" && name != "tests" {
            source_files(&path, in_src || name == "src", found);
        } else if in_src && path.extension().is_some_and(|ext| ext == "rs") {
            let name = name.to_string_lossy();
            if name != "tests.rs" && !name.ends_with("_tests.rs") {
                found.push(path);
            }
        }
    }
}

#[test]
fn every_name_joined_to_a_home_is_the_home_s_own() {
    let crates = helmsmith_test_support::repo_root().join("crates");
    let mut files = Vec::new();
    source_files(&crates, false, &mut files);
    assert!(files.len() > 100, "the product's code was not found");
    let sources: Vec<(&PathBuf, String)> = files
        .iter()
        .map(|file| (file, std::fs::read_to_string(file).unwrap()))
        .collect();
    // A constant is read from its own file first, then from any file: a
    // name defined with two values elsewhere cannot be read.
    let mut everywhere: HashMap<String, Option<String>> = HashMap::new();
    for (_, source) in &sources {
        for (name, value) in constants_of(source) {
            everywhere
                .entry(name)
                .and_modify(|known| {
                    if known.as_ref() != Some(&value) {
                        *known = None;
                    }
                })
                .or_insert(Some(value));
        }
    }
    let mut not_owned = Vec::new();
    let mut seen = 0;
    let mut constants = 0;
    for (file, source) in &sources {
        let code = source
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or(source);
        let own = constants_of(source);
        for (joined, part) in joined_to_a_home(code) {
            seen += 1;
            let name = match &joined {
                Joined::Written(name) => Some(name.clone()),
                Joined::Constant(constant) => {
                    constants += 1;
                    own.get(constant)
                        .cloned()
                        .or_else(|| everywhere.get(constant).cloned().flatten())
                }
            };
            if !name.is_some_and(|name| is_owned(&name, part.as_deref())) {
                let file = file
                    .strip_prefix(&crates)
                    .map_or_else(|_| "a file".to_owned(), |file| file.display().to_string());
                not_owned.push(format!("{file}: {joined:?}"));
            }
        }
    }
    assert!(seen > 20, "too few joins found: {seen}");
    assert!(constants > 10, "too few constants joined: {constants}");
    assert!(not_owned.is_empty(), "not a home's own: {not_owned:?}");
}

/// The controls: what is a home's, and what is not.
#[test]
fn the_joins_are_read_with_their_parts() {
    let found = joined_to_a_home(
        "a.home.join(\"x\") app_home()\n .join(\"y/z\") home.join(\".local\") \
         box_home.join(\"w\") user_home.join(\"v\") tmp.join(\"u\") \
         home.join(\"logs\").join(\"agy\") paths.home.join(FOLDER) \
         home.join(daemon::MOVED_TO) user_home.join(OTHER) home.join(name) \
         self.home.join(LOGS).join(\"agy\")",
    );
    let written = |name: &str| Joined::Written(name.to_owned());
    let constant = |name: &str| Joined::Constant(name.to_owned());
    assert_eq!(
        found,
        [
            (written("x"), None),
            (written("y"), Some("z".to_owned())),
            (written("logs"), Some("agy".to_owned())),
            (constant("FOLDER"), None),
            (constant("MOVED_TO"), None),
            (constant("LOGS"), Some("agy".to_owned())),
        ]
    );
    let constants = constants_of(
        "pub const A: &str = \"a-folder\";\nconst B : &str= \"b\"; const N: usize = 3;\n\
         const C: &str = A;",
    );
    assert_eq!(constants.get("C").map(String::as_str), Some("a-folder"));
    assert_eq!(constants.get("A").map(String::as_str), Some("a-folder"));
    assert_eq!(constants.get("B").map(String::as_str), Some("b"));
    assert_eq!(constants.get("N"), None);
    assert!(is_owned("logs", Some("agy")));
    assert!(!is_owned("logs", Some("codex")));
    assert!(!is_owned("logs", None));
    assert!(is_owned("plugins", None));
    assert!(!is_owned("config", None));
}
