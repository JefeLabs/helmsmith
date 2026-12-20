//! The Isolation group of the Agent defaults section: the radio, the engine's
//! line and Check, the image row with Build image, the image field, the two
//! menus and the note about delivering. Every choice saves the whole record
//! through [`DefaultsCoordinator`]; Check and Build image ask the daemon
//! through the link's program commands, whose answers come back as
//! `Action::ProgramsLoaded`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use helmsmith_protocol::agent::{Agent, Isolation};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::program::ProgramsStatus;

use super::kit::{
    failure_text, log_program_end, menu_entry, DefaultsControl, DefaultsCoordinator,
    UNAVAILABLE_LABEL,
};
use super::radio_group::{
    mark_color, next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint,
};
use crate::isolation_vm::{
    cpus_label, isolation_group, memory_label, own_image_input, with_isolation_change, ImageRowVm,
    IsolationChange, IsolationGroupVm, BUILD_CONFIRM_TEXT, BUILD_IMAGE_LABEL, CHECK_LABEL,
    CONTAINER_LABEL, CONTAINER_LIMITS_HELP, CPUS_LABEL, DELIVERY_NOTE, ISOLATION_CAPTION,
    ISOLATION_HELP, MEMORY_LABEL, OWN_IMAGE_HELP, OWN_IMAGE_LABEL, SAVE_LABEL, WORKTREE_LABEL,
};
use crate::registry::{Call, Read};
use crate::shell_state::{AppearanceState, ConnectionEvent, ConnectionState, ShellServices};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// Element id of the radio group, labelled `ISOLATION_CAPTION`.
pub const ISOLATION_GROUP_ID: &str = "isolation-group";
/// Element id of the line under the radio.
pub const ISOLATION_HELP_ID: &str = "isolation-help";
/// Element id of the line under the radio that says why a change failed.
pub const ISOLATION_ERROR_ID: &str = "isolation-error";
/// Element id of the engine line.
pub const ENGINE_LINE_ID: &str = "engine-line";
/// Element id of the engine line's Check button.
pub const ENGINE_CHECK_ID: &str = "engine-check";
/// Element id of the line under the engine line that says why a Check failed.
pub const ENGINE_ERROR_ID: &str = "engine-error";
/// Element id of the image row.
pub const IMAGE_ROW_ID: &str = "image-row";
/// Element id of the Build image button.
pub const BUILD_IMAGE_ID: &str = "build-image";
/// Element id of the confirmation's primary button.
pub const CONFIRM_BUILD_ID: &str = "confirm-build-image";
/// Element id of the confirmation's Cancel button.
pub const CANCEL_BUILD_ID: &str = "cancel-build-image";
/// Element id of the confirmation's text.
pub const BUILD_DESCRIPTION_ID: &str = "build-image-description";
/// Element id of the line under the image row that says why a build failed.
pub const IMAGE_ERROR_ID: &str = "image-error";
/// Element id of the image field.
pub const OWN_IMAGE_ID: &str = "own-image";
/// Element id of the image field's Save button.
pub const OWN_IMAGE_SAVE_ID: &str = "own-image-save";
/// Element id of the line under the image field that says why a save failed.
pub const OWN_IMAGE_ERROR_ID: &str = "container-image-error";
/// Element id of the memory menu's button.
pub const MEMORY_ID: &str = "container-memory";
/// Element id of the line under the memory menu that says why a change failed.
pub const MEMORY_ERROR_ID: &str = "container-memory-error";
/// Element id of the CPUs menu's button.
pub const CPUS_ID: &str = "container-cpus";
/// Element id of the line under the CPUs menu that says why a change failed.
pub const CPUS_ERROR_ID: &str = "container-cpus-error";
/// Element id of the note about delivering.
pub const DELIVERY_NOTE_ID: &str = "delivery-note";

/// Element id of `isolation`'s radio option: `isolation-worktree` or
/// `isolation-container`.
pub fn isolation_option_id(isolation: Isolation) -> ElementId {
    ElementId::Name(
        match isolation {
            Isolation::Worktree => "isolation-worktree",
            Isolation::Container => "isolation-container",
            Isolation::Folder => "isolation-folder",
        }
        .into(),
    )
}

/// Element id of the memory menu's entry for `mb`: `container-memory-<mb>`.
pub fn memory_item_id(mb: u32) -> ElementId {
    ElementId::Name(format!("container-memory-{mb}").into())
}

/// Element id of the CPUs menu's entry for `cpus`: `container-cpus-<cpus>`.
pub fn cpus_item_id(cpus: f32) -> ElementId {
    ElementId::Name(format!("container-cpus-{cpus}").into())
}

