//! The registry the shell is given its features through: what each feature
//! puts on the rail, in Settings and in the named slots of other features'
//! views. It keeps everything in the order it was registered, and a slot no
//! feature fills draws nothing. A feature's action reaches that feature
//! alone, and each of the daemon's events reaches every subscriber, each
//! told once per batch. (What comes before the shell installs the routes and
//! the subscribers is held by the shell's dispatcher: see feature_actions.rs
//! and daemon_events.rs.)
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{div, AppContext as _, IntoElement as _, TestAppContext};
use helmsmith_desktop_app::app::desktop_model::rail::AlertMark;
use helmsmith_desktop_app::app::registry::{
    ActionRoute, EventBatch, EventSubscriber, FeatureAction, FeatureId, FeatureRoutes, PaneId,
    RailEntry, Registry, SettingsEntry, SlotContext, SlotFiller, SlotId, Slots, ALERT_ACTIONS,
    ALERT_LINES, MONITOR_ACTIONS, MONITOR_LINES, RECORD_PANE_ACTIONS,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::monitor::AlertLevel;

fn rail_entry(feature: &'static str, label: &'static str) -> RailEntry {
    RailEntry {
        feature: FeatureId(feature),
        icon: IconName::Settings,
        label,
        badge: None,
        opens: PaneId(feature),
    }
}

fn settings_entry(id: &'static str, title: &'static str) -> SettingsEntry {
    SettingsEntry {
        id,
        title,
        view: Box::new(|_, _| panic!("no section is drawn in this test")),
    }
}

#[test]
fn the_registry_keeps_entries_in_registration_order() {
    let mut registry = Registry::default();
    registry.rail(rail_entry("settings", "Settings"));
    registry.settings_section(settings_entry("appearance", "Appearance"));
    registry.rail(rail_entry("feedback", "Feedback"));
    registry.settings_section(settings_entry("agent_defaults", "Agent defaults"));
    registry.rail(rail_entry("intents", "Intents"));
    registry.settings_section(settings_entry("sign_ins", "Sign-ins"));

    let rail: Vec<_> = registry
        .rail_entries()
        .iter()
        .map(|entry| (entry.feature, entry.label, entry.opens))
        .collect();
    assert_eq!(
        rail,
        [
            (FeatureId("settings"), "Settings", PaneId("settings")),
            (FeatureId("feedback"), "Feedback", PaneId("feedback")),
            (FeatureId("intents"), "Intents", PaneId("intents")),
        ]
    );
    let settings: Vec<_> = registry
        .settings_entries()
        .iter()
        .map(|entry| (entry.id, entry.title))
        .collect();
    assert_eq!(
        settings,
        [
            ("appearance", "Appearance"),
            ("agent_defaults", "Agent defaults"),
            ("sign_ins", "Sign-ins"),
        ]
    );
}

#[test]
fn a_slot_keeps_its_fillers_in_registration_order() {
    let mut registry = Registry::default();
    registry.fill_slot(ALERT_ACTIONS, Box::new(|_, _, _| Vec::new()));
    registry.fill_slot(RECORD_PANE_ACTIONS, Box::new(|_, _, _| Vec::new()));
    registry.fill_slot(ALERT_ACTIONS, Box::new(|_, _, _| Vec::new()));

    assert_eq!(registry.slot(ALERT_ACTIONS).len(), 2);
    assert_eq!(registry.slot(RECORD_PANE_ACTIONS).len(), 1);
}

#[gpui_kit::test]
fn a_slot_with_no_filler_renders_nothing(cx: &mut TestAppContext) {
    let mut registry = Registry::default();
    assert!(registry.slot(ALERT_ACTIONS).is_empty());
    // Another slot's filler, and a filler with nothing to add here.
    registry.fill_slot(
        RECORD_PANE_ACTIONS,
        Box::new(|_, _, _| vec![div().into_any_element()]),
    );
    registry.fill_slot(SlotId("nothing-to-add"), Box::new(|_, _, _| Vec::new()));
    let context = SlotContext::default();

    let window = cx.add_empty_window();
    let (alert, nothing, record) = window.update(|window, cx| {
        (
            registry
                .render_slot(ALERT_ACTIONS, &context, window, cx)
                .len(),
            registry
                .render_slot(SlotId("nothing-to-add"), &context, window, cx)
                .len(),
            registry
                .render_slot(RECORD_PANE_ACTIONS, &context, window, cx)
                .len(),
        )
    });

    assert_eq!((alert, nothing, record), (0, 0, 1));
}

/// A filler that notes `name` each time it is asked and adds `n` elements.
fn noting(called: &Rc<RefCell<Vec<&'static str>>>, name: &'static str, n: usize) -> SlotFiller {
    let called = called.clone();
    Box::new(move |_, _, _| {
        called.borrow_mut().push(name);
        (0..n).map(|_| div().into_any_element()).collect()
    })
}

#[gpui_kit::test]
fn a_slot_s_fillers_add_their_siblings_in_registration_order(cx: &mut TestAppContext) {
    let called = Rc::new(RefCell::new(Vec::new()));
    let mut registry = Registry::default();
    registry.fill_slot(ALERT_ACTIONS, noting(&called, "first", 2));
    registry.fill_slot(ALERT_ACTIONS, noting(&called, "second", 1));
    let context = SlotContext::default();

    let window = cx.add_empty_window();
    let drawn = window.update(|window, cx| {
        registry
            .render_slot(ALERT_ACTIONS, &context, window, cx)
            .len()
    });

    assert_eq!(drawn, 3);
    assert_eq!(*called.borrow(), ["first", "second"]);
}

#[gpui_kit::test]
fn installed_slots_draw_what_the_registry_was_filled_with(cx: &mut TestAppContext) {
    let mut registry = Registry::default();
    registry.fill_slot(
        MONITOR_LINES,
        Box::new(|context, _, _| {
            (context.monitor.as_deref() == Some("m1"))
                .then(|| div().into_any_element())
                .into_iter()
                .collect()
        }),
    );
    let slots = Slots::default();
    let fillers = Rc::new(registry.slot_fillers());
    slots.install(&fillers);
    let of = |monitor: &str| SlotContext {
        monitor: Some(monitor.to_owned()),
        ..SlotContext::default()
    };

    let window = cx.add_empty_window();
    let drawn = window.update(|window, cx| {
        [
            slots.render(MONITOR_LINES, &of("m1"), window, cx).len(),
            slots.render(MONITOR_LINES, &of("m2"), window, cx).len(),
            slots.render(ALERT_LINES, &of("m1"), window, cx).len(),
        ]
    });

    assert_eq!(drawn, [1, 0, 0]);
}

#[gpui_kit::test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a slot was drawn before the shell installed the slots")]
fn a_slot_drawn_before_the_slots_are_installed_is_a_mistake(cx: &mut TestAppContext) {
    let slots = Slots::default();
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        slots.render(MONITOR_ACTIONS, &SlotContext::default(), window, cx);
    });
}

