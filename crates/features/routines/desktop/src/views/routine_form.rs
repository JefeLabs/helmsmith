//! A routine's form, in place of the Routines view's detail: its label and
//! prompt, How it's done, when it runs, its runtime, repository, other
//! repositories and kind, and in Advanced its program, model, thinking and
//! caps; the lines in place; Save and Cancel.
//!
//! The app's own checks stop a save before any request, each problem under
//! its field. Save sends the whole routine, by the app; its answer is kept
//! and closes the form, a refusal shows the daemon's sentence over Save and
//! keeps every field. While the form is open, a read that brings the routine
//! changed says so and keeps the text; one without it says it was deleted
//! and makes the form a new routine's.
//!
//! The form's events tell the view to close it ([`FormEvent`]); Escape
//! closes it and keeps the draft, Cancel drops it.

use helmsmith_desktop::shell::{NextItem, PreviousItem};
use std::rc::Rc;

use crate::views::mention_menu::{follow, mention_menu, MentionShown, OnPick};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window,
};
use helmsmith_agents_desktop::shell_state::agents::AgentsOf;
use helmsmith_desktop::views::input_form::menu_entry_with_line;
use helmsmith_desktop::views::sheet_menu::{captioned, choice_id, Menu};
use helmsmith_desktop_model::workspace_vm::{runtime_shown_name, THIS_COMPUTER};
use helmsmith_intents_desktop::shell_state::intents::IntentsOf;
use helmsmith_intents_model::intent_vm::{kind_label, KIND_CHOICES};
use helmsmith_operations_model::operation_form_vm::{cap_items, program_items};
use helmsmith_programs_model::programs_vm::{effort_item, program_effort_menu, program_model_menu};
use helmsmith_protocol::agent::{AgentProgram, Effort, Repo};
use helmsmith_protocol::ids::{RepoId, RoutineId};
use helmsmith_protocol::intent::{FlowType, IntentKind};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{Routine, RoutineField, DEFAULT_RUNS_A_DAY};
use helmsmith_routines_model::form_vm::{
    changed_since, edit_title, how_items, keep_runs_items, place_line, repository_items,
    FieldProblem, HowItem, RoutineDraft, When, ADVANCED_LABEL, CANCEL_LABEL,
    CHANGED_ELSEWHERE_TEXT, CREW_ITEM, DELETED_ELSEWHERE_TEXT, FLEET_ITEM, FULL_ACCESS_TEXT,
    HOW_LABEL, KEEP_RUNS_LABEL, KIND_LABEL, LABEL_LABEL, MODEL_LABEL, MORE_REPOSITORIES_LABEL,
    NEWER_FORM_TEXT, NEW_ROUTINE_TITLE, NO_LIMIT_TEXT, PROGRAM_LABEL, PROMPT_LABEL,
    REPOSITORY_LABEL, RUNS_A_DAY_CHOICES, RUNS_A_DAY_LABEL, RUNTIME_LABEL, SAVE_EDIT_LABEL,
    SAVE_NEW_LABEL, SAVE_SILENT_TEXT, SOLO_ITEM, THINKING_LABEL,
};
use helmsmith_routines_model::list_vm::shown_label;
use helmsmith_routines_model::list_vm::NEWER_TEXT;
use helmsmith_routines_model::mention::pick;

use crate::link::routines::RoutineCommandsOf;
use crate::model::{Action, Connection};
use crate::routines::RoutinesAction;
use crate::shell_state::routines::RoutinesOf;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::views::answered;
use crate::views::schedule_fields::ScheduleParts;
pub use crate::views::schedule_fields::{CUSTOM_ID, MISSED_ID, WHEN_ID, ZONE_ID};

gpui_kit::actions!(
    helmsmith_routines,
    [
        /// Close the form, keeping its draft.
        CloseRoutineForm,
    ]
);