/// The radio's choices, in the order it draws them.
const CHOICES: [Isolation; 2] = [Isolation::Worktree, Isolation::Container];

/// The size of the engine line's mark.
const MARK_SIZE: f32 = 8.0;

/// A command the group asks of the daemon's programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgramControl {
    Check,
    Build,
}

/// Why the group's last program command failed, and the programs status it
/// failed against.
struct ProgramFailure {
    control: ProgramControl,
    text: String,
    /// The status shown when it failed: a new one says more than the
    /// failure, which then goes.
    status: Option<ProgramsStatus>,
}

/// The sentence is the daemon's and the status holds paths: only the
/// control and whether a status is held are printed.
impl std::fmt::Debug for ProgramFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramFailure")
            .field("control", &self.control)
            .field("has_status", &self.status.is_some())
            .finish_non_exhaustive()
    }
}

/// What the Isolation and Sandbox groups read of the runtime's state: its
/// programs status, its agent defaults and its open agents; and the
/// programs' commands they send: Check, and the agent image's Build.
#[derive(Clone)]
pub struct DefaultsReads {
    pub programs: Read<ProgramsStatus>,
    pub defaults: Read<AgentDefaults>,
    pub agents: Read<[Agent]>,
    pub check_programs: Call<(), ProgramsStatus>,
    pub build_image: Call<(), ProgramsStatus>,
}

/// The Isolation group.
pub struct IsolationGroup {
    appearance: Entity<AppearanceState>,
    reads: DefaultsReads,
    connection: Entity<ConnectionState>,
    coordinator: Entity<DefaultsCoordinator>,
    image_input: Entity<InputState>,
    /// What the image field was last set to from the stored record, so a
    /// later notification does not undo what the person is typing.
    synced_image: String,
    handles: Vec<FocusHandle>,
    slot: CommandSlot<ProgramControl>,
    /// Why the last program command failed, under the line of its control
    /// while that line offers it: Check on the engine line, Build image on
    /// the image row.
    error: Option<ProgramFailure>,
    _subscriptions: Vec<Subscription>,
}

