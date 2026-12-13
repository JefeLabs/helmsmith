//! The editor of a prompt-based operation ([`open`]): a new one from a
//! table, its resource filled in, or a person's own from `Edit…` in
//! Settings.
//!
//! The sheet shows `Applies to` and `Scope`, the `Label` and `Prompt` boxes
//! (an [`InputForm`]) with `Insert a field` under them, `Outcome` with the
//! line that a monitor never runs an operation that makes an intent (and,
//! for an intent given a model or a thinking level, that the intent keeps the
//! program only), `Repository`, `Program` (with `Model` and `Thinking` once
//! a program is chosen, as the composer offers them) and `Record cap`.
//! `Insert a field` puts a placeholder at the prompt's caret. A change of a
//! menu keeps what was typed; a change of program clears the model and the
//! thinking level. Each menu keeps offering what the operation stored (a
//! Codex, a repository no longer added, a cap off the list) after another is
//! chosen, and a menu's button never reads empty: a value picked that leaves
//! its list while the sheet is open (a repository no longer added, a model or
//! a thinking level no longer listed) is still offered and named, as a stored
//! one is. Nothing in the sheet turns automatic intents on.
//!
//! The sheet opens only after a connect's snapshot has given the
//! repositories: each place that opens it waits for a connect's reads
//! (`Edit…` in Settings for the operations to be known, a table's
//! `New prompt-based operation…` for the plugins to be known, which a connect
//! reads after its snapshot). That is what makes
//! `A repository no longer added` true of a repository the list lacks.
//!
//! - **Save checks first.** Every problem is drawn under its box and nothing
//!   is sent. Otherwise one create (an update for an edit) goes to the
//!   daemon, the menus and Save are off while it is out, and the answer
//!   closes the sheet, goes to the model and is said in the status bar. The
//!   kit closes only the newest dialog, so while another dialog is over the
//!   sheet the answer closes nothing: the sheet stays, says it was saved,
//!   offers no Save, and `Cancel` reads `Close`. Saved, its menus and boxes
//!   are off: an edit there would go nowhere.
//! - **A refusal stays in the sheet,** as the daemon gave it, with every box
//!   and menu as it was.
//! - **A create is not idempotent.** A second Save while one is out sends
//!   nothing. A create that got no answer, or whose connection dropped, may
//!   or may not have been made: the sheet says to look in Settings, stays
//!   open, and marks the operations stale so the watch reads them again.
//!   After a create's silence Save stays off for good; an update may be sent
//!   again. Nothing is ever created twice.
//! - **A save that is out cannot be closed:** `Cancel` is off and Escape does
//!   nothing until the answer or the timeout, so no answer is lost.
//! - **Enter saves nothing and an outside click closes nothing:** what was
//!   typed is not lost to a stray key or click. Escape and `Cancel` close it.
//! - **The content is a group named by the sheet's title.** A press between
//!   its controls puts the keyboard there, and assistive tools then say the
//!   sheet rather than an unnamed group.
//!
//! The log holds whether the sheet edits, a saved operation's id and a
//! refusal's status and code: never a label, a prompt or the daemon's
//! sentence.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use smithagents_core::agent::{AgentProgram, Effort};
use smithagents_core::ids::RepoId;
use smithagents_core::program::ProgramStatus;
use smithagents_core::prompt_operation::{
    CapSetting, OperationOutcome, OperationScope, OperationTarget, PromptOperation,
};

