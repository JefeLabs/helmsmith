//! The push of a Workspace's skill packs to the runtime shown
//! ([`PushSkillPacks`]), and the fetch question its answer may ask.
//!
//! The question is asked only from a push's own answer, never from a read:
//! a read at connect can land before the push, and would name the daemon's
//! old pins. A push asks at most once. A `409` to the person's answer means
//! the list changed since the question: the list is pushed again, and that
//! push may ask again. While a question is open, a push asks nothing.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, Window};
use helmsmith_client::ClientError;
use helmsmith_desktop::views::question::{ask_or_decline, Question};
use helmsmith_protocol::skill_packs::{
    FetchAnswer, FetchSkillPacksRequest, PackRef, SkillPackChoice, SkillPacks,
};

use super::{PushSkillPacks, ShellDispatcher, ShellServices, StateParts};
use crate::link::skill_packs::is_older;
use crate::link::{LinkError, SkillPackCommandsOf as _};
use crate::model::{Action, ShellModel};
use crate::registry::ActionTaker;
use crate::skill_packs_vm::{
    fetch_question, FetchQuestionVm, FETCH_BUTTON, FETCH_TITLE, NOT_NOW_BUTTON,
};

/// The question's title's element id.
pub const QUESTION_TITLE_ID: &str = "skill-packs-question-title";
/// The question's text's element id.
pub const QUESTION_TEXT_ID: &str = "skill-packs-question-text";
/// The Fetch button's element id.
pub const FETCH_ID: &str = "skill-packs-fetch";
/// The Not now button's element id.
pub const NOT_NOW_ID: &str = "skill-packs-not-now";

/// What the shown runtime holds of the skill packs, as the shell's actions
/// say: the list and where each pack stands, that its daemon is older, or
/// that the list could not be read. Observed by Settings' Skill packs
/// section and the Skills view.
#[derive(Default)]
pub struct SkillPacksState {
    packs: Option<SkillPacks>,
    older: bool,
    /// The list could not be read at connect, and has not been since.
    unknown: bool,
    /// The daemon's refusal of the list last pushed, until a push is taken.
    refused: Option<String>,
}

impl SkillPacksState {
    /// The runtime's list, while it is known.
    pub fn packs(&self) -> Option<&SkillPacks> {
        self.packs.as_ref()
    }

    /// Whether the runtime's daemon is older than skill packs.
    pub fn older(&self) -> bool {
        self.older
    }

    /// Whether the list could not be read at connect, and has not been
    /// since.
    pub fn unknown(&self) -> bool {
        self.unknown
    }

    /// What the runtime's info area is told of the skill packs: whether
    /// the daemon is older, and the refusal kept.
    pub fn info_actions(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.older {
            actions.push(Action::SkillPacksOlder);
        }
        if let Some(sentence) = &self.refused {
            actions.push(Action::SkillPacksRefused(sentence.clone()));
        }
        actions
    }

    fn seed_from_model(&mut self, model: &ShellModel) {
        self.packs = model.skill_packs().cloned();
        self.older = model.skill_packs_older();
        self.unknown = model.skill_packs_unknown();
        self.refused = model.skill_packs_refused().map(str::to_owned);
    }

    fn apply_action(&mut self, action: Action) -> bool {
        let refused_before = self.refused.clone();
        let (packs, older, unknown) = match action {
            Action::SkillPacksLoaded(packs) => (Some(packs), false, false),
            Action::SkillPacksPushed(packs) => {
                self.refused = None;
                (Some(packs), false, false)
            }
            Action::SkillPacksUnknown => (None, false, true),
            Action::SkillPacksOlder => (None, true, false),
            Action::SkillPacksRefused(sentence) => {
                self.refused = Some(sentence);
                return self.refused != refused_before;
            }
            _ => return false,
        };
        let changed = self.packs != packs
            || self.older != older
            || self.unknown != unknown
            || self.refused != refused_before;
        self.packs = packs;
        self.older = older;
        self.unknown = unknown;
        changed
    }
}

/// The skill packs' state as a shell's services hold it.
pub trait SkillPacksOf {
    fn skill_packs(&self) -> Entity<SkillPacksState>;
}

impl SkillPacksOf for ShellServices {
    fn skill_packs(&self) -> Entity<SkillPacksState> {
        self.state::<SkillPacksState>()
    }
}

