//! What the app says of a runtime's agent programs and of its git, from the
//! daemon's programs status: each state's line, the lines of a hold, what a
//! program menu offers, what an install says, agy's shared sign-in, a
//! program's block in Settings, Agent defaults, and what none of them prints.

mod common;

use chrono::{DateTime, FixedOffset, Utc};
use common::programs::{
    git_missing, held, limits_with_window, probing, program_entry, status_of, GIT_MISSING,
};
use common::sign_ins::agy_row;
use helmsmith_desktop_app::app::programs_vm::ProgramWarning;
use helmsmith_desktop_app::app::programs_vm::*;
use helmsmith_desktop_app::app::sign_ins_vm::{Where, AGY_FAQ_TEXT};
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::plugin::{InstallItem, InstallPlan};
use helmsmith_protocol::program::{GitState, GitStatus, HoldReason, ProgramState, ProgramStatus};
use helmsmith_protocol::sign_ins::SignInsOverview;

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}
/// 10:04 AM where the app shows times (five hours west of UTC).
fn now() -> DateTime<Utc> {
    utc("2026-11-28T15:04:05Z")
}
fn zone() -> FixedOffset {
    FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("an offset"))
}
fn here() -> Where {
    Where::ThisComputer
}
fn dev() -> Where {
    Where::Ssh {
        destination: "dev@build.example".into(),
        port: None,
    }
}
fn line(entry: &ProgramStatus, place: &Where) -> Option<(String, bool)> {
    status_line(entry, place).map(|l| (l.text, l.warning))
}
/// `program` `ok`, held for `reason` until `until`, as the daemon sends it.
fn held_entry(program: AgentProgram, reason: HoldReason, until: Option<&str>) -> ProgramStatus {
    held(
        program_entry(program, ProgramState::Ok),
        reason,
        until.map(utc),
    )
}
fn overview_with(variables: &[&str]) -> SignInsOverview {
    SignInsOverview {
        interval_mins: Some(15),
        sign_ins: vec![agy_row(variables)],
    }
}

#[test]
fn each_state_has_its_line() {
    let claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Ok);
    assert_eq!(
        line(&claude, &here()),
        Some(("Version 2.1.331 · /path/to/claude".into(), false))
    );
    let no_path = ProgramStatus {
        path: None,
        ..claude
    };
    assert_eq!(
        line(&no_path, &here()),
        Some(("Version 2.1.331".into(), false))
    );
    let missing = program_entry(AgentProgram::Agy, ProgramState::Missing);
    assert_eq!(
        line(&missing, &here()),
        Some(("Not installed on this computer.".into(), false))
    );
    assert_eq!(
        line(&missing, &dev()),
        Some(("Not installed on build.example.".into(), false))
    );
    assert_eq!(
        line(
            &program_entry(AgentProgram::Agy, ProgramState::UnknownVersion),
            &here()
        ),
        Some((
            "Installed at /path/to/agy. Its version could not be read; it runs anyway.".into(),
            true
        ))
    );
    assert_eq!(
        line(&program_entry(AgentProgram::Agy, ProgramState::TooOld), &here()),
        Some(("Version 0.1.0 is older than 1.5.18, the oldest SmithAgents works with. Update it, then Check again.".into(), false))
    );
    // Unsupported: the daemon's own sentence, whichever it is.
    let codex = program_entry(AgentProgram::Codex, ProgramState::Unsupported);
    assert_eq!(
        line(&codex, &here()),
        Some(("This daemon cannot run Codex yet.".into(), false))
    );
    let refusing = ProgramStatus {
        message: Some("This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.".into()),
        ..program_entry(AgentProgram::Agy, ProgramState::Unsupported)
    };
    assert_eq!(
        line(&refusing, &here()).map(|l| l.0),
        refusing.message.clone()
    );
    let silent = ProgramStatus {
        message: None,
        ..codex
    };
    assert_eq!(
        line(&silent, &here()).map(|l| l.0).as_deref(),
        Some("This version of SmithAgents cannot run Codex yet.")
    );
    assert_eq!(
        line(
            &program_entry(AgentProgram::Agy, ProgramState::TurnedOff),
            &here()
        ),
        Some((
            "Turned off on this runtime (its plugin is disabled).".into(),
            false
        ))
    );
    assert_eq!(
        line(
            &program_entry(AgentProgram::Agy, ProgramState::Unchecked),
            &here()
        ),
        Some(("Not checked yet.".into(), false))
    );
    assert_eq!(
        line(
            &program_entry(AgentProgram::ClaudeCode, ProgramState::SignedOut),
            &here()
        ),
        Some((
            "Claude Code's agents wait until its sign-in is fixed.".into(),
            true
        ))
    );
    for state in [
        ProgramState::Ok,
        ProgramState::UnknownVersion,
        ProgramState::SignedOut,
        ProgramState::Unchecked,
    ] {
        assert!(usable(state), "{state:?}");
    }
    for state in [
        ProgramState::TurnedOff,
        ProgramState::Unsupported,
        ProgramState::Missing,
        ProgramState::TooOld,
    ] {
        assert!(!usable(state), "{state:?}");
    }
}

