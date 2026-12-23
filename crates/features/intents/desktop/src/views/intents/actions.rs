//! The detail's actions, fixed at the bottom under the error line: why the
//! agent could not start, if it could not, then a bar with what the intent's
//! state lets the user do next.
//!
//! - Complete: "Program:" and its menu, then "Send", which asks the daemon to
//!   queue the intent (it starts an agent when a slot is free).
//! - Queued: "Program:" and its menu, then why it has not started yet
//!   ([`queued_reason`]: a dependency, an intent or agent that holds its
//!   plain folder, its program's sign-in, its program held or unable to run,
//!   a limit that holds it, or the slot limit), never the slot limit while
//!   its card's dot says its program is held or cannot run.
//! - The Program menu: `Default (…)`, naming the runtime's default program,
//!   then every program, the intent's choice checked; one that cannot run
//!   agents is disabled, with its line, and never sent. A choice asks the
//!   daemon to set the intent's program, and the button reads the daemon's
//!   copy once it arrives. The button is disabled, its text and caret muted,
//!   while a command runs and while the programs status is unknown.
//! - Sent: "Open chat", which selects the intent's agent and opens its tab
//!   (disabled, with the tooltip "The agent was closed", once the model no
//!   longer has the agent), and "Mark resolved…", which asks first (in the
//!   words of a plain folder for an intent on one: no branch is named).
//! - A draft: no bar. A resolved intent: only what other features add (an
//!   idea intent's actions).
//!
//! An idea intent that is resolved, or sent with its agent done
//! ([`idea_actions_shown`]), adds what its agent could not do ("Not done:
//! …", a status line above the buttons). What other features add to the
//! bar ([`super::parts`]) follows what the intent's state offers: Feedback
//! adds an idea intent's actions there.
//!
//! The start error ("The agent could not start: …") is drawn in every state
//! while the daemon keeps it, cleaned and cut. When the daemon's raw error
//! ends with its words for the agent's environment ("See Settings,
//! Secrets."), "Open Settings, Secrets" under it shows that section. A Send
//! the daemon refuses with that same error shows only this line, not the
//! screen's error line too. The bar's parts sit in one row that wraps. Every
//! command runs through [`IntentsPane::run`], so nothing changes on screen
//! before the daemon's copy reaches the model, and a second press while one
//! is in flight sends nothing.
//!
//! Enter never sends, resolves or opens a pull request: no key binding
//! dispatches them, and the pane never moves the focus onto them (a button
//! the user tabbed to still takes Enter, as every button does). A
//! confirmation opens with the focus on Cancel, and Enter there, which
//! gpui-base binds to the dialog's `Confirm` (running `on_ok`), dismisses it
//! like Cancel. Only its confirm button goes ahead. Both rules are the
//! shared question's ([`crate::views::question`]).

use chrono::Utc;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window,
};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::{Intent, IntentState};

use super::parts::PaneNow;
use super::{intent_program_item_id, Busy, IntentsPane, Paint, INTENT_PROGRAM_ID};
use crate::intent_vm::{
    idea_actions_shown, not_done_text, queued_reason_for, start_error_text, works_in_folder_for,
    Holds,
};
use crate::model::Action;
use crate::programs_vm::{
    intent_choice_text, program_choices, ProgramChoiceVm, INTENT_PROGRAM_CAPTION,
};
use crate::secrets_vm::sends_to_secrets;
use crate::shell_state::{ChromeState, ShellDispatcher};
use crate::sign_ins_vm::where_of;
use crate::views::input_form::menu_entry_with_line;
use crate::views::question::{self, Question};
use crate::views::row_programs::{row_programs, ProgramsNow};
use crate::views::settings::open_secrets_button;