use crate::chat_vm::{effort_item, program_effort_menu, program_model_menu};
use crate::form_vm::Entry;
use crate::model::{Action, Connection};
use crate::operation_form_vm::{
    cap_items, checked_values, form_fields, intent_note, new_operation, placeholders,
    program_items, repository_items, saved_text, set_program, OperationDraft, APPLIES_TO_LABEL,
    CANCEL_LABEL, CHOOSE_PROGRAM_TEXT, EDIT_TITLE, INSERT_LABEL, INTENT_OFF_TEXT, KEY_PROMPT,
    MODEL_LABEL, NEW_TITLE, OUTCOME_LABEL, PROGRAM_LABEL, RECORD_CAP_CHOICES, RECORD_CAP_HELP,
    RECORD_CAP_LABEL, REPOSITORY_GONE_LABEL, REPOSITORY_LABEL, SAVE_EDIT_LABEL, SAVE_NEW_LABEL,
    SAVE_SILENT_TEXT, SCOPE_LABEL, THINKING_LABEL,
};
use crate::operations_vm::{applies_to_text, outcome_text, scope_text};
use crate::sheet_vm::CLOSE_LABEL;
use crate::shell_state::{ConnectionEvent, IntentsState, ShellDispatcher, ShellServices};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, StatusMessage, NOT_CONNECTED_TEXT};
use crate::views::close_own_dialog;
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::input_form::{menu_entry, InputForm};
use crate::views::keys::without_enter;

/// The sheet's content, which holds the parts below.
pub const OPERATION_SHEET_ID: &str = "operation-sheet";
pub const OPERATION_SHEET_TITLE_ID: &str = "operation-sheet-title";
/// The menus' buttons, each labelled by its choice.
pub const OP_APPLIES_TO_ID: &str = "operation-applies-to";
pub const OP_SCOPE_ID: &str = "operation-scope";
pub const OP_OUTCOME_ID: &str = "operation-outcome";
pub const OP_REPOSITORY_ID: &str = "operation-repository";
pub const OP_PROGRAM_ID: &str = "operation-program";
pub const OP_MODEL_ID: &str = "operation-model";
pub const OP_THINKING_ID: &str = "operation-thinking";
pub const OP_RECORD_CAP_ID: &str = "operation-record-cap";
pub const OP_INSERT_ID: &str = "operation-insert";
/// The lines under `Outcome`, `Program` and `Record cap`, each a line of its own.
pub const OP_INTENT_OFF_ID: &str = "operation-intent-off";
pub const OP_INTENT_NOTE_ID: &str = "operation-intent-note";
pub const OP_PROGRAM_HELP_ID: &str = "operation-program-help";
pub const OP_RECORD_CAP_HELP_ID: &str = "operation-record-cap-help";
/// A refusal's sentence, what no answer says, or that the operation was saved.
pub const OP_SAID_ID: &str = "operation-said";
pub const OP_SAVE_ID: &str = "operation-save";
pub const OP_CANCEL_ID: &str = "operation-cancel";

/// How wide the sheet is.
const SHEET_WIDTH: f32 = 560.;

/// Entry `index` of menu `menu` (one of the ids above).
pub fn op_choice_id(menu: &str, index: usize) -> ElementId {
    ElementId::Name(format!("{menu}-{index}").into())
}

