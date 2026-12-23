use helmsmith_protocol::intent::FlowType;
use helmsmith_protocol::routine::MissedRuns;

use super::*;

#[test]
fn a_spec_this_build_reads_is_not_newer() {
    let (spec, newer) = read_spec(
        r#"{"label":"Triage","prompt":"x","schedule":{"zone":"UTC","times":["0 9 * * *"]}}"#,
    )
    .unwrap();
    assert!(!newer);
    assert_eq!(spec.label, "Triage");
}

#[test]
fn a_key_that_does_not_read_takes_its_default() {
    let (spec, newer) = read_spec(
        r#"{"label":"Night","prompt":"x","program":"future_program","keep_runs":7,
            "schedule":{"zone":"UTC","times":["0 9 * * *"],"missed":"twice"}}"#,
    )
    .unwrap();
    assert!(newer);
    assert_eq!(spec.program, None);
    assert_eq!(spec.keep_runs, 7);
    let schedule = spec.schedule.unwrap();
    assert_eq!(schedule.times, ["0 9 * * *"]);
    assert_eq!(schedule.missed, MissedRuns::Once);
}

#[test]
fn a_spec_without_a_label_and_a_prompt_does_not_read() {
    for json in [
        "[]",
        "{}",
        r#"{"label":"x"}"#,
        r#"{"label":1,"prompt":"x"}"#,
        "not json",
    ] {
        assert!(read_spec(json).is_none(), "{json}");
    }
}

#[test]
fn an_unknown_flow_type_or_an_unreadable_schedule_is_newer() {
    let (spec, newer) =
        read_spec(r#"{"label":"Night","prompt":"x","flow_type":{"type":"armada"}}"#).unwrap();
    assert!(newer);
    assert_eq!(spec.flow_type, FlowType::Unknown);
    let (_, newer) = read_spec(
        r#"{"label":"Night","prompt":"x","schedule":{"zone":"Mars/Olympus","times":["0 9 * * *"]}}"#,
    )
    .unwrap();
    assert!(newer);
}