/// Element id of the Send button.
pub const SEND_ID: &str = "intent-send";
/// Element id of why a queued intent has not started.
pub const QUEUED_REASON_ID: &str = "intent-queued-reason";
/// Element id of the Open chat button.
pub const OPEN_CHAT_ID: &str = "intent-open-chat";
/// Element id of the Mark resolved… button (it opens the confirmation).
pub const RESOLVE_ID: &str = "intent-resolve";
/// Element ids of the confirmation's title, text and buttons.
pub const RESOLVE_TITLE_ID: &str = "intent-resolve-title";
pub const RESOLVE_DESCRIPTION_ID: &str = "intent-resolve-description";
pub const RESOLVE_CANCEL_ID: &str = "intent-resolve-cancel";
pub const RESOLVE_CONFIRM_ID: &str = "intent-resolve-confirm";
/// Element id of "The agent could not start: …" (a status).
pub const START_ERROR_ID: &str = "intent-start-error";
/// Element id of the "Open Settings, Secrets" button under a start error
/// that is the daemon's refusal for the agent's environment.
pub const START_ERROR_SECRETS_ID: &str = "intent-start-error-secrets";
/// The confirmation's text.
pub const RESOLVE_DESCRIPTION: &str =
    "This means the work has landed on the default branch, so intents that depend on it can start.";
/// The confirmation's text for an intent on a plain folder, which has no
/// branch ([`works_in_folder`]).
pub const RESOLVE_IN_FOLDER_DESCRIPTION: &str =
    "This means the work is finished in the folder, so intents that depend on it can start.";
/// Element id of "Not done: …" (a status).
pub const NOT_DONE_ID: &str = "intent-not-done";

const SEND_LABEL: &str = "Send";
const OPEN_CHAT_LABEL: &str = "Open chat";
const AGENT_CLOSED_TEXT: &str = "The agent was closed";
const RESOLVE_LABEL: &str = "Mark resolved…";
const RESOLVE_TITLE: &str = "Mark as resolved?";
const RESOLVE_CONFIRM_LABEL: &str = "Mark resolved";

impl IntentsPane {
    /// The start error, then the bar; `None` when there is neither.
    pub(super) fn actions(
        &self,
        intent: &Intent,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let start_error = intent
            .last_start_error
            .as_deref()
            .map(|error| start_error_line(error, paint, &self.services.chrome));
        let idea = self.idea_shown(intent, cx);
        let not_done = intent
            .feedback_origin()
            .and_then(|origin| origin.idea.as_ref())
            .and_then(|idea| idea.not_done.as_deref())
            .filter(|_| idea)
            .map(|text| not_done_line(text, paint));
        let bar = self.action_bar(intent, paint, cx);
        if start_error.is_none() && not_done.is_none() && bar.is_none() {
            return None;
        }
        Some(
            v_flex()
                .flex_none()
                .w_full()
                .children(start_error)
                .children(not_done)
                .children(bar)
                .into_any_element(),
        )
    }

    /// Whether `intent` offers the idea actions ([`idea_actions_shown`],
    /// with its agent's state as the model has it).
    fn idea_shown(&self, intent: &Intent, cx: &Context<Self>) -> bool {
        let agent = intent
            .agent_id
            .and_then(|agent| self.services.agents().read(cx).agent(agent))
            .map(|agent| agent.state);
        idea_actions_shown(intent, agent)
    }

    /// What the other features add to `intent`'s bar
    /// ([`super::parts::IntentsPanePart::detail_actions`]), in the order
    /// they were added.
    fn parts_actions(&self, intent: &Intent, cx: &Context<Self>) -> Vec<AnyElement> {
        let now = PaneNow::new(self.busy());
        self.parts
            .iter()
            .flat_map(|part| part.detail_actions(intent, &now, cx))
            .collect()
    }