/// Opens the sheet for `draft`: a new operation, or a person's own to edit.
pub fn open(services: ShellServices, draft: OperationDraft, window: &mut Window, cx: &mut App) {
    let title: SharedString = if draft.edit_of.is_some() {
        EDIT_TITLE
    } else {
        NEW_TITLE
    }
    .into();
    tracing::debug!(edit = draft.edit_of.is_some(), "an operation's sheet opens");
    let sheet = cx.new(|cx| OperationSheet::new(services, draft, window, cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        // The builder runs again whenever the dialog layer rebuilds: focus
        // the Label box only on the first run.
        if first_build.replace(false) {
            let input = sheet.read(cx).input.clone();
            input.update(cx, |input, cx| input.focus_first(window, cx));
        }
        let closed = sheet.downgrade();
        let weak = sheet.downgrade();
        let content = sheet.clone();
        dialog
            .width(px(SHEET_WIDTH))
            .close_button(false)
            // A click outside the sheet does not close it: what was typed is
            // not lost to a stray click. Escape and `Cancel` close it.
            .overlay_closable(false)
            // Enter, in a box or anywhere, dispatches the dialog's `Confirm`,
            // which runs this: it saves nothing.
            .on_ok(|_, _, _| false)
            // Escape closes it, but not while a save is out: its answer (an
            // operation that may have been made) would be lost.
            .on_cancel(move |_, _, cx| {
                weak.update(cx, |sheet, _| {
                    let closes = !sheet.saving.is_busy();
                    sheet.closed |= closes;
                    closes
                })
                .unwrap_or(true)
            })
            .on_close(move |_, _, cx| {
                let _ = closed.update(cx, |sheet, _| sheet.closed = true);
            })
            .title(
                Label::new(title.clone())
                    .id(OPERATION_SHEET_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .content(move |body, _, _| body.child(content.clone()))
    });
}

/// What the dialog draws.
struct OperationSheet {
    services: ShellServices,
    /// The draft as the sheet opened: each menu keeps offering what it holds.
    stored: OperationDraft,
    /// The choices as they stand.
    draft: OperationDraft,
    /// `Label` and `Prompt`.
    input: Entity<InputForm>,
    /// What was said last: a refusal, or that no answer came.
    note: Option<SharedString>,
    /// The save that is out.
    saving: CommandSlot,
    /// A create got no answer: it may have been made, so Save stays off (an
    /// update is idempotent and may be sent again).
    silent: bool,
    /// The save was answered: Save is gone for good. The sheet, still drawn
    /// under another dialog or while it leaves, says it was saved.
    saved: bool,
    /// The dialog is gone.
    closed: bool,
    /// The content's own, not a tab stop: the dialog has the keyboard
    /// somewhere in it while it is the newest dialog.
    sheet_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl OperationSheet {
    fn new(
        services: ShellServices,
        draft: OperationDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let entries = vec![
            Entry::Text(draft.label.clone()),
            Entry::Text(draft.prompt.clone()),
        ];
        let input = {
            let services = services.clone();
            cx.new(|cx| InputForm::with_entries(services, form_fields(), entries, window, cx))
        };
        let subscriptions = vec![
            // A dropped connection ends the wait of the save that is out: it
            // may or may not have been made.
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, _| {
                    if matches!(event, ConnectionEvent::Dropped) && this.saving.is_busy() {
                        tracing::warn!("the connection dropped while an operation was saved");
                        this.saving.give_up();
                    }
                },
            ),
            // The menus read the plugins, the caps, the programs, the
            // defaults and the repositories.
            cx.observe(&services.plugins, |_, _, cx| cx.notify()),
            cx.observe(&services.intents, |_, _, cx| cx.notify()),
            cx.observe(&services.agents, |_, _, cx| cx.notify()),
        ];
        Self {
            services,
            stored: draft.clone(),
            draft,
            input,
            note: None,
            saving: CommandSlot::new(),
            silent: false,
            saved: false,
            closed: false,
            sheet_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn set_target(&mut self, target: OperationTarget, cx: &mut Context<Self>) {
        self.draft.applies_to.target = target;
        cx.notify();
    }

    fn set_scope(&mut self, scope: OperationScope, cx: &mut Context<Self>) {
        self.draft.applies_to.scope = scope;
        cx.notify();
    }

    fn set_outcome(&mut self, outcome: OperationOutcome, cx: &mut Context<Self>) {
        self.draft.outcome = outcome;
        cx.notify();
    }

    fn set_repository(&mut self, repository: Option<RepoId>, cx: &mut Context<Self>) {
        self.draft.repository = repository;
        cx.notify();
    }

    fn set_program(&mut self, program: Option<AgentProgram>, cx: &mut Context<Self>) {
        set_program(&mut self.draft, program);
        cx.notify();
    }

    fn set_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        self.draft.model = model;
        cx.notify();
    }

    fn set_effort(&mut self, effort: Option<Effort>, cx: &mut Context<Self>) {
        self.draft.effort = effort;
        cx.notify();
    }

    fn set_record_cap(&mut self, cap: CapSetting, cx: &mut Context<Self>) {
        self.draft.record_cap = cap;
        cx.notify();
    }

    /// Puts `placeholder` at the prompt's caret.
    fn insert(&mut self, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.insert_text(KEY_PROMPT, placeholder, window, cx)
        });
    }

    /// Checks the boxes and, when they are fine, sends the save.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_busy() || self.silent || self.saved {
            return;
        }
        // A box of spaces only is as empty as an empty one, and every box's problem is said.
        let checked = {
            let input = self.input.read(cx);
            checked_values(input.values(cx), &input.entries(cx))
        };
        let values = match checked {
            Ok(values) => values,
            Err(problems) => {
                self.input
                    .update(cx, |input, cx| input.show_problems(problems, cx));
                return;
            }
        };
        let new = new_operation(&self.draft, &values);
        self.note = None;
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let future =
                conn.operation_commands()
                    .filter(|_| connected)
                    .map(|commands| match &self.draft.edit_of {
                        Some(id) => commands.update_prompt_operation(id.clone(), new.clone()),
                        None => commands.create_prompt_operation(new.clone()),
                    });
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            self.note = Some(NOT_CONNECTED_TEXT.into());
            cx.notify();
            return;
        };
        match &self.draft.edit_of {
            Some(id) => tracing::debug!(id = %id, "an operation's change is sent"),
            None => tracing::debug!("a new operation is sent"),
        }
        self.saving.spawn_in(
            |this| &mut this.saving,
            (),
            timeout,
            future,
            window,
            cx,
            |this, (), outcome, window, cx| this.finished(outcome, window, cx),
        );
    }

    fn finished(
        &mut self,
        outcome: CommandOutcome<PromptOperation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(operation) => self.on_saved(operation, window, cx),
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "an operation was refused");
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                self.note = Some(text.into());
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer an operation's save in time");
                self.note = Some(SAVE_SILENT_TEXT.into());
                self.silent = self.draft.edit_of.is_none();
                // A person sees whether it exists: the watch reads the lists.
                ShellDispatcher::dispatch(&self.services, Action::OperationsStale, cx);
            }
        }
        cx.notify();
    }

    /// The answer of a save: it goes to the model and is said, Save is gone
    /// for good, and the sheet closes when it is the newest dialog. Under
    /// another dialog it stays, saved, until the person closes it: the kit
    /// would close the other one.
    fn on_saved(
        &mut self,
        operation: PromptOperation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(id = %operation.id, "an operation was saved");
        let said = saved_text(&operation.label);
        ShellDispatcher::dispatch(&self.services, Action::OperationUpserted(operation), cx);
        self.saved = true;
        // Saved, the sheet takes no more edits: they would go nowhere.
        self.input.update(cx, |input, cx| input.set_off(true, cx));
        self.note = Some(said.clone().into());
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_status(StatusMessage::info(said), false, cx);
        });
        if !self.closed && !close_own_dialog(&self.sheet_focus, window, cx) {
            tracing::debug!("an operation was saved under another dialog; the sheet stays");
        }
    }
}

