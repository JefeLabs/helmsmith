//! The guide's part on prompt-based operations in the app (`docs/plugins.md`'s
//! "Prompt-based operations", `### Prompt-based operations in the app`), the
//! bullet that points to it, the marks of `## In the app`, the item of
//! `## Not built yet` and the one sentence in `docs/limits.md` are pinned to
//! the app's own words: every label and sentence the part quotes is read from
//! the app's constants, so a changed sentence fails here until the guide
//! follows. The sentences the guide used to say, now false, are gone, and the
//! part's anchor is linked from both guides.
//!
//! The headings and links of `docs/plugins.md` are `monitors_guide.rs`'s to
//! check (no two headings share an anchor, every `](#anchor)` link lands); the
//! words the guides may not use are `vocabulary.rs`'s: both read this part.

use std::path::{Path, PathBuf};

use smithagents_app::actions_vm::{
    selection_count_text, CLEAR_LABEL, MAX_SELECTION, SELECTION_FULL_TEXT,
};
use smithagents_app::agent_card_vm;
use smithagents_app::call_vm::{MAX_RUN_NOTICES, START_LABEL};
use smithagents_app::on_alert_vm::{
    PLUGINS_UNREAD_TEXT, RUN_CAP_LABEL, SAVE_LABEL, WHEN_IT_ALERTS_LABEL,
};
use smithagents_app::operation_form_vm::{
    caps_unread_text, form_fields, APPLIES_TO_LABEL, CHOOSE_PROGRAM_TEXT, INSERT_LABEL,
    MODEL_LABEL, OUTCOME_LABEL, PROGRAM_LABEL, RECORD_CAP_LABEL, REPOSITORY_LABEL, SCOPE_LABEL,
    THINKING_LABEL,
};
use smithagents_app::operations_vm::{MAX_BUTTONS, MORE_OPERATIONS_LABEL, NEW_OPERATION_LABEL};
use smithagents_app::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use smithagents_app::view_models::{SettingsSection, NOT_CONNECTED_TEXT};
use smithagents_app::views::settings::{
    OPERATION_DELETE_LABEL, OPERATION_EDIT_LABEL, QUEUE_LIMIT_LABEL, UNAVAILABLE_LABEL,
};

/// The part's heading.
const PART: &str = "### Prompt-based operations in the app";

/// The heading the part sits right before.
const NEXT: &str = "### Going back";

/// What the guides used to say, now false.
const OLD_SENTENCES: [&str; 8] = [
    "The daemon's side is built; the app's is not.",
    "An action takes at most 50 records.",
    "the most one action takes",
    "They are cleared once the runs exist;",
    "In the app: the editor of a prompt-based operation, its buttons on a table and an alert's row, the call sheet, a monitor's operation in its sheet, and the caps in Settings",
    "They are not in the app yet.",
    "Each run is told once in the window",
    "An operation that makes an intent is not listed: a monitor never makes an intent by itself.",
];

/// What `docs/plugins.md` says in their place.
const NEW_SENTENCES: [&str; 7] = [
    "In the app they are made, listed, called and set on monitors (in the app). Everything below can also be done through the API.",
    "In the app: a row operation on a table's row (it is on the Record panel), a monitor's operation in the monitor's own sheet (it is set from the monitor's row), a call per record over a selection, and an operation that proposes a plugin action.",
    "While the view's resource has an action or a prompt-based operation of scope selection, the first cell of each record row of a tool's table (not of a child row) has a checkbox.",
    "At most 50 records are marked: a 51st says",
    "offers the plugin's actions and the prompt-based operations of scope selection for the records marked, in the table's order, and has Clear.",
    "They are cleared once an action's runs exist, or once an operation's Start makes its call, unless they were changed while Start waited; a question or a call sheet that was cancelled keeps them.",
    "Every operation that applies is listed, those that make an intent too.",
];

/// What `docs/limits.md` says in its place.
const LIMITS_SENTENCE: &str = "In the app they are in Settings, Agent defaults, under Agents working at once (prompt-based operations in the app).";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap_or_else(|| panic!("the repository's folder is two folders above crates/app"))
        .to_path_buf()
}