/// The most rows the prompt grows to before it scrolls.
const PROMPT_MAX_ROWS: usize = 12;
/// Key context of the form.
pub const FORM_CONTEXT: &str = "RoutineForm";
/// Element ids of the form's parts.
pub const FORM_ID: &str = "routine-form";
pub const FORM_TITLE_ID: &str = "routine-form-title";
pub const LABEL_ID: &str = "routine-form-label";
pub const PROMPT_ID: &str = "routine-form-prompt";
pub const HOW_ID: &str = "routine-form-how";
pub const RUNTIME_ID: &str = "routine-form-runtime";
pub const REPOSITORY_ID: &str = "routine-form-repository";
pub const KIND_ID: &str = "routine-form-kind";
pub const ADVANCED_ID: &str = "routine-form-advanced";
pub const PROGRAM_ID: &str = "routine-form-program";
pub const MODEL_ID: &str = "routine-form-model";
pub const THINKING_ID: &str = "routine-form-thinking";
pub const RUNS_A_DAY_ID: &str = "routine-form-runs-a-day";
pub const KEEP_RUNS_ID: &str = "routine-form-keep-runs";
pub const PLACE_LINE_ID: &str = "routine-form-place";
pub const FULL_ACCESS_ID: &str = "routine-form-full-access";
pub const NO_LIMIT_ID: &str = "routine-form-no-limit";
pub const CHANGED_ID: &str = "routine-form-changed";
pub const NEWER_ID: &str = "routine-form-newer";
pub const SAID_ID: &str = "routine-form-said";
pub const SAVE_ID: &str = "routine-form-save";
pub const CANCEL_ID: &str = "routine-form-cancel";

/// The element id of another repository's box, by its place in the list.
pub fn more_repository_id(ix: usize) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-form-more-{ix}")))
}

/// The element id of the problem under `field`.
pub fn problem_id(field: RoutineField) -> ElementId {
    ElementId::Name(SharedString::from(format!(
        "routine-form-problem-{field:?}"
    )))
}

/// The form's keys.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseRoutineForm,
        Some(FORM_CONTEXT),
    )]);
}

/// The draft of `routine`, or a new one, and the routine read for an edit.
pub fn draft_for(
    routine: Option<&Routine>,
    app_zone: Option<&str>,
) -> (RoutineDraft, Option<Routine>) {
    match routine {
        Some(routine) => (
            helmsmith_routines_model::form_vm::draft_of(routine),
            Some(routine.clone()),
        ),
        None => (
            helmsmith_routines_model::form_vm::new_draft(app_zone.unwrap_or("UTC")),
            None,
        ),
    }
}

/// What the form tells the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormEvent {
    /// Saved: routine `RoutineId` was kept; the form is done.
    Saved(RoutineId),
    /// Cancel: the draft is dropped.
    Cancelled,
    /// Escape: the form closes, its draft kept.
    Closed,
}

