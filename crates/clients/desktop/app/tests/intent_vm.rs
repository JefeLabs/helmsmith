//! The intent view models: every label, counter and sentence the intent views
//! draw, derived without GPUI.

mod common;

use chrono::{DateTime, Duration, FixedOffset, Utc};
use common::intents::{intent, item, model_with, question, FakeIntents};
use common::programs::{probing, program_entry, status_of};
use common::sign_ins::{agy_row, held as sign_in_held};
use common::ui::agent;
use helmsmith_desktop_app::app::agent_rows_vm::state_dot;
use helmsmith_desktop_app::app::intent_vm::*;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::programs_vm::program_warnings;
use helmsmith_desktop_app::app::programs_vm::{ProgramWarning, RowPrograms};
use helmsmith_desktop_app::app::secrets_vm::{sends_to_secrets, OPEN_SECRETS_LABEL, SEE_SECRETS};
use helmsmith_desktop_app::app::sign_ins_vm::Where;
use helmsmith_desktop_app::app::view_models::{
    DotFill, DotStyle, StateKind, DAEMON_UNREACHABLE_TEXT, NOT_CONNECTED_TEXT,
};
use helmsmith_desktop_app::app::workspaces::RuntimeShape::{Circle, Triangle};
use helmsmith_protocol::agent::{AgentProgram, AgentState, Repo, SourceControl};
use helmsmith_protocol::ids::{IntentId, RepoId};
use helmsmith_protocol::intent::{
    Answer, Intent, IntentKind, IntentState, Item, ItemStatus, Phase,
};
use helmsmith_protocol::limits::{Hold, LimitsStatus, MachineStatus, PeriodUsage, UsageStatus};
use helmsmith_protocol::program::{HoldReason, ProgramState, ProgramStatus};
use helmsmith_protocol::sign_ins::{SignInChoice, SignInHoldReason, SignInsOverview};

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn dot(token: &'static str, fill: DotFill, dimmed: bool) -> DotStyle {
    DotStyle {
        token,
        fill,
        dimmed,
    }
}

fn draft(slug: &str, phase: Phase) -> Intent {
    intent(slug, IntentState::Draft, phase)
}

fn api_error(code: &str, message: &str) -> LinkError {
    FakeIntents::api_error(409, code, message)
}

#[test]
fn kind_labels_and_choices() {
    let labels: Vec<_> = IntentKind::ALL.into_iter().map(kind_label).collect();
    assert_eq!(
        labels,
        [
            "New feature",
            "Enhancement",
            "Bug",
            "Refactor",
            "Maintenance",
            "Task",
            "Design",
            "Plan"
        ]
    );
    let rows: Vec<_> = KIND_CHOICES
        .iter()
        .map(|c| (c.kind, c.title, c.description, c.key, c.shortcut))
        .collect();
    assert_eq!(
        rows,
        [
            (
                IntentKind::NewFeature,
                "New feature",
                "a new capability",
                "alt-f",
                "⌥F"
            ),
            (
                IntentKind::Enhancement,
                "Enhancement",
                "extend an existing capability",
                "alt-e",
                "⌥E"
            ),
            (
                IntentKind::Bug,
                "Bug",
                "a capability that misbehaves",
                "alt-b",
                "⌥B"
            ),
            (
                IntentKind::Refactor,
                "Refactor",
                "restructure, same behavior",
                "alt-r",
                "⌥R"
            ),
            (
                IntentKind::Maintenance,
                "Maintenance",
                "upgrades, config, housekeeping",
                "alt-m",
                "⌥M"
            ),
            (
                IntentKind::Design,
                "Design",
                "a design document",
                "alt-d",
                "⌥D"
            ),
            (
                IntentKind::Plan,
                "Plan",
                "a step-by-step plan",
                "alt-p",
                "⌥P"
            ),
        ]
    );
    assert!(KIND_CHOICES.iter().all(|c| c.kind != IntentKind::Task));
}

fn one_of_each() -> Vec<(&'static str, Intent)> {
    vec![
        ("Polishing", draft("a", Phase::Polishing { pass: 1 })),
        ("Questions", draft("b", Phase::Questions)),
        ("Review", draft("c", Phase::Review)),
        (
            "Polish failed",
            draft(
                "d",
                Phase::Failed {
                    pass: 1,
                    message: "x".into(),
                },
            ),
        ),
        (
            "Complete",
            intent("e", IntentState::Complete, Phase::Review),
        ),
        ("Queued", intent("f", IntentState::Queued, Phase::Review)),
        ("Sent", intent("g", IntentState::Sent, Phase::Review)),
        (
            "Resolved",
            intent("h", IntentState::Resolved, Phase::Review),
        ),
    ]
}

#[test]
fn state_labels() {
    for (label, intent) in one_of_each() {
        assert_eq!(intent_state_label(&intent), label);
    }
}

#[test]
fn filter_membership() {
    use IntentFilterChoice::*;
    let intents = one_of_each();
    let members = |choice: IntentFilterChoice| -> Vec<&str> {
        intents
            .iter()
            .filter(|(_, i)| choice.matches(i))
            .map(|(label, _)| *label)
            .collect()
    };
    assert_eq!(members(All).len(), 8);
    assert_eq!(
        members(DraftAndPolishing),
        ["Polishing", "Questions", "Review", "Polish failed"]
    );
    assert_eq!(members(CompleteAndQueued), ["Complete", "Queued"]);
    assert_eq!(members(Sent), ["Sent"]);
    assert_eq!(members(Resolved), ["Resolved"]);
    let labels: Vec<_> = IntentFilterChoice::ALL
        .iter()
        .map(|c| (c.label(), c.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            ("All", "all"),
            ("Draft and polishing", "draft"),
            ("Complete and queued", "complete"),
            ("Sent", "sent"),
            ("Resolved", "resolved"),
        ]
    );
}

#[test]
fn meta_line_for_a_sent_intent() {
    let now = DateTime::parse_from_rfc3339("2026-11-26T10:15:00-08:00").unwrap();
    let mut sent = intent("ship-it", IntentState::Sent, Phase::Review);
    sent.created_at = utc("2026-11-26T14:15:00Z");
    sent.sent_at = Some(now.with_timezone(&Utc) - Duration::hours(4));
    let mut a = agent("worker");
    a.state = AgentState::Done;
    sent.agent_id = Some(a.id);

    let model = model_with(vec![sent.clone()], vec![a], vec![]);
    let cards = intent_cards(&model, IntentFilterChoice::All, now);
    assert_eq!(
        cards[0].meta,
        "Nov 26, 2026, 6:15 AM | Sent | Claude Code | done | 4h"
    );

    let model = model_with(vec![sent], vec![], vec![]);
    let cards = intent_cards(&model, IntentFilterChoice::All, now);
    assert_eq!(cards[0].meta, "Nov 26, 2026, 6:15 AM | Sent | 4h");

    let mut review = draft("look", Phase::Review);
    review.created_at = utc("2026-11-26T14:15:00Z");
    review.updated_at = now.with_timezone(&Utc) - Duration::minutes(5);
    let model = model_with(vec![review], vec![], vec![]);
    let cards = intent_cards(&model, IntentFilterChoice::All, now);
    assert_eq!(cards[0].meta, "Nov 26, 2026, 6:15 AM | Review | 5m");
}

#[test]
fn a_card_names_a_program_that_is_not_the_default() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let mut queued = intent("fix-zoom", IntentState::Queued, Phase::Review);
    queued.program = Some(AgentProgram::Agy);
    let parts = |default| -> Vec<String> {
        let programs = RowPrograms {
            default: Some(default),
            ..RowPrograms::default()
        };
        intent_cards_for(
            &[&queued],
            &[],
            IntentFilterChoice::All,
            now,
            &programs,
            Circle,
            None,
            false,
        )[0]
        .meta
        .split(" | ")
        .map(str::to_owned)
        .collect()
    };
    // Right after the intent's state word.
    assert_eq!(&parts(AgentProgram::ClaudeCode)[1..3], ["Queued", "agy"]);
    assert!(parts(AgentProgram::ClaudeCode)
        .iter()
        .any(|part| part == "agy"));
    assert!(!parts(AgentProgram::Agy).iter().any(|part| part == "agy"));
}

#[test]
fn a_card_carries_the_shape_it_is_given() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mercury = agent_of(&me, "Mercury", AgentState::Working, false);
    let sent = sent_by("Fix zoom", 5, &mercury);
    let queued = intent("fix-pan", IntentState::Queued, Phase::Review);
    let cards = intent_cards_for(
        &[&sent, &queued],
        &[&mercury],
        IntentFilterChoice::All,
        now,
        &RowPrograms::default(),
        Triangle,
        None,
        false,
    );
    let shapes: Vec<_> = cards.iter().map(|card| card.shape).collect();
    assert_eq!(shapes, [Triangle, Triangle]);
    // The model's cards know nothing of the runtimes: circles.
    let model = model_with(vec![queued.clone()], vec![], vec![]);
    assert_eq!(
        intent_cards(&model, IntentFilterChoice::All, now)[0].shape,
        Circle
    );
}

#[test]
fn a_sent_card_always_names_its_agents_program() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mercury = agent_of(&me, "Mercury", AgentState::Working, false);
    let sent = sent_by("Fix zoom", 5, &mercury);
    let venus = helmsmith_protocol::agent::Agent {
        program: AgentProgram::Agy,
        ..agent_of(&me, "Venus", AgentState::Working, false)
    };
    let sent_by_venus = sent_by("Fix pan", 6, &venus);
    for default in [AgentProgram::ClaudeCode, AgentProgram::Agy] {
        let cards = intent_cards_for(
            &[&sent, &sent_by_venus],
            &[&mercury, &venus],
            IntentFilterChoice::All,
            now,
            &RowPrograms {
                default: Some(default),
                ..RowPrograms::default()
            },
            Circle,
            None,
            false,
        );
        assert_eq!(cards.len(), 2);
        // Each agent's own program, after the state word and before the
        // agent's state.
        for (card, program) in cards.iter().zip(["Claude Code", "agy"]) {
            let parts: Vec<&str> = card.meta.split(" | ").collect();
            assert_eq!(
                parts[1..4],
                ["Sent", program, "working"],
                "{default:?}: {}",
                card.meta
            );
        }
        let meta = &cards[0].meta;
        assert!(
            meta.split(" | ").any(|part| part == "Claude Code"),
            "{default:?}: {meta}"
        );
    }
}

#[test]
fn a_queued_card_names_its_program_against_the_programs_default() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let mut queued = intent("fix-zoom", IntentState::Queued, Phase::Review);
    queued.program = Some(AgentProgram::Agy);
    let names_agy = |default: Option<AgentProgram>| {
        let programs = RowPrograms {
            default,
            ..RowPrograms::default()
        };
        let cards = intent_cards_for(
            &[&queued],
            &[],
            IntentFilterChoice::All,
            now,
            &programs,
            Circle,
            None,
            false,
        );
        cards[0].meta.split(" | ").any(|part| part == "agy")
    };
    assert!(names_agy(Some(AgentProgram::ClaudeCode)));
    assert!(
        names_agy(None),
        "the defaults not read: against the default program"
    );
    assert!(!names_agy(Some(AgentProgram::Agy)), "agy is the default");
}

/// `program` held, with `default` the runtime's default program.
fn held_programs(program: AgentProgram, default: Option<AgentProgram>) -> RowPrograms {
    RowPrograms {
        default,
        warnings: vec![(
            program,
            ProgramWarning::Held,
            format!("{} is held: it refused its sign-in.", program.name()),
        )],
        ..RowPrograms::default()
    }
}