/// What a pick of a menu's entry does to the sheet.
type Pick<T> = fn(&mut OperationSheet, T, &mut Window, &mut Context<OperationSheet>);

/// One of the sheet's menus: each entry's value and text, the value checked,
/// the button's text, and what a pick does.
struct Menu<T> {
    id: &'static str,
    items: Vec<(T, String)>,
    chosen: Option<T>,
    shown: String,
    pick: Pick<T>,
}

impl<T: Clone + PartialEq + 'static> Menu<T> {
    /// A choice: the button reads the entry of `chosen`, which is checked.
    fn choice(id: &'static str, items: Vec<(T, String)>, chosen: T, pick: Pick<T>) -> Self {
        let shown = items
            .iter()
            .find(|(value, _)| *value == chosen)
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        Self {
            id,
            items,
            chosen: Some(chosen),
            shown,
            pick,
        }
    }

    /// Keeps the value chosen offered when the items no longer hold it, named by `name`: a
    /// value picked that left its list while the sheet is open (a repository no longer added,
    /// a model or a level no longer listed) still reads on the button, as a stored one does.
    fn keeping(mut self, name: impl FnOnce(&T) -> String) -> Self {
        let Some(chosen) = self.chosen.clone() else {
            return self;
        };
        if !self.items.iter().any(|(value, _)| *value == chosen) {
            let text = name(&chosen);
            self.shown.clone_from(&text);
            self.items.push((chosen, text));
        }
        self
    }

    /// The button that opens the entries; each one's text is shown on one
    /// line, cut as a label is.
    fn button(self, off: bool, sheet: WeakEntity<OperationSheet>) -> impl IntoElement {
        let Menu {
            id,
            items,
            chosen,
            shown,
            pick,
        } = self;
        let trigger = Button::new(id)
            .label(shown_text(&shown, MAX_SHOWN_LABEL_CHARS))
            .outline()
            .small()
            .dropdown_caret(true)
            .disabled(off);
        crate::views::overlay::dropdown_menu(trigger, move |mut menu, _, _| {
            for (index, (value, text)) in items.iter().enumerate() {
                let (sheet, value) = (sheet.clone(), value.clone());
                menu = menu.item(
                    menu_entry(
                        op_choice_id(id, index),
                        shown_text(text, MAX_SHOWN_LABEL_CHARS),
                    )
                    .checked(chosen.as_ref() == Some(&value))
                    .on_click(move |_, window, cx| {
                        let value = value.clone();
                        let _ = sheet.update(cx, |sheet, cx| pick(sheet, value, window, cx));
                    }),
                );
            }
            menu
        })
    }
}

