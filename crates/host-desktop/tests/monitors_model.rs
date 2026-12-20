//! The monitors and alerts the monitors' feature holds (`MonitorsModel`):
//! loads, events, commands' answers and the news of alerts raised live.
//! Pure: no window, no daemon. The seq rule that drops an event a
//! reconnect replays is the shell's (feature_actions.rs).

mod common;

use common::monitors::{alert, alert_id, loaded_with, monitor, recovered};
use helmsmith_desktop_app::app::monitors::{MonitorsAction, MonitorsModel, MAX_OPEN_ALERTS};
use helmsmith_protocol::event::EventKind;

#[test]
fn a_load_tells_nothing_and_a_raise_after_it_tells_once() {
    let mut model = MonitorsModel::default();
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("github:review-waiting")],
        alerts: vec![alert(1, "github:review-waiting")],
        capped: false,
    });
    assert!(model.known());
    assert!(model.news().is_empty());
    model.apply_event(&EventKind::AlertRaised(alert(2, "github:review-waiting")));
    assert_eq!(model.news().len(), 1);
    assert_eq!(model.news()[0].serial, 1);
    assert_eq!(model.alerts().len(), 2);
}

#[test]
fn a_raise_before_the_first_load_is_kept_for_the_load_and_told_to_nobody() {
    let mut model = MonitorsModel::default();
    model.apply(MonitorsAction::ReadStarted);
    model.apply_event(&EventKind::AlertRaised(alert(7, "m1")));
    assert!(model.news().is_empty());
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![],
        capped: false,
    });
    assert_eq!(model.alerts().len(), 1); // the event's copy survives an answer read before it
    assert!(model.news().is_empty());
}

#[test]
fn a_read_that_began_before_an_event_does_not_undo_it() {
    let mut model = MonitorsModel::default();
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![alert(1, "m1")],
        capped: false,
    });
    model.apply(MonitorsAction::ReadStarted);
    model.apply_event(&EventKind::AlertRecovered(recovered(alert(1, "m1"))));
    model.apply_event(&EventKind::AlertRaised(alert(2, "m1")));
    // the answer was made before both events: it still lists alert 1 and not alert 2
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![alert(1, "m1")],
        capped: false,
    });
    let held: Vec<_> = model.alerts().iter().map(|a| a.id).collect();
    assert_eq!(held, [alert_id(2)]);
}

#[test]
fn a_monitor_with_no_open_alerts_drops_its_rows_at_once() {
    let mut model = MonitorsModel::default();
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1"), monitor("m2")],
        alerts: vec![alert(1, "m1"), alert(2, "m1"), alert(3, "m2")],
        capped: false,
    });
    assert!(!model.reread_wanted());
    let mut off = monitor("m1");
    off.enabled = false;
    off.open_alerts = 0;
    model.apply_event(&EventKind::MonitorUpdated(off.clone()));
    let held: Vec<_> = model.alerts().iter().map(|a| a.id).collect();
    assert_eq!(held, [alert_id(3)]);
    assert_eq!(model.monitor("m1"), Some(&off));
    assert!(model.reread_wanted());
    model.apply(MonitorsAction::ReadStarted);
    assert!(!model.reread_wanted());
}

#[test]
fn an_alert_raised_again_replaces_its_copy_and_is_told_again() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    let mut a = alert(1, "m1");
    model.apply_event(&EventKind::AlertRaised(a.clone()));
    a.message = "still waiting".into();
    model.apply_event(&EventKind::AlertRaised(a));
    assert_eq!(model.alerts().len(), 1);
    assert_eq!(model.alerts()[0].message, "still waiting");
    let serials: Vec<_> = model.news().iter().map(|n| n.serial).collect();
    assert_eq!(serials, [1, 2]);
}

#[test]
fn forget_drops_the_lists_and_keeps_the_news_serial() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply_event(&EventKind::AlertRaised(alert(1, "m1")));
    model.apply(MonitorsAction::Unknown);
    assert!(!model.known());
    assert!(model.alerts().is_empty() && model.monitors().is_empty());
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![],
        capped: false,
    });
    model.apply_event(&EventKind::AlertRaised(alert(2, "m1")));
    assert_eq!(model.news().last().map(|n| n.serial), Some(2));
}

#[test]
fn a_load_longer_than_the_cap_is_cut_and_capped() {
    let alerts: Vec<_> = (0..(MAX_OPEN_ALERTS as u32 + 5))
        .map(|n| alert(n, "m1"))
        .collect();
    let model = loaded_with(vec![monitor("m1")], alerts);
    assert_eq!(model.alerts().len(), MAX_OPEN_ALERTS);
    assert!(model.capped());
}

#[test]
fn an_alert_recovered_alone_asks_for_no_re_read() {
    let mut model = loaded_with(vec![monitor("m1")], vec![alert(1, "m1")]);
    model.apply_event(&EventKind::AlertRecovered(recovered(alert(1, "m1"))));
    assert!(model.alerts().is_empty());
    assert!(!model.reread_wanted());
}