#[test]
fn a_limit_hold_says_it_resets_only_when_a_plan_window_says_so() {
    let claude = held_entry(
        AgentProgram::ClaudeCode,
        HoldReason::Limit,
        Some("2026-11-28T17:40:00Z"),
    );
    let its_window = limits_with_window(
        AgentProgram::ClaudeCode,
        "five_hour",
        Some("2026-11-28T17:40:00Z"),
    );
    assert!(reset_believed(&claude, Some(&its_window)));
    assert_eq!(
        held_text(&claude, Some(&its_window), now(), &zone()).as_deref(),
        Some("Claude Code is held: its usage limit is reached, until it resets at 12:40 PM.")
    );
    assert_eq!(
        waiting_text(&claude, Some(&its_window), now(), &zone()).as_deref(),
        Some("Waiting: Claude Code's usage limit is reached. It resets at 12:40 PM.")
    );
    assert_eq!(
        queue_held_program_text(&claude, Some(&its_window), now(), &zone()).as_deref(),
        Some("Queue held: Claude Code's usage limit is reached until 12:40 PM")
    );
    // agy's window at the same time does not make Claude Code's reset believed.
    let agys = limits_with_window(
        AgentProgram::Agy,
        "gemini_models.five_hour",
        Some("2026-11-28T17:40:00Z"),
    );
    assert!(!reset_believed(&claude, Some(&agys)));
    assert!(!reset_believed(&claude, None));
    let agy = held_entry(
        AgentProgram::Agy,
        HoldReason::Limit,
        Some("2026-11-28T19:40:00Z"),
    );
    assert_eq!(
        held_text(&agy, None, now(), &zone()).as_deref(),
        Some("agy is held: its usage limit is reached, until 2:40 PM.")
    );
    assert_eq!(
        waiting_text(&agy, None, now(), &zone()).as_deref(),
        Some("Waiting: agy's usage limit is reached. agy is tried again at 2:40 PM.")
    );
    assert_eq!(
        held_text(
            &program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
            None,
            now(),
            &zone()
        ),
        None
    );
}

