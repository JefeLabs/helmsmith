//! The Program menu and the Agent programs group of the Agent defaults
//! section, above "Agents working at once": the default program, each
//! program of the shown runtime with its status line, Install… or where to
//! install it by hand (and agy's lines), its Model and Effort menus and a
//! held program's line with Try again, git's line and Check again.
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
//! - Install… asks the daemon what an install of the program would install
//!   (its plugin and command are the status's), and asks the person with
//!   that; only the question's Install installs, waiting as long as the
//!   client lets an install run. Meanwhile no program command of the group
//!   can be pressed. Under the block, the install says what it installed, or
//!   why it failed, until a status other than the one it stands against
//!   arrives; an answered install stands against the status read again after
//!   it, whichever reaches the view first. A program the daemon cannot
//!   install has a link to where to install it by hand instead.
//!
//! The log holds the command's kind, the program's word and a refusal's
//! status and code, never a path, a model, an install's item or the daemon's
//! sentence.

use std::cell::Cell;
use std::rc::Rc;

use chrono::Utc;
use futures::future::LocalBoxFuture;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use helmsmith_client::LONG_OP_TOTAL_TIMEOUT;
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::plugin::{InstallAnswer, InstallItem, InstallPlan};
use helmsmith_protocol::program::{ProgramStatus, ProgramsStatus};
use helmsmith_protocol::sign_ins::SignInsOverview;

use super::kit::{
    failure_text, log_program_end, menu_button, menu_entry, DefaultsControl, DefaultsCoordinator,
    UNAVAILABLE_LABEL,
};
use super::radio_group::{mark_color, Paint};
use crate::chat_vm::Menu;
use crate::intent_vm::body_link_opens;
use crate::isolation_vm::EngineMark;
use crate::link::programs::ProgramCommandsOf;
use crate::link::sign_ins::SignInCommandsOf;
use crate::link::LinkError;
use crate::programs_vm::{
    agy_on_own_sign_in, git_settings_line, install_question, installed_text, program_block,
    program_choices, program_status, where_of, with_effort, with_model, with_program, BlockFacts,
    GitLineVm, InstallOfferVm, ProgramBlockVm, ProgramChoiceVm, StatusLineVm, Where,
    AGENT_PROGRAMS_CAPTION, AGY_DEFAULT_NOTE, CHECKING_LABEL, CHECK_AGAIN_LABEL, EFFORT_CAPTION,
    INSTALLING_LABEL, INSTALL_CONFIRM_LABEL, INSTALL_LABEL, MODEL_CAPTION, PROGRAM_CAPTION,
    PROGRAM_HELP, TRY_AGAIN_LABEL,
};
use crate::registry::Read;
use crate::shell_state::{ConnectionEvent, ConnectionState, ShellServices};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::input_form::menu_entry_with_line;
use crate::views::model_text::opens_a_link;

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
/// The install's question: what the daemon will install.
pub const INSTALL_QUESTION_ID: &str = "install-question";
pub const INSTALL_CANCEL_ID: &str = "install-cancel";
pub const INSTALL_CONFIRM_ID: &str = "install-confirm";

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
    /// Install…: what an install of the program would install.
    InstallPlan(AgentProgram),
    /// The question's Install: the program's install.
    Install(AgentProgram),
}

impl ProgramsControl {
    /// The program whose install this asks about or makes; `None` for Check
    /// again and Try again.
    fn installs(self) -> Option<AgentProgram> {
        match self {
            ProgramsControl::InstallPlan(program) | ProgramsControl::Install(program) => {
                Some(program)
            }
            ProgramsControl::Check | ProgramsControl::TryAgain(_) => None,
        }
    }
}

/// A command's answer, of whatever it answers with.
type Command<T> = LocalBoxFuture<'static, Result<T, LinkError>>;

/// What an install names: the program, and the plugin and the command its
/// status gives.
#[derive(Clone)]
struct InstallTarget {
    program: AgentProgram,
    plugin_id: String,
    command: String,
}

