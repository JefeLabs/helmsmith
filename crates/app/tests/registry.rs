//! The registry the shell is given its features through: what each feature
//! puts on the rail, in Settings and in the named slots of other features'
//! views. It keeps everything in the order it was registered, and a slot no
//! feature fills draws nothing.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

use gpui_kit::assets::IconName;
use gpui_kit::{div, IntoElement as _, TestAppContext};
use helmsmith_app::registry::{
    FeatureId, PaneId, RailEntry, Registry, SettingsEntry, SlotContext, SlotId, ALERT_ACTIONS,
    RECORD_PANE_ACTIONS,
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