#[test]
fn refused_failing_and_probing_have_their_lines() {
    let agy = held_entry(AgentProgram::Agy, HoldReason::Refused, None);
    assert_eq!(
        agy.state,
        ProgramState::SignedOut,
        "a sign-in hold arrives signed out"
    );
    assert_eq!(
        held_text(&agy, None, now(), &zone()).as_deref(),
        Some("agy is held: it refused its sign-in.")
    );
    assert_eq!(
        waiting_text(&agy, None, now(), &zone()),
        None,
        "a sign-in reason is the sign-ins' line"
    );
    assert_eq!(queue_held_program_text(&agy, None, now(), &zone()), None);
    assert!(try_again_shown(&agy));
    let failing = held_entry(
        AgentProgram::ClaudeCode,
        HoldReason::Failing,
        Some("2026-11-28T19:40:00Z"),
    );
    assert_eq!(
        held_text(&failing, None, now(), &zone()).as_deref(),
        Some("Claude Code is held: its last two runs failed before they began, until 2:40 PM.")
    );
    assert_eq!(
        waiting_text(&failing, None, now(), &zone()).as_deref(),
        Some("Waiting: Claude Code's last two runs failed before they began. Claude Code is tried again at 2:40 PM.")
    );
    assert_eq!(
        queue_held_program_text(&failing, None, now(), &zone()).as_deref(),
        Some("Queue held: Claude Code's runs fail before they begin")
    );
    assert!(try_again_shown(&failing));
    let probe = probing(failing);
    assert_eq!(
        held_text(&probe, None, now(), &zone()).as_deref(),
        Some("Claude Code is being tried again with one intent.")
    );
    assert_eq!(
        waiting_text(&probe, None, now(), &zone()).as_deref(),
        Some("Waiting: Claude Code is being tried again with one intent first.")
    );
    assert_eq!(queue_held_program_text(&probe, None, now(), &zone()), None);
    assert!(!try_again_shown(&probe));
    let gone = held_entry(AgentProgram::ClaudeCode, HoldReason::Gone, None);
    assert_eq!(
        held_text(&gone, None, now(), &zone()).as_deref(),
        Some("Claude Code's agents wait until its sign-in is fixed.")
    );
    assert!(!try_again_shown(&gone));
    let unknown = held_entry(AgentProgram::Agy, HoldReason::Unrecognised, None);
    assert_eq!(
        held_text(&unknown, None, now(), &zone()).as_deref(),
        Some("agy is held.")
    );
    // Where Try again is, while a program shows it.
    assert_eq!(
        try_again_where_text(Some(&status_of(vec![agy]))),
        Some(TRY_AGAIN_IN_SETTINGS_TEXT)
    );
    // Not while each held program's hold is one Try again does not lift, or
    // one being tried again: both programs are read.
    let agys_probe = probing(held_entry(
        AgentProgram::Agy,
        HoldReason::Failing,
        Some("2026-11-28T19:40:00Z"),
    ));
    assert_eq!(
        try_again_where_text(Some(&status_of(vec![gone.clone()]))),
        None
    );
    assert_eq!(
        try_again_where_text(Some(&status_of(vec![agys_probe.clone()]))),
        None
    );
    assert_eq!(
        try_again_where_text(Some(&status_of(vec![gone, agys_probe]))),
        None
    );
    assert_eq!(try_again_where_text(None), None);
}

#[test]
fn a_hold_on_another_day_reads_with_its_date() {
    let agy = held_entry(
        AgentProgram::Agy,
        HoldReason::Limit,
        Some("2026-11-30T05:00:00Z"),
    );
    assert_eq!(
        held_text(&agy, None, now(), &zone()).as_deref(),
        Some("agy is held: its usage limit is reached, until Nov 30 at 12:00 AM.")
    );
    assert_eq!(
        waiting_text(&agy, None, now(), &zone()).as_deref(),
        Some("Waiting: agy's usage limit is reached. agy is tried again on Nov 30 at 12:00 AM.")
    );
    assert_eq!(
        queue_held_program_text(&agy, None, now(), &zone()).as_deref(),
        Some("Queue held: agy's usage limit is reached until Nov 30 at 12:00 AM")
    );
}