/// What a feature's route was given, in order.
type Seen = Rc<RefCell<Vec<u32>>>;

/// A route that keeps each number it is given and says it changed something.
fn keeping(seen: &Seen) -> ActionRoute {
    let seen = seen.clone();
    Box::new(move |action, _| match action.into_message::<u32>() {
        Some(number) => {
            seen.borrow_mut().push(number);
            true
        }
        None => false,
    })
}

#[gpui_kit::test]
fn a_feature_action_reaches_only_its_own_feature(cx: &mut TestAppContext) {
    let (a, b) = (Seen::default(), Seen::default());
    let mut registry = Registry::default();
    registry.on_action(FeatureId("a"), keeping(&a));
    registry.on_action(FeatureId("b"), keeping(&b));
    let routes = FeatureRoutes::default();
    routes.install(registry.action_routes());

    let routed = cx.update(|cx| {
        [
            routes.route(FeatureAction::new(FeatureId("a"), 7_u32), cx),
            routes.route(FeatureAction::new(FeatureId("a"), 8_u32), cx),
            // No feature "c": logged as an error, and nothing changed.
            routes.route(FeatureAction::new(FeatureId("c"), 9_u32), cx),
        ]
    });

    assert_eq!(routed, [true, true, false]);
    assert_eq!(*a.borrow(), [7, 8]);
    assert!(b.borrow().is_empty());
}

#[test]
fn a_feature_action_is_cloned_and_compared_with_its_message() {
    let action = FeatureAction::new(FeatureId("a"), 7_u32);
    assert_eq!(action.clone(), action);
    assert_ne!(action, FeatureAction::new(FeatureId("a"), 8_u32));
    assert_ne!(action, FeatureAction::new(FeatureId("b"), 7_u32));
    assert_ne!(action, FeatureAction::new(FeatureId("a"), 7_u64));
    assert_eq!(action.into_message::<u64>(), None);
}

#[gpui_kit::test]
#[cfg(debug_assertions)]
#[should_panic(expected = "no pane registered: agents")]
fn a_pane_the_shell_needs_and_no_feature_registered_is_a_mistake(cx: &mut TestAppContext) {
    let registry = Registry::default();
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        registry.make_pane(PaneId("agents"), window, cx);
    });
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "registered twice")]
fn a_second_route_for_one_feature_is_a_mistake() {
    let a = Seen::default();
    let mut registry = Registry::default();
    registry.on_action(FeatureId("a"), keeping(&a));
    registry.on_action(FeatureId("a"), keeping(&a));
}

/// The daemon's event of `seq`, of a kind no subscriber here reads.
fn daemon_event(seq: u64) -> Event {
    Event {
        seq,
        at: chrono::Utc::now(),
        kind: EventKind::SecretsUpdated {},
    }
}