/// `program`'s entry in `status`, when there is one.
fn entry_of(status: Option<&ProgramsStatus>, program: AgentProgram) -> Option<&ProgramStatus> {
    status.and_then(|status| program_status(status, program))
}

/// Whether `a` and `b` are the same entry, or both none, but for when the
/// program was checked: `checked_at` is set aside, as the daemon sets it
/// aside when it judges whether its status changed. Every other field
/// counts, a hold's `since` and `until` too: they say when a hold began and
/// when it ends.
fn same_but_for_times(a: Option<&ProgramStatus>, b: Option<&ProgramStatus>) -> bool {
    let without_times = |entry: Option<&ProgramStatus>| {
        entry.map(|entry| ProgramStatus {
            checked_at: None,
            ..entry.clone()
        })
    };
    without_times(a) == without_times(b)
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

/// A line a program command left (why it failed, or what an install
/// installed), and the programs status it stands against.
struct ProgramsLine {
    control: ProgramsControl,
    text: String,
    /// Whether it says why the command failed.
    failed: bool,
    /// The status shown when it was left: a new one says more than the line,
    /// which then goes.
    status: Option<ProgramsStatus>,
    /// An answered install's line, left before its program's entry showed
    /// the install: it stands against the first status whose entry of the
    /// program differs from `status`'s other than in when it was checked
    /// (the one read again after the install, [`same_but_for_times`]), not
    /// against `status`.
    reread_due: bool,
}

impl ProgramsLine {
    /// A failure of `control`, against `status`.
    fn failure(control: ProgramsControl, text: String, status: Option<ProgramsStatus>) -> Self {
        Self {
            control,
            text,
            failed: true,
            status,
            reread_due: false,
        }
    }

    /// The line once `status` is shown: kept while it is the status the
    /// line stands against, else gone; a line whose install's status is due
    /// stands against `status` when its entry of the program shows the
    /// install, and is kept as it is when it does not (a change of when the
    /// program was checked alone shows nothing).
    fn seen(mut self, status: &ProgramsStatus) -> Option<Self> {
        if self.status.as_ref() == Some(status) {
            return Some(self);
        }
        if !self.reread_due {
            return None;
        }
        let program = self.control.installs()?;
        if !same_but_for_times(
            entry_of(self.status.as_ref(), program),
            program_status(status, program),
        ) {
            self.status = Some(status.clone());
            self.reread_due = false;
        }
        Some(self)
    }
}

/// The sentence is the daemon's or names what was installed, and the status
/// holds paths: only the control, whether it failed, whether a status is
/// held and whether the install's status is due are printed.
impl std::fmt::Debug for ProgramsLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramsLine")
            .field("control", &self.control)
            .field("failed", &self.failed)
            .field("has_status", &self.status.is_some())
            .field("reread_due", &self.reread_due)
            .finish_non_exhaustive()
    }
}

/// What the Agent programs group reads of the runtime's state: its programs
/// status, its agent defaults, its limits status and its sign-ins.
#[derive(Clone)]
pub struct ProgramsReads {
    pub programs: Read<ProgramsStatus>,
    pub defaults: Read<AgentDefaults>,
    pub limits: Read<LimitsStatus>,
    pub sign_ins: Read<SignInsOverview>,
}

/// The Program menu and the Agent programs group.
pub struct AgentProgramsGroup {
    services: ShellServices,
    reads: ProgramsReads,
    coordinator: Entity<DefaultsCoordinator>,
    slot: CommandSlot<ProgramsControl>,
    /// Why the last Check again or Try again failed, under its button.
    error: Option<ProgramsLine>,
    /// What the last install said, under its program's block: what it
    /// installed, or why it or its question failed.
    install: Option<ProgramsLine>,
    _subscriptions: Vec<Subscription>,
}

