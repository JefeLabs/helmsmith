//! The Program menu and the Agent programs group of the Agent defaults
//! section, above "Agents working at once": the default program, each
//! program of the shown runtime with its status line (and agy's lines), its
//! Model and Effort menus and a held program's line with Try again, git's
//! line and Check again.
//!
//! - The menu offers every program, the stored default checked; one that
//!   cannot run agents is drawn disabled, its status line under its name and
//!   at the end of its accessible label, and is never sent. While the
//!   programs status is not read there is no choice: the menu is disabled
//!   and no block is drawn. A choice saves the whole record through
//!   [`DefaultsCoordinator`], under which its refusal shows.
//! - A block's Model and Effort menus save the whole record the same way,
//!   with that program's model or effort changed, each refusal under its own
//!   menu. Both are disabled while the agent defaults are not read.
//! - Check again asks the daemon to check its programs again, and Try again
//!   ends a held program's hold and starts its probe; either answer reaches
//!   the view as `Action::ProgramsLoaded`, so only a failure is kept, under
//!   its button, until a status other than the one it failed against
//!   arrives.
//!
//! The log holds the command's kind and a refusal's status and code, never
//! a path, a model or the daemon's sentence.

use chrono::Utc;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use smithagents_core::agent::{AgentProgram, Effort};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::program::ProgramsStatus;

use super::agent_defaults::{menu_entry, DefaultsControl, DefaultsCoordinator, UNAVAILABLE_LABEL};
use super::program_command::{failure_text, log_program_end};
use super::radio_group::{mark_color, Paint};
use crate::chat_vm::Menu;
use crate::isolation_vm::EngineMark;
use crate::programs_vm::{
    agy_uses_key, git_settings_line, program_block, program_choices, program_status, with_effort,
    with_model, with_program, BlockFacts, GitLineVm, ProgramBlockVm, ProgramChoiceVm, StatusLineVm,
    AGENT_PROGRAMS_CAPTION, AGY_DEFAULT_NOTE, CHECKING_LABEL, CHECK_AGAIN_LABEL, EFFORT_CAPTION,
    MODEL_CAPTION, PROGRAM_CAPTION, PROGRAM_HELP, TRY_AGAIN_LABEL,
};
use crate::secrets_vm::secret_error_text;
use crate::shell_state::{ConnectionEvent, ShellServices};
use crate::sign_ins_vm::{where_of, Where};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// The whole group, from the Program caption to Check again's error line.
pub const AGENT_PROGRAMS_GROUP_ID: &str = "agent-programs-group";
pub const PROGRAM_MENU_ID: &str = "default-program";
pub const PROGRAM_HELP_ID: &str = "default-program-help";
pub const PROGRAM_ERROR_ID: &str = "default-program-error";
pub const AGY_DEFAULT_NOTE_ID: &str = "default-program-agy-note";
pub const AGENT_PROGRAMS_ID: &str = "agent-programs";
pub const PROGRAMS_GIT_ID: &str = "agent-programs-git";
pub const PROGRAMS_CHECK_ID: &str = "agent-programs-check";
pub const PROGRAMS_CHECK_ERROR_ID: &str = "agent-programs-check-error";

/// "default-program-<adapter>".
pub fn program_item_id(program: AgentProgram) -> ElementId {
    ElementId::Name(format!("default-program-{}", program.adapter()).into())
}

/// A part of a program's block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramPart {
    Block,
    Status,
    Install,
    InstallNote,
    InstallResult,
    ByHand,
    Model,
    ModelError,
    Effort,
    EffortError,
    AgyLine(usize),
    ModelNote,
    Held,
    TryAgain,
    TryAgainError,
}

impl ProgramPart {
    /// The part's word in its element id.
    fn word(self) -> String {
        match self {
            ProgramPart::Block => "block".to_owned(),
            ProgramPart::Status => "status".to_owned(),
            ProgramPart::Install => "install".to_owned(),
            ProgramPart::InstallNote => "install-note".to_owned(),
            ProgramPart::InstallResult => "install-result".to_owned(),
            ProgramPart::ByHand => "by-hand".to_owned(),
            ProgramPart::Model => "model".to_owned(),
            ProgramPart::ModelError => "model-error".to_owned(),
            ProgramPart::Effort => "effort".to_owned(),
            ProgramPart::EffortError => "effort-error".to_owned(),
            ProgramPart::AgyLine(n) => format!("agy-line-{n}"),
            ProgramPart::ModelNote => "model-note".to_owned(),
            ProgramPart::Held => "held".to_owned(),
            ProgramPart::TryAgain => "try-again".to_owned(),
            ProgramPart::TryAgainError => "try-again-error".to_owned(),
        }
    }
}

