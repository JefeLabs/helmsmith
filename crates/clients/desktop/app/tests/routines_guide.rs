//! The guide's Routines page (`docs/routines.md`) is pinned to the app's own
//! words: every label and sentence it quotes is read from the app's
//! constants, so a changed sentence fails here until the guide follows. No
//! two of its headings share an anchor, every `](#…)` link lands, and the
//! Workspaces and Plugins guides link to it.
//!
//! The words the guides may not use are `vocabulary.rs`'s, which reads this
//! page too.

use std::path::PathBuf;

use helmsmith_desktop_app::app::install_vm::{
    local_restart_work, CONNECT_STEP, LOCAL_RESTART_TITLE, OTHER_BUILD_TEXT, RESTART_LABEL,
    SAME_BUILD_TEXT, START_STEP, STOP_STEP,
};
use helmsmith_desktop_app::app::intent_vm::{FROM_ROUTINES_LABEL, ROUTINE_INTENTS_HIDDEN_TEXT};
use helmsmith_desktop_model::words::NEWER_DAEMON_BANNER;
use helmsmith_protocol::routine::{RoutineWork, RunReason, StartedBy, WorkRun};
use helmsmith_routines_model::calendar_month_vm::EMPTY_MONTH_TEXT;
use helmsmith_routines_model::calendar_vm::{
    CALENDAR_FAILED_TEXT, CALENDAR_LABEL, CALENDAR_READING_TEXT, CARDS_LABEL, EMPTY_WEEK_TEXT,
    INTRO_TEXT, LEGEND, MONTH_LABEL, NEXT_MONTH_LABEL, NEXT_WEEK_LABEL, NOTE_TEXT,
    NO_ROUTINES_TEXT, PREVIOUS_MONTH_LABEL, PREVIOUS_WEEK_LABEL, TODAY_LABEL, WEEK_LABEL,
};
use helmsmith_routines_model::card_vm::{last_run_text, NOT_RUN_YET_TEXT, ROUTINES_EXPLAINER};
use helmsmith_routines_model::form_vm::{
    ADVANCED_LABEL, AS_SEND_CHOOSES, CANCEL_LABEL, CHANGED_ELSEWHERE_TEXT, CREW_GOAL_ITEM,
    CREW_LATER_TEXT, CREW_MESSAGE_ITEM, CUSTOM_HELP, CUSTOM_LABEL, DELETE_TEXT, FLEET_ITEM,
    FLEET_LATER_TEXT, FULL_ACCESS_TEXT, HOW_LABEL, KEEP_RUNS_LABEL, KIND_LABEL, LABEL_LABEL,
    LABEL_NEEDED_TEXT, MISSED_LABEL, MISSED_ONCE_LABEL, MISSED_SKIP_LABEL, MODEL_LABEL,
    MORE_REPOSITORIES_LABEL, NO_LIMIT_TEXT, PLAIN_FOLDER_TEXT, PROGRAM_LABEL, PROMPT_LABEL,
    PROMPT_NEEDED_TEXT, REPOSITORY_LABEL, REPOSITORY_NEEDED_TEXT, RUNS_A_DAY_LABEL, RUNTIME_LABEL,
    SAVE_EDIT_LABEL, SAVE_NEW_LABEL, SOLO_ITEM, THINKING_LABEL, TIME_UNREADABLE_TEXT, WHEN_LABEL,
    ZONE_LABEL,
};
use helmsmith_routines_model::history_vm::{
    who_text, HISTORY_LABEL, NO_RUNS_TEXT, OPEN_CHAT_LABEL, OPEN_INTENT_LABEL, SHOW_OLDER_LABEL,
    WAITING_TO_START_TEXT, WORK_TIP_TEXT, WORK_WAITING_MARK,
};
use helmsmith_routines_model::list_vm::{
    header_text, CHANGED_OUTSIDE_TEXT, DELETE_LABEL, EDIT_LABEL, NEWER_TEXT, NEW_ROUTINE_LABEL,
    PAUSED_TEXT, PAUSE_LABEL, READING_TEXT, READ_FAILED_TEXT, RESUME_LABEL, ROUTINES_NAME,
    RUN_NOW_LABEL, TRY_AGAIN_LABEL,
};
use helmsmith_routines_model::mention::CHIEF_OF_STAFF;
use helmsmith_routines_model::notice_vm::{MAX_RUN_NOTICES, MORE_TITLE};
use helmsmith_routines_model::preview_vm::PREVIEW_SILENT_TEXT;
use helmsmith_routines_model::schedule_form::{
    CHECK_FAILED_TEXT, EVERY_DAY_LABEL, EVERY_FEW_HOURS_LABEL, EVERY_MONTH_LABEL, EVERY_WEEK_LABEL,
    NEXT_RUNS_LABEL, SEVERAL_TIMES_LABEL, WEEKDAYS_LABEL, ZONE_FALLBACK_TEXT,
};
use helmsmith_routines_model::schedule_words::ON_DEMAND_TEXT;
use helmsmith_routines_model::work_vm::{work_line, SHOW_WORKTREE_LABEL};