impl AgentProgramsGroup {
    /// Made with Agent defaults, beside the Isolation group, on the
    /// coordinator every Agent defaults group writes the record through.
    pub fn new(
        services: &ShellServices,
        reads: ProgramsReads,
        coordinator: Entity<DefaultsCoordinator>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // A new programs status may outdate the lines kept under the blocks.
        let on_status = |this: &mut Self, cx: &mut Context<Self>| {
            let programs = this.reads.programs.clone();
            this.forget_outdated_lines(programs.get(cx));
            cx.notify();
        };
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            reads.programs.observe(cx, on_status),
            reads.defaults.observe(cx, on_status),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            reads.sign_ins.observe(cx, |_, cx| cx.notify()),
            // The blocks draw the limits' holds.
            reads.limits.observe(cx, |_, cx| cx.notify()),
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
            reads,
            coordinator,
            slot: CommandSlot::new(),
            error: None,
            install: None,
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

    /// Check again: asks the daemon to check its programs again. The answer
    /// reaches the view as `ProgramsLoaded`, so only a failure is kept here.
    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start(
            ProgramsControl::Check,
            |conn| {
                conn.program_commands()
                    .map(|commands| commands.check_programs())
            },
            window,
            cx,
            |_, _, _, _| {},
        );
    }

    /// A held program's Try again: ends its hold and starts its probe. The
    /// answer reaches the view as `ProgramsLoaded`, so only a failure is
    /// kept here.
    fn try_again(&mut self, program: AgentProgram, window: &mut Window, cx: &mut Context<Self>) {
        self.start(
            ProgramsControl::TryAgain(program),
            move |conn| {
                conn.sign_in_commands()
                    .map(|commands| commands.try_again(program))
            },
            window,
            cx,
            |_, _, _, _| {},
        );
    }

    /// Install…: asks the daemon what an install of `program` would install,
    /// by the plugin and the command its status gives, then asks the person
    /// with that.
    fn ask_to_install(
        &mut self,
        program: AgentProgram,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.install_target(program, cx) else {
            tracing::debug!(
                program = program.adapter(),
                "the status names no plugin or command to install"
            );
            return;
        };
        let (plugin_id, command) = (target.plugin_id.clone(), target.command.clone());
        self.start(
            ProgramsControl::InstallPlan(program),
            move |conn| {
                tracing::debug!(
                    program = program.adapter(),
                    "asking what an install would install"
                );
                conn.program_commands()
                    .map(|commands| commands.install_plan(&plugin_id, &command))
            },
            window,
            cx,
            move |_, plan: InstallPlan, window, cx| {
                let group = cx.entity().downgrade();
                confirm_install(group, target, install_question(&plan), window, cx);
            },
        );
    }

    /// The question's Install: installs `target`; what it installed shows
    /// under its block.
    fn install(&mut self, target: InstallTarget, window: &mut Window, cx: &mut Context<Self>) {
        let program = target.program;
        // The program's entry before the install: the answer tells by it
        // whether the status read again after the install has been shown.
        let before = entry_of(self.reads.programs.get(cx), program).cloned();
        self.start(
            ProgramsControl::Install(program),
            move |conn| {
                tracing::debug!(program = program.adapter(), "installing a program");
                conn.program_commands()
                    .map(|commands| commands.install(&target.plugin_id, &target.command))
            },
            window,
            cx,
            move |this, answer: InstallAnswer, _, cx| {
                this.keep_installed(program, &answer.installed, before.as_ref(), cx);
            },
        );
    }

    /// `program`'s plugin and command, as the status shown now gives them.
    fn install_target(&self, program: AgentProgram, cx: &App) -> Option<InstallTarget> {
        let entry = entry_of(self.reads.programs.get(cx), program)?;
        Some(InstallTarget {
            program,
            plugin_id: entry.plugin_id.clone()?,
            command: entry.command.clone()?,
        })
    }