#[test]
fn the_menus_offer_usable_programs_and_show_the_rest_disabled() {
    let status = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        program_entry(AgentProgram::Agy, ProgramState::Missing),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ]);
    let choices = program_choices(Some(&status), &here());
    assert_eq!(
        choices,
        [
            ProgramChoiceVm {
                program: AgentProgram::ClaudeCode,
                usable: true,
                line: None
            },
            ProgramChoiceVm {
                program: AgentProgram::Agy,
                usable: false,
                line: Some("Not installed on this computer.".into())
            },
            ProgramChoiceVm {
                program: AgentProgram::Codex,
                usable: false,
                line: Some("This daemon cannot run Codex yet.".into())
            },
        ]
    );
    assert!(program_choices(None, &here()).is_empty());
    let short = status_of(vec![program_entry(
        AgentProgram::ClaudeCode,
        ProgramState::Ok,
    )]);
    assert_eq!(
        program_choices(Some(&short), &here())[1],
        ProgramChoiceVm {
            program: AgentProgram::Agy,
            usable: false,
            line: None
        }
    );
    assert_eq!(
        new_agent_item_text(AgentProgram::ClaudeCode, AgentProgram::ClaudeCode),
        "New agent with Claude Code (default)"
    );
    assert_eq!(
        new_agent_item_text(AgentProgram::Agy, AgentProgram::ClaudeCode),
        "New agent with agy"
    );
    assert_eq!(
        intent_choice_text(None, AgentProgram::ClaudeCode),
        "Default (Claude Code)"
    );
    assert_eq!(intent_choice_text(None, AgentProgram::Agy), "Default (agy)");
    assert_eq!(
        intent_choice_text(Some(AgentProgram::Codex), AgentProgram::ClaudeCode),
        "Codex"
    );
    // A held program is usable and is named among the warnings; a missing one too.
    let mut held_status = status.clone();
    held_status.programs[0] = held_entry(AgentProgram::ClaudeCode, HoldReason::Refused, None);
    assert_eq!(
        program_warnings(Some(&held_status), &here(), None, now(), &zone()),
        [
            (
                AgentProgram::ClaudeCode,
                ProgramWarning::Held,
                "Claude Code is held: it refused its sign-in.".to_owned()
            ),
            (
                AgentProgram::Agy,
                ProgramWarning::CannotRun,
                "Not installed on this computer.".to_owned()
            ),
            (
                AgentProgram::Codex,
                ProgramWarning::CannotRun,
                "This daemon cannot run Codex yet.".to_owned()
            ),
        ]
    );
    // An unknown version is a note, not a warning.
    let noted = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        program_entry(AgentProgram::Agy, ProgramState::UnknownVersion),
    ]);
    assert!(program_warnings(Some(&noted), &here(), None, now(), &zone()).is_empty());
    assert_eq!(
        program_notes(Some(&noted)),
        [(
            AgentProgram::Agy,
            "agy did not say its version; SmithAgents runs it anyway.".to_owned()
        )]
    );
    assert!(program_notes(None).is_empty());
}

#[test]
fn install_says_what_it_installs_before_and_after() {
    let mut claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Missing);
    assert!(install_offered(&claude));
    assert_eq!(
        install_note(&claude),
        "Installs Claude Code on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there."
    );
    let plan = InstallPlan {
        will_install: vec![
            InstallItem::mise("2026.11.9", "~/.local/bin/mise"),
            InstallItem::command("Claude Code", "claude"),
        ],
    };
    assert_eq!(
        install_question(&plan),
        "Install on this runtime, with mise: mise 2026.11.9 (in ~/.local/bin), Claude Code (claude)? It can take a few minutes."
    );
    let with_node = InstallPlan {
        will_install: vec![
            InstallItem::node("node@lts"),
            InstallItem::command("Pretty", "npm:pretty-tool"),
        ],
    };
    assert_eq!(
        install_question(&with_node),
        "Install on this runtime, with mise: Node.js, Pretty (npm:pretty-tool)? It can take a few minutes."
    );
    assert_eq!(
        installed_text(&plan.will_install).as_deref(),
        Some("Installed: mise 2026.11.9, Claude Code.")
    );
    assert_eq!(installed_text(&[]), None);
    claude.installable = false;
    assert!(!install_offered(&claude));
    assert_eq!(
        by_hand_text(&claude).as_deref(),
        Some("Install Claude Code by hand on this runtime: https://code.claude.com/docs/en/setup")
    );
    claude.installable = true;
    claude.plugin_id = None;
    assert!(!install_offered(&claude), "no plugin, no route");
    assert!(!install_offered(&program_entry(
        AgentProgram::ClaudeCode,
        ProgramState::Ok
    )));
}