#[test]
fn a_queued_card_reads_its_program_s_warning() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let blocked = state_dot(StateKind::Dead);
    let clear = dot("muted-foreground", DotFill::Ring, false);
    let dot_of = |intent: &Intent, programs: &RowPrograms| {
        intent_cards_for(
            &[intent],
            &[],
            IntentFilterChoice::All,
            now,
            programs,
            Circle,
            None,
            false,
        )[0]
        .dot
    };
    let mut of_agy = intent("fix-zoom", IntentState::Queued, Phase::Review);
    of_agy.program = Some(AgentProgram::Agy);
    assert_eq!(
        dot_of(&of_agy, &held_programs(AgentProgram::Agy, None)),
        blocked
    );
    assert_eq!(
        dot_of(&of_agy, &held_programs(AgentProgram::ClaudeCode, None)),
        clear,
        "another program held"
    );
    // With no program of its own, the runtime's default.
    let of_default = intent("fix-pan", IntentState::Queued, Phase::Review);
    let agy = Some(AgentProgram::Agy);
    assert_eq!(
        dot_of(&of_default, &held_programs(AgentProgram::Agy, agy)),
        blocked
    );
    assert_eq!(
        dot_of(&of_default, &held_programs(AgentProgram::ClaudeCode, agy)),
        clear,
        "a program other than the default held"
    );
}

#[test]
fn a_sent_card_s_dot_is_its_agent_s_blocked_too() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mercury = agent_of(&me, "Mercury", AgentState::Done, false);
    let sent = sent_by("Fix zoom", 5, &mercury);
    let dot_of = |programs: &RowPrograms| {
        intent_cards_for(
            &[&sent],
            &[&mercury],
            IntentFilterChoice::All,
            now,
            programs,
            Circle,
            None,
            false,
        )[0]
        .dot
    };
    // Done while its program is held: its agent is blocked, and so is its dot.
    assert_eq!(
        dot_of(&held_programs(mercury.program, None)),
        state_dot(StateKind::Dead)
    );
    assert_eq!(dot_of(&RowPrograms::default()), state_dot(StateKind::Done));
}

/// The parts of a card's meta line.
fn meta_parts(meta: &str) -> Vec<&str> {
    meta.split(" | ").collect()
}

#[test]
fn a_queued_card_of_a_warned_program_says_why_even_of_the_default() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let of_default = intent("fix-the-zoom", IntentState::Queued, Phase::Review);
    let mut of_codex = intent("fix-the-pan", IntentState::Queued, Phase::Review);
    of_codex.program = Some(AgentProgram::Codex);
    let claude_code = Some(AgentProgram::ClaudeCode);
    let card = |intent: &Intent, programs: &RowPrograms, runtime: Option<&str>| {
        intent_cards_for(
            &[intent],
            &[],
            IntentFilterChoice::All,
            now,
            programs,
            Circle,
            runtime,
            false,
        )
        .remove(0)
    };

    // The default program fine (another is held): unnamed, the meta and the
    // label as they were.
    let fine = card(
        &of_default,
        &held_programs(AgentProgram::Agy, claude_code),
        None,
    );
    let as_it_was = meta_parts(&fine.meta);
    assert_eq!(as_it_was.len(), 3, "{}", fine.meta);
    assert_eq!(as_it_was[1], "Queued", "{}", fine.meta);
    assert_eq!(fine.a11y_label, "Fix the zoom, Queued");

    // The runtime's default program, held: named, with why, first in the
    // meta, then the intent's state, then the other parts in their order;
    // and in the label, before the runtime.
    let held = held_programs(AgentProgram::ClaudeCode, claude_code);
    let blocked = card(&of_default, &held, None);
    assert_eq!(blocked.dot, state_dot(StateKind::Dead));
    assert_eq!(
        meta_parts(&blocked.meta),
        ["Claude Code (held)", "Queued", as_it_was[0], as_it_was[2]],
        "{}",
        blocked.meta
    );
    assert_eq!(
        blocked.a11y_label,
        "Fix the zoom, Queued, Claude Code is held"
    );
    assert_eq!(
        card(&of_default, &held, Some("build box")).a11y_label,
        "Fix the zoom, Queued, Claude Code is held, on build box"
    );

    // Its own program, fine: named after the state, as it was.
    let codex_fine = card(
        &of_codex,
        &RowPrograms {
            default: claude_code,
            ..RowPrograms::default()
        },
        None,
    );
    let codex_as_it_was = meta_parts(&codex_fine.meta);
    assert_eq!(
        codex_as_it_was[1..3],
        ["Queued", "Codex"],
        "{}",
        codex_fine.meta
    );

    // Its own program, which cannot run: first, then the state.
    let cannot_run = RowPrograms {
        default: claude_code,
        warnings: vec![(
            AgentProgram::Codex,
            ProgramWarning::CannotRun,
            "This version of Helmsmith cannot run Codex yet.".to_owned(),
        )],
        ..RowPrograms::default()
    };
    let codex = card(&of_codex, &cannot_run, None);
    assert_eq!(
        meta_parts(&codex.meta),
        [
            "Codex (cannot run)",
            "Queued",
            codex_as_it_was[0],
            codex_as_it_was[3]
        ],
        "{}",
        codex.meta
    );
    assert_eq!(codex.a11y_label, "Fix the pan, Queued, Codex cannot run");
}

#[test]
fn a_sent_card_of_a_done_agent_whose_agy_is_held_says_why() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let venus = helmsmith_protocol::agent::Agent {
        program: AgentProgram::Agy,
        ..agent_of(&me, "Venus", AgentState::Done, false)
    };
    let sent = sent_by("Fix the zoom", 5, &venus);
    let card = |programs: &RowPrograms| {
        intent_cards_for(
            &[&sent],
            &[&venus],
            IntentFilterChoice::All,
            now,
            programs,
            Circle,
            None,
            false,
        )
        .remove(0)
    };
    let claude_code = Some(AgentProgram::ClaudeCode);

    // agy fine: its name alone after the state, and the label as it was.
    let fine = card(&RowPrograms {
        default: claude_code,
        ..RowPrograms::default()
    });
    let as_it_was = meta_parts(&fine.meta);
    assert_eq!(as_it_was[1..4], ["Sent", "agy", "done"], "{}", fine.meta);
    assert_eq!(fine.a11y_label, "Fix the zoom, Sent");

    // agy held: its words first, then the intent's state, then the other
    // parts in their order.
    let blocked = card(&held_programs(AgentProgram::Agy, claude_code));
    assert_eq!(blocked.dot, state_dot(StateKind::Dead), "blocked");
    assert_eq!(
        meta_parts(&blocked.meta),
        ["agy (held)", "Sent", as_it_was[0], "done", as_it_was[4]],
        "{}",
        blocked.meta
    );
    assert_eq!(blocked.a11y_label, "Fix the zoom, Sent, agy is held");
}

#[test]
fn a_sent_card_of_a_done_agent_whose_agy_cannot_run_says_why_first() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let venus = helmsmith_protocol::agent::Agent {
        program: AgentProgram::Agy,
        ..agent_of(&me, "Venus", AgentState::Done, false)
    };
    let sent = sent_by("Fix the zoom", 5, &venus);
    let card = |programs: &RowPrograms| {
        intent_cards_for(
            &[&sent],
            &[&venus],
            IntentFilterChoice::All,
            now,
            programs,
            Circle,
            None,
            false,
        )
        .remove(0)
    };
    let claude_code = Some(AgentProgram::ClaudeCode);
    let fine = card(&RowPrograms {
        default: claude_code,
        ..RowPrograms::default()
    });
    let as_it_was = meta_parts(&fine.meta);
    assert_eq!(as_it_was[1..4], ["Sent", "agy", "done"], "{}", fine.meta);

    // agy unable to run: its words first, then the intent's state, then the
    // other parts in their order.
    let cannot_run = card(&RowPrograms {
        default: claude_code,
        warnings: vec![(
            AgentProgram::Agy,
            ProgramWarning::CannotRun,
            "This version of Helmsmith cannot run agy yet.".to_owned(),
        )],
        ..RowPrograms::default()
    });
    assert_eq!(cannot_run.dot, state_dot(StateKind::Dead), "blocked");
    assert_eq!(
        meta_parts(&cannot_run.meta),
        [
            "agy (cannot run)",
            "Sent",
            as_it_was[0],
            "done",
            as_it_was[4]
        ],
        "{}",
        cannot_run.meta
    );
    assert_eq!(cannot_run.a11y_label, "Fix the zoom, Sent, agy cannot run");
}

#[test]
fn the_runtime_follows_the_state_in_a_card_s_label() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mercury = agent_of(&me, "Mercury", AgentState::Working, false);
    let sent = sent_by("Fix the zoom", 5, &mercury);
    let label = |runtime: Option<&str>| {
        intent_cards_for(
            &[&sent],
            &[&mercury],
            IntentFilterChoice::All,
            now,
            &RowPrograms::default(),
            Triangle,
            runtime,
            false,
        )
        .remove(0)
        .a11y_label
    };
    assert_eq!(label(Some("build box")), "Fix the zoom, Sent, on build box");
    assert_eq!(label(None), "Fix the zoom, Sent", "no runtime: as it was");
}

#[test]
fn a_card_s_debug_line_holds_no_runtime_name_or_text_of_the_intent() {
    let (now, zone) = local(NOW);
    let now = now.with_timezone(&zone);
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mercury = agent_of(&me, "Mercury", AgentState::Working, false);
    let mut sent = sent_by("Fix the zoom", 5, &mercury);
    sent.content.current_behavior = "## Crash\nThe app quits when a tab closes".into();
    let card = intent_cards_for(
        &[&sent],
        &[&mercury],
        IntentFilterChoice::All,
        now,
        &RowPrograms::default(),
        Triangle,
        Some("build box"),
        false,
    )
    .remove(0);
    assert!(card.a11y_label.contains("build box"), "the label names it");
    assert_eq!(card.preview.heading.as_deref(), Some("Crash"));
    assert_eq!(
        card.preview.line.as_deref(),
        Some("The app quits when a tab closes")
    );
    let printed = format!("{card:?}");
    let texts = [
        "build box",
        card.title.as_str(),
        card.slug.as_str(),
        card.meta.as_str(),
        "Crash",
        "The app quits when a tab closes",
    ];
    let leaked: Vec<&str> = texts
        .into_iter()
        .filter(|text| printed.contains(text))
        .collect();
    assert_eq!(leaked, Vec::<&str>::new(), "{printed}");
    assert!(
        printed.contains("Triangle"),
        "the shape is still shown: {printed}"
    );
}

#[test]
fn created_text_uses_the_offset() {
    let offset = FixedOffset::west_opt(8 * 3600).unwrap();
    assert_eq!(
        created_text(utc("2026-11-26T14:15:00Z"), offset),
        "Nov 26, 2026, 6:15 AM"
    );
    assert_eq!(
        created_text(
            utc("2026-01-05T23:05:00Z"),
            FixedOffset::east_opt(0).unwrap()
        ),
        "Jan 5, 2026, 11:05 PM"
    );
}