/// A routine's form.
pub struct RoutineForm {
    pub(crate) services: ShellServices,
    pub(crate) draft: RoutineDraft,
    /// The routine as it was at the opening, for the menus' stored values.
    stored: Option<Routine>,
    label: Entity<InputState>,
    prompt: Entity<TextareaState>,
    pub(crate) schedule: ScheduleParts,
    focus: FocusHandle,
    save_focus: FocusHandle,
    advanced: bool,
    pub(crate) problems: Vec<FieldProblem>,
    said: Option<String>,
    saving: Option<Task<()>>,
    changed_elsewhere: bool,
    deleted_elsewhere: bool,
    /// The `@` mention's menu, while one is typed in the prompt.
    mention: Option<MentionShown>,
    /// The `@` whose menu Escape closed, until the caret leaves it.
    mention_dismissed: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for RoutineForm {}

impl Focusable for RoutineForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RoutineForm {
    /// A form on `draft`, the routine `stored` as it was read for an edit.
    pub fn new(
        services: ShellServices,
        draft: RoutineDraft,
        stored: Option<Routine>,
        zone_fallback: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let label = cx.new(|cx| InputState::new(window, cx).default_value(draft.label.clone()));
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, PROMPT_MAX_ROWS)
                .default_value(draft.prompt.clone())
        });
        let schedule = ScheduleParts::new(&draft.when, &draft.zone, zone_fallback, window, cx);
        let opens_scheduled = !matches!(draft.when, When::OnDemand);
        let form_keys = cx.entity().downgrade();
        let subscriptions = vec![
            cx.observe(&services.routines(), |this, _, cx| {
                this.follow_the_routine(cx);
            }),
            // The prompt's text or caret moved: the `@` mention's menu follows.
            cx.observe(&prompt, |this, _, cx| this.follow_mention(cx)),
            // Before any key binding: the menu's keys while it is shown.
            cx.intercept_keystrokes(move |event, window, cx| {
                let _ = form_keys.update(cx, |form, cx| form.mention_key(event, window, cx));
            }),
        ];
        let mut form = Self {
            services,
            draft,
            stored,
            label,
            prompt,
            schedule,
            focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            advanced: false,
            problems: Vec::new(),
            said: None,
            saving: None,
            changed_elsewhere: false,
            deleted_elsewhere: false,
            mention: None,
            mention_dismissed: None,
            _subscriptions: subscriptions,
        };
        // An edit of a scheduled routine checks it once, for Next runs and
        // the warnings.
        if opens_scheduled {
            form.send_check(cx);
        }
        form
    }

    /// The Label box's focus, which the form takes when it opens.
    pub fn label_focus(&self, cx: &App) -> FocusHandle {
        self.label.read(cx).focus_handle(cx)
    }

    /// The Prompt box's focus.
    pub fn prompt_focus(&self, cx: &App) -> FocusHandle {
        self.prompt.read(cx).focus_handle(cx)
    }

    /// What the Prompt box holds.
    pub fn prompt_text(&self, cx: &App) -> String {
        self.prompt.read(cx).value().to_string()
    }

    /// How it's done, as the draft holds it.
    pub fn flow_type(&self) -> &helmsmith_protocol::intent::FlowType {
        &self.draft.flow_type
    }

    /// The `@` mention's menu, while it is shown.
    pub fn mention(&self) -> Option<&MentionShown> {
        self.mention.as_ref()
    }

    /// The menu follows the prompt's text and caret.
    fn follow_mention(&mut self, cx: &mut Context<Self>) {
        let (text, caret) = {
            let prompt = self.prompt.read(cx);
            (prompt.value().to_string(), prompt.cursor())
        };
        let shown = {
            let model = self.services.routines().read(cx).model();
            follow(
                &text,
                caret,
                model.flow_types(),
                self.mention.as_ref(),
                &mut self.mention_dismissed,
            )
        };
        if shown != self.mention {
            self.mention = shown;
            cx.notify();
        }
    }

    /// A key while the menu is shown and the prompt has the keyboard: Up and
    /// Down move the selection, Enter picks an item that is not greyed (with
    /// every item greyed it types its line break), Escape closes the menu
    /// and leaves the `@` as typed (the form stays open).
    fn mention_key(
        &mut self,
        event: &gpui_kit::KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let plain = !keystroke.modifiers.modified();
        if !plain || self.mention.is_none() {
            return;
        }
        if !self.prompt.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(shown) = self.mention.as_mut() else {
            return;
        };
        match keystroke.key.as_str() {
            // With nothing that can be picked, Up and Down are the prompt's.
            "up" | "down" if shown.items.iter().any(|item| item.enabled) => {
                shown.step(keystroke.key == "down");
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                let selected = shown.selected;
                if shown.items.get(selected).is_some_and(|item| item.enabled) {
                    cx.stop_propagation();
                    self.pick_mention(selected, window, cx);
                }
            }
            "escape" => {
                self.mention_dismissed = Some(shown.query.start);
                self.mention = None;
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    /// Picks the menu's item `n`: How it's done is set to what it names, and
    /// the query in the prompt becomes the item's plain name.
    fn pick_mention(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.mention.take() else {
            return;
        };
        let Some(item) = shown.items.get(n).filter(|item| item.enabled) else {
            self.mention = Some(shown);
            return;
        };
        let text = self.prompt.read(cx).value().to_string();
        let (picked, caret) = pick(&text, &shown.query, item);
        self.draft.flow_type = item.sets.clone();
        tracing::debug!(item = n, "a mention set How it's done");
        let before = &picked[..caret];
        let line = before.matches('\n').count();
        let character = before
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count();
        self.prompt.update(cx, |prompt, cx| {
            prompt.set_value(picked.clone(), window, cx);
            prompt.set_cursor_position(
                gpui_kit::base::input::Position {
                    line: u32::try_from(line).unwrap_or(u32::MAX),
                    character: u32::try_from(character).unwrap_or(u32::MAX),
                },
                window,
                cx,
            );
        });
        self.mention = None;
        cx.notify();
    }

    /// What the Label box holds.
    pub fn label_text(&self, cx: &App) -> String {
        self.label.read(cx).value().to_string()
    }

    /// What the Time zone box holds.
    pub fn zone_text(&self, cx: &App) -> String {
        self.schedule.zone_text(cx)
    }

    /// Save's focus.
    pub fn save_focus(&self) -> &FocusHandle {
        &self.save_focus
    }

    /// The routine edited, if any (none once it was deleted elsewhere).
    pub fn edit_of(&self) -> Option<RoutineId> {
        self.draft.edit_of
    }

    /// Gives the keyboard to Label.
    pub fn focus_label(&self, window: &mut Window, cx: &mut App) {
        self.label_focus(cx).focus(window, cx);
    }

    /// A read brought the routine edited changed, or without it: says so,
    /// keeps the text; without it, the form makes it again as new.
    fn follow_the_routine(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.draft.edit_of else {
            return;
        };
        let model = self.services.routines().read(cx).model();
        if model.routines().is_none() {
            return;
        }
        match model.routine(id) {
            Some(routine) => {
                let changed = changed_since(&self.draft, routine);
                if changed && !self.changed_elsewhere {
                    tracing::debug!(routine = %id, "the routine changed while its form is open");
                    self.changed_elsewhere = true;
                    cx.notify();
                }
            }
            None => {
                tracing::debug!(routine = %id, "the routine went while its form is open");
                self.draft.edit_of = None;
                self.changed_elsewhere = false;
                self.deleted_elsewhere = true;
                cx.notify();
            }
        }
    }

    /// The draft with what the boxes hold.
    fn read_boxes(&mut self, cx: &App) {
        self.draft.label = self.label.read(cx).value().to_string();
        self.draft.prompt = self.prompt.read(cx).value().to_string();
        self.draft.zone = self.schedule.zone_text(cx);
        self.draft.when = self.schedule.when(cx);
    }

    fn connected(&self, cx: &App) -> bool {
        self.services.connection.read(cx).connection() == Connection::Connected
    }

    fn newer(&self) -> bool {
        self.draft.flow_type.is_newer()
    }

    /// Save: the app's own checks, then `create_routine` or `update_routine`.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        self.read_boxes(cx);
        let save = match self.draft.to_save() {
            Ok(save) => save,
            Err(problems) => {
                tracing::debug!(problems = problems.len(), "the app refused the routine");
                self.problems = problems;
                cx.notify();
                return;
            }
        };
        self.problems.clear();
        let edit_of = self.draft.edit_of;
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            let command = conn.routine_commands().map(|commands| match edit_of {
                Some(id) => commands.update_routine(id, save),
                None => commands.create_routine(save),
            });
            (command, conn.command_timeout())
        };
        let Some(command) = command else {
            return;
        };
        tracing::debug!(routine = ?edit_of, "routine save sent");
        self.said = None;
        let timer = cx.background_executor().timer(timeout);
        self.saving = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| {
                this.saving = None;
                match answer {
                    Some(Ok(routine)) => {
                        let id = routine.id;
                        tracing::debug!(routine = %id, "routine saved");
                        ShellDispatcher::dispatch(
                            &this.services,
                            Action::feature(RoutinesAction::Upserted(Box::new(routine))),
                            cx,
                        );
                        cx.emit(FormEvent::Saved(id));
                    }
                    Some(Err(error)) => {
                        tracing::warn!(error = %error.logged(), "routine save refused");
                        this.said =
                            Some(helmsmith_desktop::view_models::command_error_text(&error));
                    }
                    None => {
                        tracing::warn!("routine save: no answer in time");
                        this.said = Some(SAVE_SILENT_TEXT.to_owned());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(FormEvent::Cancelled);
    }

    fn on_close(&mut self, _: &CloseRoutineForm, _: &mut Window, cx: &mut Context<Self>) {
        self.read_boxes(cx);
        cx.emit(FormEvent::Closed);
    }

    fn set_how(&mut self, item: HowItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(flow_type) = item.flow_type() {
            self.draft.flow_type = flow_type;
            cx.notify();
        }
    }

    fn set_repository(
        &mut self,
        repository: Option<RepoId>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft.repository = repository;
        self.draft
            .more_repositories
            .retain(|id| Some(*id) != repository);
        cx.notify();
    }

    fn toggle_more(&mut self, id: RepoId, cx: &mut Context<Self>) {
        if let Some(at) = self
            .draft
            .more_repositories
            .iter()
            .position(|held| *held == id)
        {
            self.draft.more_repositories.remove(at);
        } else {
            self.draft.more_repositories.push(id);
        }
        cx.notify();
    }

    fn set_kind(&mut self, kind: IntentKind, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.kind = kind;
        cx.notify();
    }

    fn set_program(
        &mut self,
        program: Option<AgentProgram>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft.program != program {
            self.draft.model = None;
            self.draft.effort = None;
        }
        self.draft.program = program;
        cx.notify();
    }

    fn set_model(&mut self, model: Option<String>, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.model = model;
        cx.notify();
    }

    fn set_effort(&mut self, effort: Option<Effort>, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.effort = effort;
        cx.notify();
    }

    fn set_runs_a_day(&mut self, cap: CapSetting, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.runs_a_day = cap;
        self.schedule_edited(cx);
    }

    fn set_keep_runs(&mut self, keep: u32, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.keep_runs = keep;
        cx.notify();
    }

    fn repos<'a>(&self, cx: &'a App) -> &'a [Repo] {
        self.services.agents().read(cx).repos()
    }

    fn runtime_name(&self, cx: &App) -> String {
        self.services
            .meta
            .read(cx)
            .shown_runtime()
            .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name)
    }

    /// The problem under `field`, if the app found one.
    pub(crate) fn problem(&self, field: RoutineField, cx: &App) -> Option<AnyElement> {
        let found = self
            .problems
            .iter()
            .find(|problem| problem.field == field)?;
        Some(line(
            problem_id(field),
            found.message,
            self.paint(cx).danger,
        ))
    }

    /// How it's done: Solo, Crew's two and Fleet; a greyed item says why
    /// under it and cannot be picked.
    fn how_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = how_items(self.services.routines().read(cx).model().flow_types());
        let shown = match &self.draft.flow_type {
            FlowType::Solo => SOLO_ITEM,
            FlowType::Crew { .. } => CREW_ITEM,
            FlowType::Fleet { .. } => FLEET_ITEM,
            FlowType::Unknown => NEWER_TEXT,
        };
        let muted = self.paint(cx).muted_foreground;
        let weak = cx.entity().downgrade();
        let trigger = Button::new(HOW_ID)
            .label(shown)
            .outline()
            .small()
            .dropdown_caret(true)
            .disabled(self.newer() || self.saving.is_some());
        let chosen = self.draft.flow_type.clone();
        helmsmith_desktop::views::overlay::dropdown_menu(trigger, move |mut menu, _, _| {
            for (ix, item) in items.iter().enumerate() {
                let (weak, how) = (weak.clone(), item.item);
                let checked = item.item.flow_type().as_ref() == Some(&chosen);
                menu = menu.item(
                    menu_entry_with_line(
                        choice_id(HOW_ID, ix),
                        item.label.to_owned(),
                        item.reason.map(str::to_owned),
                        muted,
                    )
                    .checked(checked)
                    .disabled(!item.enabled)
                    .on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |form, cx| form.set_how(how, window, cx));
                    }),
                );
            }
            menu
        })
        .into_any_element()
    }

    fn repository_menu(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let items = repository_items(self.draft.repository, self.repos(cx));
        Menu::choice(
            REPOSITORY_ID,
            items,
            self.draft.repository,
            |form: &mut Self, repo, window, cx| form.set_repository(repo, window, cx),
        )
        .button(off, cx.entity().downgrade())
        .into_any_element()
    }

    fn kind_menu(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        // A routine's intent is never a document (a design or a plan): the
        // daemon refuses those kinds on save.
        let mut items: Vec<(IntentKind, String)> = KIND_CHOICES
            .iter()
            .filter(|choice| !choice.kind.is_document())
            .map(|choice| (choice.kind, kind_label(choice.kind).to_owned()))
            .collect();
        if !items.iter().any(|(kind, _)| *kind == self.draft.kind) {
            items.push((self.draft.kind, kind_label(self.draft.kind).to_owned()));
        }
        Menu::choice(
            KIND_ID,
            items,
            self.draft.kind,
            |form: &mut Self, kind, window, cx| form.set_kind(kind, window, cx),
        )
        .button(off, cx.entity().downgrade())
        .into_any_element()
    }

    /// Advanced's controls: Program, Model and Thinking as the operation
    /// editor's, Runs a day and Runs kept open.
    fn advanced(&self, off: bool, muted: Hsla, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let weak = cx.entity().downgrade();
        let defaults = self.services.agents().read(cx).agent_defaults().cloned();
        let stored_program = self.stored.as_ref().and_then(|r| r.spec.program);
        let mut parts = vec![captioned(
            PROGRAM_LABEL,
            Menu::choice(
                PROGRAM_ID,
                program_items(stored_program, defaults.as_ref()),
                self.draft.program,
                |form: &mut Self, program, window, cx| form.set_program(program, window, cx),
            )
            .button(off, weak.clone()),
            muted,
        )
        .into_any_element()];
        if let Some(program) = self.draft.program {
            let intents = self.services.intents().read(cx);
            let status = intents.programs().and_then(|programs| {
                programs
                    .programs
                    .iter()
                    .find(|status| status.program == program)
            });
            if let Some(menu) = program_model_menu(
                program,
                self.draft.model.as_deref(),
                status,
                defaults.as_ref(),
            ) {
                parts.push(
                    captioned(
                        MODEL_LABEL,
                        Menu::choice(
                            MODEL_ID,
                            menu.items,
                            self.draft.model.clone(),
                            |form: &mut Self, model, window, cx| form.set_model(model, window, cx),
                        )
                        .keeping(|model| model.clone().unwrap_or_default())
                        .button(off, weak.clone()),
                        muted,
                    )
                    .into_any_element(),
                );
            }
            if let Some(menu) =
                program_effort_menu(program, self.draft.effort, status, defaults.as_ref())
            {
                parts.push(
                    captioned(
                        THINKING_LABEL,
                        Menu::choice(
                            THINKING_ID,
                            menu.items,
                            self.draft.effort,
                            |form: &mut Self, effort, window, cx| {
                                form.set_effort(effort, window, cx);
                            },
                        )
                        .keeping(|effort| effort.map(effort_item).unwrap_or_default())
                        .button(off, weak.clone()),
                        muted,
                    )
                    .into_any_element(),
                );
            }
        }
        parts.extend(self.caps(off, muted, cx));
        parts
    }

    /// Runs a day and Runs kept open.
    fn caps(&self, off: bool, muted: Hsla, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let weak = cx.entity().downgrade();
        let mut parts = Vec::new();
        let stored_cap = self
            .stored
            .as_ref()
            .map_or(CapSetting::Default, |r| r.spec.runs_a_day.clone());
        parts.push(
            captioned(
                RUNS_A_DAY_LABEL,
                Menu::choice(
                    RUNS_A_DAY_ID,
                    cap_items(
                        stored_cap,
                        &RUNS_A_DAY_CHOICES,
                        Some(Some(DEFAULT_RUNS_A_DAY)),
                    ),
                    self.draft.runs_a_day.clone(),
                    |form: &mut Self, cap, window, cx| form.set_runs_a_day(cap, window, cx),
                )
                .button(off, weak.clone()),
                muted,
            )
            .into_any_element(),
        );
        parts.push(
            captioned(
                KEEP_RUNS_LABEL,
                Menu::choice(
                    KEEP_RUNS_ID,
                    keep_runs_items(self.draft.keep_runs)
                        .into_iter()
                        .map(|n| (n, n.to_string()))
                        .collect(),
                    self.draft.keep_runs,
                    |form: &mut Self, keep, window, cx| form.set_keep_runs(keep, window, cx),
                )
                .button(off, weak),
                muted,
            )
            .into_any_element(),
        );
        parts
    }

    /// The other repositories' boxes: each repository but the one chosen.
    fn more_repositories(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let boxes: Vec<AnyElement> = self
            .repos(cx)
            .iter()
            .filter(|repo| Some(repo.id) != self.draft.repository)
            .enumerate()
            .map(|(ix, repo)| {
                let (weak, id) = (weak.clone(), repo.id);
                Checkbox::new(more_repository_id(ix))
                    .label(helmsmith_desktop_model::words::repo_title(&repo.path))
                    .checked(self.draft.more_repositories.contains(&repo.id))
                    .disabled(off)
                    .on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |form, cx| form.toggle_more(id, cx));
                    })
                    .into_any_element()
            })
            .collect();
        v_flex().gap_1().children(boxes).into_any_element()
    }

    /// The lines in place: the place line, full access, and No limit's.
    fn lines(&self, muted: Hsla, cx: &App) -> Vec<AnyElement> {
        let repo = self
            .draft
            .repository
            .and_then(|id| self.repos(cx).iter().find(|repo| repo.id == id));
        let mut lines = Vec::new();
        if let Some(text) = place_line(repo, self.draft.keep_runs) {
            lines.push(line(PLACE_LINE_ID, text, muted));
        }
        lines.push(line(FULL_ACCESS_ID, FULL_ACCESS_TEXT, muted));
        if self.draft.runs_a_day == CapSetting::NoLimit {
            lines.push(line(NO_LIMIT_ID, NO_LIMIT_TEXT, muted));
        }
        lines
    }

    fn title(&self) -> String {
        match (self.draft.edit_of, &self.stored) {
            (Some(_), Some(routine)) => edit_title(&shown_label(&routine.spec.label)),
            _ => NEW_ROUTINE_TITLE.to_owned(),
        }
    }

    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (save, cancel) = (cx.entity().downgrade(), cx.entity().downgrade());
        let label = if self.draft.edit_of.is_some() {
            SAVE_EDIT_LABEL
        } else {
            SAVE_NEW_LABEL
        };
        h_flex()
            .gap_2()
            .justify_end()
            .child(
                Button::new(CANCEL_ID)
                    .small()
                    .label(CANCEL_LABEL)
                    .on_click(move |_, _, cx| {
                        let _ = cancel.update(cx, |form, cx| form.cancel(cx));
                    }),
            )
            .child(
                Button::new(SAVE_ID)
                    .small()
                    .primary()
                    .label(label)
                    .track_focus(&self.save_focus)
                    .disabled(
                        self.newer()
                            || self.saving.is_some()
                            || !self.connected(cx)
                            || self.schedule.holds_save(),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = save.update(cx, |form, cx| form.save(cx));
                    }),
            )
    }

    fn top_lines(&self, cx: &App) -> Vec<AnyElement> {
        let warn = self.paint(cx).warning;
        let mut lines = Vec::new();
        if self.newer() {
            lines.push(line(NEWER_ID, NEWER_FORM_TEXT, warn));
        }
        if self.changed_elsewhere {
            lines.push(line(CHANGED_ID, CHANGED_ELSEWHERE_TEXT, warn));
        }
        if self.deleted_elsewhere {
            lines.push(line(CHANGED_ID, DELETED_ELSEWHERE_TEXT, warn));
        }
        lines
    }

    /// The fields, top to bottom, each problem under its field.
    fn fields(&self, off: bool, muted: Hsla, cx: &mut Context<Self>) -> gpui_kit::Div {
        v_flex()
            .gap_3()
            .child(captioned(LABEL_LABEL, Input::new(&self.label).disabled(off), muted).w_full())
            .children(self.problem(RoutineField::Label, cx))
            .child(
                captioned(
                    PROMPT_LABEL,
                    Textarea::new(&self.prompt).disabled(off),
                    muted,
                )
                .w_full(),
            )
            .children(self.mention.as_ref().map(|shown| {
                let weak = cx.entity().downgrade();
                let on_pick: OnPick = Rc::new(move |n, window, cx| {
                    let _ = weak.update(cx, |form, cx| form.pick_mention(n, window, cx));
                });
                mention_menu(shown, &on_pick, self.paint(cx))
            }))
            .children(self.problem(RoutineField::Prompt, cx))
            .child(captioned(HOW_LABEL, self.how_menu(cx), muted))
            .children(self.problem(RoutineField::FlowType, cx))
            .children(self.schedule_fields(off, muted, cx))
            .child(captioned(
                RUNTIME_LABEL,
                div()
                    .id(RUNTIME_ID)
                    .test_support()
                    .aria_label(self.runtime_name(cx))
                    .child(Label::new(self.runtime_name(cx))),
                muted,
            ))
            .child(captioned(
                REPOSITORY_LABEL,
                self.repository_menu(off, cx),
                muted,
            ))
            .children(self.problem(RoutineField::Repository, cx))
            .child(captioned(
                MORE_REPOSITORIES_LABEL,
                self.more_repositories(off, cx),
                muted,
            ))
            .child(captioned(KIND_LABEL, self.kind_menu(off, cx), muted))
            .child(
                Button::new(ADVANCED_ID)
                    .small()
                    .ghost()
                    .label(ADVANCED_LABEL)
                    .on_click(self.weak_toggle(cx)),
            )
            .when(self.advanced, |this| {
                this.children(self.advanced(off, muted, cx))
            })
            .children(self.lines(muted, cx))
    }

    fn weak_toggle(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
        let weak = cx.entity().downgrade();
        move |_, _, cx| {
            let _ = weak.update(cx, |form, cx| {
                form.advanced = !form.advanced;
                cx.notify();
            });
        }
    }
}

