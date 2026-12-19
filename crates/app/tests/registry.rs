//! The registry the shell is given its features through: what each feature
//! puts on the rail, in Settings and in the named slots of other features'
//! views. It keeps everything in the order it was registered, and a slot no
//! feature fills draws nothing. A feature's action reaches that feature
//! alone, and an action that comes before the routes are installed is held
//! for them, never dropped.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{div, IntoElement as _, TestAppContext};
use helmsmith_app::registry::{
    ActionRoute, FeatureAction, FeatureId, FeatureRoutes, PaneId, RailEntry, Registry,
    SettingsEntry, SlotContext, SlotId, ALERT_ACTIONS, RECORD_PANE_ACTIONS,
};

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
    registry.fill_slot(ALERT_ACTIONS, Box::new(|_, _, _| None));
    registry.fill_slot(RECORD_PANE_ACTIONS, Box::new(|_, _, _| None));
    registry.fill_slot(ALERT_ACTIONS, Box::new(|_, _, _| None));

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
        Box::new(|_, _, _| Some(div().into_any_element())),
    );
    registry.fill_slot(SlotId("nothing-to-add"), Box::new(|_, _, _| None));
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
    cx.update(|cx| routes.install(registry.action_routes(), cx));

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

#[gpui_kit::test]
fn actions_before_the_routes_are_held_and_applied_in_order(cx: &mut TestAppContext) {
    let (a, b) = (Seen::default(), Seen::default());
    let mut registry = Registry::default();
    registry.on_action(FeatureId("a"), keeping(&a));
    registry.on_action(FeatureId("b"), keeping(&b));
    let routes = FeatureRoutes::default();

    let before = cx.update(|cx| {
        [
            routes.route(FeatureAction::new(FeatureId("a"), 1_u32), cx),
            routes.route(FeatureAction::new(FeatureId("b"), 2_u32), cx),
            routes.route(FeatureAction::new(FeatureId("a"), 3_u32), cx),
        ]
    });
    assert_eq!(before, [false; 3], "held: nothing applied yet");
    assert!(a.borrow().is_empty() && b.borrow().is_empty());

    let installed = cx.update(|cx| routes.install(registry.action_routes(), cx));
    assert!(installed, "the held actions changed something");
    assert_eq!(*a.borrow(), [1, 3]);
    assert_eq!(*b.borrow(), [2]);

    let after = cx.update(|cx| routes.route(FeatureAction::new(FeatureId("b"), 4_u32), cx));
    assert!(after);
    assert_eq!(*b.borrow(), [2, 4]);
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
fn other_work_held_before_the_routes_keeps_its_place_among_the_actions(cx: &mut TestAppContext) {
    let a = Seen::default();
    let mut registry = Registry::default();
    registry.on_action(FeatureId("a"), keeping(&a));
    let routes = FeatureRoutes::default();
    // As the daemon's event that falls between two of a feature's actions.
    let work = |n: u32| -> Box<dyn FnOnce(&mut gpui_kit::App) -> bool> {
        let seen = a.clone();
        Box::new(move |_| {
            seen.borrow_mut().push(n);
            false
        })
    };

    cx.update(|cx| {
        routes.route(FeatureAction::new(FeatureId("a"), 1_u32), cx);
        routes.hold(work(2));
        routes.route(FeatureAction::new(FeatureId("a"), 3_u32), cx);
    });
    assert!(a.borrow().is_empty(), "held: nothing applied yet");

    cx.update(|cx| routes.install(registry.action_routes(), cx));
    assert_eq!(*a.borrow(), [1, 2, 3]);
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