#[test]
fn age_steps() {
    let now = utc("2026-11-26T12:00:00Z");
    let age = |d: Duration| age_text(now - d, now);
    assert_eq!(age(Duration::seconds(59)), "now");
    assert_eq!(age(Duration::seconds(60)), "1m");
    assert_eq!(age(Duration::minutes(59)), "59m");
    assert_eq!(age(Duration::minutes(60)), "1h");
    assert_eq!(age(Duration::hours(23)), "23h");
    assert_eq!(age(Duration::hours(24)), "1d");
    assert_eq!(age(Duration::days(3)), "3d");
    assert_eq!(age(Duration::minutes(-5)), "now");
}

#[test]
fn body_preview_reads_the_first_heading_and_line() {
    let preview = body_preview("## What happens\n\nIn the **app**, `x` is [wrong](http://e).\n");
    assert_eq!(preview.heading.as_deref(), Some("What happens"));
    assert_eq!(preview.line.as_deref(), Some("In the app, x is wrong."));
}

#[test]
fn body_preview_makes_lines_plain() {
    for (raw, plain) in [
        ("- item one", "item one"),
        ("* item __two__", "item two"),
        ("> quoted", "quoted"),
        ("12. numbered", "numbered"),
        ("  spaced  ", "spaced"),
    ] {
        assert_eq!(body_preview(raw).line.as_deref(), Some(plain), "{raw}");
    }
}

#[test]
fn body_preview_survives_odd_markdown() {
    assert_eq!(
        body_preview(""),
        BodyPreview {
            heading: None,
            line: None
        }
    );
    assert_eq!(
        body_preview("just text"),
        BodyPreview {
            heading: None,
            line: Some("just text".into())
        }
    );
    assert_eq!(
        body_preview("```\n```"),
        BodyPreview {
            heading: None,
            line: None
        }
    );
    let crlf = body_preview("# Title\r\n\r\nBody line\r\n");
    assert_eq!(crlf.heading.as_deref(), Some("Title"));
    assert_eq!(crlf.line.as_deref(), Some("Body line"));
    let long = body_preview(&"é".repeat(10_000));
    assert_eq!(long.line.unwrap().chars().count(), 200);
    assert_eq!(
        body_preview("# Only a heading"),
        BodyPreview {
            heading: Some("Only a heading".into()),
            line: None
        }
    );
    // No heading: the first non-empty line, even above a later heading.
    let two = body_preview("\n\nfirst\n# later");
    assert_eq!(two.heading.as_deref(), Some("later"));
    // With a heading, the line is the one after it, not one before it.
    assert_eq!(two.line, None);
    // Seven marks is not a heading.
    assert_eq!(body_preview("####### no").heading, None);
}

#[test]
fn a_line_of_brackets_is_cut_before_its_links_are_stripped() {
    // Each `[` without a link used to scan the rest of the line again.
    let brackets = "[".repeat(50_000);
    let preview = body_preview(&brackets);
    assert_eq!(preview.line, Some("[".repeat(200)));
    // A link that starts inside the kept part and ends past it stays text.
    let late_link = format!("[{}](https://example.com)", "a".repeat(2_500));
    let line = body_preview(&late_link).line.unwrap();
    assert_eq!(line, format!("[{}", "a".repeat(199)));
}

#[test]
fn only_http_and_https_body_links_open() {
    for (url, opens) in [
        ("https://example.com/x", true),
        ("http://example.com", true),
        ("HTTPS://EXAMPLE.COM", true),
        ("file:///etc/passwd", false),
        ("helmsmith://x", false),
        ("javascript:alert(1)", false),
        ("mailto:a@example.com", false),
        ("docs/readme.md", false),
        ("", false),
    ] {
        assert_eq!(body_link_opens(url), opens, "{url:?}");
    }
}

