//! The `NEEDS YOU:` line: what a step agent ends its message with when it needs the
//! person, read from its last non-empty line, and nowhere else.

use helmsmith_flows_service::steps::{needs_you_line, NEEDS_YOU};

#[test]
fn the_words_are_the_constant() {
    assert_eq!(NEEDS_YOU, "NEEDS YOU:");
}

#[test]
fn a_last_line_that_begins_with_the_words_is_a_question() {
    assert_eq!(
        needs_you_line("Done the first half.\n\nNEEDS YOU: Red or blue?"),
        Some("Red or blue?".to_owned())
    );
    assert_eq!(
        needs_you_line("Done the first half.\n\nNEEDS YOU: Red or blue?  \n \n\n"),
        Some("Red or blue?".to_owned())
    );
    assert_eq!(needs_you_line("NEEDS YOU:"), Some(String::new()));
    assert_eq!(
        needs_you_line("Half.\nNEEDS YOU:   \n"),
        Some(String::new())
    );
}

#[test]
fn the_words_elsewhere_are_not_a_question() {
    for reply in [
        "NEEDS YOU: Red or blue?\nThen I chose red myself.",
        "I would have written `NEEDS YOU: Red or blue?` here.",
        "needs you: red or blue?",
        "Needs You: Red or blue?",
        "",
        "Made it.",
    ] {
        assert_eq!(needs_you_line(reply), None, "{reply:?}");
    }
}

#[test]
fn a_long_question_is_cut_to_2000_characters() {
    let question = "é".repeat(2001);
    let read = needs_you_line(&format!("NEEDS YOU: {question}")).unwrap_or_default();
    assert_eq!(read.chars().count(), 2000);
    assert!(read.chars().all(|c| c == 'é'));
}

/// Each fixture of a program's last message, by its file's name.
fn fixtures() -> Vec<(String, String)> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/needs_you");
    let mut found: Vec<(String, String)> = std::fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("the fixtures' folder did not read: {e}"))
        .map(|entry| {
            let path = entry
                .unwrap_or_else(|e| panic!("a fixture did not list: {e}"))
                .path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{name} did not read: {e}"));
            (name, text)
        })
        .collect();
    found.sort();
    found
}

#[test]
fn the_recordings_read_as_their_names_say() {
    let found = fixtures();
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "agy-asks.txt",
            "agy-done.txt",
            "claude-code-asks.txt",
            "claude-code-done.txt"
        ]
    );
    for (name, text) in &found {
        let read = needs_you_line(text);
        if name.ends_with("-asks.txt") {
            assert!(read.is_some_and(|q| !q.is_empty()), "{name} asks nothing");
        } else {
            assert_eq!(read, None, "{name} reads as a question");
        }
    }
}

/// The fixtures are the programs' own messages, not the hand-written stand-ins.
#[test]
#[ignore = "until the recording replaces the stand-ins"]
fn the_fixtures_are_the_recordings() {
    for (name, text) in fixtures() {
        assert!(!text.starts_with("STAND-IN:"), "{name} is a stand-in");
    }
}