/// The entry of `program` in the daemon's programs status, as the composer
/// reads it.
fn program_status(intents: &IntentsState, program: AgentProgram) -> Option<&ProgramStatus> {
    intents.programs().and_then(|programs| {
        programs
            .programs
            .iter()
            .find(|status| status.program == program)
    })
}

/// A caption above its control.
fn captioned(caption: &'static str, control: impl IntoElement, muted: Hsla) -> gpui_kit::Div {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(caption),
        )
        .child(div().child(control))
}

/// A line of help under a control.
fn help(id: &'static str, text: &'static str, muted: Hsla) -> Label {
    Label::new(text).id(id).text_xs().text_color(muted)
}

impl OperationSheet {
    fn applies_to_menu(&self, cx: &App) -> Menu<OperationTarget> {
        let plugins = self.services.plugins.read(cx).plugins();
        let items = self
            .draft
            .targets
            .iter()
            .map(|target| (target.clone(), applies_to_text(target, plugins)))
            .collect();
        Menu::choice(
            OP_APPLIES_TO_ID,
            items,
            self.draft.applies_to.target.clone(),
            |sheet, target, _, cx| sheet.set_target(target, cx),
        )
    }

    fn scope_menu(&self) -> Menu<OperationScope> {
        let items = [
            OperationScope::Row,
            OperationScope::Selection,
            OperationScope::Dataset,
        ]
        .into_iter()
        .map(|scope| (scope, scope_text(scope).to_owned()))
        .collect();
        Menu::choice(
            OP_SCOPE_ID,
            items,
            self.draft.applies_to.scope,
            |sheet, scope, _, cx| sheet.set_scope(scope, cx),
        )
    }

    fn outcome_menu(&self) -> Menu<OperationOutcome> {
        let items = [OperationOutcome::Chat, OperationOutcome::Intent]
            .into_iter()
            .map(|outcome| (outcome, outcome_text(outcome).to_owned()))
            .collect();
        Menu::choice(
            OP_OUTCOME_ID,
            items,
            self.draft.outcome,
            |sheet, outcome, _, cx| sheet.set_outcome(outcome, cx),
        )
    }

    /// The placeholders of the draft's target and scope; a pick puts one at
    /// the prompt's caret.
    fn insert_menu(&self, cx: &App) -> Menu<String> {
        let plugins = self.services.plugins.read(cx).plugins();
        let items = placeholders(&self.draft, plugins)
            .into_iter()
            .map(|(text, placeholder)| (placeholder, text))
            .collect();
        Menu {
            id: OP_INSERT_ID,
            items,
            chosen: None,
            shown: INSERT_LABEL.to_owned(),
            pick: |sheet, placeholder, window, cx| sheet.insert(&placeholder, window, cx),
        }
    }

