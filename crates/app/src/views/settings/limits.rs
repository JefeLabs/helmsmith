//! The Limits section, the last of the pane: the limits that hold the queue,
//! captioned "Hold the queue while", their two help lines, and what the
//! daemon measures now, where a plan that could not be read has a Check again
//! beside its line.

use chrono::Utc;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Context, ElementId, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window,
};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::{Limits, LimitsStatus};
use helmsmith_protocol::program::ProgramsStatus;

use super::kit::{menu_entry, DefaultsControl, DefaultsCoordinator, UNAVAILABLE_LABEL};
use super::radio_group::{caption, Paint};
use crate::desktop_model::words::intent_error_text;
use crate::limits_vm::{
    now_lines, LimitField, NowLine, BUDGETS_HELP, LIMITS_CAPTION, LIMITS_HELP, NOW_CAPTION,
    PLAN_NOTE_CHECK_LABEL,
};
use crate::model::Connection;
use crate::registry::{Call, Read};
use crate::shell_state::{AppearanceState, ConnectionEvent, ConnectionState};
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// Element id of the limits' caption, "Hold the queue while".
pub const LIMITS_CAPTION_ID: &str = "limits-caption";
/// Element id of the help line under the limits.
pub const LIMITS_HELP_ID: &str = "limits-help";
/// Element id of the help line of the token budgets.
pub const BUDGETS_HELP_ID: &str = "limits-budgets-help";
/// Element id of the `Now` block, a group named "Now"; each of its lines
/// is a label with its [`NowLine`] id.
pub const LIMITS_NOW_ID: &str = "limits-now";

/// A limit's menu entry: "<field id>-off", "<field id>-<value>", the plan's
/// "limit-plan-on".
pub fn limit_item_id(field: LimitField, value: Option<u64>) -> ElementId {
    let stem = field.id();
    ElementId::Name(match (field, value) {
        (_, None) => format!("{stem}-off").into(),
        (LimitField::Plan, Some(_)) => format!("{stem}-on").into(),
        (_, Some(value)) => format!("{stem}-{value}").into(),
    })
}

/// The line under a limit's control that says why its change failed:
/// "<field id>-error".
pub fn limit_error_id(field: LimitField) -> ElementId {
    ElementId::Name(format!("{}-error", field.id()).into())
}

fn limit_group_id(field: LimitField) -> ElementId {
    ElementId::Name(format!("{}-group", field.id()).into())
}

pub struct LimitsSection {
    appearance: Entity<AppearanceState>,
    /// The runtime's limits status.
    status: Read<LimitsStatus>,
    /// The runtime's agent defaults, which hold the limits.
    defaults: Read<AgentDefaults>,
    /// The programs' Check, which a plan note's Check again sends.
    check_programs: Call<(), ProgramsStatus>,
    connection: Entity<ConnectionState>,
    coordinator: Entity<DefaultsCoordinator>,
    /// A plan note's Check again, while its call is in flight.
    slot: CommandSlot<()>,
    /// Why the last Check again failed, under each plan note's line, until
    /// the status has no note left.
    check_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl LimitsSection {
    pub fn new(
        appearance: Entity<AppearanceState>,
        (status, defaults, check_programs): (
            Read<LimitsStatus>,
            Read<AgentDefaults>,
            Call<(), ProgramsStatus>,
        ),
        connection: Entity<ConnectionState>,
        coordinator: Entity<DefaultsCoordinator>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            status.observe(cx, |this, cx| {
                // A Check again's failure is said under the notes it was
                // pressed beside: once none is in the status, it goes, so a
                // note that comes back has no stale failure under it.
                if !has_plan_note(this.status.get(cx)) {
                    this.check_error = None;
                }
                cx.notify();
            }),
            defaults.observe(cx, |_, cx| cx.notify()),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) && this.slot.give_up() {
                    cx.notify();
                }
            }),
        ];
        Self {
            appearance,
            status,
            defaults,
            check_programs,
            connection,
            coordinator,
            slot: CommandSlot::new(),
            check_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// A plan note's Check again: the daemon checks its programs again and
    /// runs their plan runs. Its answer reaches the view as `ProgramsLoaded`,
    /// and the daemon publishes `limits_updated` without the note once a run
    /// reads the plan, so only a failure is kept here.
    fn check_programs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            tracing::debug!("a plan note's Check again is already in flight");
            return;
        }
        let (command, timeout) = (
            self.check_programs.send((), cx),
            self.connection.read(cx).command_timeout(),
        );
        let Some(command) = command else {
            self.check_error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        self.check_error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            (),
            timeout,
            command,
            window,
            cx,
            |this, (), outcome, _, cx| {
                // A failure that ends after its note left is not kept.
                let noted = has_plan_note(this.status.get(cx));
                this.check_error = check_failure(&outcome).filter(|_| noted);
                cx.notify();
            },
        );
    }

    /// The `Now` block: each line a label; a plan note's line has a Check
    /// again beside it.
    fn now_block(
        &self,
        lines: Vec<NowLine>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id(LIMITS_NOW_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(NOW_CAPTION)
            .w_full()
            .gap_1()
            .mt_2()
            .child(caption(NOW_CAPTION, paint))
            .children(lines.into_iter().map(|line| {
                if line.check_again {
                    self.note_line(line, paint, cx).into_any_element()
                } else {
                    now_label(line, paint).into_any_element()
                }
            }))
    }

    /// A plan note's line, its Check again ("<line id>-check") beside it,
    /// disabled while one is in flight, and under it the last one's failure
    /// ("<line id>-error").
    fn note_line(&self, line: NowLine, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.slot.is_busy();
        let check_id = ElementId::Name(format!("{}-check", line.id).into());
        let error_id = ElementId::Name(format!("{}-error", line.id).into());
        let error = self.check_error.clone().map(|text| {
            div()
                .id(error_id)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_xs()
                .text_color(paint.destructive())
                .child(text)
        });
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(now_label(line, paint).flex_1().min_w_0())
                    .child(
                        Button::new(check_id)
                            .label(PLAN_NOTE_CHECK_LABEL)
                            .outline()
                            .small()
                            .flex_none()
                            .loading(busy)
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.check_programs(window, cx);
                            })),
                    ),
            )
            .children(error)
    }
}