fn repository() -> PathBuf {
    helmsmith_test_support::repo_root().to_path_buf()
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

/// For each line, whether it is inside a fenced code block.
fn fenced(lines: &[&str]) -> Vec<bool> {
    let mut inside = false;
    lines
        .iter()
        .map(|line| {
            if line.trim_start().starts_with("```") {
                inside = !inside;
                true
            } else {
                inside
            }
        })
        .collect()
}

/// The headings outside code fences, their text after the `#`s.
fn headings(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let inside = fenced(&lines);
    lines
        .iter()
        .enumerate()
        .filter(|(at, _)| !inside[*at])
        .filter_map(|(_, line)| {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            (hashes > 0 && line[hashes..].starts_with(' '))
                .then(|| line[hashes..].trim().to_owned())
        })
        .collect()
}

/// The anchor GitHub gives a heading.
fn slug(heading: &str) -> String {
    heading
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// Every `](#anchor)` outside code fences.
fn links(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let inside = fenced(&lines);
    let mut found = Vec::new();
    for (_, line) in lines.iter().enumerate().filter(|(at, _)| !inside[*at]) {
        let mut rest = *line;
        while let Some(open) = rest.find("](#") {
            let after = &rest[open + 3..];
            let Some(close) = after.find(')') else { break };
            found.push(after[..close].to_owned());
            rest = &after[close..];
        }
    }
    found
}

/// The constants the page quotes.
const QUOTED: &[&str] = &[
    ROUTINES_NAME,
    NEW_ROUTINE_LABEL,
    ROUTINES_EXPLAINER,
    NOT_RUN_YET_TEXT,
    READING_TEXT,
    READ_FAILED_TEXT,
    TRY_AGAIN_LABEL,
    RUN_NOW_LABEL,
    PAUSE_LABEL,
    RESUME_LABEL,
    EDIT_LABEL,
    DELETE_LABEL,
    PAUSED_TEXT,
    NEWER_TEXT,
    CHANGED_OUTSIDE_TEXT,
    DELETE_TEXT,
    LABEL_LABEL,
    PROMPT_LABEL,
    LABEL_NEEDED_TEXT,
    PROMPT_NEEDED_TEXT,
    HOW_LABEL,
    SOLO_ITEM,
    CREW_GOAL_ITEM,
    CREW_MESSAGE_ITEM,
    CREW_LATER_TEXT,
    FLEET_ITEM,
    FLEET_LATER_TEXT,
    WHEN_LABEL,
    ON_DEMAND_TEXT,
    CUSTOM_LABEL,
    ZONE_LABEL,
    MISSED_LABEL,
    MISSED_ONCE_LABEL,
    MISSED_SKIP_LABEL,
    RUNTIME_LABEL,
    REPOSITORY_LABEL,
    MORE_REPOSITORIES_LABEL,
    KIND_LABEL,
    REPOSITORY_NEEDED_TEXT,
    ADVANCED_LABEL,
    PROGRAM_LABEL,
    MODEL_LABEL,
    THINKING_LABEL,
    AS_SEND_CHOOSES,
    RUNS_A_DAY_LABEL,
    KEEP_RUNS_LABEL,
    FULL_ACCESS_TEXT,
    SAVE_NEW_LABEL,
    SAVE_EDIT_LABEL,
    CANCEL_LABEL,
    CHANGED_ELSEWHERE_TEXT,
    EVERY_DAY_LABEL,
    WEEKDAYS_LABEL,
    EVERY_WEEK_LABEL,
    EVERY_FEW_HOURS_LABEL,
    EVERY_MONTH_LABEL,
    SEVERAL_TIMES_LABEL,
    CUSTOM_HELP,
    TIME_UNREADABLE_TEXT,
    NEXT_RUNS_LABEL,
    CHECK_FAILED_TEXT,
    ZONE_FALLBACK_TEXT,
    NO_LIMIT_TEXT,
    PREVIEW_SILENT_TEXT,
    HISTORY_LABEL,
    SHOW_OLDER_LABEL,
    WAITING_TO_START_TEXT,
    NO_RUNS_TEXT,
    OPEN_INTENT_LABEL,
    OPEN_CHAT_LABEL,
    PLAIN_FOLDER_TEXT,
    WORK_TIP_TEXT,
    WORK_WAITING_MARK,
    SHOW_WORKTREE_LABEL,
    MORE_TITLE,
    FROM_ROUTINES_LABEL,
    ROUTINE_INTENTS_HIDDEN_TEXT,
    RESTART_LABEL,
    NEWER_DAEMON_BANNER,
    OTHER_BUILD_TEXT,
    LOCAL_RESTART_TITLE,
    SAME_BUILD_TEXT,
    STOP_STEP,
    START_STEP,
    CONNECT_STEP,
    CHIEF_OF_STAFF,
    CARDS_LABEL,
    CALENDAR_LABEL,
    PREVIOUS_WEEK_LABEL,
    TODAY_LABEL,
    NEXT_WEEK_LABEL,
    INTRO_TEXT,
    NOTE_TEXT,
    CALENDAR_READING_TEXT,
    CALENDAR_FAILED_TEXT,
    NO_ROUTINES_TEXT,
    EMPTY_WEEK_TEXT,
    WEEK_LABEL,
    MONTH_LABEL,
    PREVIOUS_MONTH_LABEL,
    NEXT_MONTH_LABEL,
    EMPTY_MONTH_TEXT,
    "Too many times to count them all.",
];

/// Every text the page quotes, as the app has it.
fn quoted() -> Vec<String> {
    let mut texts: Vec<String> = QUOTED.iter().map(|text| (*text).to_owned()).collect();
    texts.extend([
        who_text(StartedBy::Person).to_owned(),
        who_text(StartedBy::Schedule).to_owned(),
        who_text(StartedBy::CatchUp).to_owned(),
        local_restart_work(0, Some(0)),
        "Routines on".to_owned(),
    ]);
    for key in &LEGEND {
        texts.push(format!("{}: {}", key.label, key.meaning));
    }
    for reason in [
        RunReason::LastRunWaiting,
        RunReason::Asleep,
        RunReason::HeldTooLong,
        RunReason::Cancelled,
        RunReason::IntentNotMade,
    ] {
        texts.push(reason.sentence().to_owned());
    }
    texts
}

#[test]
fn the_page_quotes_the_app_s_own_words() {
    let page = words(&guide("routines.md"));
    let missing: Vec<String> = quoted()
        .into_iter()
        .filter(|text| !page.contains(&words(text)))
        .collect();
    assert!(
        missing.is_empty(),
        "not on the page as the app says it: {missing:#?}"
    );
    assert!(header_text("Laptop").starts_with("Routines on "));
    assert!(
        words(&page).contains(&last_run_text("Failed")),
        "the guide quotes a card's last run"
    );
}

#[test]
fn the_page_s_examples_are_what_the_app_says() {
    let page = words(&guide("routines.md"));
    let run = WorkRun {
        run: helmsmith_protocol::ids::RoutineRunId::new(),
        created_at: chrono::Utc::now(),
        intent: helmsmith_protocol::ids::IntentId::new(),
        agent: helmsmith_protocol::ids::AgentId::new(),
        agent_open: false,
    };
    let three = RoutineWork {
        waiting: vec![run.clone(), run.clone(), run],
        unread: Vec::new(),
        looked_at: 3,
        more: false,
    };
    let line = work_line(&three).unwrap_or_else(|| panic!("a line"));
    assert!(page.contains(&line), "{line}");
    assert!(page.contains(&format!("newest {MAX_RUN_NOTICES}")));
    assert!(page.contains("A held program's routines wait until you use that program once."));
    assert!(
        page.contains("[the calendar](#the-calendar)"),
        "the contents link it"
    );
}

#[test]
fn no_two_headings_share_an_anchor_and_every_link_lands() {
    let page = guide("routines.md");
    let mut anchors: Vec<String> = headings(&page).iter().map(|h| slug(h)).collect();
    let count = anchors.len();
    anchors.sort();
    anchors.dedup();
    assert_eq!(anchors.len(), count, "two headings share an anchor");
    let missing: Vec<String> = links(&page)
        .into_iter()
        .filter(|link| !anchors.contains(link))
        .collect();
    assert!(missing.is_empty(), "links that land nowhere: {missing:?}");
}

#[test]
fn the_workspaces_and_plugins_guides_link_to_the_page() {
    let anchors: Vec<String> = headings(&guide("routines.md"))
        .iter()
        .map(|h| slug(h))
        .collect();
    for name in ["workspaces.md", "plugins.md"] {
        let text = guide(name);
        let targets: Vec<&str> = text
            .match_indices("](routines.md")
            .map(|(at, _)| {
                let rest = &text[at + 2..];
                &rest[..rest.find(')').unwrap_or(rest.len())]
            })
            .collect();
        assert!(!targets.is_empty(), "{name} links to the Routines page");
        for target in targets {
            if let Some((_, anchor)) = target.split_once('#') {
                assert!(
                    anchors.iter().any(|a| a == anchor),
                    "{name}: {target} lands"
                );
            }
        }
    }
}