#[test]
fn git_has_its_lines() {
    let ok = GitStatus {
        state: GitState::Ok,
        path: Some("/path/to/git".into()),
        version: Some("2.47.1".into()),
        message: None,
        checked_at: None,
    };
    assert_eq!(
        git_settings_line(&ok),
        GitLineVm {
            text: "git 2.47.1 · /path/to/git".into(),
            warning: false
        }
    );
    assert_eq!(
        git_info_line(&ok),
        Some(GitLineVm {
            text: "git 2.47.1".into(),
            warning: false
        })
    );
    let no_version = GitStatus {
        version: None,
        ..ok
    };
    assert_eq!(git_settings_line(&no_version).text, "git · /path/to/git");
    assert_eq!(git_info_line(&no_version), None);
    let missing = git_missing();
    assert_eq!(
        git_settings_line(&missing),
        GitLineVm {
            text: GIT_MISSING.into(),
            warning: true
        }
    );
    assert_eq!(git_info_line(&missing).map(|l| l.warning), Some(true));
    let unchecked = GitStatus {
        state: GitState::Unchecked,
        message: None,
        ..missing
    };
    assert_eq!(git_settings_line(&unchecked).text, "git: not checked yet.");
    assert_eq!(git_info_line(&unchecked), None);
}

#[test]
fn a_missing_git_without_the_daemons_sentence_reads_git() {
    let silent = GitStatus {
        message: None,
        ..git_missing()
    };
    let marked = GitLineVm {
        text: "git".into(),
        warning: true,
    };
    assert_eq!(git_settings_line(&silent), marked);
    assert_eq!(git_info_line(&silent), Some(marked));
}

#[test]
fn nodejs_is_asked_for_by_its_name_alone() {
    let node = InstallItem {
        version: Some("22.11.0".into()),
        ..InstallItem::node("node@lts")
    };
    assert_eq!(
        install_question(&InstallPlan {
            will_install: vec![node]
        }),
        "Install on this runtime, with mise: Node.js? It can take a few minutes."
    );
}

#[test]
fn agys_shared_sign_in_sentence_follows_where_it_runs() {
    assert!(agy_shared_text(&here(), true, Some(false)).is_some_and(|t| t.starts_with(
        "Uses the Google sign-in stored for your user on this computer, the same as every runtime of yours here"
    )));
    assert!(agy_shared_text(&here(), false, Some(false))
        .is_some_and(|t| t.contains("any runtime you add here later")));
    assert!(agy_shared_text(&dev(), false, Some(false)).is_some_and(|t| t.starts_with(
        "Uses the Google sign-in stored for dev on build.example, the same as every runtime that runs agy there as dev without an API key."
    )));
    let alias = Where::Ssh {
        destination: "build.example".into(),
        port: Some(2222),
    };
    assert!(agy_shared_text(&alias, false, Some(false))
        .is_some_and(|t| t.contains("for the user it signs in as on build.example")));
    assert_eq!(agy_shared_text(&here(), true, Some(true)), None);
    assert_eq!(agy_shared_text(&here(), true, None), None);
    assert_eq!(
        agy_on_own_sign_in(Some(&overview_with(&["GEMINI_API_KEY"]))),
        Some(true)
    );
    assert_eq!(
        agy_on_own_sign_in(Some(&overview_with(&["AGY_ADC_AUTH"]))),
        Some(true),
        "Google Cloud credentials are agy's own sign-in too"
    );
    assert_eq!(agy_on_own_sign_in(Some(&overview_with(&[]))), Some(false));
    assert_eq!(
        agy_on_own_sign_in(Some(&SignInsOverview {
            interval_mins: None,
            sign_ins: vec![]
        })),
        None
    );
    assert_eq!(agy_on_own_sign_in(None), None);
}

