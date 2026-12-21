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