/// "program-<adapter>-<part's word>", `AgyLine(n)` as "agy-line-<n>".
pub fn program_part_id(program: AgentProgram, part: ProgramPart) -> ElementId {
    ElementId::Name(format!("program-{}-{}", program.adapter(), part.word()).into())
}

/// "program-<adapter>-model-<ix>": the Model menu's item at `ix` of
/// `Menu::items` (0 is the first, `None`'s).
pub fn model_item_id(program: AgentProgram, ix: usize) -> ElementId {
    ElementId::Name(format!("program-{}-model-{ix}", program.adapter()).into())
}

/// "program-<adapter>-effort-<word>", `default` for `None`.
pub fn effort_item_id(program: AgentProgram, effort: Option<Effort>) -> ElementId {
    let word = effort.map_or("default", Effort::word);
    ElementId::Name(format!("program-{}-effort-{word}", program.adapter()).into())
}

/// The size of a warning line's mark.
const MARK_SIZE: f32 = 8.0;

/// A command the group asks of the daemon's programs, one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgramsControl {
    Check,
    /// A held program's Try again.
    TryAgain(AgentProgram),
}

/// What an item of a block's Model or Effort menu sets: a program's model,
/// or its effort (`None`: cleared).
#[derive(Clone)]
enum Setting {
    Model(AgentProgram, Option<String>),
    Effort(AgentProgram, Option<Effort>),
}

impl Setting {
    /// The control a choice of this is sent as, under which its refusal
    /// shows.
    fn control(&self) -> DefaultsControl {
        match self {
            Setting::Model(program, _) => DefaultsControl::Model(*program),
            Setting::Effort(program, _) => DefaultsControl::Effort(*program),
        }
    }

    /// `stored` with this set, the rest kept.
    fn applied(self, stored: AgentDefaults) -> AgentDefaults {
        match self {
            Setting::Model(program, model) => with_model(stored, program, model),
            Setting::Effort(program, effort) => with_effort(stored, program, effort),
        }
    }
}

/// An item of a block's Model or Effort menu: its id and text, whether it is
/// the one chosen, and what it sets.
#[derive(Clone)]
struct SettingItem {
    id: ElementId,
    text: String,
    checked: bool,
    setting: Setting,
}

/// A block's Model or Effort menu, both drawn alike: the control a choice is
/// sent as, the caption, the button's id and text, and the items.
struct SettingMenu {
    control: DefaultsControl,
    caption: &'static str,
    button: ElementId,
    shown: String,
    items: Vec<SettingItem>,
}

impl SettingMenu {
    /// `program`'s Model menu, each item by its place in `menu`.
    fn model(program: AgentProgram, menu: &Menu<String>) -> Self {
        let items = menu
            .items
            .iter()
            .enumerate()
            .map(|(ix, (model, text))| SettingItem {
                id: model_item_id(program, ix),
                text: text.clone(),
                checked: *model == menu.chosen,
                setting: Setting::Model(program, model.clone()),
            })
            .collect();
        Self {
            control: DefaultsControl::Model(program),
            caption: MODEL_CAPTION,
            button: program_part_id(program, ProgramPart::Model),
            shown: menu.shown.clone(),
            items,
        }
    }

    /// `program`'s Effort menu, each item by its level's word.
    fn effort(program: AgentProgram, menu: &Menu<Effort>) -> Self {
        let items = menu
            .items
            .iter()
            .map(|(effort, text)| SettingItem {
                id: effort_item_id(program, *effort),
                text: text.clone(),
                checked: *effort == menu.chosen,
                setting: Setting::Effort(program, *effort),
            })
            .collect();
        Self {
            control: DefaultsControl::Effort(program),
            caption: EFFORT_CAPTION,
            button: program_part_id(program, ProgramPart::Effort),
            shown: menu.shown.clone(),
            items,
        }
    }
}

