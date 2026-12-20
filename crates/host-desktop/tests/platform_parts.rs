//! The real screen capturer and the system's file dialog reach a shell only
//! through the app's `main`: no test names what makes them, so no shell a
//! test opens can capture the screen or open the dialog.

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

#[test]
fn no_test_names_what_makes_the_platform_s_parts() {
    let root = helmsmith_test_support::repo_root();
    let mut files = Vec::new();
    // Every crate's tests, found by listing, and the desktop host's binary.
    for crates in [
        "crates",
        "crates/clients/desktop",
        "crates/features",
        "tools",
    ] {
        let Ok(entries) = std::fs::read_dir(root.join(crates)) else {
            continue;
        };
        for entry in entries.flatten() {
            let tests = entry.path().join("tests");
            if tests.is_dir() {
                rust_files(&tests, &mut files);
            }
            for part in ["model", "desktop"] {
                let tests = entry.path().join(part).join("tests");
                if tests.is_dir() {
                    rust_files(&tests, &mut files);
                }
            }
        }
    }
    let this = root.join("crates/host-desktop/tests/platform_parts.rs");
    assert!(
        files.contains(&this) && files.len() > 150,
        "the tests were found: {}",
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
    let main = std::fs::read_to_string(root.join("crates/host-desktop/src/main.rs"))
        .unwrap_or_else(|e| panic!("could not read main.rs: {e}"));
    assert!(
        main.contains("feedback::state::with_platform"),
        "main gives the platform's parts"
    );
    let register = std::fs::read_to_string(root.join("crates/host-desktop/src/register.rs"))
        .unwrap_or_else(|e| panic!("could not read register.rs: {e}"));
    assert!(
        !register.contains("feedback::state::with_platform"),
        "the features every test opens a shell with give the platform's parts"
    );
}