/// A subscriber `name` that writes each event it is handed into `log`,
/// changes its state on the seqs `changes_on`, and writes `name` into
/// `told` when it is told of a change.
fn logging(
    cx: &mut TestAppContext,
    name: &'static str,
    changes_on: &'static [u64],
    log: &Rc<RefCell<Vec<(&'static str, u64)>>>,
    told: &Rc<RefCell<Vec<&'static str>>>,
) -> EventSubscriber {
    let (log, told) = (log.clone(), told.clone());
    let state = cx.update(|cx| cx.new(|_| State));
    EventSubscriber {
        owner: state.entity_id(),
        apply: Box::new(move |event, _| {
            log.borrow_mut().push((name, event.seq));
            changes_on.contains(&event.seq)
        }),
        notify: Box::new(move |_| {
            // The state lives as long as its subscriber.
            let _ = &state;
            told.borrow_mut().push(name);
        }),
    }
}

/// A subscriber's state, which holds nothing here.
struct State;

#[gpui_kit::test]
fn a_state_another_action_changed_is_told_once_in_its_subscriber_s_place(cx: &mut TestAppContext) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut registry = Registry::default();
    registry.on_event(logging(cx, "a", &[], &log, &told));
    registry.on_event(logging(cx, "b", &[1], &log, &told));
    registry.on_event(logging(cx, "c", &[], &log, &told));
    let owner = |n: usize| registry.event_subscribers()[n].owner;
    let (b, c) = (owner(1), owner(2));
    let stranger = cx.update(|cx| cx.new(|_| State));
    let marked = cx.update(|cx| {
        let mut batch = EventBatch::new(registry.event_subscribers());
        let marked = [batch.mark(c), batch.mark(stranger.entity_id())];
        batch.apply(&daemon_event(1), cx);
        let b_marked = batch.mark(b);
        batch.finish(cx);
        (marked, b_marked)
    });
    assert_eq!(marked, ([true, false], true));
    assert_eq!(
        *told.borrow(),
        ["b", "c"],
        "in registration order, once each"
    );
}

#[gpui_kit::test]
fn every_subscriber_is_handed_each_event_in_registration_order(cx: &mut TestAppContext) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut registry = Registry::default();
    registry.on_event(logging(cx, "a", &[], &log, &told));
    registry.on_event(logging(cx, "b", &[], &log, &told));
    cx.update(|cx| {
        let mut batch = EventBatch::new(registry.event_subscribers());
        batch.apply(&daemon_event(1), cx);
        batch.apply(&daemon_event(2), cx);
        batch.finish(cx);
    });
    assert_eq!(*log.borrow(), [("a", 1), ("b", 1), ("a", 2), ("b", 2)]);
}

#[gpui_kit::test]
fn a_subscriber_is_told_once_at_a_batch_s_end_only_when_it_changed(cx: &mut TestAppContext) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut registry = Registry::default();
    registry.on_event(logging(cx, "a", &[1, 2], &log, &told));
    registry.on_event(logging(cx, "b", &[], &log, &told));
    registry.on_event(logging(cx, "c", &[2], &log, &told));
    let changed = cx.update(|cx| {
        let mut batch = EventBatch::new(registry.event_subscribers());
        batch.apply(&daemon_event(1), cx);
        batch.apply(&daemon_event(2), cx);
        assert!(told.borrow().is_empty(), "no one is told before the end");
        batch.finish(cx)
    });
    assert_eq!(*told.borrow(), ["a", "c"]);
    assert!(changed, "the batch changed a state");
    let unchanged = cx.update(|cx| {
        let mut batch = EventBatch::new(registry.event_subscribers());
        batch.apply(&daemon_event(3), cx);
        batch.finish(cx)
    });
    assert!(!unchanged);
    assert_eq!(*told.borrow(), ["a", "c"], "no one is told of nothing");
}

#[test]
fn the_features_set_the_app_up_in_today_s_order() {
    let names: Vec<&str> = helmsmith_desktop_app::register::FEATURE_INITS
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        names,
        [
            "agents",
            "settings",
            "intents",
            "feedback",
            "terminals",
            "flows",
            "routines"
        ]
    );
}

#[gpui_kit::test]
fn the_rail_s_marks_are_what_the_registered_hook_gives(cx: &mut TestAppContext) {
    let mut registry = Registry::default();
    assert!(registry.rail_marks().is_none(), "marks before any hook");
    let mark = AlertMark {
        level: AlertLevel::Alert,
        open: 2,
    };
    let given = HashMap::from([("github:issues".to_owned(), mark)]);
    let hooked = given.clone();
    registry.on_rail_marks(Box::new(move |_| hooked.clone()));
    let marks = cx.update(|cx| registry.rail_marks().map(|marks| marks(cx)));
    assert_eq!(marks, Some(given));
}