impl IsolationGroup {
    pub fn new(
        services: &ShellServices,
        reads: DefaultsReads,
        coordinator: Entity<DefaultsCoordinator>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stored_image = stored_image(&reads.defaults, cx);
        let image_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(stored_image.clone(), window, cx);
            input
        });
        let mut handles = Vec::new();
        sync_focus_handles(&mut handles, CHOICES.len(), cx);
        // A new programs status may outdate a failure; new defaults may hold
        // another image.
        let on_status = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let programs = this.reads.programs.clone();
            this.forget_an_outdated_failure(programs.get(cx));
            this.sync_image(window, cx);
            cx.notify();
        };
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            reads.programs.observe_in(window, cx, on_status),
            reads.defaults.observe_in(window, cx, on_status),
            reads.agents.observe(cx, |_, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) && this.slot.give_up() {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &image_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_image(window, cx);
                    }
                },
            ),
        ];
        Self {
            appearance: services.appearance.clone(),
            reads,
            connection: services.connection.clone(),
            coordinator,
            image_input,
            synced_image: stored_image,
            handles,
            slot: CommandSlot::new(),
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Puts the stored image into the field when the record's image changed
    /// since the field was last set from it.
    fn sync_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stored = stored_image(&self.reads.defaults, cx);
        if stored == self.synced_image {
            return;
        }
        self.synced_image.clone_from(&stored);
        self.image_input
            .update(cx, |input, cx| input.set_value(stored, window, cx));
    }

    /// Sends the stored record with `change` made in it, if there is one.
    fn save(
        &mut self,
        control: DefaultsControl,
        change: &IsolationChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.coordinator.update(cx, |coordinator, cx| {
            let Some(stored) = coordinator.stored_defaults(cx) else {
                return;
            };
            let defaults = with_isolation_change(&stored, change);
            coordinator.set_defaults(control, defaults, window, cx);
        });
    }

    /// Whether the group's choices wait: while a change of the record runs,
    /// and before the defaults load.
    fn locked(&self, cx: &App) -> bool {
        self.coordinator.read(cx).busy().is_some() || self.reads.defaults.get(cx).is_none()
    }

    fn choose_isolation(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = CHOICES.get(ix) else {
            return;
        };
        let Some(stored) = self.reads.defaults.get(cx).map(|d| d.isolation.default) else {
            return;
        };
        if stored == *choice {
            return;
        }
        tracing::debug!(?choice, "isolation chosen");
        self.save(
            isolation_control(),
            &IsolationChange::Default(*choice),
            window,
            cx,
        );
    }

    fn step_isolation(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let locked = self.locked(cx);
        let Some(next) = next_handle_index(&self.handles, locked, forward, window) else {
            return;
        };
        tracing::debug!(next, "radio group arrow key");
        self.handles[next].focus(window, cx);
        self.choose_isolation(next, window, cx);
    }

    fn save_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.image_input.read(cx).value();
        let image = own_image_input(&typed);
        tracing::debug!(named = image.is_some(), "container image saved");
        self.save(image_control(), &IsolationChange::Image(image), window, cx);
    }

    /// Asks the daemon for `control`; the answer reaches the view as
    /// `ProgramsLoaded`, so only a failure is kept here.
    fn run_program(
        &mut self,
        control: ProgramControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot.is_busy() {
            tracing::debug!(?control, "a program command is already in flight");
            return;
        }
        let (command, timeout) = {
            let call = match control {
                ProgramControl::Check => &self.reads.check_programs,
                ProgramControl::Build => &self.reads.build_image,
            };
            (
                call.send((), cx),
                self.connection.read(cx).command_timeout(),
            )
        };
        let Some(command) = command else {
            self.keep_failure(control, NOT_CONNECTED_TEXT.to_owned(), cx);
            cx.notify();
            return;
        };
        self.error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            control,
            timeout,
            command,
            window,
            cx,
            |this, control, outcome, _, cx| {
                this.program_command_ended(control, outcome, cx);
                cx.notify();
            },
        );
    }

    /// Keeps what a program command's end says: only a failure is kept.
    fn program_command_ended<T>(
        &mut self,
        control: ProgramControl,
        outcome: CommandOutcome<T>,
        cx: &App,
    ) {
        log_program_end(control, &outcome);
        if let Some(text) = failure_text(&outcome) {
            self.keep_failure(control, text, cx);
        }
    }

    /// Keeps `text` as why `control` failed, against the programs status
    /// shown now.
    fn keep_failure(&mut self, control: ProgramControl, text: String, cx: &App) {
        let status = self.reads.programs.get(cx).cloned();
        self.error = Some(ProgramFailure {
            control,
            text,
            status,
        });
    }

    /// Drops the last failure, a Check's or a Build's, once a programs status
    /// other than the one it failed against arrives. A status that is gone
    /// (the connection dropped, say) says nothing new: the failure stays.
    fn forget_an_outdated_failure(&mut self, programs: Option<&ProgramsStatus>) {
        let outdated = self.error.as_ref().is_some_and(|failure| {
            programs.is_some_and(|status| failure.status.as_ref() != Some(status))
        });
        if outdated {
            self.error = None;
        }
    }

    /// The line under the engine line or the image row for `control`'s
    /// failure, if it is the one that failed and `offered`, its control
    /// still shown.
    fn program_error(
        &self,
        control: ProgramControl,
        offered: bool,
        id: &'static str,
        paint: &Paint,
    ) -> Option<impl IntoElement> {
        let failure = self
            .error
            .as_ref()
            .filter(|failure| offered && failure.control == control)?;
        Some(
            div()
                .id(id)
                .role(Role::Status)
                .test_support()
                .aria_label(failure.text.clone())
                .text_xs()
                .text_color(paint.destructive())
                .child(failure.text.clone()),
        )
    }
}

/// The stored record's image name, or the empty text.
fn stored_image(defaults: &Read<AgentDefaults>, cx: &App) -> String {
    defaults
        .get(cx)
        .and_then(|defaults| defaults.isolation.container.image.clone())
        .unwrap_or_default()
}

