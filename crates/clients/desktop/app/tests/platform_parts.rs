//! The real screen capturer and the system's file dialog reach a shell only
//! through the app's `main`: no test names what makes them, neither a test
//! file nor a `#[cfg(test)]` module in a crate's sources, so no shell a test
//! opens can capture the screen or open the dialog.

use std::path::{Path, PathBuf};

/// What makes the platform's parts, which only `main` may name.
const PLATFORM: [&str; 3] = ["with_platform", "XcapCapturer", "native_file_picker"];

/// Every `.rs` file under `dir`, at any depth.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("could not read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("an entry of {}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Every `.rs` file under each `src` folder below `dir`, at any depth.
fn source_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("could not read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("an entry of {}: {e}", dir.display()))
            .path();
        if !path.is_dir() || path.file_name().is_some_and(|name| name == "target") {
            continue;
        }
        if path.file_name().is_some_and(|name| name == "src") {
            rust_files(&path, found);
        } else {
            source_files(&path, found);
        }
    }
}

/// Every crate's folder under `dir`, at any depth: a folder that holds a
/// `Cargo.toml`, whose own folders are not searched further. Build output
/// and hidden folders are left out.
fn crate_dirs(dir: &Path, found: &mut Vec<PathBuf>) {
    if dir.join("Cargo.toml").is_file() {
        found.push(dir.to_path_buf());
        return;
    }
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("could not read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("an entry of {}: {e}", dir.display()))
            .path();
        let skipped = path
            .file_name()
            .is_some_and(|name| name == "target" || name.to_string_lossy().starts_with('.'));
        if path.is_dir() && !skipped {
            crate_dirs(&path, found);
        }
    }
}

/// The `#[cfg(test)]` modules of the source file `file`: the text of each
/// written inline (from its attribute to its closing brace), and the files
/// of those kept in a file of their own (`mod tests;`).
fn test_modules(file: &Path, text: &str) -> (Vec<String>, Vec<PathBuf>) {
    let (mut inline, mut own) = (Vec::new(), Vec::new());
    // A module `m` of `a/b.rs` is in `a/b/m.rs`; of `a/mod.rs` or `a/lib.rs`, in `a/m.rs`.
    let stem = file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let dir = file.parent().unwrap_or_else(|| Path::new("."));
    let dir = if ["mod", "lib", "main"].contains(&stem) {
        dir.to_path_buf()
    } else {
        dir.join(stem)
    };
    // Text inside a test module already read is not read again: a test may
    // hold code in its strings.
    let mut read_to = 0;
    for (at, _) in text.match_indices("#[cfg(test)]") {
        if at < read_to {
            continue;
        }
        // An attribute starts its line: one in a comment is no code.
        let line = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
        if !line.trim().is_empty() {
            continue;
        }
        let rest = text[at + "#[cfg(test)]".len()..].trim_start();
        let rest = rest
            .strip_prefix("pub(crate) ")
            .or_else(|| rest.strip_prefix("pub(super) "))
            .or_else(|| rest.strip_prefix("pub "))
            .unwrap_or(rest);
        let Some(rest) = rest.strip_prefix("mod ") else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let after = rest[name.len()..].trim_start();
        if after.starts_with(';') {
            let path = [
                dir.join(format!("{name}.rs")),
                dir.join(&name).join("mod.rs"),
            ]
            .into_iter()
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("the test module {name} of {} is found", file.display()));
            own.push(path);
        } else if after.starts_with('{') {
            let start = text.len() - after.len();
            let mut depth = 0usize;
            let mut end = text.len();
            for (i, c) in text[start..].char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = start + i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            inline.push(text[at..end].to_owned());
            read_to = end;
        }
    }
    (inline, own)
}

#[test]
fn no_test_module_in_a_crate_s_sources_names_what_makes_the_platform_s_parts() {
    let root = helmsmith_test_support::repo_root();
    let mut sources = Vec::new();
    for folder in ["crates", "tools"] {
        source_files(&root.join(folder), &mut sources);
    }
    let mut named = Vec::new();
    let mut modules = 0usize;
    for file in &sources {
        let text = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("could not read {}: {e}", file.display()));
        let (inline, own) = test_modules(file, &text);
        modules += inline.len() + own.len();
        let own: Vec<String> = own
            .iter()
            .map(|path| {
                std::fs::read_to_string(path)
                    .unwrap_or_else(|e| panic!("could not read {}: {e}", path.display()))
            })
            .collect();
        for module in inline.iter().chain(&own) {
            for word in PLATFORM {
                if module.contains(word) {
                    named.push(format!("{}: {word}", file.display()));
                }
            }
        }
    }
    // When this guard was written the sources held 232 inline test modules
    // in 619 files: what it reads now must not be fewer.
    assert!(
        sources.len() >= 600 && modules >= 220,
        "the sources were found: {} files, {modules} test modules",
        sources.len()
    );
    assert!(
        named.is_empty(),
        "a test module names a platform part:\n{}",
        named.join("\n")
    );
}

