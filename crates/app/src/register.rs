//! What the app registers with the shell ([`Registry`]), feature by feature:
//! the rail's entries in today's order, each with the badge its feature's
//! state gives. The shell draws what is registered and names no feature.

use gpui_kit::assets::IconName;

use crate::action_runs_vm::{changes_button_label, CHANGES_LABEL};
use crate::alerts_vm::{alerts_button_label, level_token, open_not_muted, ALERTS_LABEL};
use crate::registry::{FeatureId, RailBadge, RailEntry, Registry};
use crate::shell::{ALERTS_PANE, CHANGES_PANE};
use crate::shell_state::ShellServices;
use crate::views::rail::RailEntry as RightDockEntry;

/// Registers everything the app's features add to the shell built on
/// `services`, in today's order.
pub fn register_all(registry: &mut Registry, services: &ShellServices) {
    register_rail(registry, services);
}

/// The rail's entries, top to bottom: Settings, Feedback and Intents in the
/// right dock, then Changes and Alerts in the bottom pane.
fn register_rail(registry: &mut Registry, services: &ShellServices) {
    registry.rail(right_dock_entry("shell", RightDockEntry::Settings));
    registry.rail(right_dock_entry("feedback", RightDockEntry::Feedback));
    registry.rail(right_dock_entry("intents", RightDockEntry::Intents));
    registry.rail(changes_entry(services));
    registry.rail(alerts_entry(services));
}

/// The rail entry of `feature` that shows `entry`'s pane in the right dock,
/// with that entry's icon and label and no badge.
fn right_dock_entry(feature: &'static str, entry: RightDockEntry) -> RailEntry {
    RailEntry {
        feature: FeatureId(feature),
        icon: entry.icon(),
        label: entry.label(),
        badge: None,
        opens: entry.pane(),
    }
}

/// Changes: a dot in `status-warn` while runs await a decision, as far as
/// they are known, and a label that says how many.
fn changes_entry(services: &ShellServices) -> RailEntry {
    let plugins = services.plugins.clone();
    RailEntry {
        feature: FeatureId("plugins"),
        icon: IconName::ListChecks,
        label: CHANGES_LABEL,
        badge: Some(Box::new(move |cx| {
            let runs = plugins.read(cx).action_runs();
            let awaiting = if runs.known() { runs.awaiting() } else { 0 };
            (awaiting > 0).then(|| RailBadge {
                token: "status-warn",
                label: Some(changes_button_label(awaiting)),
            })
        })),
        opens: CHANGES_PANE,
    }
}

/// Alerts: a dot in the token of the worst open alert that is not muted,
/// while there is one, and a label that says how many there are.
fn alerts_entry(services: &ShellServices) -> RailEntry {
    let plugins = services.plugins.clone();
    RailEntry {
        feature: FeatureId("monitors"),
        icon: IconName::Bell,
        label: ALERTS_LABEL,
        badge: Some(Box::new(move |cx| {
            let (open, tone) = open_not_muted(plugins.read(cx).monitors());
            tone.filter(|_| open > 0).map(|tone| RailBadge {
                token: level_token(tone),
                label: Some(alerts_button_label(open)),
            })
        })),
        opens: ALERTS_PANE,
    }
}