    fn repository_menu(&self, cx: &App) -> Menu<Option<RepoId>> {
        let repos = self.services.agents.read(cx).repos();
        Menu::choice(
            OP_REPOSITORY_ID,
            repository_items(self.stored.repository, repos),
            self.draft.repository,
            |sheet, repository, _, cx| sheet.set_repository(repository, cx),
        )
        .keeping(|_| REPOSITORY_GONE_LABEL.to_owned())
    }

    fn program_menu(&self, cx: &App) -> Menu<Option<AgentProgram>> {
        let defaults = self.services.intents.read(cx).agent_defaults();
        Menu::choice(
            OP_PROGRAM_ID,
            program_items(self.stored.program, defaults),
            self.draft.program,
            |sheet, program, _, cx| sheet.set_program(program, cx),
        )
    }

    /// The composer's model menu of the program chosen, the stored model
    /// kept in it while that program is chosen; none with no program, or
    /// when the composer's has none.
    fn model_menu(&self, cx: &App) -> Option<Menu<Option<String>>> {
        let program = self.draft.program?;
        let intents = self.services.intents.read(cx);
        let stored = self
            .stored
            .model
            .as_deref()
            .filter(|_| self.stored.program == Some(program));
        let (status, defaults) = (program_status(intents, program), intents.agent_defaults());
        // A model picked is drawn even when the program lists none, so a
        // pick is never sent unseen.
        let menu = program_model_menu(program, stored, status, defaults).or_else(|| {
            program_model_menu(program, self.draft.model.as_deref(), status, defaults)
        })?;
        // A model no longer listed is named by its id, as a stored one is.
        Some(
            Menu::choice(
                OP_MODEL_ID,
                menu.items,
                self.draft.model.clone(),
                |sheet, model, _, cx| sheet.set_model(model, cx),
            )
            .keeping(|model| model.clone().unwrap_or_default()),
        )
    }

    /// As [`model_menu`](Self::model_menu), of the thinking levels.
    fn effort_menu(&self, cx: &App) -> Option<Menu<Option<Effort>>> {
        let program = self.draft.program?;
        let intents = self.services.intents.read(cx);
        let stored = self
            .stored
            .effort
            .filter(|_| self.stored.program == Some(program));
        let menu = program_effort_menu(
            program,
            stored,
            program_status(intents, program),
            intents.agent_defaults(),
        )?;
        Some(
            Menu::choice(
                OP_THINKING_ID,
                menu.items,
                self.draft.effort,
                |sheet, effort, _, cx| sheet.set_effort(effort, cx),
            )
            .keeping(|effort| effort.map(effort_item).unwrap_or_default()),
        )
    }

    fn record_cap_menu(&self, cx: &App) -> Menu<CapSetting> {
        let default = self
            .services
            .plugins
            .read(cx)
            .operations()
            .caps()
            .map(|caps| caps.record_cap);
        Menu::choice(
            OP_RECORD_CAP_ID,
            cap_items(self.stored.record_cap.clone(), &RECORD_CAP_CHOICES, default),
            self.draft.record_cap.clone(),
            |sheet, cap, _, cx| sheet.set_record_cap(cap, cx),
        )
    }

    /// The menus are off while a save is out, and for good once saved.
    fn menus_off(&self) -> bool {
        self.saving.is_busy() || self.saved
    }

    /// `Applies to`, `Scope`, the two boxes and `Insert a field`.
    fn what_it_says(&self, muted: Hsla, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (off, sheet) = (self.menus_off(), cx.entity().downgrade());
        vec![
            captioned(
                APPLIES_TO_LABEL,
                self.applies_to_menu(cx).button(off, sheet.clone()),
                muted,
            )
            .into_any_element(),
            captioned(
                SCOPE_LABEL,
                self.scope_menu().button(off, sheet.clone()),
                muted,
            )
            .into_any_element(),
            self.input.clone().into_any_element(),
            div()
                .child(self.insert_menu(cx).button(off, sheet))
                .into_any_element(),
        ]
    }

