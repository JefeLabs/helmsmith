//! The Agent defaults section. Its changes go through
//! [`DefaultsCoordinator`], which it shares with [`super::limits`] because
//! both write the single `AgentDefaults` record.

use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, AnyView, Context, ElementId, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, WeakEntity, Window,
};
use helmsmith_protocol::intent::AgentDefaults;

use super::agent_programs::AgentProgramsGroup;
use super::isolation::IsolationGroup;
use super::kit::{
    menu_button, menu_entry, DefaultsControl, DefaultsCoordinator, UNAVAILABLE_LABEL,
};
use super::radio_group::Paint;
use super::sandbox::SandboxGroup;
use crate::limits_vm::{queue_limit_label, QUEUE_LIMIT_CHOICES};
use crate::shell_state::{AppearanceState, WorkspaceAgentsState};
use crate::view_models::NOT_CONNECTED_TEXT;

/// The caption over the control, and its accessible group name.
pub const QUEUE_LIMIT_LABEL: &str = "Agents working at once";
/// Element id of the caption.
pub const QUEUE_LIMIT_LABEL_ID: &str = "queue-limit-label";
/// Element id of the dropdown button; its label is the current limit.
pub const QUEUE_LIMIT_ID: &str = "queue-limit";
/// The help line under the control.
pub const QUEUE_LIMIT_HELP: &str =
    "Every agent that is replying counts. Agents you start yourself never wait.";
/// Element id of the help line.
pub const QUEUE_LIMIT_HELP_ID: &str = "queue-limit-help";
/// Element id of the line under the control that says why a change failed.
pub const QUEUE_LIMIT_ERROR_ID: &str = "queue-limit-error";

/// Element id of `limit`'s entry in the menu ("queue-limit-none" or
/// "queue-limit-<n>").
pub fn queue_limit_item_id(limit: Option<u32>) -> ElementId {
    ElementId::Name(match limit {
        None => "queue-limit-none".into(),
        Some(n) => format!("queue-limit-{n}").into(),
    })
}

/// The groups Agent defaults draws, each made with the section where it is registered and
/// observed by the section.
pub struct DefaultsGroups {
    pub isolation: Entity<IsolationGroup>,
    pub sandbox: Entity<SandboxGroup>,
    /// The operations' caps, a higher feature's group.
    pub caps: DefaultsGroup,
    pub programs: Entity<AgentProgramsGroup>,
}

/// A group another feature draws in Agent defaults: its view, and how the section is told
/// each time the group is, which the group's type would otherwise be needed for.
pub struct DefaultsGroup {
    view: AnyView,
    observe: Box<Observer>,
}

/// Tells the section each time one group is notified, for as long as the subscription is
/// kept.
type Observer = dyn Fn(&mut Context<AgentDefaultsSection>) -> Subscription;

impl DefaultsGroup {
    /// The group `group`.
    pub fn new<V: Render>(group: Entity<V>) -> Self {
        let observed = group.clone();
        Self {
            view: group.into(),
            observe: Box::new(move |cx| cx.observe(&observed, |_, _, cx| cx.notify())),
        }
    }
}

pub struct AgentDefaultsSection {
    appearance: Entity<AppearanceState>,
    agents: Entity<WorkspaceAgentsState>,
    coordinator: Entity<DefaultsCoordinator>,
    groups: DefaultsGroups,
    _subscriptions: Vec<Subscription>,
}

impl AgentDefaultsSection {
    pub fn new(
        appearance: Entity<AppearanceState>,
        agents: Entity<WorkspaceAgentsState>,
        coordinator: Entity<DefaultsCoordinator>,
        groups: DefaultsGroups,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&agents, |_, _, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            (groups.caps.observe)(cx),
            cx.observe(&groups.isolation, |_, _, cx| cx.notify()),
            cx.observe(&groups.sandbox, |_, _, cx| cx.notify()),
            cx.observe(&groups.programs, |_, _, cx| cx.notify()),
        ];
        Self {
            appearance,
            agents,
            coordinator,
            groups,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for AgentDefaultsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let current = self
            .agents
            .read(cx)
            .agent_defaults()
            .map(|defaults| defaults.queue_limit);
        let coordinator_ref = self.coordinator.read(cx);
        let busy = coordinator_ref.busy();
        let error = coordinator_ref.error_line(
            DefaultsControl::new("QueueLimit", QUEUE_LIMIT_ERROR_ID),
            &paint,
        );
        let coordinator = self.coordinator.downgrade();
        let label = current.map_or_else(|| UNAVAILABLE_LABEL.to_owned(), queue_limit_label);
        v_flex()
            .w_full()
            .gap_1p5()
            .child(self.groups.programs.clone())
            .child(
                Label::new(QUEUE_LIMIT_LABEL)
                    .id(QUEUE_LIMIT_LABEL_ID)
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground()),
            )
            .child(
                div().child(crate::views::overlay::dropdown_menu(
                    menu_button(
                        QUEUE_LIMIT_ID,
                        label,
                        busy.is_some() || current.is_none(),
                        &paint,
                    )
                    .loading(
                        busy == Some(DefaultsControl::new("QueueLimit", QUEUE_LIMIT_ERROR_ID)),
                    ),
                    move |menu, _, _| queue_limit_menu(menu, current, &coordinator),
                )),
            )
            .children(error)
            .child(
                Label::new(if current.is_some() {
                    QUEUE_LIMIT_HELP
                } else {
                    NOT_CONNECTED_TEXT
                })
                .id(QUEUE_LIMIT_HELP_ID)
                .text_xs()
                .text_color(paint.muted_foreground()),
            )
            .child(self.groups.caps.view.clone())
            .child(self.groups.isolation.clone())
            .child(self.groups.sandbox.clone())
    }
}

fn queue_limit_menu(
    mut menu: PopupMenu,
    current: Option<Option<u32>>,
    coordinator: &WeakEntity<DefaultsCoordinator>,
) -> PopupMenu {
    let current = current.map(|limit| limit.filter(|n| *n != 0));
    let choices = std::iter::once(None).chain(QUEUE_LIMIT_CHOICES.map(Some));
    for choice in choices {
        let coordinator = coordinator.clone();
        menu = menu.item(
            menu_entry(queue_limit_item_id(choice), queue_limit_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = coordinator.update(cx, |coord, cx| {
                        let Some(stored) = coord.stored_defaults(cx) else {
                            return;
                        };
                        let defaults = AgentDefaults {
                            queue_limit: choice,
                            ..stored
                        };
                        coord.set_defaults(
                            DefaultsControl::new("QueueLimit", QUEUE_LIMIT_ERROR_ID),
                            defaults,
                            window,
                            cx,
                        );
                    });
                }),
        );
    }
    menu
}