#[test]
fn a_polishing_drafts_card_previews_its_seed() {
    let now = DateTime::parse_from_rfc3339("2026-11-26T10:15:00-08:00").unwrap();
    let mut zoom = draft("untitled-intent", Phase::Polishing { pass: 1 });
    zoom.content.title = "Untitled intent".into();
    zoom.seed.text = "Make the zoom remember each site".into();
    let mut crash = draft("untitled-intent-2", Phase::Polishing { pass: 1 });
    crash.content.title = "Untitled intent".into();
    crash.seed.text = "## Crash\nThe app quits when a tab closes".into();
    let mut polished = draft("polished", Phase::Review);
    polished.content.current_behavior = "Today the zoom resets".into();
    // Newest first.
    zoom.updated_at = utc("2026-11-26T15:00:00Z");
    crash.updated_at = utc("2026-11-26T14:00:00Z");
    polished.updated_at = utc("2026-11-26T13:00:00Z");
    let model = model_with(vec![zoom, crash, polished], vec![], vec![]);

    let cards = intent_cards(&model, IntentFilterChoice::All, now);
    let previews: Vec<_> = cards
        .iter()
        .map(|card| {
            (
                card.preview.heading.as_deref(),
                card.preview.line.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        previews,
        [
            (None, Some("Make the zoom remember each site")),
            (Some("Crash"), Some("The app quits when a tab closes")),
            (None, Some("Today the zoom resets")),
        ]
    );
}

#[test]
fn dots_by_state() {
    let dots: Vec<_> = one_of_each()
        .iter()
        .map(|(_, i)| intent_dot(i, None, None))
        .collect();
    // Green while something runs for it, yellow while it waits on the
    // person, red when it failed, clear while nothing happens.
    assert_eq!(
        dots,
        [
            dot("status-ok", DotFill::Solid, false),
            dot("status-warn", DotFill::Half, false),
            dot("status-warn", DotFill::Half, false),
            dot("status-error", DotFill::Split, false),
            dot("status-warn", DotFill::Half, false),
            dot("muted-foreground", DotFill::Ring, false),
            dot("muted-foreground", DotFill::Ring, false),
            dot("muted-foreground", DotFill::Ring, true),
        ]
    );
    // A Sent intent's dot is its agent's.
    let sent = intent("g", IntentState::Sent, Phase::Review);
    let done = intent_dot(&sent, Some(state_dot(StateKind::Done)), None);
    assert_eq!(done, state_dot(StateKind::Done));
    assert_eq!(done, dot("status-warn", DotFill::Half, false));
    let working = intent_dot(&sent, Some(state_dot(StateKind::Working)), None);
    assert_eq!(working, state_dot(StateKind::Working));
    assert_eq!(working, dot("status-ok", DotFill::Solid, false));
    // A fill means one colour, the agents' dots among them: the same look
    // means the same thing in both panes.
    let states = [
        StateKind::Idle,
        StateKind::Working,
        StateKind::Quiet,
        StateKind::Done,
        StateKind::Dead,
    ]
    .map(state_dot);
    let all: Vec<DotStyle> = dots.into_iter().chain(states).collect();
    for one in &all {
        for two in &all {
            assert!(
                one.fill != two.fill || one.token == two.token,
                "{one:?} and {two:?} share a fill with another colour"
            );
        }
    }
}

#[test]
fn a_queued_intent_whose_program_is_held_is_blocked() {
    let blocked = dot("status-error", DotFill::Split, false);
    assert_eq!(
        blocked,
        state_dot(StateKind::Dead),
        "the stopped agent's dot"
    );
    let warnings = [ProgramWarning::Held, ProgramWarning::CannotRun];
    let queued = intent("f", IntentState::Queued, Phase::Review);
    for warning in warnings {
        assert_eq!(
            intent_dot(&queued, None, Some(warning)),
            blocked,
            "{warning:?}"
        );
    }
    assert_eq!(
        intent_dot(&queued, None, None),
        dot("muted-foreground", DotFill::Ring, false),
        "its program fine: clear"
    );
    // A warning changes no other state's dot: a Sent intent's is its agent's.
    let others = one_of_each()
        .into_iter()
        .filter(|(label, _)| *label != "Queued");
    for (label, intent) in others {
        for warning in warnings {
            assert_eq!(
                intent_dot(&intent, None, Some(warning)),
                intent_dot(&intent, None, None),
                "{label}, {warning:?}"
            );
        }
    }
    let sent = intent("g", IntentState::Sent, Phase::Review);
    let done = Some(state_dot(StateKind::Done));
    assert_eq!(
        intent_dot(&sent, done, Some(ProgramWarning::Held)),
        state_dot(StateKind::Done)
    );
}

#[test]
fn cards_are_filtered_and_ordered() {
    let now = DateTime::parse_from_rfc3339("2026-11-26T10:15:00-08:00").unwrap();
    let mut a = agent("worker");
    a.color.h = 210.0;
    let mut sent = intent("sent-one", IntentState::Sent, Phase::Review);
    sent.agent_id = Some(a.id);
    sent.updated_at = utc("2026-11-26T14:00:00Z");
    let mut sent_orphan = intent("sent-orphan", IntentState::Sent, Phase::Review);
    sent_orphan.agent_id = Some(helmsmith_protocol::ids::AgentId::new());
    sent_orphan.updated_at = utc("2026-11-26T13:00:00Z");
    let mut review = draft("review-one", Phase::Review);
    review.content.current_behavior = "# Heading\nBody".into();
    review.updated_at = utc("2026-11-26T15:00:00Z");
    let model = model_with(
        vec![sent.clone(), sent_orphan.clone(), review.clone()],
        vec![a],
        vec![],
    );

    let all = intent_cards(&model, IntentFilterChoice::All, now);
    let slugs: Vec<_> = all.iter().map(|c| c.slug.as_str()).collect();
    assert_eq!(slugs, ["review-one", "sent-one", "sent-orphan"]);
    let hues: Vec<_> = all.iter().map(|c| c.accent_hue).collect();
    assert_eq!(hues, [None, Some(210.0), None]);
    assert_eq!(all[0].title, "Review one");
    assert_eq!(all[0].id, review.id);
    assert_eq!(all[0].a11y_label, "Review one, Review");
    assert_eq!(all[0].preview.heading.as_deref(), Some("Heading"));
    assert_eq!(all[0].preview.line.as_deref(), Some("Body"));
    // The agent is Idle: the idle dot.
    assert_eq!(all[1].dot, dot("muted-foreground", DotFill::Ring, false));

    let only_sent = intent_cards(&model, IntentFilterChoice::Sent, now);
    assert_eq!(only_sent.len(), 2);
    assert_eq!(
        only_sent[1].dot,
        dot("muted-foreground", DotFill::Ring, false),
        "no agent in the model"
    );
    assert!(intent_cards(&model, IntentFilterChoice::Resolved, now).is_empty());
}

#[test]
fn empty_texts() {
    let never = ShellModel::new();
    assert_eq!(
        list_empty_text(&never, IntentFilterChoice::All),
        Some(NOT_CONNECTED_TEXT)
    );
    let loaded_empty = model_with(vec![], vec![], vec![]);
    assert_eq!(
        list_empty_text(&loaded_empty, IntentFilterChoice::All),
        Some("No intents yet. Press + to describe what you want.")
    );
    let one = model_with(vec![draft("a", Phase::Review)], vec![], vec![]);
    assert_eq!(
        list_empty_text(&one, IntentFilterChoice::Sent),
        Some("No intents match this filter.")
    );
    assert_eq!(list_empty_text(&one, IntentFilterChoice::All), None);
    // Loaded once, then the connection drops: the list still stands.
    let mut dropped = model_with(vec![draft("a", Phase::Review)], vec![], vec![]);
    dropped.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(list_empty_text(&dropped, IntentFilterChoice::All), None);
}

#[test]
fn section_counters_and_status() {
    let mut c = draft("s", Phase::Questions).content;
    c.questions = vec![
        question(
            "a?",
            &["Yes"],
            Answer::Option {
                option_id: "o1".into(),
            },
        ),
        question("b?", &["Yes"], Answer::Skipped),
        question("c?", &["Yes"], Answer::Unanswered),
    ];
    let q = section_vm(&c, SectionKind::Questions);
    assert_eq!(q.title, "Questions");
    assert_eq!(q.counter, "2 of 3 answered");
    assert_eq!(q.status, "1 to answer");
    assert!(q.starts_open);
    assert_eq!((q.pending, q.skipped), (1, 0));

    c.criteria = vec![
        item("a", ItemStatus::Accepted),
        item("b", ItemStatus::Accepted),
        item("c", ItemStatus::Dropped),
    ];
    let s = section_vm(&c, SectionKind::Criteria);
    assert_eq!(s.title, "Acceptance criteria");
    assert_eq!(s.counter, "2 of 2 accepted");
    assert_eq!(s.status, "✓ done");
    assert_eq!(s.skipped, 1);
    assert!(!s.starts_open);

    let stories = section_vm(&c, SectionKind::Stories);
    assert_eq!(stories.title, "Stories");
    assert_eq!(stories.counter, "0 of 0 accepted");
    assert_eq!(stories.status, "none");
    assert!(!stories.starts_open);

    c.preconditions = vec![
        item("p", ItemStatus::Pending),
        item("q", ItemStatus::Accepted),
    ];
    let p = section_vm(&c, SectionKind::Preconditions);
    assert_eq!(p.counter, "1 of 2 accepted");
    assert_eq!(p.status, "1 to review");
    assert!(p.starts_open);

    c.depends_on = vec![item("d", ItemStatus::Pending)];
    let d = section_vm(&c, SectionKind::DependsOn);
    assert_eq!(d.title, "Depends on");
    assert_eq!(
        (d.counter.as_str(), d.status.as_str()),
        ("0 picked", "1 to review")
    );
    c.depends_on = vec![item("d", ItemStatus::Dropped)];
    let d = section_vm(&c, SectionKind::DependsOn);
    assert_eq!(
        (d.counter.as_str(), d.status.as_str()),
        ("0 picked", "none")
    );
    c.depends_on = vec![item("d", ItemStatus::Accepted)];
    let d = section_vm(&c, SectionKind::DependsOn);
    assert_eq!(
        (d.counter.as_str(), d.status.as_str()),
        ("1 picked", "✓ done")
    );

    assert_eq!(
        SectionKind::ALL.map(SectionKind::as_str),
        [
            "questions",
            "preconditions",
            "criteria",
            "stories",
            "depends_on"
        ]
    );
    assert_eq!(section_items(&c, SectionKind::Questions).len(), 0);
    assert_eq!(section_items(&c, SectionKind::Criteria).len(), 3);
    assert_eq!(section_items(&c, SectionKind::DependsOn).len(), 1);
}

#[test]
fn answers() {
    let yes = question(
        "q",
        &["Yes", "No"],
        Answer::Option {
            option_id: "o1".into(),
        },
    );
    assert_eq!(answer_text(&yes).as_deref(), Some("→ Yes"));
    let skipped = question("q", &["Yes"], Answer::Skipped);
    assert_eq!(answer_text(&skipped).as_deref(), Some("→ Skipped"));
    let open = question("q", &["Yes"], Answer::Unanswered);
    assert_eq!(answer_text(&open), None);
}

#[test]
fn polishing_sentence() {
    assert_eq!(polishing_text(1), "Polishing… (pass 1 of 2)");
    assert_eq!(polishing_text(2), "Polishing… (pass 2 of 2)");
}

#[test]
fn body_falls_back_to_the_seed() {
    let mut i = draft("b", Phase::Review);
    assert_eq!(body_text(&i), "Seed of b");
    i.content.current_behavior = "  \n ".into();
    assert_eq!(body_text(&i), "Seed of b");
    i.content.current_behavior = "Real".into();
    assert_eq!(body_text(&i), "Real");
}

#[test]
fn header_is_editable_only_in_draft_and_complete() {
    assert!(header_editable(&draft("a", Phase::Review)));
    assert!(header_editable(&draft("a", Phase::Questions)));
    assert!(header_editable(&draft(
        "a",
        Phase::Failed {
            pass: 1,
            message: "x".into()
        }
    )));
    assert!(!header_editable(&draft("a", Phase::Polishing { pass: 1 })));
    assert!(header_editable(&intent(
        "a",
        IntentState::Complete,
        Phase::Review
    )));
    for state in [
        IntentState::Queued,
        IntentState::Sent,
        IntentState::Resolved,
    ] {
        assert!(!header_editable(&intent("a", state, Phase::Review)));
    }
}

fn depends(on: &Intent) -> Item {
    let mut it = item("dep", ItemStatus::Accepted);
    it.intent_ref = Some(on.id);
    it
}

/// The limits' moment: Saturday 2026-11-28, on a machine five hours behind
/// UTC.
const NOW: &str = "2026-11-28T10:04:05-05:00";

/// The instant of an RFC 3339 time, and its offset as a zone of one offset.
fn local(text: &str) -> (DateTime<Utc>, FixedOffset) {
    let time = DateTime::parse_from_rfc3339(text).unwrap();
    (time.with_timezone(&Utc), *time.offset())
}

/// `queued_reason` at [`NOW`], in its offset.
fn reason_now(model: &ShellModel, intent: &Intent) -> String {
    let (now, zone) = local(NOW);
    queued_reason(model, intent, now, &zone)
}

#[test]
fn queued_reasons() {
    let a = intent("a-one", IntentState::Queued, Phase::Review);
    let b = intent("b-two", IntentState::Sent, Phase::Review);
    let done = intent("c-three", IntentState::Resolved, Phase::Review);
    let mut me = intent("me", IntentState::Queued, Phase::Review);
    me.content.depends_on = vec![depends(&a), depends(&b)];
    let model = model_with(
        vec![a.clone(), b.clone(), done.clone(), me.clone()],
        vec![],
        vec![],
    );
    assert_eq!(
        reason_now(&model, &me),
        "Waiting for a-one, b-two to be resolved."
    );

    me.content.depends_on = vec![depends(&done)];
    assert_eq!(reason_now(&model, &me), "Waiting for a free agent slot.");

    let mut pending = depends(&a);
    pending.status = ItemStatus::Pending;
    me.content.depends_on = vec![pending];
    assert_eq!(reason_now(&model, &me), "Waiting for a free agent slot.");

    let mut ghost = item("dep", ItemStatus::Accepted);
    ghost.intent_ref = Some(IntentId::new());
    me.content.depends_on = vec![ghost];
    assert_eq!(
        reason_now(&model, &me),
        "Waiting for another intent to be resolved."
    );
}

const SLOT_TEXT: &str = "Waiting for a free agent slot.";
const HOLDER_TEXT: &str = "Waiting for \"Fix the zoom\" to be resolved or its agent closed. \
     One intent works in this folder at a time.";
const WORKING_TEXT: &str = "Waiting: another agent is working in this folder.";

/// `me`'s repository: a plain folder, or a git repository.
fn repo_of(me: &Intent, plain: bool) -> Repo {
    Repo {
        id: me.repo_id,
        path: "/src/notes".into(),
        source_control: (!plain).then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: me.created_at,
    }
}

/// An agent of `me`'s repository in `state`, working in place or not.
fn agent_of(
    me: &Intent,
    name: &str,
    state: AgentState,
    in_place: bool,
) -> helmsmith_protocol::agent::Agent {
    helmsmith_protocol::agent::Agent {
        repo_id: me.repo_id,
        state,
        branch: (!in_place).then(|| format!("agent/{name}")),
        ..agent(name)
    }
}

/// An intent of `me`'s repository titled `title`, sent `minutes` after the
/// fixture time by `agent`.
fn sent_by(title: &str, minutes: i64, agent: &helmsmith_protocol::agent::Agent) -> Intent {
    let mut sent = intent(
        &title.to_lowercase().replace(' ', "-"),
        IntentState::Sent,
        Phase::Review,
    );
    sent.content.title = title.to_owned();
    sent.agent_id = Some(agent.id);
    sent.sent_at = sent.sent_at.map(|at| at + Duration::minutes(minutes));
    sent.updated_at += Duration::minutes(minutes);
    sent
}

#[test]
fn a_queued_intent_on_a_plain_folder_says_what_holds_the_folder() {
    let me = intent("me", IntentState::Queued, Phase::Review);
    let first_agent = agent_of(&me, "Mercury", AgentState::Done, true);
    let later_agent = agent_of(&me, "Venus", AgentState::Done, true);
    let first = sent_by("Fix the zoom", 1, &first_agent);
    let later = sent_by("Later work", 5, &later_agent);
    let reason = |intents: Vec<Intent>, agents, plain| {
        let model = model_with(intents, agents, vec![repo_of(&me, plain)]);
        reason_now(&model, &me)
    };

    // A sent intent whose agent is open holds the folder; of two, the one
    // sent first is named, by its title.
    let both = vec![later.clone(), first.clone(), me.clone()];
    let agents = vec![first_agent.clone(), later_agent.clone()];
    assert_eq!(reason(both.clone(), agents.clone(), true), HOLDER_TEXT);

    // Its agent closed: an agent that works in place and is in a turn.
    for state in [AgentState::Working, AgentState::Quiet] {
        let chatting = agent_of(&me, "Mars", state, true);
        assert_eq!(
            reason(vec![first.clone(), me.clone()], vec![chatting], true),
            WORKING_TEXT,
            "{state:?}"
        );
    }

    // Nothing holds it: an idle agent in place, a busy agent with its own
    // worktree, or a busy agent of another repository.
    let idle = agent_of(&me, "Mars", AgentState::Idle, true);
    let worktree = agent_of(&me, "Jupiter", AgentState::Working, false);
    let elsewhere = helmsmith_protocol::agent::Agent {
        repo_id: RepoId::new(),
        ..agent_of(&me, "Saturn", AgentState::Working, true)
    };
    assert_eq!(
        reason(
            vec![first.clone(), me.clone()],
            vec![idle, worktree, elsewhere],
            true
        ),
        SLOT_TEXT
    );
    assert_eq!(reason(vec![me.clone()], vec![], true), SLOT_TEXT);

    // A git repository keeps the slot sentence in every case.
    let mut busy = agents.clone();
    busy.push(agent_of(&me, "Mars", AgentState::Working, true));
    assert_eq!(reason(both, busy, false), SLOT_TEXT);

    // A dependency still waiting is said first.
    let mut waits = me.clone();
    waits.content.depends_on = vec![depends(&first)];
    let model = model_with(
        vec![first.clone(), waits.clone()],
        vec![first_agent],
        vec![repo_of(&me, true)],
    );
    assert_eq!(
        reason_now(&model, &waits),
        "Waiting for fix-the-zoom to be resolved."
    );
}

/// A status of the limits that holds only `holds`, read at [`NOW`].
fn holding(holds: Vec<Hold>) -> LimitsStatus {
    let (at, _) = local(NOW);
    let period = PeriodUsage {
        from: at,
        to: at,
        counted_tokens: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_creation_tokens: 0,
        cache_read_tokens: 0,
        cost_usd: None,
        runs: 0,
    };
    LimitsStatus {
        at,
        machine: MachineStatus {
            cpu_percent: None,
            memory: None,
            disks: Vec::new(),
        },
        usage: UsageStatus {
            day: period.clone(),
            week: period,
        },
        plan: Vec::new(),
        holds,
        plan_notes: Vec::new(),
    }
}

/// `model` with `holds` loaded as its limits status.
fn held(mut model: ShellModel, holds: Vec<Hold>) -> ShellModel {
    model.apply(Action::LimitsLoaded(holding(holds)));
    model
}

/// `model` with Claude Code held for `reason` in the sign-ins overview.
fn signed_out_of(mut model: ShellModel, reason: SignInHoldReason) -> ShellModel {
    let mut overview = common::sign_ins::overview(15);
    overview.sign_ins.push(common::sign_ins::held(
        common::sign_ins::claude_row(SignInChoice::Machine, &[]),
        reason,
    ));
    model.apply(Action::SignInsLoaded(overview));
    model
}

#[test]
fn a_queued_intent_of_a_held_program_says_how_to_fix_it() {
    const MEMORY_TEXT: &str = "Waiting: 3.1 GB of memory is free. The limit is 4 GB.";
    let me = intent("me", IntentState::Queued, Phase::Review);
    let memory = Hold::Memory {
        available_bytes: 3_328_599_654,
        min_free_gb: 4,
    };
    let reason_of = |reason, me: &Intent, others: Vec<Intent>| {
        let mut intents = others;
        intents.push(me.clone());
        let model = held(model_with(intents, vec![], vec![]), vec![memory.clone()]);
        reason_now(&signed_out_of(model, reason), me)
    };
    for (reason, text) in [
        (
            SignInHoldReason::SignedOut,
            "Waiting: Claude Code is not signed in. Sign-ins says how.",
        ),
        (
            SignInHoldReason::Gone,
            "Waiting: Claude Code is not signed in. Sign-ins says how.",
        ),
        (
            SignInHoldReason::Refused,
            "Waiting: Claude Code's sign-in was refused. Sign it in again, then press Try again in Sign-ins.",
        ),
        (
            SignInHoldReason::AccountOnHold,
            "Waiting: Claude Code's sign-in was refused. Sign it in again, then press Try again in Sign-ins.",
        ),
        (
            SignInHoldReason::Organization,
            "Waiting: Claude Code's sign-in was refused. Sign it in again, then press Try again in Sign-ins.",
        ),
        (
            SignInHoldReason::OtherSignIn,
            "Waiting: Claude Code uses another sign-in than the one assigned. Sign-ins says which.",
        ),
    ] {
        assert_eq!(reason_of(reason, &me, vec![]), text, "{reason:?}");
    }
    // Not a sign-in's reasons: the limits hold reads.
    for reason in [SignInHoldReason::Limit, SignInHoldReason::Failing] {
        assert_eq!(reason_of(reason, &me, vec![]), MEMORY_TEXT, "{reason:?}");
    }

    // An intent of another program: the limits hold, or the free slot.
    let mut codex = me.clone();
    codex.program = Some(AgentProgram::Codex);
    assert_eq!(
        reason_of(SignInHoldReason::SignedOut, &codex, vec![]),
        MEMORY_TEXT
    );
    let model = signed_out_of(
        model_with(vec![codex.clone()], vec![], vec![]),
        SignInHoldReason::SignedOut,
    );
    assert_eq!(reason_now(&model, &codex), SLOT_TEXT);

    // The order: a dependency first, a held folder second, then this, then
    // a limits hold.
    let mut waits = me.clone();
    let blocker = intent("blocker", IntentState::Queued, Phase::Review);
    waits.content.depends_on = vec![depends(&blocker)];
    assert_eq!(
        reason_of(SignInHoldReason::SignedOut, &waits, vec![blocker.clone()]),
        "Waiting for blocker to be resolved."
    );
    let first_agent = agent_of(&me, "Mercury", AgentState::Done, true);
    let first = sent_by("Fix the zoom", 1, &first_agent);
    let model = held(
        model_with(
            vec![first, me.clone()],
            vec![first_agent],
            vec![repo_of(&me, true)],
        ),
        vec![memory.clone()],
    );
    assert_eq!(
        reason_now(&signed_out_of(model, SignInHoldReason::SignedOut), &me),
        HOLDER_TEXT
    );
}

#[test]
fn a_queued_agy_intent_of_a_refused_agy_names_try_again() {
    let mut me = intent("me", IntentState::Queued, Phase::Review);
    me.program = Some(AgentProgram::Agy);
    let mut row = common::sign_ins::claude_row(SignInChoice::Machine, &[]);
    row.id = "agents:agy".into();
    row.program = Some(AgentProgram::Agy);
    row.name = "agy".into();
    for reason in [
        SignInHoldReason::Refused,
        SignInHoldReason::AccountOnHold,
        SignInHoldReason::Organization,
    ] {
        let mut overview = common::sign_ins::overview(15);
        overview
            .sign_ins
            .push(common::sign_ins::held(row.clone(), reason));
        let mut model = model_with(vec![me.clone()], vec![], vec![]);
        model.apply(Action::SignInsLoaded(overview));
        assert_eq!(
            reason_now(&model, &me),
            "Waiting: agy's sign-in was refused. Sign it in again, then press Try again in Sign-ins.",
            "{reason:?}"
        );
    }
}

#[test]
fn a_queued_intent_names_the_first_hold_that_applies_to_it() {
    const MEMORY_TEXT: &str = "Waiting: 3.1 GB of memory is free. The limit is 4 GB.";
    const SPACING_TEXT: &str = "Waiting: measuring the machine before the next agent starts.";
    let me = intent("me", IntentState::Queued, Phase::Review);
    let disk_of = |repo_id| Hold::Disk {
        repo_id: Some(repo_id),
        available_bytes: 8_804_682_957,
        min_free_gb: 10,
    };
    let elsewhere = disk_of(RepoId::new());
    let memory = Hold::Memory {
        available_bytes: 3_328_599_654,
        min_free_gb: 4,
    };
    let spacing = Hold::Spacing {
        until: utc("2026-11-28T15:05:00Z"),
    };
    let holds = vec![elsewhere.clone(), memory.clone(), spacing.clone()];
    let reason = |holds: Vec<Hold>| {
        reason_now(
            &held(model_with(vec![me.clone()], vec![], vec![]), holds),
            &me,
        )
    };

    // A disk hold of another repository is never this intent's reason, and
    // `spacing` comes after every other hold, wherever the status lists it.
    assert_eq!(reason(holds.clone()), MEMORY_TEXT);
    assert_eq!(reason(vec![spacing.clone(), memory.clone()]), MEMORY_TEXT);
    assert_eq!(reason(vec![elsewhere.clone()]), SLOT_TEXT);
    assert_eq!(
        reason(vec![disk_of(me.repo_id)]),
        "Waiting: 8.2 GB of disk space is free where this repository is. The limit is 10 GB."
    );
    assert_eq!(reason(vec![spacing.clone()]), SPACING_TEXT);
    assert_eq!(reason(vec![]), SLOT_TEXT);

    // Its dependencies come first, under the same holds.
    let a = intent("a-one", IntentState::Queued, Phase::Review);
    let mut waits = me.clone();
    waits.content.depends_on = vec![depends(&a)];
    let model = held(
        model_with(vec![a.clone(), waits.clone()], vec![], vec![]),
        holds.clone(),
    );
    assert_eq!(
        reason_now(&model, &waits),
        "Waiting for a-one to be resolved."
    );

    // Then its folder: on a plain folder another intent holds.
    let holder_agent = agent_of(&me, "Mercury", AgentState::Done, true);
    let holder = sent_by("Fix the zoom", 1, &holder_agent);
    let model = held(
        model_with(
            vec![holder, me.clone()],
            vec![holder_agent],
            vec![repo_of(&me, true)],
        ),
        holds.clone(),
    );
    assert_eq!(reason_now(&model, &me), HOLDER_TEXT);

    // No status loaded: the slot.
    assert_eq!(
        reason_now(&model_with(vec![me.clone()], vec![], vec![]), &me),
        SLOT_TEXT
    );
}

#[test]
fn a_claude_code_intent_does_not_wait_for_agys_plan() {
    const AGY_PLAN_TEXT: &str = "Waiting: the plan's usage limit is reached. It resets at 1:10 PM.";
    let (now, zone) = local(NOW);
    let status = holding(vec![Hold::Plan {
        program: AgentProgram::Agy,
        window: "gemini_models.five_hour".to_owned(),
        resets_at: Some(utc("2026-11-28T18:10:00Z")),
        until: utc("2026-11-28T18:10:00Z"),
    }]);
    let claude_code = Holds {
        limits: Some(&status),
        sign_ins: None,
        programs: None,
        default_program: AgentProgram::ClaudeCode,
        warnings: &[],
        groups: None,
    };
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mut agy = me.clone();
    agy.program = Some(AgentProgram::Agy);
    let reason = |holds: Holds<'_>, intent: &Intent| {
        queued_reason_for(&[intent], &[], &[], holds, intent, now, &zone)
    };

    // An intent of no program is the defaults' program's, Claude Code's:
    // agy's plan does not hold it.
    assert_eq!(reason(claude_code, &me), SLOT_TEXT);
    // agy's own intent waits for its plan.
    assert_eq!(reason(claude_code, &agy), AGY_PLAN_TEXT);
    // Where the defaults' program is agy, an intent of no program is agy's.
    let agy_default = Holds {
        default_program: AgentProgram::Agy,
        ..claude_code
    };
    assert_eq!(reason(agy_default, &me), AGY_PLAN_TEXT);
    let mut claude = me.clone();
    claude.program = Some(AgentProgram::ClaudeCode);
    assert_eq!(reason(agy_default, &claude), SLOT_TEXT);
}

#[test]
fn a_held_program_waits_after_a_sign_in_hold_and_before_a_limits_hold() {
    let (now, zone) = local(NOW);
    let agy = common::programs::held(
        program_entry(AgentProgram::Agy, ProgramState::Ok),
        HoldReason::Limit,
        Some(utc("2026-11-28T19:40:00Z")),
    );
    let programs = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        agy,
    ]);
    let plan = holding(vec![Hold::Plan {
        program: AgentProgram::Agy,
        window: "gemini_models.five_hour".to_owned(),
        resets_at: Some(utc("2026-11-28T18:10:00Z")),
        until: utc("2026-11-28T18:10:00Z"),
    }]);
    let warnings = program_warnings(
        Some(&programs),
        &Where::ThisComputer,
        Some(&plan),
        now,
        &zone,
    );
    let holds = Holds {
        limits: Some(&plan),
        sign_ins: None,
        programs: Some(&programs),
        default_program: AgentProgram::ClaudeCode,
        warnings: &warnings,
        groups: None,
    };
    let mut agys = intent("agy-work", IntentState::Queued, Phase::Review);
    agys.program = Some(AgentProgram::Agy);
    let reason = |holds: Holds<'_>, intent: &Intent| {
        queued_reason_for(&[intent], &[], &[], holds, intent, now, &zone)
    };
    // The program hold beats the plan hold of the same program.
    assert_eq!(
        reason(holds, &agys),
        "Waiting: agy's usage limit is reached. agy is tried again at 2:40 PM."
    );
    // A Claude Code intent waits for a free slot, not for agy.
    let mine = intent("me", IntentState::Queued, Phase::Review);
    assert_eq!(reason(holds, &mine), SLOT_TEXT);
    // agy's sign-in held refused: the built line first.
    let overview = SignInsOverview {
        interval_mins: Some(15),
        sign_ins: vec![sign_in_held(agy_row(&[]), SignInHoldReason::Refused)],
    };
    let with_sign_in = Holds {
        sign_ins: Some(&overview),
        ..holds
    };
    assert!(reason(with_sign_in, &agys).starts_with("Waiting: agy's sign-in was refused."));
    // agy probing.
    let mut trying = programs.clone();
    trying.programs[1] = probing(trying.programs[1].clone());
    let while_probing = Holds {
        programs: Some(&trying),
        ..holds
    };
    assert_eq!(
        reason(while_probing, &agys),
        "Waiting: agy is being tried again with one intent first."
    );
}

