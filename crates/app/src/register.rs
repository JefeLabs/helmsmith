//! What the app registers with the shell ([`Registry`]), feature by feature:
//! the rail's entries in today's order, each with the badge its feature's
//! state gives, and Settings' sections in today's order. The shell draws
//! what is registered and names no feature.

use gpui_kit::assets::IconName;
use gpui_kit::{App, AppContext as _, Entity, FocusHandle, Window};

use crate::action_runs_vm::{changes_button_label, CHANGES_LABEL};
use crate::alerts_vm::{alerts_button_label, level_token, open_not_muted, ALERTS_LABEL};
use crate::registry::{FeatureId, RailBadge, RailEntry, Registry, SectionView, SettingsEntry};
use crate::shell::{ALERTS_PANE, CHANGES_PANE};
use crate::shell_state::ShellServices;
use crate::view_models::SettingsSection;
use crate::views::operations_watch::OperationsWatch;
use crate::views::rail::RailEntry as RightDockEntry;
use crate::views::settings::{
    AgentDefaultsSection, AgentProgramsGroup, AppearanceSection, DefaultsCoordinator,
    DefaultsGroups, IsolationGroup, LimitsSection, OperationCapsGroup, OperationsSection,
    RepositoriesSection, SandboxGroup, SecretsSection, SignInsSection,
};

/// What Settings' sections are made with besides the shell's services: the
/// watch of the daemon's prompt-based operations, and the Settings pane's
/// own focus, which the Secrets section gives back the focus to.
pub struct SettingsParts {
    pub operations_watch: Entity<OperationsWatch>,
    pub focus: FocusHandle,
}

/// Registers everything the app's features add to the shell built on
/// `services`, in today's order.
pub fn register_all(
    registry: &mut Registry,
    services: &ShellServices,
    settings: &SettingsParts,
    cx: &mut App,
) {
    register_rail(registry, services);
    register_settings(registry, services, settings, cx);
}

/// The entry of `section`, whose view `view` makes.
fn settings_entry(
    section: SettingsSection,
    view: impl Fn(&mut Window, &mut App) -> SectionView + 'static,
) -> SettingsEntry {
    SettingsEntry {
        id: section.as_str(),
        title: section.title(),
        view: Box::new(view),
    }
}

/// Settings' sections, top to bottom, in [`SettingsSection::ALL`]'s order.
/// Agent defaults, its groups and Limits share one coordinator of the
/// runtime's agent defaults.
fn register_settings(
    registry: &mut Registry,
    services: &ShellServices,
    settings: &SettingsParts,
    cx: &mut App,
) {
    let coordinator = cx.new(|cx| {
        DefaultsCoordinator::new(services.intents.clone(), services.connection.clone(), cx)
    });
    let s = services.clone();
    registry.settings_section(settings_entry(SettingsSection::Appearance, move |_, cx| {
        SectionView::new(cx.new(|cx| AppearanceSection::new(s.appearance.clone(), cx)))
    }));
    let (s, coordinator_, watch) = (
        services.clone(),
        coordinator.clone(),
        settings.operations_watch.clone(),
    );
    registry.settings_section(settings_entry(
        SettingsSection::AgentDefaults,
        move |window, cx| {
            let coordinator = coordinator_.clone();
            let programs =
                cx.new(|cx| AgentProgramsGroup::new(&s, coordinator.clone(), window, cx));
            let isolation = cx.new(|cx| IsolationGroup::new(&s, coordinator.clone(), window, cx));
            let sandbox = cx.new(|cx| SandboxGroup::new(&s, coordinator.clone(), window, cx));
            let caps = cx.new(|cx| OperationCapsGroup::new(&s, watch.clone(), window, cx));
            let groups = DefaultsGroups {
                isolation,
                sandbox,
                caps,
                programs,
            };
            SectionView::new(cx.new(|cx| {
                AgentDefaultsSection::new(
                    s.appearance.clone(),
                    s.intents.clone(),
                    coordinator,
                    groups,
                    cx,
                )
            }))
        },
    ));
    let s = services.clone();
    registry.settings_section(settings_entry(
        SettingsSection::SignIns,
        move |window, cx| SectionView::new(cx.new(|cx| SignInsSection::new(&s, window, cx))),
    ));
    let (s, focus) = (services.clone(), settings.focus.clone());
    registry.settings_section(settings_entry(
        SettingsSection::Secrets,
        move |window, cx| {
            SectionView::new(cx.new(|cx| SecretsSection::new(&s, focus.clone(), window, cx)))
        },
    ));
    let s = services.clone();
    registry.settings_section(settings_entry(
        SettingsSection::Repositories,
        move |window, cx| SectionView::new(cx.new(|cx| RepositoriesSection::new(&s, window, cx))),
    ));
    let s = services.clone();
    registry.settings_section(settings_entry(SettingsSection::Limits, move |_, cx| {
        SectionView::new(cx.new(|cx| {
            LimitsSection::new(
                s.appearance.clone(),
                s.intents.clone(),
                s.connection.clone(),
                coordinator.clone(),
                cx,
            )
        }))
    }));
    let (s, watch) = (services.clone(), settings.operations_watch.clone());
    registry.settings_section(settings_entry(
        SettingsSection::PromptOperations,
        move |_, cx| {
            SectionView::new(cx.new(|cx| OperationsSection::new(s.clone(), watch.clone(), cx)))
        },
    ));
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