    /// Sends `control`'s command, as `command` makes it, unless a program
    /// command is out; `answered` takes its answer, and a failure is kept as
    /// `control`'s line. An install waits as long as the client lets one
    /// run; every other command, the shell's command timeout.
    fn start<T: 'static>(
        &mut self,
        control: ProgramsControl,
        command: impl FnOnce(&ConnectionState) -> Option<Command<T>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        answered: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.slot.is_busy() {
            tracing::debug!(?control, "a program command is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (command(conn), conn.command_timeout())
        };
        *self.line_of(control) = None;
        let Some(command) = command else {
            self.keep_failure(control, NOT_CONNECTED_TEXT.to_owned(), cx);
            cx.notify();
            return;
        };
        let wait = match control {
            ProgramsControl::Install(_) => LONG_OP_TOTAL_TIMEOUT.max(timeout),
            _ => timeout,
        };
        self.slot.spawn_in(
            |this| &mut this.slot,
            control,
            wait,
            command,
            window,
            cx,
            move |this, control, outcome, window, cx| {
                log_program_end(control, &outcome);
                match outcome {
                    CommandOutcome::Answered(answer) => answered(this, answer, window, cx),
                    outcome => {
                        if let Some(text) = failure_text(&outcome) {
                            this.keep_failure(control, text, cx);
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// Where `control`'s line is kept: an install's under its block, Check
    /// again's and Try again's under their buttons.
    fn line_of(&mut self, control: ProgramsControl) -> &mut Option<ProgramsLine> {
        match control.installs() {
            Some(_) => &mut self.install,
            None => &mut self.error,
        }
    }

    /// Keeps `text` as why `control` failed, against the programs status
    /// shown now.
    fn keep_failure(&mut self, control: ProgramsControl, text: String, cx: &App) {
        let status = self.reads.programs.get(cx).cloned();
        *self.line_of(control) = Some(ProgramsLine::failure(control, text, status));
    }

    /// Keeps what an answered install of `program` installed, under its
    /// block; nothing when the answer names nothing (an older daemon's). It
    /// stands against the status read again after the install: the one shown
    /// now when `program`'s entry in it differs from `before` (its entry
    /// when the install was sent) other than in when it was checked
    /// ([`same_but_for_times`]), else the first that brings such an entry.
    fn keep_installed(
        &mut self,
        program: AgentProgram,
        installed: &[InstallItem],
        before: Option<&ProgramStatus>,
        cx: &App,
    ) {
        let Some(text) = installed_text(installed) else {
            return;
        };
        let status = self.reads.programs.get(cx).cloned();
        let reread_due = same_but_for_times(entry_of(status.as_ref(), program), before);
        self.install = Some(ProgramsLine {
            control: ProgramsControl::Install(program),
            text,
            failed: false,
            status,
            reread_due,
        });
    }

    /// Drops each line once a programs status other than the one it stands
    /// against arrives ([`ProgramsLine::seen`]). A status that is gone (the
    /// connection dropped, say) says nothing new: the lines stay.
    fn forget_outdated_lines(&mut self, programs: Option<&ProgramsStatus>) {
        let Some(status) = programs else {
            return;
        };
        self.error = self.error.take().and_then(|line| line.seen(status));
        self.install = self.install.take().and_then(|line| line.seen(status));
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
        Some(command_line(id, failure, paint))
    }

    /// The line `program`'s install left under its block, if the last
    /// install was its.
    fn install_line(&self, program: AgentProgram, paint: &Paint) -> Option<AnyElement> {
        let line = self
            .install
            .as_ref()
            .filter(|line| line.control.installs() == Some(program))?;
        Some(command_line(
            program_part_id(program, ProgramPart::InstallResult),
            line,
            paint,
        ))
    }

    /// Install… with its note, or where to install the program by hand, as
    /// a link.
    fn install_offer(
        &self,
        vm: &ProgramBlockVm,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let program = vm.program;
        match vm.install.as_ref()? {
            InstallOfferVm::Install { note } => {
                let key = self.slot.key();
                let installing = key == Some(&ProgramsControl::Install(program));
                let asking = key == Some(&ProgramsControl::InstallPlan(program));
                Some(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div().child(
                                Button::new(program_part_id(program, ProgramPart::Install))
                                    .label(if installing {
                                        INSTALLING_LABEL
                                    } else {
                                        INSTALL_LABEL
                                    })
                                    .outline()
                                    .small()
                                    .loading(installing || asking)
                                    .disabled(self.slot.is_busy())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ask_to_install(program, window, cx);
                                    })),
                            ),
                        )
                        .child(
                            Label::new(note.clone())
                                .id(program_part_id(program, ProgramPart::InstallNote))
                                .text_xs()
                                .text_color(paint.muted_foreground),
                        )
                        .into_any_element(),
                )
            }
            InstallOfferVm::ByHand { text, url } => Some(by_hand_link(
                program_part_id(program, ProgramPart::ByHand),
                text,
                url,
                paint,
            )),
        }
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
        let disabled = busy.is_some() || current.is_none() || status.is_none();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(PROGRAM_CAPTION, paint))
            .child(
                div().child(crate::views::overlay::dropdown_menu(
                    menu_button(PROGRAM_MENU_ID, label, disabled, paint)
                        .loading(busy == Some(DefaultsControl::Program)),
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
                        .on_click(cx.listener(|this, _, window, cx| this.check(window, cx))),
                ),
            )
            .children(self.failure_line(ProgramsControl::Check, PROGRAMS_CHECK_ERROR_ID, paint))
    }

    /// A program's block: its name, its status line, Install… with its note
    /// or where to install it by hand, the line its install left, agy's
    /// lines, its Model menu (agy's note under it) and its Effort menu, then
    /// its hold. `read`: whether the agent defaults are read.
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
            .children(self.install_offer(vm, paint, cx))
            .children(self.install_line(program, paint))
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
                    menu_button(button, shown, busy.is_some() || !read, paint)
                        .loading(busy == Some(control)),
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
                        this.try_again(program, window, cx);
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
        let status = self.reads.programs.get(cx);
        let defaults = self.reads.defaults.get(cx);
        let meta = self.services.meta.read(cx);
        let place = where_of(meta.shown_runtime());
        let conn = self.services.connection.read(cx);
        let zone = conn.zone();
        let facts = BlockFacts {
            place: &place,
            others_here: meta.others_here(),
            agy_on_own_sign_in: agy_on_own_sign_in(self.reads.sign_ins.get(cx)),
            defaults,
            limits: self.reads.limits.get(cx),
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

/// The line a program command left, at `id`: in the destructive color when
/// it says why the command failed.
fn command_line(id: impl Into<ElementId>, line: &ProgramsLine, paint: &Paint) -> AnyElement {
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(line.text.clone())
        .text_xs()
        .text_color(if line.failed {
            paint.destructive
        } else {
            paint.foreground
        })
        .child(line.text.clone())
        .into_any_element()
}

/// Where to install a program by hand: `text`, a link that opens `url` in
/// the browser on the presses a link opens on ([`opens_a_link`]: not a right
/// click), only when it is an `http` or `https` address
/// ([`body_link_opens`]): the address is the daemon's.
fn by_hand_link(id: ElementId, text: &str, url: &str, paint: &Paint) -> AnyElement {
    let url = url.to_owned();
    div()
        .id(id)
        .role(Role::Link)
        .test_support()
        .aria_label(text.to_owned())
        .min_w_0()
        .text_xs()
        .underline()
        .cursor_pointer()
        .text_color(paint.foreground)
        .child(text.to_owned())
        .on_click(move |event, _, cx| {
            if opens_a_link(event) && body_link_opens(&url) {
                cx.open_url(&url);
            }
        })
        .into_any_element()
}

/// Asks before installing, with `question` (what the daemon said it would
/// install): Cancel is focused on the first build and is what Enter does;
/// only Install installs.
fn confirm_install(
    group: WeakEntity<AgentProgramsGroup>,
    target: InstallTarget,
    question: String,
    window: &mut Window,
    cx: &mut App,
) {
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let group = group.clone();
        let target = target.clone();
        alert
            .title(Label::new(INSTALL_CONFIRM_LABEL).text_color(cx.theme().popover_foreground))
            .description(
                Label::new(question.clone())
                    .id(INSTALL_QUESTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`: here it dismisses, like
            // Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(INSTALL_CANCEL_ID)
                            .label("Cancel")
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(INSTALL_CONFIRM_ID)
                            .label(INSTALL_CONFIRM_LABEL)
                            .primary()
                            .on_click(move |_, window, cx| {
                                let target = target.clone();
                                let _ = group.update(cx, |group, cx| {
                                    group.install(target, window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// The Program menu: every program by its name, the stored default checked;
/// one that cannot run agents disabled, with its line under its name, muted,
/// and at the end of its accessible label, and never sent.
fn program_menu(
    mut menu: PopupMenu,
    choices: &[ProgramChoiceVm],
    current: Option<AgentProgram>,
    muted: Hsla,
    group: &WeakEntity<AgentProgramsGroup>,
) -> PopupMenu {
    for choice in choices {
        let program = choice.program;
        let item = menu_entry_with_line(
            program_item_id(program),
            program.name().to_owned(),
            choice.line.clone(),
            muted,
        )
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

#[cfg(test)]
mod tests {
    use super::{ProgramsControl, ProgramsLine};

    #[test]
    fn a_failure_s_debug_says_its_control_and_never_its_sentence() {
        let failure = ProgramsLine::failure(
            ProgramsControl::Check,
            "A refusal of the test's.".to_owned(),
            None,
        );
        let shown = format!("{failure:?}");
        assert!(!shown.contains("refusal"), "the Debug prints the sentence");
        assert_eq!(
            shown,
            "ProgramsLine { control: Check, failed: true, has_status: false, reread_due: false, .. }"
        );
    }
}

#[cfg(test)]
mod watch_tests {
    use gpui_kit::{AppContext as _, TestAppContext};
    use helmsmith_protocol::limits::LimitsStatus;

    use super::{AgentProgramsGroup, ProgramsReads};
    use crate::registry::Read;
    use crate::shell_state::agents::AgentsOf;
    use crate::shell_state::intents::IntentsOf;
    use crate::shell_state::sign_ins::SignInsOf;
    use crate::views::settings::test_support::{notifications, services};
    use crate::views::settings::DefaultsCoordinator;

    /// A limits status in a state of its own, so that a change of it is the
    /// only change.
    struct OwnLimits(Option<LimitsStatus>);

    #[gpui_kit::test]
    fn the_group_is_told_when_only_the_limits_it_draws_change(cx: &mut TestAppContext) {
        let (_state, services) = services(cx);
        let limits = cx.update(|cx| cx.new(|_| OwnLimits(None)));
        let cx = cx.add_empty_window();
        let group = cx.update(|window, cx| {
            let reads = ProgramsReads {
                programs: Read::new(&services.intents(), |intents| intents.programs(), cx),
                defaults: Read::new(&services.agents(), |agents| agents.agent_defaults(), cx),
                limits: Read::new(&limits, |own| own.0.as_ref(), cx),
                sign_ins: Read::new(&services.sign_ins(), |sign_ins| sign_ins.sign_ins(), cx),
            };
            let defaults = reads.defaults.clone();
            let connection = services.connection.clone();
            let coordinator = cx.new(|cx| DefaultsCoordinator::new(defaults, connection, cx));
            cx.new(|cx| AgentProgramsGroup::new(&services, reads, coordinator, window, cx))
        });
        let (told, _told) = notifications(cx, &group);
        limits.update(cx, |_, cx| cx.notify());
        assert!(told.get() > 0, "a change of the limits drawn was not told");
    }
}