/// `model` with `entries` loaded as its programs status.
fn with_programs(mut model: ShellModel, entries: Vec<ProgramStatus>) -> ShellModel {
    model.apply(Action::ProgramsLoaded(status_of(entries)));
    model
}

/// A memory hold of the limits status, which holds every intent.
fn memory_hold() -> Hold {
    Hold::Memory {
        available_bytes: 3_328_599_654,
        min_free_gb: 4,
    }
}

#[test]
fn a_queued_intent_of_a_program_that_cannot_run_says_so() {
    let me = intent("me", IntentState::Queued, Phase::Review);
    let mut of_codex = intent("fix-the-pan", IntentState::Queued, Phase::Review);
    of_codex.program = Some(AgentProgram::Codex);
    let mut of_agy = intent("fix-the-zoom", IntentState::Queued, Phase::Review);
    of_agy.program = Some(AgentProgram::Agy);
    let intents = vec![me.clone(), of_codex.clone(), of_agy.clone()];
    let model = with_programs(
        model_with(intents, vec![], vec![]),
        vec![
            program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            program_entry(AgentProgram::Agy, ProgramState::Missing),
            program_entry(AgentProgram::Codex, ProgramState::Unsupported),
        ],
    );
    assert_eq!(reason_now(&model, &of_codex), "Waiting: Codex cannot run.");
    assert_eq!(reason_now(&model, &of_agy), "Waiting: agy cannot run.");
    // Claude Code, the default, runs: the free slot.
    assert_eq!(reason_now(&model, &me), SLOT_TEXT);
    // Before a limits hold that applies to it.
    assert_eq!(
        reason_now(&held(model, vec![memory_hold()]), &of_codex),
        "Waiting: Codex cannot run."
    );

    // An intent of no program of its own, when the default cannot run.
    let model = with_programs(
        model_with(vec![me.clone()], vec![], vec![]),
        vec![program_entry(
            AgentProgram::ClaudeCode,
            ProgramState::TurnedOff,
        )],
    );
    assert_eq!(reason_now(&model, &me), "Waiting: Claude Code cannot run.");
}