/// The skill packs' taker of the shell's own actions.
pub fn action_taker(state: &Entity<SkillPacksState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| {
            matches!(
                action,
                Action::SkillPacksLoaded(_)
                    | Action::SkillPacksPushed(_)
                    | Action::SkillPacksUnknown
                    | Action::SkillPacksOlder
                    | Action::SkillPacksRefused(_)
            )
        },
        take: Box::new(move |action, cx| {
            take.update(cx, |state, _| state.apply_action(action))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// Makes the skill packs' state, seeded from the model, and provides it with
/// the push of a Workspace's list ([`PushSkillPacks`]).
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let state = cx.new(|_| SkillPacksState::default());
    state.update(cx, |state, _| state.seed_from_model(parts.model()));
    parts.parts().provide(state);
    let push: PushSkillPacks = Rc::new(push);
    parts.parts().provide(push);
}

/// Sends `packs` with the shell's commands, then takes the answer into
/// `services` and asks the fetch question from it in `window`. Nothing is
/// sent while the shell has no commands.
fn push(packs: Vec<SkillPackChoice>, services: &ShellServices, window: &mut Window, cx: &mut App) {
    let Some(command) = services
        .connection
        .read(cx)
        .skill_pack_commands()
        .map(|commands| commands.put_skill_packs(packs.clone()))
    else {
        return;
    };
    let services = services.clone();
    window
        .spawn(cx, async move |cx| {
            let answer = command.await;
            let _ = cx.update(|window, cx| pushed(answer, packs, &services, window, cx));
        })
        .detach();
}

/// The answer of a push of `packs`: the list taken (and the question asked
/// when it has something to ask), the daemon's refusal kept, or an older
/// daemon said.
fn pushed(
    answer: Result<SkillPacks, LinkError>,
    packs: Vec<SkillPackChoice>,
    services: &ShellServices,
    window: &mut Window,
    cx: &mut App,
) {
    match answer {
        Ok(list) => {
            ShellDispatcher::dispatch(services, Action::SkillPacksPushed(list.clone()), cx);
            let runtime = services.meta.read(cx).runtime_name().to_owned();
            // A question already open (this one, from an earlier push, or
            // any other) is not stacked on: the next push asks again.
            if window.has_active_dialog(cx) {
                return;
            }
            if let Some(question) = fetch_question(&runtime, &list) {
                ask(question, packs, services, window, cx);
            }
        }
        Err(LinkError::Client(e)) if is_older(&e) => {
            ShellDispatcher::dispatch(services, Action::SkillPacksOlder, cx);
        }
        Err(LinkError::Client(ClientError::Api {
            status: 422,
            message,
            ..
        })) => {
            ShellDispatcher::dispatch(services, Action::SkillPacksRefused(message), cx);
        }
        Err(e) => tracing::info!("the skill packs were not sent: {}", e.logged()),
    }
}

/// Asks the fetch question: Fetch and Not now each send the answer for the
/// question's own pins; Enter and Escape only close it, and the next push
/// asks again.
fn ask(
    question: FetchQuestionVm,
    packs: Vec<SkillPackChoice>,
    services: &ShellServices,
    window: &mut Window,
    cx: &mut App,
) {
    let FetchQuestionVm { text, packs: pins } = question;
    let asked = Question::new(
        QUESTION_TITLE_ID,
        FETCH_TITLE,
        QUESTION_TEXT_ID,
        text,
        NOT_NOW_ID,
        FETCH_ID,
        FETCH_BUTTON,
    )
    .with_cancel(NOT_NOW_BUTTON)
    .confirm_ignoring_enter();
    let fetch = Answering {
        pins: pins.clone(),
        packs: packs.clone(),
        services: services.clone(),
    };
    let decline = Answering {
        pins,
        packs,
        services: services.clone(),
    };
    ask_or_decline(
        asked,
        move |window, cx| fetch.send(FetchAnswer::Fetch, window, cx),
        move |window, cx| decline.send(FetchAnswer::NotNow, window, cx),
        window,
        cx,
    );
}

/// What an answer to the question is sent with.
struct Answering {
    /// The pins the question showed.
    pins: Vec<PackRef>,
    /// The list pushed, pushed again after a `409`.
    packs: Vec<SkillPackChoice>,
    services: ShellServices,
}

impl Answering {
    fn send(&self, answer: FetchAnswer, window: &mut Window, cx: &mut App) {
        let req = FetchSkillPacksRequest {
            answer,
            packs: self.pins.clone(),
        };
        let Some(command) = self
            .services
            .connection
            .read(cx)
            .skill_pack_commands()
            .map(|commands| commands.answer_skill_packs(req))
        else {
            return;
        };
        let (packs, services) = (self.packs.clone(), self.services.clone());
        window
            .spawn(cx, async move |cx| {
                let answered = command.await;
                let _ = cx.update(|window, cx| match answered {
                    Ok(list) => {
                        ShellDispatcher::dispatch(&services, Action::SkillPacksLoaded(list), cx);
                    }
                    Err(LinkError::Client(ClientError::Api { status: 409, .. })) => {
                        push(packs, &services, window, cx);
                    }
                    Err(e) => tracing::info!(
                        "the answer to the fetch question was not sent: {}",
                        e.logged()
                    ),
                });
            })
            .detach();
    }
}
