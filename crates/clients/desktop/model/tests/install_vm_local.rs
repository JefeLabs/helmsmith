//! The local restart's cases, its question and its steps' answers: kept
//! beside `install_vm`, whose code reads no clock.

use std::time::Instant;

use helmsmith_desktop_model::install_vm::*;
use helmsmith_protocol::daemon::Health;

fn health(version: &str, protocol: u32, hash: &str) -> Health {
    serde_json::from_value(serde_json::json!({
        "version": version, "protocol": protocol, "schema_hash": hash,
        "pid": 1, "running_agents": 0, "ws_clients": 0,
    }))
    .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn each_case_is_read_from_the_health() {
    use helmsmith_protocol::{PROTOCOL, WIRE_SCHEMA_HASH};
    let v = "0.4.0";
    use helmsmith_client::LocalHealth;
    let case = |h: Health| local_restart_case(&LocalHealth::Answers(h), v);
    assert_eq!(
        local_restart_case(&LocalHealth::Free, v),
        LocalRestartCase::NothingRuns
    );
    assert_eq!(
        local_restart_case(&LocalHealth::Silent { version: v.into() }, v),
        LocalRestartCase::Silent,
        "a daemon that did not answer is never nothing"
    );
    assert_eq!(
        case(health(v, PROTOCOL + 1, WIRE_SCHEMA_HASH)),
        LocalRestartCase::Newer
    );
    assert_eq!(
        case(health(v, PROTOCOL - 1, WIRE_SCHEMA_HASH)),
        LocalRestartCase::Older
    );
    assert_eq!(
        case(health(v, PROTOCOL, WIRE_SCHEMA_HASH)),
        LocalRestartCase::SameBuild
    );
    assert_eq!(
        case(health(v, PROTOCOL, "0123456789abcdef")),
        LocalRestartCase::OtherBuild
    );
    assert_eq!(
        case(health("not one", PROTOCOL, WIRE_SCHEMA_HASH)),
        LocalRestartCase::Unreadable
    );
}

#[test]
fn the_question_says_what_stops() {
    assert_eq!(
        local_restart_question(2, Some(0), false),
        "2 agents are working in it. Their turns stop as when Helmsmith quits."
    );
    assert_eq!(
        local_restart_question(1, None, false),
        "1 agent is working in it. Its turn stops as when Helmsmith quits."
    );
    assert_eq!(
        local_restart_question(0, Some(1), false),
        "It is still finishing work, which stops."
    );
    assert_eq!(
        local_restart_question(0, None, false),
        "It may still be finishing work."
    );
    assert_eq!(
        local_restart_question(0, Some(0), false),
        "Nothing is working in it."
    );
    assert_eq!(
        local_restart_question(0, Some(0), true),
        "It is another build of Helmsmith. Nothing is working in it."
    );
}

#[test]
fn a_refusal_before_a_stop_never_says_the_daemon_stopped() {
    let now = Instant::now();
    let mut vm = local_steps_vm(true, false, now);
    vm.local_answered(&LocalRestartAnswer::NotStopped("refused".into()));
    assert_eq!(vm.rows[0].state, StepState::Failed("refused".into()));
    assert_eq!(vm.rows[1].state, StepState::Pending);
    let mut vm = local_steps_vm(true, false, now);
    vm.local_answered(&LocalRestartAnswer::NotAsAsked);
    assert_ne!(vm.rows[0].state, StepState::Done(None));
    assert_eq!(vm.ending.as_deref(), Some(NOT_AS_ASKED_TEXT));
}