#[test]
fn a_hold_with_no_end_says_its_program_is_held() {
    let mut of_agy = intent("me", IntentState::Queued, Phase::Review);
    of_agy.program = Some(AgentProgram::Agy);
    let agy_held = |reason| {
        with_programs(
            model_with(vec![of_agy.clone()], vec![], vec![]),
            vec![common::programs::held(
                program_entry(AgentProgram::Agy, ProgramState::Ok),
                reason,
                None,
            )],
        )
    };
    // No end, so no time to wait for: its program is held, said before a
    // limits hold that applies to it.
    for reason in [
        HoldReason::Limit,
        HoldReason::Failing,
        HoldReason::Unrecognised,
    ] {
        let model = agy_held(reason);
        assert_eq!(
            reason_now(&model, &of_agy),
            "Waiting: agy is held.",
            "{reason:?}"
        );
        assert_eq!(
            reason_now(&held(model, vec![memory_hold()]), &of_agy),
            "Waiting: agy is held.",
            "{reason:?}, under a memory hold"
        );
    }

    // A sign-in hold's sentence still comes first.
    let mine = intent("mine", IntentState::Queued, Phase::Review);
    let model = with_programs(
        model_with(vec![mine.clone()], vec![], vec![]),
        vec![common::programs::held(
            program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            HoldReason::SignedOut,
            None,
        )],
    );
    assert_eq!(reason_now(&model, &mine), "Waiting: Claude Code is held.");
    assert_eq!(
        reason_now(&signed_out_of(model, SignInHoldReason::SignedOut), &mine),
        "Waiting: Claude Code is not signed in. Sign-ins says how."
    );
}

/// agy's status entries: held for each reason, with an end and without,
/// being tried again or not; each state agy cannot run in; and too old with
/// no versions and no sentence, which has no status line.
fn agy_entries() -> Vec<ProgramStatus> {
    let until = Some(utc("2026-11-28T19:40:00Z"));
    let mut entries = Vec::new();
    for reason in [
        HoldReason::Limit,
        HoldReason::Refused,
        HoldReason::Failing,
        HoldReason::AccountOnHold,
        HoldReason::Organization,
        HoldReason::SignedOut,
        HoldReason::OtherSignIn,
        HoldReason::Gone,
        HoldReason::Unrecognised,
    ] {
        for end in [None, until] {
            let entry = common::programs::held(
                program_entry(AgentProgram::Agy, ProgramState::Ok),
                reason,
                end,
            );
            entries.push(probing(entry.clone()));
            entries.push(entry);
        }
    }
    for state in [
        ProgramState::TurnedOff,
        ProgramState::Unsupported,
        ProgramState::Missing,
        ProgramState::TooOld,
    ] {
        entries.push(program_entry(AgentProgram::Agy, state));
    }
    let mut unread = program_entry(AgentProgram::Agy, ProgramState::TooOld);
    unread.version = None;
    unread.minimum = None;
    unread.message = None;
    entries.push(unread);
    entries
}

#[test]
fn a_blocked_queued_card_never_waits_for_a_free_agent_slot() {
    let (now, zone) = local(NOW);
    let mut of_agy = intent("fix-the-zoom", IntentState::Queued, Phase::Review);
    of_agy.program = Some(AgentProgram::Agy);
    let blocked = state_dot(StateKind::Dead);
    let mut kinds = Vec::new();
    for entry in agy_entries() {
        let what = format!("{entry:?}");
        let status = status_of(vec![
            program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            entry,
        ]);
        // What the Intents pane reads: the card's dot and the opened
        // intent's sentence, from one list of warnings.
        let warnings = program_warnings(Some(&status), &Where::ThisComputer, None, now, &zone);
        let programs = RowPrograms {
            default: Some(AgentProgram::ClaudeCode),
            warnings: warnings.clone(),
            ..RowPrograms::default()
        };
        let card = intent_cards_for(
            &[&of_agy],
            &[],
            IntentFilterChoice::All,
            now.with_timezone(&zone),
            &programs,
            Circle,
            None,
            false,
        )
        .remove(0);
        let holds = Holds {
            limits: None,
            sign_ins: None,
            programs: Some(&status),
            default_program: AgentProgram::ClaudeCode,
            warnings: &warnings,
            groups: None,
        };
        let reason = queued_reason_for(&[&of_agy], &[], &[], holds, &of_agy, now, &zone);
        let kind = programs.warning_kind_of(AgentProgram::Agy);
        assert_eq!(card.dot == blocked, kind.is_some(), "{what}");
        if kind.is_some() {
            assert_ne!(reason, SLOT_TEXT, "{kind:?}, {what}");
        }
        kinds.extend(kind);
    }
    for kind in [ProgramWarning::Held, ProgramWarning::CannotRun] {
        assert!(kinds.contains(&kind), "{kind:?} is walked: {kinds:?}");
    }
}

#[test]
fn a_queued_intent_keeps_the_last_reason_known_while_not_connected() {
    let me = intent("me", IntentState::Queued, Phase::Review);
    let day = Hold::TokensDay {
        used: 5_100_000,
        budget: 5_000_000,
        until: utc("2026-11-29T05:00:00Z"),
    };
    let mut model = held(model_with(vec![me.clone()], vec![], vec![]), vec![day]);
    model.apply(Action::ConnectionChanged(Connection::Reconnecting));

    // The last status the model has, with its hold.
    assert_eq!(
        reason_now(&model, &me),
        "Waiting: today's token budget (5M) is used. A new day starts at 12:00 AM."
    );
    // Read on Sunday morning, that midnight has passed: it reads with its
    // date, never as the midnight that began the day.
    let (sunday, zone) = local("2026-11-29T08:00:00-05:00");
    assert_eq!(
        queued_reason(&model, &me, sunday, &zone),
        "Waiting: today's token budget (5M) is used. A new day starts on Nov 29 at 12:00 AM."
    );
}

#[test]
fn dependencies_resolve_through_the_model() {
    let a = intent("a-one", IntentState::Queued, Phase::Review);
    let model = model_with(vec![a.clone()], vec![], vec![]);
    let known = dependency_vm(&model, &depends(&a));
    assert_eq!(known.slug.as_deref(), Some("a-one"));
    assert_eq!(known.title, "A one");
    assert_eq!(known.status, ItemStatus::Accepted);
    let mut ghost = item("Needs the thing", ItemStatus::Pending);
    ghost.intent_ref = Some(IntentId::new());
    let unknown = dependency_vm(&model, &ghost);
    assert_eq!(unknown.slug, None);
    assert_eq!(unknown.title, "Needs the thing");
    assert_eq!(unknown.item_id, ghost.id);
    let plain = dependency_vm(&model, &item("No ref", ItemStatus::Dropped));
    assert_eq!((plain.slug, plain.title.as_str()), (None, "No ref"));
}

fn repo(at: &str) -> Repo {
    Repo {
        id: RepoId::new(),
        path: "/tmp/r".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: utc(at),
    }
}

#[test]
fn default_repo_prefers_the_last_used() {
    let old = repo("2026-11-01T00:00:00Z");
    let new = repo("2026-11-20T00:00:00Z");
    let repos = vec![new.clone(), old.clone()];
    assert_eq!(default_repo(&repos, None), Some(old.id));
    assert_eq!(default_repo(&repos, Some(new.id)), Some(new.id));
    assert_eq!(default_repo(&repos, Some(RepoId::new())), Some(old.id));
    assert_eq!(default_repo(&[], Some(new.id)), None);
}

#[test]
fn error_sentences() {
    assert_eq!(
        intent_error_text(&LinkError::NotConnected),
        NOT_CONNECTED_TEXT
    );
    assert_eq!(
        intent_error_text(&LinkError::Stopped),
        "The daemon link has stopped"
    );
    for (code, text) in [
        ("polishing", "The intent is still being polished."),
        (
            "invalid_state",
            "The intent changed, so this is no longer possible.",
        ),
        ("already_answered", "That question is already answered."),
        (
            "dependency_cycle",
            "Those intents would depend on each other.",
        ),
        (
            "dependency_cross_repo",
            "A dependency must be in the same repository.",
        ),
        ("intent_not_found", "That intent no longer exists."),
        ("repo_not_found", "That repository no longer exists."),
        // A send refused while another agent works in the plain folder.
        ("folder_busy", "Another agent is working in this folder."),
    ] {
        assert_eq!(intent_error_text(&api_error(code, "raw daemon text")), text);
    }
    assert_eq!(
        intent_error_text(&api_error("weird", "store:  bad  thing")),
        "Store: bad thing"
    );
    assert_eq!(
        intent_error_text(&api_error("weird", "  \n ")),
        "The daemon could not do that."
    );
}