/// Why the group's last program command failed, and the programs status it
/// failed against.
struct ProgramsFailure {
    control: ProgramsControl,
    text: String,
    /// The status shown when it failed: a new one says more than the
    /// failure, which then goes.
    status: Option<ProgramsStatus>,
}

/// The sentence is the daemon's and the status holds paths: only the
/// control and whether a status is held are printed.
impl std::fmt::Debug for ProgramsFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramsFailure")
            .field("control", &self.control)
            .field("has_status", &self.status.is_some())
            .finish_non_exhaustive()
    }
}

/// The Program menu and the Agent programs group.
pub struct AgentProgramsGroup {
    services: ShellServices,
    coordinator: Entity<DefaultsCoordinator>,
    slot: CommandSlot<ProgramsControl>,
    /// Why the last program command failed, under its control.
    error: Option<ProgramsFailure>,
    _subscriptions: Vec<Subscription>,
}

impl AgentProgramsGroup {
    /// Made in `SettingsPane::new`, beside the Isolation group, on the
    /// coordinator every Agent defaults group writes the record through.
    pub(super) fn new(
        services: &ShellServices,
        coordinator: Entity<DefaultsCoordinator>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.intents, |this, intents, cx| {
                this.forget_an_outdated_failure(intents.read(cx).programs());
                cx.notify();
            }),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.sign_ins, |_, _, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            // A drop ends the wait of what is out: its answer is not coming.
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) && this.slot.give_up() {
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            services: services.clone(),
            coordinator,
            slot: CommandSlot::new(),
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Sends the stored record with `program` the default program.
    fn choose(&mut self, program: AgentProgram, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(program = program.adapter(), "default program chosen");
        self.save(
            DefaultsControl::Program,
            |stored| with_program(stored, program),
            window,
            cx,
        );
    }

    /// Sends the stored record with what `setting` sets.
    fn set(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        self.save(
            setting.control(),
            |stored| setting.applied(stored),
            window,
            cx,
        );
    }

    /// Sends the stored record as `change` makes it, as `control`; nothing
    /// while the record is not read.
    fn save(
        &mut self,
        control: DefaultsControl,
        change: impl FnOnce(AgentDefaults) -> AgentDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.coordinator.update(cx, |coordinator, cx| {
            let Some(stored) = coordinator.stored_defaults(cx) else {
                return;
            };
            coordinator.set_defaults(control, change(stored), window, cx);
        });
    }

    /// Asks the daemon for `control`; a check's or a Try again's answer
    /// reaches the view as `ProgramsLoaded`, so only a failure is kept here.
    fn run(&mut self, control: ProgramsControl, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            tracing::debug!(?control, "a program command is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            let command = match control {
                ProgramsControl::Check => conn
                    .program_commands()
                    .map(|commands| commands.check_programs()),
                ProgramsControl::TryAgain(program) => conn
                    .sign_in_commands()
                    .map(|commands| commands.try_again(program)),
            };
            (command, conn.command_timeout())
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
                this.ended(control, &outcome, cx);
                cx.notify();
            },
        );
    }

    /// Keeps what a program command's end says: only a failure is kept.
    fn ended<T>(&mut self, control: ProgramsControl, outcome: &CommandOutcome<T>, cx: &App) {
        log_program_end(control, outcome);
        let text = match (control, outcome) {
            // Try again is a sign-in command: its refusal reads as on a
            // Sign-ins row, the daemon's sentence as it is.
            (ProgramsControl::TryAgain(_), CommandOutcome::Error(e)) => Some(secret_error_text(e)),
            _ => failure_text(outcome),
        };
        if let Some(text) = text {
            self.keep_failure(control, text, cx);
        }
    }

    /// Keeps `text` as why `control` failed, against the programs status
    /// shown now.
    fn keep_failure(&mut self, control: ProgramsControl, text: String, cx: &App) {
        let status = self.services.intents.read(cx).programs().cloned();
        self.error = Some(ProgramsFailure {
            control,
            text,
            status,
        });
    }

    /// Drops the last failure once a programs status other than the one it
    /// failed against arrives. A status that is gone (the connection
    /// dropped, say) says nothing new: the failure stays.
    fn forget_an_outdated_failure(&mut self, programs: Option<&ProgramsStatus>) {
        let outdated = self.error.as_ref().is_some_and(|failure| {
            programs.is_some_and(|status| failure.status.as_ref() != Some(status))
        });
        if outdated {
            self.error = None;
        }
    }

    /// The line under `control`'s button that says why it failed, if it is
    /// the one that failed.
    fn failure_line(
        &self,
        control: ProgramsControl,
        id: impl Into<ElementId>,
        paint: &Paint,
    ) -> Option<AnyElement> {
        let failure = self
            .error
            .as_ref()
            .filter(|failure| failure.control == control)?;
        Some(
            div()
                .id(id)
                .role(Role::Status)
                .test_support()
                .aria_label(failure.text.clone())
                .text_xs()
                .text_color(paint.destructive)
                .child(failure.text.clone())
                .into_any_element(),
        )
    }

    /// The Program caption, its menu button (the stored default's name), the
    /// line that says why a choice failed, and the help line.
    fn program_menu(
        &self,
        status: Option<&ProgramsStatus>,
        defaults: Option<&AgentDefaults>,
        place: &Where,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let coordinator = self.coordinator.read(cx);
        let busy = coordinator.busy();
        let error = coordinator.error_line(DefaultsControl::Program, paint);
        let current = defaults.map(|defaults| defaults.program);
        let label = current.map_or(UNAVAILABLE_LABEL, AgentProgram::name);
        let choices = program_choices(status, place);
        let muted = paint.muted_foreground;
        let group = cx.entity().downgrade();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(PROGRAM_CAPTION, paint))
            .child(
                div().child(crate::views::overlay::dropdown_menu(
                    Button::new(PROGRAM_MENU_ID)
                        .label(label)
                        .outline()
                        .small()
                        .dropdown_caret(true)
                        .loading(busy == Some(DefaultsControl::Program))
                        .disabled(busy.is_some() || current.is_none() || status.is_none()),
                    move |menu, _, _| program_menu(menu, &choices, current, muted, &group),
                )),
            )
            .children(error)
            .child(
                Label::new(PROGRAM_HELP)
                    .id(PROGRAM_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
    }

    /// The Agent programs caption, one block per program the status lists,
    /// git's line, Check again and why it failed.
    fn programs(
        &self,
        status: &ProgramsStatus,
        facts: &BlockFacts<'_>,
        marks: &Marks,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let paint = &marks.paint;
        let read = facts.defaults.is_some();
        let blocks = AgentProgram::ALL
            .into_iter()
            .filter_map(|program| program_status(status, program))
            .map(|entry| self.block(&program_block(entry, facts), read, marks, cx));
        let checking = self.slot.key() == Some(&ProgramsControl::Check);
        v_flex()
            .w_full()
            .gap_1p5()
            .mt_2()
            .child(
                Label::new(AGENT_PROGRAMS_CAPTION)
                    .id(AGENT_PROGRAMS_ID)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground),
            )
            .children(blocks)
            .child(git_line(&git_settings_line(&status.git), marks))
            .child(
                div().child(
                    Button::new(PROGRAMS_CHECK_ID)
                        .label(if checking {
                            CHECKING_LABEL
                        } else {
                            CHECK_AGAIN_LABEL
                        })
                        .outline()
                        .small()
                        .loading(checking)
                        .disabled(self.slot.is_busy())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run(ProgramsControl::Check, window, cx)
                        })),
                ),
            )
            .children(self.failure_line(ProgramsControl::Check, PROGRAMS_CHECK_ERROR_ID, paint))
    }

    /// A program's block: its name, its status line, agy's lines, its Model
    /// menu (agy's note under it) and its Effort menu, then its hold. `read`:
    /// whether the agent defaults are read.
    fn block(
        &self,
        vm: &ProgramBlockVm,
        read: bool,
        marks: &Marks,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let program = vm.program;
        let paint = &marks.paint;
        let status = vm.status.clone().map(|StatusLineVm { text, warning }| {
            line(
                program_part_id(program, ProgramPart::Status),
                text,
                warning,
                marks,
            )
        });
        let agy_lines = vm.agy_lines.iter().enumerate().map(|(n, text)| {
            Label::new(text.clone())
                .id(program_part_id(program, ProgramPart::AgyLine(n)))
                .text_xs()
                .text_color(paint.muted_foreground)
        });
        let model = vm
            .model
            .as_ref()
            .map(|menu| self.setting_menu(SettingMenu::model(program, menu), read, paint, cx));
        let model_note = vm.model_note.clone().map(|note| {
            Label::new(note)
                .id(program_part_id(program, ProgramPart::ModelNote))
                .text_xs()
                .text_color(paint.muted_foreground)
        });
        let effort = vm
            .effort
            .as_ref()
            .map(|menu| self.setting_menu(SettingMenu::effort(program, menu), read, paint, cx));
        v_flex()
            .id(program_part_id(program, ProgramPart::Block))
            .test_support()
            .w_full()
            .gap_1()
            .mt_1()
            .child(
                Label::new(vm.name.clone())
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.foreground),
            )
            .children(status)
            .children(agy_lines)
            .children(model)
            .children(model_note)
            .children(effort)
            .children(self.hold(vm, marks, cx))
    }

    /// A block's Model or Effort: its caption over its menu button, and the
    /// line that says why a choice failed. The button is disabled while the
    /// agent defaults are not read, and while any change of them is out.
    fn setting_menu(
        &self,
        menu: SettingMenu,
        read: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let coordinator = self.coordinator.read(cx);
        let busy = coordinator.busy();
        let error = coordinator.error_line(menu.control, paint);
        let group = cx.entity().downgrade();
        let SettingMenu {
            control,
            caption: text,
            button,
            shown,
            items,
        } = menu;
        v_flex()
            .w_full()
            .gap_1()
            .child(caption(text, paint))
            .child(
                div().child(crate::views::overlay::dropdown_menu(
                    Button::new(button)
                        .label(shown)
                        .outline()
                        .small()
                        .dropdown_caret(true)
                        .loading(busy == Some(control))
                        .disabled(busy.is_some() || !read),
                    move |menu, _, _| setting_items(menu, &items, &group),
                )),
            )
            .children(error)
    }

    /// A held program's line, in the warning's color; Try again when it
    /// lifts the hold, and the line that says why it failed.
    fn hold(&self, vm: &ProgramBlockVm, marks: &Marks, cx: &Context<Self>) -> Option<AnyElement> {
        let text = vm.held.clone()?;
        let program = vm.program;
        let control = ProgramsControl::TryAgain(program);
        let try_again = vm.try_again.then(|| {
            div().child(
                Button::new(program_part_id(program, ProgramPart::TryAgain))
                    .label(TRY_AGAIN_LABEL)
                    .outline()
                    .small()
                    .loading(self.slot.key() == Some(&control))
                    .disabled(self.slot.is_busy())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run(control, window, cx);
                    })),
            )
        });
        let error = self.failure_line(
            control,
            program_part_id(program, ProgramPart::TryAgainError),
            &marks.paint,
        );
        Some(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    Label::new(text)
                        .id(program_part_id(program, ProgramPart::Held))
                        .text_xs()
                        .text_color(marks.warn),
                )
                .children(try_again)
                .children(error)
                .into_any_element(),
        )
    }
}