    /// `Outcome` and its lines, `Repository`, `Program` and its line, and
    /// `Model` and `Thinking` while a program is chosen.
    fn how_it_runs(&self, muted: Hsla, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (off, sheet) = (self.menus_off(), cx.entity().downgrade());
        let note = intent_note(&self.draft).map(|note| help(OP_INTENT_NOTE_ID, note, muted));
        let choose = self
            .draft
            .program
            .is_none()
            .then(|| help(OP_PROGRAM_HELP_ID, CHOOSE_PROGRAM_TEXT, muted));
        let mut rows = vec![
            captioned(
                OUTCOME_LABEL,
                self.outcome_menu().button(off, sheet.clone()),
                muted,
            )
            .child(help(OP_INTENT_OFF_ID, INTENT_OFF_TEXT, muted))
            .children(note)
            .into_any_element(),
            captioned(
                REPOSITORY_LABEL,
                self.repository_menu(cx).button(off, sheet.clone()),
                muted,
            )
            .into_any_element(),
            captioned(
                PROGRAM_LABEL,
                self.program_menu(cx).button(off, sheet.clone()),
                muted,
            )
            .children(choose)
            .into_any_element(),
        ];
        if let Some(menu) = self.model_menu(cx) {
            rows.push(
                captioned(MODEL_LABEL, menu.button(off, sheet.clone()), muted).into_any_element(),
            );
        }
        if let Some(menu) = self.effort_menu(cx) {
            rows.push(
                captioned(THINKING_LABEL, menu.button(off, sheet.clone()), muted)
                    .into_any_element(),
            );
        }
        rows.push(
            captioned(
                RECORD_CAP_LABEL,
                self.record_cap_menu(cx).button(off, sheet),
                muted,
            )
            .child(help(OP_RECORD_CAP_HELP_ID, RECORD_CAP_HELP, muted))
            .into_any_element(),
        );
        rows
    }

    /// `Cancel` and the save button; Enter never presses the save button.
    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let submittable =
            !self.saving.is_busy() && !self.silent && self.input.read(cx).can_submit();
        let label = if self.draft.edit_of.is_some() {
            SAVE_EDIT_LABEL
        } else {
            SAVE_NEW_LABEL
        };
        // Once saved, Save is gone and Cancel reads Close.
        let save = (!self.saved).then(|| {
            without_enter(
                Button::new(OP_SAVE_ID)
                    .label(label)
                    .primary()
                    .disabled(!submittable)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
        });
        let cancel_label = if self.saved {
            CLOSE_LABEL
        } else {
            CANCEL_LABEL
        };
        let cancel = Button::new(OP_CANCEL_ID)
            .label(cancel_label)
            .outline()
            .disabled(self.saving.is_busy())
            .on_click(cx.listener(|this, _, window, cx| {
                this.closed = true;
                window.close_dialog(cx);
            }));
        h_flex()
            .w_full()
            .gap_2()
            .justify_end()
            .child(cancel)
            .children(save)
    }
}

impl Render for OperationSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let muted = token_paint(native, "muted-foreground", cx);
        let destructive = token_paint(native, "destructive", cx);
        let note_color = if self.saved {
            token_paint(native, "popover-foreground", cx)
        } else {
            destructive
        };
        let said = self.note.clone().map(|note| {
            Label::new(note)
                .id(OP_SAID_ID)
                .text_sm()
                .text_color(note_color)
        });
        let title = if self.draft.edit_of.is_some() {
            EDIT_TITLE
        } else {
            NEW_TITLE
        };
        v_flex()
            .id(OPERATION_SHEET_ID)
            .test_support()
            .track_focus(&self.sheet_focus)
            // A press between the controls puts the keyboard here: named, so
            // assistive tools say the sheet rather than an unnamed group.
            .role(Role::Group)
            .aria_label(title)
            .w_full()
            .gap_3()
            .children(self.what_it_says(muted, cx))
            .children(self.how_it_runs(muted, cx))
            .children(said)
            .child(self.buttons(cx))
    }
}