#[test]
fn a_muted_raise_gets_no_news_and_no_serial() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    let mut muted = alert(1, "m1");
    muted.muted = true;
    model.apply_event(&EventKind::AlertRaised(muted));
    model.apply_event(&EventKind::AlertRaised(alert(2, "m1")));
    assert_eq!(model.alerts().len(), 2); // held and listed
    let serials: Vec<_> = model.news().iter().map(|n| n.serial).collect();
    assert_eq!(serials, [1]);
    assert_eq!(model.last_serial(), 1);
}

/// A monitor muted until `until` minutes after the alerts' base time, as the
/// app still holds it when the daemon ended the mute but has not yet said so.
fn muted_until(id: &str, minutes: i64) -> helmsmith_protocol::monitor::Monitor {
    let mut held = monitor(id);
    held.muted = true;
    held.muted_until = Some(common::monitors::alert_time() + chrono::TimeDelta::minutes(minutes));
    held
}

#[test]
fn a_raise_after_its_monitors_timed_mute_ended_is_told() {
    // The mute ended at minute 5; the daemon's `monitor_updated` has not
    // come, so the held copy still says `muted`. The alert was raised at
    // minute 6 (its `notified_at`) and is told, and still listed.
    let mut model = loaded_with(vec![muted_until("m1", 5)], vec![]);
    let mut raised = alert(1, "m1");
    raised.notified_at = Some(common::monitors::alert_time() + chrono::TimeDelta::minutes(6));
    model.apply_event(&EventKind::AlertRaised(raised));
    assert_eq!(model.alerts().len(), 1);
    assert_eq!(model.news().len(), 1, "told");
}

#[test]
fn a_raise_before_its_monitors_mute_ends_tells_nobody() {
    let mut model = loaded_with(vec![muted_until("m1", 5)], vec![]);
    let mut raised = alert(1, "m1");
    raised.notified_at = Some(common::monitors::alert_time() + chrono::TimeDelta::minutes(4));
    model.apply_event(&EventKind::AlertRaised(raised));
    assert_eq!(model.alerts().len(), 1);
    assert!(model.news().is_empty(), "not told");
    // A mute with no end counts, and an alert's own mute still counts.
    let mut forever = monitor("m2");
    forever.muted = true;
    let mut model = loaded_with(vec![forever, monitor("m3")], vec![]);
    let mut late = alert(2, "m2");
    late.notified_at = Some(common::monitors::alert_time() + chrono::TimeDelta::days(30));
    model.apply_event(&EventKind::AlertRaised(late));
    let mut own = alert(3, "m3");
    own.muted = true;
    model.apply_event(&EventKind::AlertRaised(own));
    assert!(model.news().is_empty());
}

#[test]
fn a_deleted_monitor_is_not_brought_back_by_its_late_update() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    let mut off = monitor("m1");
    off.enabled = false;
    off.open_alerts = 0;
    model.apply_event(&EventKind::MonitorUpdated(off)); // the daemon publishes a delete as a turn off
    assert!(model.monitor("m1").is_none());
    model.apply(MonitorsAction::Loaded {
        monitors: vec![],
        alerts: vec![],
        capped: false,
    });
    model.apply_event(&EventKind::MonitorUpdated(monitor("m1"))); // a load lacked it: a new m1 is allowed again
    assert!(model.monitor("m1").is_some());
}

#[test]
fn a_stale_mark_asks_for_a_re_read_and_changes_nothing_drawn() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    assert!(!model.reread_wanted());
    model.apply(MonitorsAction::Stale);
    assert!(model.reread_wanted());
    // nothing else moved
    assert!(model.alerts().is_empty() && model.news().is_empty());
}

#[test]
fn a_command_answer_upserts_without_asking_for_a_re_read() {
    let mut model = loaded_with(vec![monitor("m1")], vec![alert(1, "m1")]);
    let mut muted = monitor("m1");
    muted.muted = true;
    model.apply(MonitorsAction::MonitorUpserted(muted.clone()));
    assert_eq!(model.monitor("m1"), Some(&muted));
    model.apply(MonitorsAction::AlertUpserted(recovered(alert(1, "m1"))));
    assert!(model.alerts().is_empty());
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    assert!(model.monitor("m1").is_none());
    assert!(!model.reread_wanted());
    assert!(model.news().is_empty());
}

#[test]
fn a_recovery_gives_no_news_and_no_serial() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply_event(&EventKind::AlertRaised(alert(1, "m1")));
    assert_eq!(model.last_serial(), 1);
    model.apply_event(&EventKind::AlertRecovered(recovered(alert(1, "m1"))));
    assert_eq!(model.news().len(), 1);
    assert_eq!(model.last_serial(), 1);
}