impl Render for AgentProgramsGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let paint = Paint::new(native, cx);
        let warn = mark_color(EngineMark::Warning, native, &paint, cx);
        let marks = Marks { paint, warn };
        let intents = self.services.intents.read(cx);
        let status = intents.programs();
        let defaults = intents.agent_defaults();
        let meta = self.services.meta.read(cx);
        let place = where_of(meta.shown_runtime());
        let conn = self.services.connection.read(cx);
        let zone = conn.zone();
        let facts = BlockFacts {
            place: &place,
            others_here: meta.others_here(),
            agy_uses_key: agy_uses_key(self.services.sign_ins.read(cx).sign_ins()),
            defaults,
            limits: intents.limits(),
            now: conn.now().with_timezone(&Utc),
            zone: &*zone,
        };
        let agy_default =
            status.is_some() && defaults.is_some_and(|d| d.program == AgentProgram::Agy);
        v_flex()
            .id(AGENT_PROGRAMS_GROUP_ID)
            .test_support()
            .w_full()
            .gap_1p5()
            .child(self.program_menu(status, defaults, &place, &marks.paint, cx))
            .when(agy_default, |this| {
                this.child(
                    Label::new(AGY_DEFAULT_NOTE)
                        .id(AGY_DEFAULT_NOTE_ID)
                        .text_xs()
                        .text_color(marks.paint.muted_foreground),
                )
            })
            .when_some(status, |this, status| {
                this.child(self.programs(status, &facts, &marks, cx))
            })
    }
}