impl Render for IsolationGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.appearance.read(cx).native_theme();
        let paint = Paint::new(native, cx);
        let defaults = self.reads.defaults.get(cx).cloned();
        let available = defaults.is_some();
        let vm = isolation_group(
            &defaults.unwrap_or_default(),
            self.reads.programs.get(cx),
            self.reads.agents.get(cx).unwrap_or_default(),
        );
        let locked = self.locked(cx);
        let coordinator = self.coordinator.read(cx);
        let busy = coordinator.busy();
        let isolation_error = coordinator.error_line(isolation_control(), &paint);
        let image_error = coordinator.error_line(image_control(), &paint);
        let memory_error = coordinator.error_line(memory_control(), &paint);
        let cpus_error = coordinator.error_line(cpus_control(), &paint);
        let mark = mark_color(vm.engine.mark, native, &paint, cx);
        let running = self.slot.key().copied();
        let group = cx.entity().downgrade();
        v_flex()
            .w_full()
            .gap_1p5()
            .mt_2()
            .child(
                Label::new(ISOLATION_CAPTION)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground()),
            )
            .child(self.radio(&vm, available, locked, &paint, cx))
            .children(isolation_error)
            .child(
                Label::new(ISOLATION_HELP)
                    .id(ISOLATION_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .child(self.engine_line(&vm, mark, running, &paint, cx))
            .children(self.program_error(
                ProgramControl::Check,
                vm.engine.check,
                ENGINE_ERROR_ID,
                &paint,
            ))
            .when(vm.image.is_some(), |this| {
                this.child(self.image_row(&vm, running, &paint, cx))
            })
            .children(self.program_error(
                ProgramControl::Build,
                vm.image.as_ref().is_some_and(|row| row.build),
                IMAGE_ERROR_ID,
                &paint,
            ))
            .child(self.image_field(available, busy.clone(), &paint, cx))
            .children(image_error)
            .child(
                Label::new(OWN_IMAGE_HELP)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .child(limit_row(
                MEMORY_LABEL,
                MEMORY_ID,
                if available {
                    memory_label(vm.memory_mb)
                } else {
                    UNAVAILABLE_LABEL.to_owned()
                },
                busy == Some(memory_control()),
                locked,
                &paint,
                memory_menu(vm.memory_choices, vm.memory_mb, &group),
            ))
            .children(memory_error)
            .child(limit_row(
                CPUS_LABEL,
                CPUS_ID,
                if available {
                    cpus_label(vm.cpus)
                } else {
                    UNAVAILABLE_LABEL.to_owned()
                },
                busy == Some(cpus_control()),
                locked,
                &paint,
                cpus_menu(vm.cpu_choices.clone(), vm.cpus, &group),
            ))
            .children(cpus_error)
            .child(
                Label::new(CONTAINER_LIMITS_HELP)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .child(
                Label::new(DELIVERY_NOTE)
                    .id(DELIVERY_NOTE_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
    }
}

impl IsolationGroup {
    fn radio(
        &self,
        vm: &IsolationGroupVm,
        available: bool,
        locked: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let options = CHOICES
            .iter()
            .zip([WORKTREE_LABEL, CONTAINER_LABEL])
            .map(|(choice, label)| {
                OptionVm::new(
                    label.to_owned(),
                    available && vm.selected == *choice,
                    Some(isolation_option_id(*choice)),
                )
            })
            .collect();
        radio_group(
            ISOLATION_GROUP_ID,
            ISOLATION_CAPTION,
            options,
            &self.handles,
            locked,
            paint,
            Self::choose_isolation,
            Self::step_isolation,
            cx,
        )
    }

    fn engine_line(
        &self,
        vm: &IsolationGroupVm,
        mark: Hsla,
        running: Option<ProgramControl>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .size(px(MARK_SIZE))
                    .rounded_full()
                    .bg(mark),
            )
            .child(
                Label::new(vm.engine.text.clone())
                    .id(ENGINE_LINE_ID)
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(paint.foreground()),
            )
            .when(vm.engine.check, |this| {
                this.child(
                    Button::new(ENGINE_CHECK_ID)
                        .label(CHECK_LABEL)
                        .outline()
                        .small()
                        .flex_none()
                        .loading(running == Some(ProgramControl::Check))
                        .disabled(running.is_some())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_program(ProgramControl::Check, window, cx)
                        })),
                )
            })
    }

    fn image_row(
        &self,
        vm: &IsolationGroupVm,
        running: Option<ProgramControl>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let row = vm.image.clone().unwrap_or_else(|| ImageRowVm {
            text: String::new(),
            build: false,
        });
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                Label::new(row.text)
                    .id(IMAGE_ROW_ID)
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(paint.foreground()),
            )
            .when(row.build, |this| {
                this.child(
                    Button::new(BUILD_IMAGE_ID)
                        .label(BUILD_IMAGE_LABEL)
                        .outline()
                        .small()
                        .flex_none()
                        .disabled(running.is_some())
                        .on_click(cx.listener(|_, _, window, cx| {
                            confirm_build(cx.entity().downgrade(), window, cx)
                        })),
                )
            })
    }

    fn image_field(
        &self,
        available: bool,
        busy: Option<DefaultsControl>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let locked = busy.is_some() || !available;
        v_flex()
            .w_full()
            .gap_1()
            .child(
                Label::new(OWN_IMAGE_LABEL)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground()),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.image_input)
                                .id(OWN_IMAGE_ID)
                                .aria_label(OWN_IMAGE_LABEL)
                                .small()
                                .disabled(locked),
                        ),
                    )
                    .child(
                        Button::new(OWN_IMAGE_SAVE_ID)
                            .label(SAVE_LABEL)
                            .outline()
                            .small()
                            .flex_none()
                            .loading(
                                busy == Some(DefaultsControl::new(
                                    "ContainerImage",
                                    OWN_IMAGE_ERROR_ID,
                                )),
                            )
                            .disabled(locked)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_image(window, cx)),
                            ),
                    ),
            )
    }
}