fn guide(name: &str) -> String {
    let path = repository().join("docs").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// `text` as words: code marks and emphasis taken out, runs of white space
/// made one space, so a sentence broken across lines is found.
fn words(text: &str) -> String {
    let plain: String = text.chars().filter(|c| !matches!(c, '`' | '*')).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` as [`words`] with each link's target taken out: `[a](#b)` reads `a`.
fn prose(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        match after.find(')') {
            Some(end) => rest = &after[end + 1..],
            None => {
                rest = after;
                break;
            }
        }
    }
    out.push_str(rest);
    words(&out.replace('[', ""))
}

/// For each line of `text`, whether it is inside a fenced code block (the
/// fence lines themselves count as inside).
fn fenced(lines: &[&str]) -> Vec<bool> {
    let mut inside = false;
    lines
        .iter()
        .map(|line| {
            let fence = line.trim_start().starts_with("```");
            if fence {
                inside = !inside;
                true
            } else {
                inside
            }
        })
        .collect()
}

/// The lines of `text` from the line `heading` to the next `## ` or `### `
/// heading outside a fence; the heading that ends it, if any.
fn part_of<'a>(text: &'a str, heading: &str) -> (String, Option<&'a str>) {
    let lines: Vec<&str> = text.lines().collect();
    let inside = fenced(&lines);
    let start = lines
        .iter()
        .position(|line| *line == heading)
        .unwrap_or_else(|| panic!("the guide has no {heading:?}"));
    let end = (start + 1..lines.len())
        .find(|&i| !inside[i] && (lines[i].starts_with("## ") || lines[i].starts_with("### ")));
    let part = lines[start..end.unwrap_or(lines.len())].join("\n");
    (part, end.map(|i| lines[i]))
}

/// The part, as words.
fn the_part() -> String {
    words(&part_of(&guide("plugins.md"), PART).0)
}

#[test]
fn the_part_quotes_the_app_s_own_words() {
    let part = the_part();
    let section = SettingsSection::PromptOperations.title();
    let defaults = SettingsSection::AgentDefaults.title();
    let caps_unread = caps_unread_text("<reason>");
    let boxes: Vec<String> = form_fields().into_iter().map(|field| field.label).collect();
    let mut said: Vec<&str> = vec![
        NEW_OPERATION_LABEL,
        MORE_OPERATIONS_LABEL,
        INSERT_LABEL,
        START_LABEL,
        WHEN_IT_ALERTS_LABEL,
        PLUGINS_UNREAD_TEXT,
        agent_card_vm::OPERATION_LABEL,
        RECORD_CAP_LABEL,
        RUN_CAP_LABEL,
        section,
        defaults,
        QUEUE_LIMIT_LABEL,
        OPERATION_EDIT_LABEL,
        OPERATION_DELETE_LABEL,
        UNAVAILABLE_LABEL,
        APPLIES_TO_LABEL,
        SCOPE_LABEL,
        OUTCOME_LABEL,
        REPOSITORY_LABEL,
        PROGRAM_LABEL,
        MODEL_LABEL,
        THINKING_LABEL,
        CHOOSE_PROGRAM_TEXT,
        NOT_CONNECTED_TEXT,
        LOADING_TEXT,
        TRY_AGAIN_LABEL,
        SAVE_LABEL,
        &caps_unread,
    ];
    said.extend(boxes.iter().map(String::as_str));
    for said in said {
        assert!(
            part.contains(&words(said)),
            "the part does not say {said:?}"
        );
    }
    assert_eq!(MAX_BUTTONS, 3, "the part says the first three");
    assert!(part.contains("The first three of a place are buttons"));
    assert_eq!(MAX_RUN_NOTICES, 3, "the part says a burst tells three");
    assert!(part.contains("a burst tells three and counts the rest"));
    let all = words(&guide("plugins.md"));
    assert!(all.contains(&words(SELECTION_FULL_TEXT)));
    assert!(all.contains(&format!("and has {CLEAR_LABEL}.")));
    assert!(all.contains(&words(
        &selection_count_text(MAX_SELECTION).replace("50", "<n>")
    )));
}

#[test]
fn the_part_sits_right_before_going_back() {
    let plugins = guide("plugins.md");
    let (_, next) = part_of(&plugins, PART);
    assert_eq!(next, Some(NEXT), "the part is not right before {NEXT:?}");
    // Under `## Prompt-based operations`: after its heading, before the next
    // part of that level.
    let lines: Vec<&str> = plugins.lines().collect();
    let heading = |wanted: &str| {
        lines
            .iter()
            .position(|line| *line == wanted)
            .unwrap_or_else(|| panic!("the guide has no {wanted:?}"))
    };
    assert!(heading("## Prompt-based operations") < heading(PART));
    assert!(heading(PART) < heading("## Icons"));
}

#[test]
fn the_old_sentences_are_gone_and_the_new_ones_said() {
    for name in ["plugins.md", "limits.md"] {
        let text = words(&guide(name));
        for old in OLD_SENTENCES {
            assert!(!text.contains(&words(old)), "{name} still says {old:?}");
        }
    }
    let plugins = prose(&guide("plugins.md"));
    for new in NEW_SENTENCES {
        assert!(
            plugins.contains(&words(new)),
            "plugins.md does not say {new:?}"
        );
    }
    let limits = prose(&guide("limits.md"));
    assert!(
        limits.contains(&words(LIMITS_SENTENCE)),
        "limits.md does not say {LIMITS_SENTENCE:?}"
    );
}

#[test]
fn the_part_has_its_anchor_and_both_guides_link_to_it() {
    let plugins = guide("plugins.md");
    let headings = plugins.lines().filter(|line| *line == PART).count();
    assert_eq!(headings, 1, "plugins.md has {PART:?} {headings} times");
    assert!(
        plugins.contains("](#prompt-based-operations-in-the-app)"),
        "plugins.md does not link to the part"
    );
    assert!(
        guide("limits.md").contains("](plugins.md#prompt-based-operations-in-the-app)"),
        "limits.md does not link to the part"
    );
    assert!(
        the_part().contains("(limits.md#the-caps-of-prompt-based-operations)"),
        "the part does not link to the caps in limits.md"
    );
}

#[test]
fn the_part_says_what_the_app_does_beyond_the_labels() {
    let part = the_part();
    for needle in [
        "Another runtime's daemon keeps its own",
        "nothing starts until Start is pressed",
        "Enter never presses Start",
        "The records are read again at Start",
        "Start waits until the app has read it again",
        "A call made on a selection clears the marks, unless they were changed while Start waited",
        "unless the runtime was switched meanwhile (the agent is then in that runtime's agents list",
        "Each run that ends while the app is connected is told once in the window",
        "after a drop",
        "Save is off until Try again answers",
        "stays shown",
        "its buttons are off while the caps are read",
        "cannot be changed",
    ] {
        assert!(part.contains(needle), "the part does not say {needle:?}");
    }
    // The older name and the rest are `vocabulary.rs`'s, for every guide.
    for banned in ["Space ", "routine", "Workspace runs", "decision"] {
        assert!(!part.contains(banned), "the part says {banned:?}");
    }
}