#[test]
fn a_block_has_the_parts_its_state_allows() {
    let place = here();
    let facts = BlockFacts {
        place: &place,
        others_here: false,
        agy_on_own_sign_in: Some(false),
        defaults: None,
        limits: None,
        now: now(),
        zone: &zone(),
    };
    let agy = program_block(&program_entry(AgentProgram::Agy, ProgramState::Ok), &facts);
    assert_eq!(
        agy.status.map(|l| l.text).as_deref(),
        Some("Version 1.5.18 · /path/to/agy")
    );
    assert_eq!(agy.agy_lines.len(), 3);
    assert_eq!(agy.agy_lines[0], AGY_FAQ_TEXT);
    assert!(agy.agy_lines[1].contains("any runtime you add here later"));
    assert_eq!(agy.agy_lines[2], AGY_OWN_FOLDER_TEXT);
    let model = agy.model.unwrap_or_else(|| panic!("agy's Model menu"));
    assert_eq!(
        model.items.first(),
        Some(&(None, "Default (Gemini 4 Carbon (Medium))".to_owned())),
        "what clearing it runs"
    );
    assert_eq!(model.items.len(), 3);
    assert_eq!(model.chosen, None);
    assert_eq!(agy.model_note.as_deref(), Some(AGY_MODEL_NOTE));
    assert_eq!(agy.effort, None, "agy lists no level");
    assert_eq!((agy.install, agy.held, agy.try_again), (None, None, false));

    let claude = program_block(
        &program_entry(AgentProgram::ClaudeCode, ProgramState::Missing),
        &facts,
    );
    assert!(
        matches!(&claude.install, Some(InstallOfferVm::Install { note }) if note.starts_with("Installs Claude Code"))
    );
    assert_eq!(
        claude.model.map(|menu| menu.items[0].1.clone()).as_deref(),
        Some("Default")
    );
    let effort = claude
        .effort
        .unwrap_or_else(|| panic!("Claude Code's Effort menu"));
    let texts: Vec<&str> = effort.items.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Default thinking",
            "Low thinking",
            "Medium thinking",
            "High thinking",
            "Extra high thinking",
            "Max thinking"
        ]
    );
    assert!(claude.agy_lines.is_empty());
    assert_eq!(claude.model_note, None);

    let codex = program_block(
        &program_entry(AgentProgram::Codex, ProgramState::Unsupported),
        &facts,
    );
    assert!(codex.status.is_some());
    assert_eq!(
        (codex.model, codex.install, codex.effort),
        (None, None, None)
    );

    let signed_out = program_block(
        &held_entry(AgentProgram::Agy, HoldReason::Refused, None),
        &facts,
    );
    assert_eq!(signed_out.status, None, "the hold's line is drawn once");
    assert_eq!(
        signed_out.held.as_deref(),
        Some("agy is held: it refused its sign-in.")
    );
    assert!(signed_out.try_again);
}

#[test]
fn a_stored_model_or_level_the_list_lacks_is_kept_and_checked() {
    let place = here();
    let mut stored = AgentDefaults::default();
    stored.programs.claude_code.model = Some("claude-next".into());
    stored.programs.claude_code.effort = Some(Effort::Max);
    let facts = BlockFacts {
        place: &place,
        others_here: false,
        agy_on_own_sign_in: None,
        defaults: Some(&stored),
        limits: None,
        now: now(),
        zone: &zone(),
    };
    let mut claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Ok);
    claude.efforts = vec![Effort::Low, Effort::Medium, Effort::High];
    let block = program_block(&claude, &facts);
    let model = block.model.unwrap_or_else(|| panic!("a Model menu"));
    assert_eq!(
        model.items.last(),
        Some(&(Some("claude-next".to_owned()), "claude-next".to_owned()))
    );
    assert_eq!(
        (model.chosen.as_deref(), model.shown.as_str()),
        (Some("claude-next"), "claude-next")
    );
    assert_eq!(
        model.items[0].1, "Default",
        "the first item never names the model it clears"
    );
    let effort = block.effort.unwrap_or_else(|| panic!("an Effort menu"));
    assert_eq!(
        effort.items.last(),
        Some(&(Some(Effort::Max), "Max thinking".to_owned()))
    );
    assert_eq!(effort.chosen, Some(Effort::Max));
}