    /// A Complete or Queued intent's "Program:" and the menu that chooses
    /// its program ([`program_menu`]), labelled with the program it names or
    /// `Default (…)`. Disabled while a command runs and while the programs
    /// status is unknown: no status, no choice.
    fn program_parts(&self, intent: &Intent, paint: &Paint, cx: &Context<Self>) -> Vec<AnyElement> {
        let (choices, default) = {
            let intents = self.services.intents().read(cx);
            let place = where_of(self.services.meta.read(cx).shown_runtime());
            (
                program_choices(intents.programs(), &place),
                self.services.agents().read(cx).default_program(),
            )
        };
        let (id, current) = (intent.id, intent.program);
        // The choices are empty only while the status is unknown.
        let disabled = self.busy().is_some() || choices.is_empty();
        let muted = paint.muted_foreground;
        // The kit draws its own caret in its normal tone even when disabled:
        // the caret is drawn here, muted with the text while disabled.
        let tone = if disabled { muted } else { paint.foreground };
        let pane = cx.entity().downgrade();
        let button = Button::new(INTENT_PROGRAM_ID)
            .label(intent_choice_text(current, default))
            .outline()
            .small()
            .text_color(tone)
            .child(
                Icon::new(IconName::ChevronDown)
                    .small()
                    .ml_auto()
                    .text_color(tone),
            )
            .loading(self.busy() == Some(Busy::Program))
            .disabled(disabled);
        vec![
            Label::new(INTENT_PROGRAM_CAPTION)
                .text_sm()
                .text_color(muted)
                .into_any_element(),
            crate::views::overlay::dropdown_menu(button, move |menu, _, _| {
                program_menu(menu, &choices, id, current, default, muted, &pane)
            })
            .into_any_element(),
        ]
    }

    /// What the intent's state offers, then what the other features add
    /// ([`Self::parts_actions`]); `None` for a draft, or a resolved intent
    /// they add nothing to. A Complete or Queued
    /// intent's bar starts with its Program menu ([`Self::program_parts`]).
    /// The bar's parts sit in one row that wraps, so more of them fit a
    /// narrow pane.
    fn action_bar(&self, intent: &Intent, paint: &Paint, cx: &Context<Self>) -> Option<AnyElement> {
        let id = intent.id;
        let busy = self.busy().is_some();
        let idea = self.parts_actions(intent, cx);
        let mut parts: Vec<AnyElement> = match intent.state {
            IntentState::Draft => return None,
            // Nothing to offer, but what the other features add.
            IntentState::Resolved if idea.is_empty() => return None,
            IntentState::Resolved => Vec::new(),
            IntentState::Complete => {
                let mut parts = self.program_parts(intent, paint, cx);
                parts.push(
                    Button::new(SEND_ID)
                        .label(SEND_LABEL)
                        .primary()
                        .small()
                        .disabled(busy)
                        .loading(self.busy() == Some(Busy::Send))
                        .on_click(cx.listener(move |this, _, window, cx| this.send(id, window, cx)))
                        .into_any_element(),
                );
                parts
            }
            IntentState::Queued => {
                let intents_state = self.services.intents().read(cx);
                let agents_state = self.services.agents().read(cx);
                let conn = self.services.connection.read(cx);
                // The warnings the card's dot reads, so the two agree.
                let now = ProgramsNow::new(
                    intents_state.programs(),
                    agents_state.agent_defaults(),
                    intents_state.limits(),
                );
                let programs = row_programs(self.services.meta.read(cx), now, conn);
                let holds = Holds {
                    limits: intents_state.limits(),
                    sign_ins: self.services.sign_ins().read(cx).sign_ins(),
                    programs: intents_state.programs(),
                    default_program: agents_state.default_program(),
                    warnings: &programs.warnings,
                    groups: intents_state.queue_groups(),
                };
                let reason = queued_reason_for(
                    &intents_state.intents(),
                    &agents_state.agents(),
                    agents_state.repos(),
                    holds,
                    intent,
                    conn.now().with_timezone(&Utc),
                    &*conn.zone(),
                );
                let mut parts = self.program_parts(intent, paint, cx);
                parts.push(
                    Label::new(reason)
                        .id(QUEUED_REASON_ID)
                        .w_full()
                        .min_w_0()
                        .text_sm()
                        .text_color(paint.muted_foreground)
                        .into_any_element(),
                );
                parts
            }
            IntentState::Sent => {
                let agent = intent
                    .agent_id
                    .filter(|agent| self.services.agents().read(cx).has_agent(*agent));
                vec![
                    open_chat_button(agent, cx).into_any_element(),
                    Button::new(RESOLVE_ID)
                        .label(RESOLVE_LABEL)
                        .outline()
                        .small()
                        .disabled(busy)
                        .loading(self.busy() == Some(Busy::Resolve))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_to_resolve(id, window, cx)
                        }))
                        .into_any_element(),
                ]
            }
        };
        parts.extend(idea);
        Some(
            h_flex()
                .flex_none()
                .flex_wrap()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_end()
                .gap_2()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(paint.border)
                .children(parts)
                .into_any_element(),
        )
    }

    /// Whether the error line only repeats the start-error line: it shows
    /// the daemon's refusal of a Send, and `intent`'s start error, which the
    /// daemon records with the same message, ends with that message. (The
    /// refusal and the intent's copy arrive in either order.)
    pub(super) fn error_line_repeats_start_error(&self, intent: &Intent) -> bool {
        let (Some(error), Some((line, message)), Some(start_error)) = (
            self.error.as_deref(),
            self.send_refusal.as_ref(),
            intent.last_start_error.as_deref(),
        ) else {
            return false;
        };
        let message = message.trim();
        error == line && !message.is_empty() && start_error.trim_end().ends_with(message)
    }

    /// Asks the daemon to send the intent; nothing while another command is
    /// in flight.
    fn send(&mut self, id: IntentId, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(%id, "sending an intent");
        self.command(
            Busy::Send,
            move |commands| commands.send_intent(id),
            |_, _, _, _| {},
            window,
            cx,
        );
    }

    /// Asks the daemon to set the intent's program (`None`: the runtime's
    /// default); nothing while another command is in flight. The menu shows
    /// the daemon's copy once it reaches the model; a refusal shows on the
    /// error line.
    fn choose_program(
        &mut self,
        id: IntentId,
        program: Option<AgentProgram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(
            %id,
            program = program.map(AgentProgram::adapter),
            "choosing an intent's program"
        );
        self.command(
            Busy::Program,
            move |commands| commands.set_intent_program(id, program),
            |_, _, _, _| {},
            window,
            cx,
        );
    }

    /// Opens the confirmation, in the words of the intent's repository;
    /// nothing while a command is in flight.
    fn ask_to_resolve(&mut self, id: IntentId, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy().is_some() {
            return;
        }
        let repos = self.services.agents().read(cx).repos();
        let in_folder = self
            .services
            .intents()
            .read(cx)
            .intent(id)
            .is_some_and(|intent| works_in_folder_for(repos, intent));
        confirm(
            cx.entity().downgrade(),
            if in_folder {
                &RESOLVE_IN_FOLDER_CONFIRMATION
            } else {
                &RESOLVE_CONFIRMATION
            },
            move |pane, window, cx| pane.resolve(id, window, cx),
            window,
            cx,
        );
    }

    /// Asks the daemon to mark the intent resolved; nothing while another
    /// command is in flight.
    fn resolve(&mut self, id: IntentId, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(%id, "resolving an intent");
        self.command(
            Busy::Resolve,
            move |commands| commands.resolve_intent(id),
            |_, _, _, _| {},
            window,
            cx,
        );
    }

    /// Selects the agent and opens its tab, as the agents pane does.
    fn open_chat(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        tracing::debug!(%agent, "opening an intent's chat");
        ShellDispatcher::dispatch(&self.services, Action::OpenTab(agent), cx);
    }
}