impl RoutineForm {
    /// The form's colours, read through the center's region.
    pub(crate) fn paint(&self, cx: &App) -> crate::views::routines_paint::RoutinesPaint {
        crate::views::routines_paint::RoutinesPaint::of(&self.services, cx)
    }
}

impl Render for RoutineForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The `@` menu goes when the prompt loses the keyboard.
        if self.mention.is_some() && !self.prompt.read(cx).focus_handle(cx).is_focused(window) {
            self.mention = None;
        }
        let muted = self.paint(cx).muted_foreground;
        let off = self.newer() || self.saving.is_some();
        let title = self.title();
        let fields = self.fields(off, muted, cx);
        v_flex()
            .id(FORM_ID)
            .test_support()
            .key_context(FORM_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_close))
            // ⌘] and ⌘[ (and the View menu's items) would show another
            // routine and hide the form being filled in: taken here, they do
            // nothing.
            .on_action(|_: &NextItem, _, _| {})
            .on_action(|_: &PreviousItem, _, _| {})
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_3()
            .child(
                div()
                    .id(FORM_TITLE_ID)
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .text_lg()
                    .child(Label::new(title)),
            )
            .children(self.top_lines(cx))
            .child(fields)
            .children(
                self.said
                    .clone()
                    .map(|said| line(SAID_ID, said, self.paint(cx).danger)),
            )
            .child(self.buttons(cx))
    }
}

/// A line of text with an element id, in `color`.
pub(crate) fn line(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    color: Hsla,
) -> AnyElement {
    let text = text.into();
    div()
        .id(id.into())
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(Label::new(text))
        .into_any_element()
}