/// A row of a caption and the menu button `id` that says `label`, with the
/// menu `menu` under it.
fn limit_row(
    caption: &'static str,
    id: &'static str,
    label: String,
    loading: bool,
    locked: bool,
    paint: &Paint,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    h_flex()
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
                .child(caption),
        )
        .child(crate::views::overlay::dropdown_menu(
            Button::new(id)
                .label(label)
                .outline()
                .small()
                .flex_none()
                .dropdown_caret(true)
                .loading(loading)
                .disabled(locked),
            menu,
        ))
}

/// The memory menu: one entry per choice, the stored one checked.
fn memory_menu(
    choices: Vec<u32>,
    current: u32,
    group: &WeakEntity<IsolationGroup>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let group = group.clone();
    move |mut menu, _, _| {
        for mb in choices.iter().copied() {
            let group = group.clone();
            menu = menu.item(
                menu_entry(memory_item_id(mb), memory_label(mb))
                    .checked(mb == current)
                    .on_click(move |_, window, cx| {
                        let _ = group.update(cx, |group, cx| {
                            group.save(memory_control(), &IsolationChange::MemoryMb(mb), window, cx)
                        });
                    }),
            );
        }
        menu
    }
}

/// The CPUs menu: one entry per choice, the stored one checked.
fn cpus_menu(
    choices: Vec<f32>,
    current: f32,
    group: &WeakEntity<IsolationGroup>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let group = group.clone();
    move |mut menu, _, _| {
        for cpus in choices.iter().copied() {
            let group = group.clone();
            menu = menu.item(
                menu_entry(cpus_item_id(cpus), cpus_label(cpus))
                    .checked(cpus == current)
                    .on_click(move |_, window, cx| {
                        let _ = group.update(cx, |group, cx| {
                            group.save(cpus_control(), &IsolationChange::Cpus(cpus), window, cx)
                        });
                    }),
            );
        }
        menu
    }
}

/// Asks before building the image: Cancel is focused on the first build and
/// is what Enter does; only the primary button builds.
fn confirm_build(group: WeakEntity<IsolationGroup>, window: &mut Window, cx: &mut App) {
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let group = group.clone();
        alert
            .title(Label::new(BUILD_IMAGE_LABEL).text_color(cx.theme().popover_foreground))
            .description(
                Label::new(BUILD_CONFIRM_TEXT)
                    .id(BUILD_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`: here it dismisses, like
            // Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(CANCEL_BUILD_ID)
                            .label("Cancel")
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(CONFIRM_BUILD_ID)
                            .label(BUILD_IMAGE_LABEL)
                            .primary()
                            .on_click(move |_, window, cx| {
                                let _ = group.update(cx, |group, cx| {
                                    group.run_program(ProgramControl::Build, window, cx)
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// The Isolation radio, as the agent defaults' coordinator knows it.
fn isolation_control() -> DefaultsControl {
    DefaultsControl::isolation(ISOLATION_ERROR_ID)
}

/// The container image field.
fn image_control() -> DefaultsControl {
    DefaultsControl::new("ContainerImage", OWN_IMAGE_ERROR_ID)
}

/// The container's memory menu.
fn memory_control() -> DefaultsControl {
    DefaultsControl::new("ContainerMemory", MEMORY_ERROR_ID)
}

/// The container's CPUs menu.
fn cpus_control() -> DefaultsControl {
    DefaultsControl::new("ContainerCpus", CPUS_ERROR_ID)
}

#[cfg(test)]
mod tests {
    use super::{ProgramControl, ProgramFailure};

    #[test]
    fn a_failure_s_debug_says_its_control_and_never_its_sentence() {
        let failure = ProgramFailure {
            control: ProgramControl::Build,
            text: "A refusal of the test's.".to_owned(),
            status: None,
        };
        let shown = format!("{failure:?}");
        assert!(!shown.contains("refusal"), "the Debug prints the sentence");
        assert_eq!(
            shown,
            "ProgramFailure { control: Build, has_status: false, .. }"
        );
    }
}