/// "The agent could not start: …" ([`start_error_text`]), a status in
/// `destructive`; under it "Open Settings, Secrets" when the daemon's raw
/// error is its refusal for the agent's environment ([`sends_to_secrets`]).
fn start_error_line(error: &str, paint: &Paint, chrome: &Entity<ChromeState>) -> impl IntoElement {
    let text = start_error_text(error);
    let secrets = sends_to_secrets(error).then(|| {
        h_flex()
            .px_3()
            .pb_2()
            .child(open_secrets_button(START_ERROR_SECRETS_ID, chrome))
    });
    v_flex()
        .w_full()
        .min_w_0()
        .child(
            div()
                .id(START_ERROR_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .w_full()
                // A long path has no space to break at: it wraps where it
                // reaches the edge instead of widening the pane.
                .min_w_0()
                .whitespace_normal()
                .px_3()
                .pb_2()
                .text_xs()
                .text_color(paint.destructive)
                .child(text),
        )
        .children(secrets)
}

/// Open chat for `agent`, the intent's agent while the model has it;
/// without one it is disabled and its tooltip says why.
fn open_chat_button(agent: Option<AgentId>, cx: &Context<IntentsPane>) -> Button {
    Button::new(OPEN_CHAT_ID)
        .label(OPEN_CHAT_LABEL)
        .primary()
        .small()
        .map(|button| match agent {
            Some(agent) => {
                button.on_click(cx.listener(move |this, _, _, cx| this.open_chat(agent, cx)))
            }
            None => button.disabled(true).tooltip(AGENT_CLOSED_TEXT),
        })
}

/// Intent `id`'s Program menu: `Default (…)` naming `default`, then each
/// program of `choices`, `current` (the intent's choice) checked. A program
/// that cannot run agents is disabled, with its line under its name, muted,
/// and at the end of its accessible label, and never sent.
fn program_menu(
    mut menu: PopupMenu,
    choices: &[ProgramChoiceVm],
    id: IntentId,
    current: Option<AgentProgram>,
    default: AgentProgram,
    muted: Hsla,
    pane: &WeakEntity<IntentsPane>,
) -> PopupMenu {
    menu = menu.max_w(px(420.));
    // The default first: it can always be chosen, and has no line.
    let entries = std::iter::once((None, true, None)).chain(
        choices
            .iter()
            .map(|choice| (Some(choice.program), choice.usable, choice.line.clone())),
    );
    for (program, usable, line) in entries {
        let item = menu_entry_with_line(
            intent_program_item_id(program),
            intent_choice_text(program, default),
            line,
            muted,
        )
        .checked(current == program)
        .disabled(!usable);
        menu = menu.item(if usable {
            let pane = pane.clone();
            item.on_click(move |_, window, cx| {
                let _ = pane.update(cx, |pane, cx| pane.choose_program(id, program, window, cx));
            })
        } else {
            item
        });
    }
    menu
}

/// "Not done: …" ([`not_done_text`]), a status in `muted-foreground`.
fn not_done_line(text: &str, paint: &Paint) -> impl IntoElement {
    let text = not_done_text(text);
    div()
        .id(NOT_DONE_ID)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .px_3()
        .pb_2()
        .text_xs()
        .text_color(paint.muted_foreground)
        .child(text)
}

/// What a confirmation says, with the ids of its parts.
struct Confirmation {
    title_id: &'static str,
    title: &'static str,
    description_id: &'static str,
    description: &'static str,
    cancel_id: &'static str,
    confirm_id: &'static str,
    confirm: &'static str,
}

/// "Mark as resolved?"
const RESOLVE_CONFIRMATION: Confirmation = Confirmation {
    title_id: RESOLVE_TITLE_ID,
    title: RESOLVE_TITLE,
    description_id: RESOLVE_DESCRIPTION_ID,
    description: RESOLVE_DESCRIPTION,
    cancel_id: RESOLVE_CANCEL_ID,
    confirm_id: RESOLVE_CONFIRM_ID,
    confirm: RESOLVE_CONFIRM_LABEL,
};

/// "Mark as resolved?" for an intent on a plain folder.
const RESOLVE_IN_FOLDER_CONFIRMATION: Confirmation = Confirmation {
    description: RESOLVE_IN_FOLDER_DESCRIPTION,
    ..RESOLVE_CONFIRMATION
};

use crate::shell_state::agents::AgentsOf;
use crate::shell_state::intents::IntentsOf;
use crate::shell_state::sign_ins::SignInsOf;

/// Asks first ([`question::ask`], which holds the question's rules):
/// `what`'s title and text, with Cancel (focused, and what Enter does) and
/// its confirm button, the only way to `go_ahead`.
fn confirm(
    pane: WeakEntity<IntentsPane>,
    what: &'static Confirmation,
    go_ahead: impl Fn(&mut IntentsPane, &mut Window, &mut Context<IntentsPane>) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let asked = Question::new(
        what.title_id,
        what.title,
        what.description_id,
        what.description,
        what.cancel_id,
        what.confirm_id,
        what.confirm,
    );
    question::ask(
        asked,
        move |window, cx| {
            let _ = pane.update(cx, |pane, cx| go_ahead(pane, window, cx));
        },
        window,
        cx,
    );
}
