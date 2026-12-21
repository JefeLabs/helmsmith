//! What the daemon and the app write in a home, beside what `Paths` names,
//! is the home's own too ([`helmsmith_protocol::daemon::home_entry`]), so a
//! move copies it: a name joined to a home anywhere in the product's code
//! (`crates/**/src`, test code left out) and not in the list fails here.
//! The old home's folder is shared with other tools, and a name not in the
//! list is left behind as theirs.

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

/// The paths joined to a home in `source`, each its first name and the name
/// after it, if any: `<…home>.join("<a>/<b>")` or
/// `<…home>.join("<a>").join("<b>")`, the home being `home`, `self.home`,
/// `app_home`, `home()`… The person's own home (`user_home`, a name
/// starting with `.`) and the sandbox tool's (`box_home`) are not a home of
/// ours.
fn joined_to_a_home(source: &str) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    for (at, _) in source.match_indices(JOIN) {
        let before = source[..at].trim_end();
        let before = before.strip_suffix("()").unwrap_or(before);
        let start = before
            .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
            .map_or(0, |i| i + 1);
        let receiver = &before[start..];
        let ours = receiver == "home"
            || (receiver.ends_with("_home") && !["user_home", "box_home"].contains(&receiver));
        let rest = &source[at + JOIN.len()..];
        let (name, after) = rest.split_once('"').unwrap_or((rest, ""));
        if !ours || name.starts_with('.') {
            continue;
        }
        let mut names = name.splitn(3, '/');
        let first = names.next().unwrap_or_default().to_owned();
        let part = names.next().map(str::to_owned).or_else(|| {
            after
                .strip_prefix(')')
                .map(str::trim_start)
                .and_then(|next| next.strip_prefix(JOIN))
                .and_then(|next| next.split('"').next())
                .map(str::to_owned)
        });
        found.push((first, part));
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
    let mut not_owned = Vec::new();
    let mut seen = 0;
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        let code = source
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or(&source);
        for (name, part) in joined_to_a_home(code) {
            seen += 1;
            if !is_owned(&name, part.as_deref()) {
                let file = file
                    .strip_prefix(&crates)
                    .map_or_else(|_| "a file".to_owned(), |file| file.display().to_string());
                not_owned.push(format!("{file}: {name}"));
            }
        }
    }
    assert!(seen > 20, "too few joins found: {seen}");
    assert!(not_owned.is_empty(), "not a home's own: {not_owned:?}");
}

/// The controls: what is a home's, and what is not.
#[test]
fn the_joins_are_read_with_their_parts() {
    let found = joined_to_a_home(
        "a.home.join(\"x\") app_home()\n .join(\"y/z\") home.join(\".local\") \
         box_home.join(\"w\") user_home.join(\"v\") tmp.join(\"u\") \
         home.join(\"logs\").join(\"agy\")",
    );
    let found: Vec<(&str, Option<&str>)> = found
        .iter()
        .map(|(name, part)| (name.as_str(), part.as_deref()))
        .collect();
    assert_eq!(
        found,
        [("x", None), ("y", Some("z")), ("logs", Some("agy"))]
    );
    assert!(is_owned("logs", Some("agy")));
    assert!(!is_owned("logs", Some("codex")));
    assert!(!is_owned("logs", None));
    assert!(is_owned("plugins", None));
    assert!(!is_owned("config", None));
}