/// What a frame paints with: the Settings paint and the warning mark's
/// color.
struct Marks {
    paint: Paint,
    warn: Hsla,
}

/// A field's visible caption.
fn caption(text: &'static str, paint: &Paint) -> impl IntoElement {
    Label::new(text)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(paint.muted_foreground)
}

/// The warning mark before a line.
fn mark(color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .mt(px(5.))
        .size(px(MARK_SIZE))
        .rounded_full()
        .bg(color)
}

/// `text` at `id`, after the warning mark when `warning`.
fn line(id: ElementId, text: String, warning: bool, marks: &Marks) -> AnyElement {
    let label = Label::new(text)
        .id(id)
        .text_xs()
        .text_color(marks.paint.foreground);
    if !warning {
        return label.into_any_element();
    }
    h_flex()
        .w_full()
        .min_w_0()
        .gap_1p5()
        .items_start()
        .child(mark(marks.warn))
        .child(div().flex_1().min_w_0().child(label))
        .into_any_element()
}

/// git's line at the group's foot, with the warning mark when it warns.
fn git_line(vm: &GitLineVm, marks: &Marks) -> AnyElement {
    line(PROGRAMS_GIT_ID.into(), vm.text.clone(), vm.warning, marks)
}

/// The Program menu: every program, the stored default checked; one that
/// cannot run agents disabled, with its line, and never sent.
fn program_menu(
    mut menu: PopupMenu,
    choices: &[ProgramChoiceVm],
    current: Option<AgentProgram>,
    muted: Hsla,
    group: &WeakEntity<AgentProgramsGroup>,
) -> PopupMenu {
    for choice in choices {
        let program = choice.program;
        let item = program_entry(choice, muted)
            .checked(current == Some(program))
            .disabled(!choice.usable);
        menu = menu.item(if choice.usable {
            let group = group.clone();
            item.on_click(move |_, window, cx| {
                let _ = group.update(cx, |group, cx| group.choose(program, window, cx));
            })
        } else {
            item
        });
    }
    menu
}