#[test]
fn an_intent_error_shows_no_body_that_is_not_the_daemons_and_one_bounded_line() {
    // A-M3: as `submit_error_text`.
    let proxy = FakeIntents::api_error(502, "http_502", "<html>LEAK a proxy's page</html>");
    assert_eq!(intent_error_text(&proxy), "The daemon could not do that.");
    let long = format!("line one\nline two {}", "é".repeat(500));
    let text = intent_error_text(&api_error("weird", &long));
    assert!(!text.contains('\n'), "{text:?}");
    assert_eq!(text.chars().count(), 301, "{text:?}");
    assert!(text.starts_with("Line one line two é"), "{text:?}");
    assert!(text.ends_with('…'), "{text:?}");
}

#[test]
fn an_idea_action_shows_the_daemons_sentence_for_its_state() {
    // A-M2: "the agent is still working" reaches the user.
    for message in [
        "the agent is still working",
        "the idea intent has not been sent yet",
    ] {
        let e = api_error("invalid_state", message);
        assert_eq!(idea_action_error_text(&e), capitalized_for_test(message));
        assert_eq!(
            intent_error_text(&e),
            "The intent changed, so this is no longer possible."
        );
    }
    // Every other answer as an intent command's.
    let e = api_error("intent_not_found", "LEAK");
    assert_eq!(idea_action_error_text(&e), "That intent no longer exists.");
    let proxy = FakeIntents::api_error(502, "http_502", "LEAK");
    assert_eq!(
        idea_action_error_text(&proxy),
        "The daemon could not do that."
    );
}

/// `text` with its first letter upper-case.
fn capitalized_for_test(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

const START_PREFIX: &str = "The agent could not start: ";

#[test]
fn a_long_start_error_is_one_line_and_cut() {
    // 13 + 1 + 600 characters over two lines, non-ASCII where the cut falls.
    let message = format!("no directory\n\tat /moved/{}", "é".repeat(600));
    let text = start_error_text(&message);
    assert!(!text.contains(['\n', '\t']), "{text:?}");
    let rest = text
        .strip_prefix(START_PREFIX)
        .expect("the sentence's start");
    let cut = rest
        .strip_suffix('…')
        .expect("an ellipsis where it was cut");
    assert_eq!(cut.chars().count(), 300);
    assert!(
        format!("no directory at /moved/{}", "é".repeat(600)).starts_with(cut),
        "the first 300 characters of the message on one line"
    );

    // Exactly 300 characters are kept whole.
    let fits = "a".repeat(300);
    assert_eq!(start_error_text(&fits), format!("{START_PREFIX}{fits}"));
}

#[test]
fn the_daemons_own_prefix_is_not_repeated() {
    assert_eq!(
        start_error_text("could not start the agent: no directory at /moved/repo"),
        "The agent could not start: no directory at /moved/repo"
    );
    assert_eq!(
        start_error_text("Could Not Start The Agent:  git\nfailed"),
        "The agent could not start: git failed"
    );
    // Once only.
    assert_eq!(
        start_error_text("could not start the agent: could not start the agent: x"),
        "The agent could not start: could not start the agent: x"
    );
}

#[test]
fn an_empty_start_error_is_a_plain_sentence() {
    for empty in [
        "",
        "  \n\t ",
        "could not start the agent: ",
        "could not start the agent:",
        "  Could not start the agent:  \n",
    ] {
        assert_eq!(
            start_error_text(empty),
            "The agent could not start.",
            "{empty:?}"
        );
    }
}

#[test]
fn a_short_start_error_is_unchanged() {
    assert_eq!(
        start_error_text("no directory at /moved/repo"),
        "The agent could not start: no directory at /moved/repo"
    );
}

#[test]
fn a_refusal_for_the_agent_s_environment_is_cleaned_and_sends_to_secrets() {
    assert_eq!(SEE_SECRETS, "See Settings, Secrets.");
    assert_eq!(OPEN_SECRETS_LABEL, "Open Settings, Secrets");
    let sentence = "the agent's environment could not be put together: GH_TOKEN (Fake Vault is not signed in). See Settings, Secrets.";
    let start = format!("could not start the agent: {sentence}");
    assert_eq!(
        start_error_text(&start),
        format!("The agent could not start: {sentence}")
    );
    assert!(sends_to_secrets(&start));
    assert!(sends_to_secrets(&format!(
        "polish pass 1 could not start: {sentence}\n"
    )));
    assert!(!sends_to_secrets("polish pass 1 timed out; retry"));
    assert_eq!(
        start_error_text("could not start the agent: a\u{202e}b\u{1b}c"),
        "The agent could not start: a b c"
    );
    assert_eq!(
        polish_failed_text(&format!("polish pass 1 could not start: {sentence}")),
        format!("Polish failed: polish pass 1 could not start: {sentence}")
    );
    let long = polish_failed_text(&"é".repeat(400));
    assert_eq!(
        long.strip_prefix("Polish failed: ")
            .unwrap()
            .chars()
            .count(),
        301
    );
    assert!(long.ends_with('…'));
    // Cut as a start error is: 300 characters whole, one more cut.
    let fits = "a".repeat(300);
    assert_eq!(polish_failed_text(&fits), format!("Polish failed: {fits}"));
    assert_eq!(
        polish_failed_text(&format!("{fits}b")),
        format!("Polish failed: {fits}…")
    );
    assert_eq!(
        polish_failed_text("polish pass 2 timed out;\u{202e} retry\n\tlater"),
        "Polish failed: polish pass 2 timed out; retry later"
    );
    // A message with nothing to show once cleaned: the line alone, no
    // dangling colon.
    for blank in ["", "  \n\t", "\u{200b}"] {
        assert_eq!(polish_failed_text(blank), "Polish failed.", "{blank:?}");
    }
    assert_eq!(
        intent_error_text(&api_error("agent_env_unresolved", "x\u{200b}y")),
        "X y"
    );

    // Only the daemon's own ending sends there: a text from another
    // machine's daemon that only looks like it does not.
    for lookalike in [
        format!("could not start the agent: {SEE_SECRETS} Then it stopped."),
        start.replace(SEE_SECRETS, "see settings, secrets."),
        start.replace(SEE_SECRETS, "SEE SETTINGS, SECRETS."),
        start.replace(SEE_SECRETS, "See Settings, Secrets\u{200b}."),
        start.replace(SEE_SECRETS, "See Settings, Secrets\u{202e}."),
        start.replace(SEE_SECRETS, "See\u{00a0}Settings, Secrets."),
        start.replace(SEE_SECRETS, "See Settings, Secrets"),
        format!("{start}\u{200b}"),
        String::new(),
    ] {
        assert!(!sends_to_secrets(&lookalike), "{lookalike:?}");
    }
    // White space at the end aside.
    assert!(sends_to_secrets(&format!("{start} \t\r\n")));
    assert!(sends_to_secrets(SEE_SECRETS));
}

#[test]
fn transport_errors_are_unreachable() {
    let http = LinkError::Client(helmsmith_client::ClientError::Transport(
        "http://127.0.0.1:1/bad".to_owned(),
    ));
    assert_eq!(intent_error_text(&http), DAEMON_UNREACHABLE_TEXT);
    let ws = LinkError::Client(helmsmith_client::ClientError::WebSocket(
        "connection closed".to_owned(),
    ));
    assert_eq!(intent_error_text(&ws), DAEMON_UNREACHABLE_TEXT);
}

#[test]
fn a_file_that_could_not_be_opened_is_not_a_daemon_error() {
    let file = LinkError::Client(helmsmith_client::ClientError::File {
        path: "/moved/shot.png".into(),
        source: std::io::ErrorKind::NotFound.into(),
    });
    assert_eq!(
        intent_error_text(&file),
        "A file to upload could not be opened"
    );
}

#[test]
fn idea_actions_are_shown_once_the_agent_is_done() {
    use common::feedback_submit::idea_intent;
    for (state, agent, shown) in [
        (IntentState::Resolved, None, true),
        (IntentState::Resolved, Some(AgentState::Working), true),
        (IntentState::Sent, Some(AgentState::Done), true),
        (IntentState::Sent, Some(AgentState::Working), false),
        (IntentState::Sent, Some(AgentState::Idle), false),
        (IntentState::Sent, None, false),
        (IntentState::Complete, None, false),
        (IntentState::Queued, None, false),
        (IntentState::Draft, None, false),
    ] {
        let idea = idea_intent(state, None);
        assert_eq!(
            idea_actions_shown(&idea, agent),
            shown,
            "{state:?} {agent:?}"
        );
        // Never for an intent that is no idea package.
        let plain = intent("plain", state, Phase::Review);
        assert!(!idea_actions_shown(&plain, agent), "{state:?} {agent:?}");
    }
}

#[test]
fn only_a_github_pull_request_address_is_shown() {
    assert!(shows_pull_request_url(
        "https://github.com/helmsmith-test-invalid/widgets/pull/8"
    ));
    for bad in [
        "",
        "javascript:alert(1)",
        "http://github.com/o/r/pull/8",
        "https://github.com.evil.example/o/r/pull/8",
        "https://github.com/o/r/issues/8",
        "https://github.com/o/r/pull/8/files",
        "https://github.com/o/r/pull/8?x=1",
        "https://github.com/o/r/pull/x",
        "https://github.com/../r/pull/8",
        "file:///etc/passwd",
    ] {
        assert!(!shows_pull_request_url(bad), "{bad}");
    }
    assert_eq!(
        not_done_text("The demo video:\nthe project did not start."),
        "Not done: The demo video: the project did not start."
    );
}

#[test]
fn an_idea_actions_lasting_refusals_say_the_daemons_sentence() {
    for (code, message, shown) in [
        (
            "idea_branch_missing",
            "the idea agent's branch no longer exists",
            "The idea agent's branch no longer exists",
        ),
        (
            "idea_agent_missing",
            "the idea intent's agent no longer exists",
            "The idea intent's agent no longer exists",
        ),
        (
            "idea_origin_invalid",
            "the idea intent's folder or branch is not one Submit made",
            "The idea intent's folder or branch is not one Submit made",
        ),
        (
            "idea_incomplete",
            "The idea's issue.md is missing from the agent's branch, so a pull request cannot be opened.",
            "The idea's issue.md is missing from the agent's branch, so a pull request cannot be opened.",
        ),
        (
            "unpushed_commits",
            "The default branch has commits that are not on origin. Push them first, so they are not published with this feedback.",
            "The default branch has commits that are not on origin. Push them first, so they are not published with this feedback.",
        ),
    ] {
        assert_eq!(intent_error_text(&api_error(code, message)), shown, "{code}");
    }
    // The two races keep the intent's sentence.
    assert_eq!(
        intent_error_text(&api_error("invalid_state", "the agent is still working")),
        "The intent changed, so this is no longer possible."
    );
}

/// An intent a routine called `label` made.
fn routine_intent(slug: &str, label: &str) -> Intent {
    use helmsmith_protocol::intent::{IntentOrigin, RoutineRunOrigin};
    let mut made = intent(slug, IntentState::Sent, Phase::Review);
    made.origin = Some(IntentOrigin::Routine(RoutineRunOrigin {
        run_id: helmsmith_protocol::ids::RoutineRunId::new(),
        routine_id: helmsmith_protocol::ids::RoutineId::new(),
        label: label.into(),
        automatic: true,
        records: Vec::new(),
        record_count: 0,
        model: None,
        effort: None,
    }));
    made
}

fn cards_with(intents: &[&Intent], from_routines: bool) -> Vec<IntentCardVm> {
    let (now, zone) = local(NOW);
    intent_cards_for(
        intents,
        &[],
        IntentFilterChoice::All,
        now.with_timezone(&zone),
        &RowPrograms::default(),
        Circle,
        None,
        from_routines,
    )
}

#[test]
fn routine_intents_are_hidden_unless_asked() {
    let mine = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let made = routine_intent("plan-the-day", "Start of day");
    let ids = |cards: Vec<IntentCardVm>| cards.into_iter().map(|card| card.id).collect::<Vec<_>>();
    assert_eq!(ids(cards_with(&[&mine, &made], false)), [mine.id]);
    assert_eq!(ids(cards_with(&[&mine, &made], true)), [mine.id, made.id]);
}

#[test]
fn a_routine_intent_s_card_names_its_routine() {
    let mine = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let made = routine_intent("plan-the-day", "Start of day");
    let cards = cards_with(&[&mine, &made], true);
    assert_eq!(cards[0].routine, None);
    assert_eq!(cards[1].routine.as_deref(), Some("From Start of day"));
    assert_eq!(FROM_ROUTINES_LABEL, "From routines");
}

#[test]
fn only_hidden_routine_intents_say_so() {
    let made = routine_intent("plan-the-day", "Start of day");
    let connected = Connection::Connected;
    assert_eq!(
        list_empty_text_for(&[&made], true, connected, IntentFilterChoice::All, false),
        Some(ROUTINE_INTENTS_HIDDEN_TEXT)
    );
    assert_eq!(
        ROUTINE_INTENTS_HIDDEN_TEXT,
        "Intents a routine made are hidden. Turn on From routines to see them."
    );
    assert_eq!(
        list_empty_text_for(&[&made], true, connected, IntentFilterChoice::All, true),
        None
    );
    assert_eq!(
        list_empty_text_for(&[], true, connected, IntentFilterChoice::All, false),
        Some("No intents yet. Press + to describe what you want."),
        "an empty list still says it is empty"
    );
    assert_eq!(
        list_empty_text_for(
            &[&made],
            true,
            connected,
            IntentFilterChoice::Resolved,
            false
        ),
        Some("No intents match this filter.")
    );
}

// ---- the document kinds and References ------------------------------------

#[test]
fn kind_choices_end_with_design_and_plan_and_keys_are_unique() {
    let kinds: Vec<IntentKind> = KIND_CHOICES.iter().map(|c| c.kind).collect();
    assert_eq!(kinds.len(), 7);
    assert_eq!(kinds[5..], [IntentKind::Design, IntentKind::Plan]);
    assert!(!kinds.contains(&IntentKind::Task));
    let design = KIND_CHOICES[5];
    assert_eq!(
        (
            design.title,
            design.description,
            design.key,
            design.shortcut
        ),
        ("Design", "a design document", "alt-d", "⌥D")
    );
    let plan = KIND_CHOICES[6];
    assert_eq!(
        (plan.title, plan.description, plan.key, plan.shortcut),
        ("Plan", "a step-by-step plan", "alt-p", "⌥P")
    );
    let mut keys: Vec<&str> = KIND_CHOICES.iter().map(|c| c.key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), KIND_CHOICES.len(), "every key is its own");
}