/// Whether the limits status `status` holds a plan note.
fn has_plan_note(status: Option<&LimitsStatus>) -> bool {
    status.is_some_and(|status| !status.plan_notes.is_empty())
}

/// What a plan note's Check again keeps of its end: nothing once it
/// answered, else the failure's text. Logged by its kind only.
fn check_failure<T>(outcome: &CommandOutcome<T>) -> Option<String> {
    match outcome {
        CommandOutcome::Answered(_) => {
            tracing::debug!("a plan note's Check again answered");
            None
        }
        CommandOutcome::Error(e) => {
            tracing::warn!(error = %e.logged(), "a plan note's Check again failed");
            Some(intent_error_text(e))
        }
        CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
            tracing::warn!("the daemon did not answer a plan note's Check again in time");
            Some(DAEMON_SILENT_TEXT.to_owned())
        }
    }
}

impl Render for LimitsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let conn = self.connection.read(cx);
        let limits = self
            .defaults
            .get(cx)
            .map(|defaults| defaults.limits.clone().without_zeros());
        let now = match (conn.connection(), self.status.get(cx)) {
            (Connection::Connected, Some(status)) => Some(now_lines(
                status,
                &limits.clone().unwrap_or_default(),
                conn.now().with_timezone(&Utc),
                &*conn.zone(),
            )),
            _ => None,
        };
        let coord_ref = self.coordinator.read(cx);
        let busy = coord_ref.busy();
        let coord = self.coordinator.downgrade();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                Label::new(LIMITS_CAPTION)
                    .id(LIMITS_CAPTION_ID)
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground()),
            )
            .children(LimitField::ALL.map(|field| {
                let error = coord_ref.error_line(
                    DefaultsControl::new(format!("Limit({field:?})"), limit_error_id(field)),
                    &paint,
                );
                limit_row(field, limits.as_ref(), busy.clone(), error, &paint, &coord)
            }))
            .child(
                Label::new(if limits.is_some() {
                    LIMITS_HELP
                } else {
                    NOT_CONNECTED_TEXT
                })
                .id(LIMITS_HELP_ID)
                .text_xs()
                .text_color(paint.muted_foreground()),
            )
            .child(
                Label::new(BUDGETS_HELP)
                    .id(BUDGETS_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .when_some(now, |this, lines| {
                this.child(self.now_block(lines, &paint, cx))
            })
    }
}

fn limit_row(
    field: LimitField,
    limits: Option<&Limits>,
    busy: Option<DefaultsControl>,
    error: Option<impl IntoElement>,
    paint: &Paint,
    coord: &WeakEntity<DefaultsCoordinator>,
) -> impl IntoElement {
    let control = DefaultsControl::new(format!("Limit({field:?})"), limit_error_id(field));
    let current = limits.map(|limits| field.value(limits));
    let label = current.map_or_else(
        || UNAVAILABLE_LABEL.to_owned(),
        |value| field.value_label(value),
    );
    let coord = coord.clone();
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .id(limit_group_id(field))
                .role(Role::Group)
                .test_support()
                .aria_label(field.label())
                .w_full()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(paint.foreground())
                        .child(field.label()),
                )
                .child(crate::views::overlay::dropdown_menu(
                    Button::new(field.id())
                        .label(label)
                        .outline()
                        .small()
                        .flex_none()
                        .dropdown_caret(true)
                        .loading(busy == Some(control))
                        .disabled(busy.is_some() || current.is_none()),
                    move |menu, _, _| limit_menu(menu, field, current, &coord),
                )),
        )
        .children(error)
}

/// A line of the `Now` block: a label with its [`NowLine`] id.
fn now_label(line: NowLine, paint: &Paint) -> Label {
    Label::new(line.text)
        .id(ElementId::Name(line.id.into()))
        .text_xs()
        .text_color(paint.foreground())
}

fn limit_menu(
    mut menu: PopupMenu,
    field: LimitField,
    current: Option<Option<u64>>,
    coord: &WeakEntity<DefaultsCoordinator>,
) -> PopupMenu {
    let choices = std::iter::once(None).chain(field.offered().iter().copied().map(Some));
    for choice in choices {
        let coord = coord.clone();
        menu = menu.item(
            menu_entry(limit_item_id(field, choice), field.value_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = coord.update(cx, |coord, cx| {
                        let Some(stored) = coord.stored_defaults(cx) else {
                            return;
                        };
                        let defaults = AgentDefaults {
                            limits: field.with(&stored.limits, choice),
                            ..stored
                        };
                        coord.set_defaults(
                            DefaultsControl::new(
                                format!("Limit({field:?})"),
                                limit_error_id(field),
                            ),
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