#[test]
fn no_test_names_what_makes_the_platform_s_parts() {
    let root = helmsmith_test_support::repo_root();
    // Every crate's tests, its crate found by its `Cargo.toml` under
    // `crates` and `tools`, at any depth.
    let mut crates = Vec::new();
    for folder in ["crates", "tools"] {
        crate_dirs(&root.join(folder), &mut crates);
    }
    let mut files = Vec::new();
    for krate in &crates {
        let tests = krate.join("tests");
        if tests.is_dir() {
            rust_files(&tests, &mut files);
        }
    }
    let this = root.join("crates/clients/desktop/app/tests/platform_parts.rs");
    let nested = root.join("crates/providers/runtime/ssh/tests/remote_scripts.rs");
    // When this was written there were 48 crates, whose tests were 423 files.
    println!("{} crates, {} test files", crates.len(), files.len());
    assert!(
        files.contains(&this) && files.contains(&nested),
        "the tests of the app and of a crate two folders down were not found"
    );
    assert!(
        crates.len() >= 40 && files.len() > 350,
        "the tests were found: {} crates, {} files",
        crates.len(),
        files.len()
    );
    // The capture crate's own manual check makes a capturer; it is ignored
    // unless asked for, and never runs in a check.
    let manual = root.join("crates/clients/desktop/capture/tests/manual.rs");
    let mut named = Vec::new();
    for file in files
        .iter()
        .filter(|file| **file != this && **file != manual)
    {
        let text = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("could not read {}: {e}", file.display()));
        for word in PLATFORM {
            if text.contains(word) {
                named.push(format!("{}: {word}", file.display()));
            }
        }
    }
    assert!(
        named.is_empty(),
        "a test names a platform part:\n{}",
        named.join("\n")
    );
    // And the desktop host gives them in `main` alone.
    let main = std::fs::read_to_string(root.join("crates/clients/desktop/app/src/main.rs"))
        .unwrap_or_else(|e| panic!("could not read main.rs: {e}"));
    assert!(
        main.contains("platform::platform_parts"),
        "main gives the platform's parts"
    );
    let composed = std::fs::read_to_string(root.join("crates/clients/desktop/app/src/platform.rs"))
        .unwrap_or_else(|e| panic!("could not read platform.rs: {e}"));
    assert!(
        composed.contains("feedback::state::with_platform"),
        "the parts are composed in one place"
    );
    let register = std::fs::read_to_string(root.join("crates/clients/desktop/app/src/register.rs"))
        .unwrap_or_else(|e| panic!("could not read register.rs: {e}"));
    assert!(
        !register.contains("feedback::state::with_platform"),
        "the features every test opens a shell with give the platform's parts"
    );
}

/// The app's platform parts, as `main` gives them, hold each feature's: feedback's capturer
/// and file dialog, the flows' Import and Export dialogs, and the routines' zone name and
/// folder shower. Built on a bare `Given`, with no
/// shell: nothing is captured and no dialog opens. A feature's part dropped from the one place
/// that composes them turns this red.
#[test]
fn the_app_s_platform_parts_hold_each_feature_s() {
    use helmsmith_desktop_app::app::feedback::state::FeedbackOptions;
    use helmsmith_desktop_app::app::shell_state::Given;
    let mut given = Given::default();
    given.set(FeedbackOptions::default());
    helmsmith_desktop_app::platform::platform_parts(&mut given);
    let feedback = given
        .get::<FeedbackOptions>()
        .unwrap_or_else(|| panic!("feedback's options are kept"));
    assert!(feedback.capturer.is_some(), "feedback's screen capturer");
    assert!(feedback.picker.is_some(), "feedback's file dialog");
    assert!(
        given
            .get::<helmsmith_flows_desktop::FlowFileDialogs>()
            .is_some(),
        "the flows' Import and Export dialogs"
    );
    assert!(
        given
            .get::<std::rc::Rc<dyn helmsmith_routines_desktop::app_zone::AppZone>>()
            .is_some(),
        "the routines' zone name"
    );
    assert!(
        given
            .get::<std::rc::Rc<dyn helmsmith_routines_desktop::folder_show::FolderShow>>()
            .is_some(),
        "the routines' folder shower"
    );
}
