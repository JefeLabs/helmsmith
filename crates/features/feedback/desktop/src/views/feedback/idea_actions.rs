//! An idea intent's actions, which Feedback adds to the Intents pane's
//! action bar ([`fill_intents_pane`]), after what the intent's state
//! offers.
//!
//! An idea intent that is resolved, or sent with its agent done
//! ([`idea_actions_shown`]), offers "Open pull request…", which asks first
//! and then has the daemon push the idea branch and open a draft pull
//! request, or once there is one its address (only a github.com pull
//! request's, [`shows_pull_request_url`]), which opens in the browser, with
//! "Copy link"; and "Create implementation intent…", which asks first (its
//! agent's pull request will carry the idea's files) and opens the intent
//! the daemon answers with while the idea's detail is still on screen. Both
//! run through the feedback commands, disabled without them, and both are
//! sent with the user's acknowledgement once confirmed. Neither button is
//! offered once the intent's repository is a plain folder (Feedback needs
//! source control); an existing pull request's address still is.
//!
//! Both run through the pane's one command path ([`IntentsPaneHost::run`]),
//! so a second press while one is in flight sends nothing, and each waits
//! as long as a submission ([`SUBMIT_TIMEOUT`]): a push and `gh` can take
//! minutes. Enter never sends them: a confirmation opens with the focus on
//! Cancel, and Enter there dismisses it ([`question::ask`]).

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::{
    div, AnyElement, App, ClipboardItem, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::Intent;

use crate::feedback::state::SUBMIT_TIMEOUT;
use crate::feedback::text::{
    COPY_LINK_LABEL, IMPLEMENT_CONFIRM_LABEL, IMPLEMENT_DESCRIPTION, IMPLEMENT_LABEL,
    IMPLEMENT_TITLE, OPEN_PR_CONFIRM_LABEL, OPEN_PR_LABEL, PR_DESCRIPTION, PR_TITLE,
};
use crate::intent_vm::{idea_actions_shown, shows_pull_request_url, works_in_folder_for};
use crate::link::feedback::FeedbackCommandsOf;
use crate::link::{FeedbackCommands, IntentAnswer};
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::ShellServices;
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::intents::parts::{IntentsPaneHost, IntentsPanePart, IntentsPaneParts, PaneNow};
use crate::views::intents::{Busy, IntentsPane, Screen};
use crate::views::model_text::opens_a_link;
use crate::views::question::{self, Question};

/// Element id of an idea intent's "Open pull request…" button (it opens the
/// confirmation), and of the confirmation's title, text and buttons.
pub const OPEN_PR_ID: &str = "intent-open-pr";
pub const OPEN_PR_TITLE_ID: &str = "intent-open-pr-title";
pub const OPEN_PR_DESCRIPTION_ID: &str = "intent-open-pr-description";
pub const OPEN_PR_CANCEL_ID: &str = "intent-open-pr-cancel";
pub const OPEN_PR_CONFIRM_ID: &str = "intent-open-pr-confirm";
/// Element id of the idea's pull request address (a label).
pub const PR_URL_ID: &str = "intent-pr-url";
/// Element id of the "Create implementation intent…" button (it opens the
/// confirmation), and of the confirmation's title, text and buttons.
pub const IMPLEMENT_ID: &str = "intent-implement";
pub const IMPLEMENT_TITLE_ID: &str = "intent-implement-title";
pub const IMPLEMENT_DESCRIPTION_ID: &str = "intent-implement-description";
pub const IMPLEMENT_CANCEL_ID: &str = "intent-implement-cancel";
pub const IMPLEMENT_CONFIRM_ID: &str = "intent-implement-confirm";
/// Element id of the button that copies the pull request's address.
pub const PR_COPY_ID: &str = "intent-pr-copy";
/// Element id of the pull request address's clickable area.
const PR_LINK_ID: &str = "intent-pr-link";

/// Adds an idea intent's actions to the Intents pane, after what the
/// intent's state offers.
pub fn fill_intents_pane(services: &ShellServices) {
    let Some(parts) = services.expect_part::<Rc<IntentsPaneParts>>() else {
        return;
    };
    parts.add(Box::new(|services, host, _| {
        Box::new(IdeaPart {
            services: services.clone(),
            host: host.clone(),
        })
    }));
}

/// The idea actions' part of an Intents pane: the pane's services and
/// handle.
struct IdeaPart {
    services: ShellServices,
    host: IntentsPaneHost,
}

impl IntentsPanePart for IdeaPart {
    /// "Open pull request…" or its address, then "Create implementation
    /// intent". Empty for any other intent. On a plain folder
    /// ([`works_in_folder_for`]) both buttons could only be refused, so only
    /// an address that exists is shown.
    fn detail_actions(&self, intent: &Intent, pane: &PaneNow, cx: &App) -> Vec<AnyElement> {
        let agent = intent
            .agent_id
            .and_then(|agent| self.services.agents().read(cx).agent(agent))
            .map(|agent| agent.state);
        let Some(idea) = intent
            .feedback_origin()
            .and_then(|origin| origin.idea.as_ref())
            .filter(|_| idea_actions_shown(intent, agent))
        else {
            return Vec::new();
        };
        let id = intent.id;
        let disabled = pane.busy().is_some()
            || self
                .services
                .connection
                .read(cx)
                .feedback_commands()
                .is_none();
        let in_folder = works_in_folder_for(self.services.agents().read(cx).repos(), intent);
        let mut parts = Vec::new();
        match idea.pr_url.as_deref() {
            None if in_folder => {}
            None => parts.push({
                let (services, host) = (self.services.clone(), self.host.clone());
                Button::new(OPEN_PR_ID)
                    .label(OPEN_PR_LABEL)
                    .outline()
                    .small()
                    .disabled(disabled)
                    .loading(pane.busy() == Some(Busy::PullRequest))
                    .on_click(move |_, window, cx| {
                        ask_to_open_pull_request(&services, &host, id, window, cx);
                    })
                    .into_any_element()
            }),
            Some(url) if shows_pull_request_url(url) => {
                parts.push(pull_request_link(url, cx));
                parts.push(copy_link_button(url));
            }
            // Not an address the app shows; there is a pull request all the
            // same, so no second one is offered.
            Some(_) => {}
        }
        if in_folder {
            return parts;
        }
        let (services, host) = (self.services.clone(), self.host.clone());
        parts.push(
            Button::new(IMPLEMENT_ID)
                .label(IMPLEMENT_LABEL)
                .outline()
                .small()
                .disabled(disabled)
                .loading(pane.busy() == Some(Busy::Implementation))
                .on_click(move |_, window, cx| {
                    ask_to_create_implementation(&services, &host, id, window, cx);
                })
                .into_any_element(),
        );
        parts
    }
}

/// Whether a press may ask: no command in flight, and feedback commands.
fn may_ask(services: &ShellServices, host: &IntentsPaneHost, cx: &App) -> bool {
    host.busy(cx).is_none() && services.connection.read(cx).feedback_commands().is_some()
}

/// Opens the pull request's confirmation; nothing while a command is in
/// flight or without feedback commands.
fn ask_to_open_pull_request(
    services: &ShellServices,
    host: &IntentsPaneHost,
    id: IntentId,
    window: &mut Window,
    cx: &mut App,
) {
    if !may_ask(services, host, cx) {
        return;
    }
    let (services, host) = (services.clone(), host.clone());
    question::ask(
        Question::new(
            OPEN_PR_TITLE_ID,
            PR_TITLE,
            OPEN_PR_DESCRIPTION_ID,
            PR_DESCRIPTION,
            OPEN_PR_CANCEL_ID,
            OPEN_PR_CONFIRM_ID,
            OPEN_PR_CONFIRM_LABEL,
        ),
        move |window, cx| open_pull_request(&services, &host, id, window, cx),
        window,
        cx,
    );
}

/// Asks the daemon to push the idea branch and open its pull request;
/// nothing while another command is in flight. Only sent from the
/// confirmation, whose text says a public repository shows the
/// screenshots to anyone: so it is acknowledged (the daemon refuses a
/// public or possibly public repository without it, which this answer
/// then never meets).
fn open_pull_request(
    services: &ShellServices,
    host: &IntentsPaneHost,
    id: IntentId,
    window: &mut Window,
    cx: &mut App,
) {
    tracing::debug!(%id, "opening an idea's pull request");
    feedback_command(
        services,
        host,
        Busy::PullRequest,
        move |commands| commands.open_pull_request(id, true),
        |_, _, _, _| {},
        window,
        cx,
    );
}

/// Opens the implementation intent's confirmation; nothing while a
/// command is in flight or without feedback commands.
fn ask_to_create_implementation(
    services: &ShellServices,
    host: &IntentsPaneHost,
    id: IntentId,
    window: &mut Window,
    cx: &mut App,
) {
    if !may_ask(services, host, cx) {
        return;
    }
    let (services, host) = (services.clone(), host.clone());
    question::ask(
        Question::new(
            IMPLEMENT_TITLE_ID,
            IMPLEMENT_TITLE,
            IMPLEMENT_DESCRIPTION_ID,
            IMPLEMENT_DESCRIPTION,
            IMPLEMENT_CANCEL_ID,
            IMPLEMENT_CONFIRM_ID,
            IMPLEMENT_CONFIRM_LABEL,
        ),
        move |window, cx| create_implementation(&services, &host, id, window, cx),
        window,
        cx,
    );
}

/// Asks the daemon for the idea's implementation intent, and opens it
/// while the idea's detail is still on screen (a user who went elsewhere
/// is not pulled away); nothing while another command is in flight. Only
/// sent from the confirmation, whose text says that its pull request may
/// show the idea's files to anyone: so it is acknowledged.
fn create_implementation(
    services: &ShellServices,
    host: &IntentsPaneHost,
    id: IntentId,
    window: &mut Window,
    cx: &mut App,
) {
    tracing::debug!(%id, "creating an idea's implementation intent");
    feedback_command(
        services,
        host,
        Busy::Implementation,
        move |commands| commands.create_implementation_intent(id, true),
        move |pane: &mut IntentsPane, created, window, cx| {
            if *pane.screen() == Screen::Detail(id) {
                pane.open_screen(Screen::Detail(created.id), window, cx);
            }
        },
        window,
        cx,
    );
}

/// The pane's run ([`IntentsPaneHost::run`]) of a feedback command `make`
/// builds, waiting as long as a submission: while another command is in
/// flight it does nothing (`make` is not called, so nothing is sent);
/// without feedback commands the error line says so.
fn feedback_command(
    services: &ShellServices,
    host: &IntentsPaneHost,
    key: Busy,
    make: impl FnOnce(&dyn FeedbackCommands) -> IntentAnswer,
    done: impl FnOnce(&mut IntentsPane, Intent, &mut Window, &mut gpui_kit::Context<IntentsPane>)
        + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if !host.alive() {
        return;
    }
    if let Some(busy) = host.busy(cx) {
        tracing::debug!(?key, ?busy, "an intent command is already in flight");
        return;
    }
    let Some(command) = services.connection.read(cx).feedback_commands().map(make) else {
        host.show_error(NOT_CONNECTED_TEXT.to_owned(), cx);
        return;
    };
    host.run(key, SUBMIT_TIMEOUT, command, done, window, cx);
}

/// "Copy link": puts the pull request's address on the clipboard, only when
/// [`shows_pull_request_url`] allows it (the caller checked; the click
/// checks again).
fn copy_link_button(url: &str) -> AnyElement {
    let url = url.to_owned();
    Button::new(PR_COPY_ID)
        .icon(IconName::Copy)
        .ghost()
        .xsmall()
        .tooltip(COPY_LINK_LABEL)
        .on_click(move |_, _, cx| {
            if shows_pull_request_url(&url) {
                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
            }
        })
        .into_any_element()
}

/// The pull request's address, a label in the link color that opens it in
/// the browser on the presses a link opens on ([`opens_a_link`]: not a right
/// click), only when [`shows_pull_request_url`] allows it (the caller
/// checked; the click checks again).
fn pull_request_link(url: &str, cx: &App) -> AnyElement {
    let url = SharedString::from(url.to_owned());
    div()
        .id(PR_LINK_ID)
        .min_w_0()
        .cursor_pointer()
        .child(
            Label::new(url.clone())
                .id(PR_URL_ID)
                .text_sm()
                .underline()
                .text_color(cx.theme().link),
        )
        .on_click(move |event, _, cx| {
            if opens_a_link(event) && shows_pull_request_url(&url) {
                cx.open_url(&url);
            }
        })
        .into_any_element()
}