fn ref_draft(repo: Option<RepoId>, path: &str, anchor: &str) -> ReferenceDraft {
    ReferenceDraft {
        kind: helmsmith_protocol::references::ReferenceKind::Design,
        repo,
        path: path.into(),
        anchor: anchor.into(),
    }
}

#[test]
fn reference_of_refuses_no_repository_and_a_path_outside() {
    let repo = Some(RepoId::new());
    assert_eq!(
        reference_of(&ref_draft(None, "docs/design.md", "")),
        Err("Choose a repository.")
    );
    for path in ["../x", "/etc/passwd", "", "a//b", ".git/config"] {
        assert_eq!(
            reference_of(&ref_draft(repo, path, "")),
            Err("Write a path inside the repository, such as docs/design.md."),
            "{path}"
        );
    }
    for path in [".env", "config/.ENV.local", "deploy/key.pem", "id_ed25519"] {
        assert_eq!(
            reference_of(&ref_draft(repo, path, "")),
            Err("A secret file cannot be referenced."),
            "{path}"
        );
    }
    let taken = reference_of(&ref_draft(repo, "  docs/design.md ", " 4.2 ")).unwrap();
    assert_eq!(taken.anchor.as_deref(), Some("4.2"));
    assert_eq!(taken.label, None);
    assert!(matches!(
        &taken.at,
        helmsmith_protocol::references::ReferenceAt::Repo { path, commit: None, .. } if path == "docs/design.md"
    ));
    assert_eq!(
        reference_of(&ref_draft(repo, "docs/design.md", "  "))
            .unwrap()
            .anchor,
        None
    );
}

#[test]
fn reference_line_shows_label_kind_and_folder() {
    let web = Repo {
        id: RepoId::new(),
        path: "/path/to/shop-web".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    let mut r = reference_of(&ref_draft(Some(web.id), "docs/design.md", "4.2")).unwrap();
    assert_eq!(
        reference_line(&r, std::slice::from_ref(&web)),
        "design.md §4.2 · Design · shop-web"
    );
    r.label = Some("The design".into());
    r.kind = helmsmith_protocol::references::ReferenceKind::PlanTask;
    assert_eq!(
        reference_line(&r, &[]),
        "The design §4.2 · Plan task · a repository not here"
    );
}

// ---- a grouped intent's waiting sentence ----

/// A group of `id`'s, with `cap` and `hold`.
fn group(
    id: helmsmith_protocol::ids::GroupId,
    cap: Option<&str>,
    hold: Option<&str>,
) -> helmsmith_protocol::queue::QueueGroup {
    helmsmith_protocol::queue::QueueGroup {
        id,
        rank: 0,
        cap: cap.map(str::to_owned),
        hold: hold.map(str::to_owned),
    }
}

const CREW_SHARE: &str = "the crew's share of agents working at once";

/// The groups `groups` and the crew's cap of `max`.
fn groups_with_cap(
    groups: Vec<helmsmith_protocol::queue::QueueGroup>,
    max: u32,
) -> helmsmith_protocol::queue::QueueGroups {
    helmsmith_protocol::queue::QueueGroups {
        groups,
        caps: vec![helmsmith_protocol::queue::QueueCap {
            name: "crew".into(),
            max,
            label: CREW_SHARE.into(),
        }],
    }
}

/// A queued intent of `group`.
fn grouped(slug: &str, group: helmsmith_protocol::ids::GroupId) -> Intent {
    let mut grouped = intent(slug, IntentState::Queued, Phase::Review);
    grouped.group_id = Some(group);
    grouped
}

/// An agent in `state` working for `intent`.
fn working_for(intent: &Intent, state: AgentState) -> helmsmith_protocol::agent::Agent {
    let mut working = agent("crew");
    working.intent_id = Some(intent.id);
    working.state = state;
    working
}

/// What `queued_reason_for` says of `me` among `intents` and `agents`, with `groups`.
fn group_sentence(
    intents: &[&Intent],
    agents: &[&helmsmith_protocol::agent::Agent],
    groups: Option<&helmsmith_protocol::queue::QueueGroups>,
    me: &Intent,
) -> String {
    let (now, zone) = local(NOW);
    let holds = Holds {
        groups,
        ..Holds::default()
    };
    queued_reason_for(intents, agents, &[], holds, me, now, &zone)
}

#[test]
fn a_held_group_s_intent_says_the_hold() {
    let id = helmsmith_protocol::ids::GroupId::new();
    let groups = groups_with_cap(
        vec![group(id, None, Some("Waiting for the goal's design."))],
        2,
    );
    let me = grouped("me", id);
    assert_eq!(
        group_reason(&[&me], &[], &groups, &me),
        Some(GroupReason::Hold("Waiting for the goal's design.".into()))
    );
    assert_eq!(
        group_sentence(&[&me], &[], Some(&groups), &me),
        "Waiting for the goal's design."
    );
}

#[test]
fn a_full_cap_says_its_label_and_counts() {
    let (a, b) = (
        helmsmith_protocol::ids::GroupId::new(),
        helmsmith_protocol::ids::GroupId::new(),
    );
    // Two groups name the crew's cap; one agent of each works.
    let groups = groups_with_cap(
        vec![group(a, Some("crew"), None), group(b, Some("crew"), None)],
        2,
    );
    let (first, second, me) = (grouped("first", a), grouped("second", b), grouped("me", a));
    let busy = [
        working_for(&first, AgentState::Working),
        working_for(&second, AgentState::Quiet),
    ];
    let agents: Vec<&helmsmith_protocol::agent::Agent> = busy.iter().collect();
    let intents = [&first, &second, &me];
    assert_eq!(
        group_reason(&intents, &agents, &groups, &me),
        Some(GroupReason::CapFull {
            label: CREW_SHARE.into(),
            running: 2,
            max: 2
        })
    );
    assert_eq!(
        group_sentence(&intents, &agents, Some(&groups), &me),
        "Waiting: the crew's share of agents working at once (2 of 2) is in use."
    );
}

#[test]
fn a_cap_with_room_falls_through_to_a_free_slot() {
    let a = helmsmith_protocol::ids::GroupId::new();
    let groups = groups_with_cap(vec![group(a, Some("crew"), None)], 2);
    let (first, me) = (grouped("first", a), grouped("me", a));
    // One works; an idle one and one of an ungrouped intent are not counted.
    let ungrouped = intent("mine", IntentState::Sent, Phase::Review);
    let busy = [
        working_for(&first, AgentState::Working),
        working_for(&me, AgentState::Idle),
        working_for(&ungrouped, AgentState::Working),
    ];
    let agents: Vec<&helmsmith_protocol::agent::Agent> = busy.iter().collect();
    let intents = [&first, &me, &ungrouped];
    assert_eq!(group_reason(&intents, &agents, &groups, &me), None);
    assert_eq!(
        group_sentence(&intents, &agents, Some(&groups), &me),
        SLOT_TEXT
    );
}

#[test]
fn dependencies_still_come_first() {
    let a = helmsmith_protocol::ids::GroupId::new();
    let groups = groups_with_cap(vec![group(a, None, Some("Held."))], 2);
    let first = intent("first-step", IntentState::Queued, Phase::Review);
    let mut me = grouped("me", a);
    let mut needs = item("first step", ItemStatus::Accepted);
    needs.intent_ref = Some(first.id);
    me.content.depends_on = vec![needs];
    assert_eq!(
        group_sentence(&[&first, &me], &[], Some(&groups), &me),
        "Waiting for first-step to be resolved."
    );
}

#[test]
fn no_groups_known_changes_nothing() {
    let a = helmsmith_protocol::ids::GroupId::new();
    let me = grouped("me", a);
    // None known.
    assert_eq!(group_sentence(&[&me], &[], None, &me), SLOT_TEXT);
    // Known, with no row for its group, and a cap with no row.
    let other = groups_with_cap(
        vec![group(
            helmsmith_protocol::ids::GroupId::new(),
            None,
            Some("Held."),
        )],
        2,
    );
    assert_eq!(group_sentence(&[&me], &[], Some(&other), &me), SLOT_TEXT);
    let no_cap_row = helmsmith_protocol::queue::QueueGroups {
        groups: vec![group(a, Some("crew"), None)],
        caps: Vec::new(),
    };
    assert_eq!(group_reason(&[&me], &[], &no_cap_row, &me), None);
    // An ungrouped intent is never held by a group.
    let mine = intent("mine", IntentState::Queued, Phase::Review);
    let held = groups_with_cap(vec![group(a, None, Some("Held."))], 2);
    assert_eq!(group_sentence(&[&mine], &[], Some(&held), &mine), SLOT_TEXT);
}