#[test]
fn agys_default_model_is_its_manifests() {
    let manifest = |name: &str| {
        std::fs::read_to_string(
            helmsmith_test_support::repo_root()
                .join(format!("crates/server/src/plugins/embedded/{name}.toml")),
        )
        .unwrap_or_else(|e| panic!("{name}'s manifest: {e}"))
    };
    assert!(manifest("agy").contains(&format!("default_model = \"{AGY_DEFAULT_MODEL}\"")));
    assert!(
        !manifest("claude-code")
            .lines()
            .any(|line| line.trim_start().starts_with("default_model")),
        "Claude Code's first item names no model"
    );
    assert!(AGY_MODEL_NOTE.contains(AGY_DEFAULT_MODEL));
    assert_eq!(
        cleared_defaults(AgentProgram::Agy)
            .and_then(|defaults| defaults.programs.agy.model)
            .as_deref(),
        Some(AGY_DEFAULT_MODEL)
    );
    assert_eq!(cleared_defaults(AgentProgram::ClaudeCode), None);
}

#[test]
fn nothing_private_is_printed() {
    let place = dev();
    let mut stored = AgentDefaults::default();
    stored.programs.agy.model = Some("model-5ecret".into());
    let facts = BlockFacts {
        place: &place,
        others_here: false,
        agy_on_own_sign_in: Some(false),
        defaults: Some(&stored),
        limits: None,
        now: now(),
        zone: &zone(),
    };
    // No minimum: its status line is the daemon's sentence.
    let old = ProgramStatus {
        path: Some("/path/to/5ecret/agy".into()),
        minimum: None,
        message: Some("older 5ecret".into()),
        install_url: Some("https://example.com/5ecret".into()),
        installable: false,
        ..program_entry(AgentProgram::Agy, ProgramState::TooOld)
    };
    let block = program_block(&old, &facts);
    // A missing program's line names the machine.
    let status = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Missing),
        old.clone(),
    ]);
    let choices = program_choices(Some(&status), &place);
    let missing_git = GitStatus {
        message: Some("git 5ecret".into()),
        ..git_missing()
    };
    let printed = format!(
        "{block:?} {:?} {:?} {choices:?} {:?} {:?}",
        block.status,
        block.install,
        git_settings_line(&missing_git),
        status_line(&old, &place)
    );
    for private in ["5ecret", "/path/to", "build.example", "example.com"] {
        assert!(!printed.contains(private), "{private} in {printed}");
    }
}

#[test]
fn the_defaults_change_one_program_and_keep_the_rest() {
    let mut stored = AgentDefaults {
        queue_limit: Some(3),
        ..AgentDefaults::default()
    };
    stored.programs.claude_code.effort = Some(Effort::High);
    let set = with_model(
        stored.clone(),
        AgentProgram::Agy,
        Some("gemini-4-carbon-high".into()),
    );
    assert_eq!(
        set.programs.agy.model.as_deref(),
        Some("gemini-4-carbon-high")
    );
    assert_eq!(set.programs.claude_code.effort, Some(Effort::High));
    assert_eq!(set.queue_limit, Some(3));
    assert_eq!(
        with_model(set, AgentProgram::Agy, None).programs.agy.model,
        None
    );
    assert_eq!(
        with_effort(stored.clone(), AgentProgram::ClaudeCode, None)
            .programs
            .claude_code
            .effort,
        None
    );
    assert_eq!(
        with_program(stored, AgentProgram::Agy).program,
        AgentProgram::Agy
    );
}