/// A block's Model or Effort menu: each item by its text, the chosen one
/// checked; a choice saves what it sets.
fn setting_items(
    mut menu: PopupMenu,
    items: &[SettingItem],
    group: &WeakEntity<AgentProgramsGroup>,
) -> PopupMenu {
    for item in items {
        let group = group.clone();
        let setting = item.setting.clone();
        menu = menu.item(
            menu_entry(item.id.clone(), item.text.clone())
                .checked(item.checked)
                .on_click(move |_, window, cx| {
                    let setting = setting.clone();
                    let _ = group.update(cx, |group, cx| group.set(setting, window, cx));
                }),
        );
    }
    menu
}

/// A program's entry: its name, and for one that cannot run agents its
/// line under the name, muted, and at the end of its accessible label.
fn program_entry(choice: &ProgramChoiceVm, muted: Hsla) -> PopupMenuItem {
    let id = program_item_id(choice.program);
    let name = choice.program.name();
    let line = choice.line.clone();
    let label = match &line {
        Some(line) => format!("{name}, {line}"),
        None => name.to_owned(),
    };
    PopupMenuItem::element(move |_, _| {
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .aria_label(label.clone())
            .text_sm()
            .child(name)
            .children(
                line.clone()
                    .map(|line| div().text_xs().text_color(muted).child(line)),
            )
    })
}

#[cfg(test)]
mod tests {
    use super::{ProgramsControl, ProgramsFailure};

    #[test]
    fn a_failure_s_debug_says_its_control_and_never_its_sentence() {
        let failure = ProgramsFailure {
            control: ProgramsControl::Check,
            text: "A refusal of the test's.".to_owned(),
            status: None,
        };
        let shown = format!("{failure:?}");
        assert!(!shown.contains("refusal"), "the Debug prints the sentence");
        assert_eq!(
            shown,
            "ProgramsFailure { control: Check, has_status: false, .. }"
        );
    }
}