#[test]
fn an_unmute_gives_no_news_and_no_serial() {
    let mut muted = alert(1, "m1");
    muted.muted = true;
    let mut model = loaded_with(vec![monitor("m1")], vec![muted]);
    // a command's answer: the alert, unmuted
    model.apply(MonitorsAction::AlertUpserted(alert(1, "m1")));
    assert!(!model.alerts()[0].muted);
    assert!(model.news().is_empty());
    assert_eq!(model.last_serial(), 0);
    // a re-read that lists an alert unmuted since it was held muted
    let mut muted = alert(2, "m1");
    muted.muted = true;
    model.apply_event(&EventKind::AlertRaised(muted));
    model.apply(MonitorsAction::ReadStarted);
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![alert(2, "m1"), alert(1, "m1")],
        capped: false,
    });
    assert!(model.alerts().iter().all(|a| !a.muted));
    assert!(model.news().is_empty());
    assert_eq!(model.last_serial(), 0);
}

#[test]
fn a_raise_while_the_lists_are_not_known_gets_no_serial() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply_event(&EventKind::AlertRaised(alert(1, "m1")));
    model.apply(MonitorsAction::Unknown);
    model.apply_event(&EventKind::AlertRaised(alert(2, "m1")));
    assert_eq!(model.news().len(), 1);
    assert_eq!(model.last_serial(), 1);
}

#[test]
fn deleting_a_monitor_drops_its_alerts_and_a_stale_read_cannot_bring_them_back() {
    let mut model = loaded_with(
        vec![monitor("m1"), monitor("m2")],
        vec![alert(1, "m1"), alert(2, "m2")],
    );
    model.apply(MonitorsAction::ReadStarted);
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    let held: Vec<_> = model.alerts().iter().map(|a| a.id).collect();
    assert_eq!(held, [alert_id(2)]);
    // the answer was made before the delete
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1"), monitor("m2")],
        alerts: vec![alert(1, "m1"), alert(2, "m2")],
        capped: false,
    });
    let held: Vec<_> = model.alerts().iter().map(|a| a.id).collect();
    assert_eq!(held, [alert_id(2)]);
}

#[test]
fn a_stale_read_that_still_lists_a_deleted_monitor_does_not_bring_it_back() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply(MonitorsAction::ReadStarted);
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![],
        capped: false,
    });
    assert!(model.monitor("m1").is_none());
    // still removed: its late update is ignored too
    model.apply_event(&EventKind::MonitorUpdated(monitor("m1")));
    assert!(model.monitor("m1").is_none());
}

#[test]
fn a_read_begun_after_a_delete_that_still_lists_the_monitor_is_believed() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    model.apply(MonitorsAction::ReadStarted);
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![],
        capped: false,
    });
    assert!(model.monitor("m1").is_some());
}

#[test]
fn an_update_or_an_upsert_for_a_deleted_monitor_asks_for_a_re_read() {
    let mut model = loaded_with(vec![monitor("m1")], vec![]);
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    model.apply_event(&EventKind::MonitorUpdated(monitor("m1")));
    assert!(model.monitor("m1").is_none());
    assert!(model.reread_wanted());
    model.apply(MonitorsAction::ReadStarted);
    assert!(!model.reread_wanted());
    model.apply(MonitorsAction::MonitorUpserted(monitor("m1")));
    assert!(model.monitor("m1").is_none());
    assert!(model.reread_wanted());
}

#[test]
fn forget_clears_what_events_touched_and_the_removed_ids() {
    let mut model = loaded_with(vec![monitor("m1"), monitor("m2")], vec![alert(1, "m2")]);
    model.apply(MonitorsAction::ReadStarted);
    model.apply(MonitorsAction::MonitorRemoved("m1".into()));
    model.apply_event(&EventKind::AlertRecovered(recovered(alert(1, "m2"))));
    model.apply(MonitorsAction::Unknown);
    // a removed id is allowed again
    model.apply_event(&EventKind::MonitorUpdated(monitor("m1")));
    assert!(model.monitor("m1").is_some());
    // nothing touched is merged into the next answer
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1"), monitor("m2")],
        alerts: vec![alert(1, "m2")],
        capped: false,
    });
    assert_eq!(model.alerts().len(), 1);
}

#[test]
fn a_raise_of_an_alert_that_is_not_open_removes_it_without_news_or_serial() {
    let mut model = loaded_with(vec![monitor("m1")], vec![alert(1, "m1")]);
    model.apply(MonitorsAction::ReadStarted);
    model.apply_event(&EventKind::AlertRaised(recovered(alert(1, "m1"))));
    assert!(model.alerts().is_empty());
    assert!(model.news().is_empty());
    assert_eq!(model.last_serial(), 0);
    // a read made before it still lists the alert: it stays gone
    model.apply(MonitorsAction::Loaded {
        monitors: vec![monitor("m1")],
        alerts: vec![alert(1, "m1")],
        capped: false,
    });
    assert!(model.alerts().is_empty());
}
