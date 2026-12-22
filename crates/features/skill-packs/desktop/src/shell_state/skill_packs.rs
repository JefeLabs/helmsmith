//! The push of a Workspace's skill packs to the runtime shown
//! ([`PushSkillPacks`]), and the fetch question its answer may ask.
//!
//! The question is asked only from a push's own answer, never from a read:
//! a read at connect can land before the push, and would name the daemon's
//! old pins. A push asks at most once. A `409` to the person's answer means
//! the list changed since the question: the list is pushed again, and that
//! push may ask again.

use std::rc::Rc;

use gpui_kit::{App, Window};
use helmsmith_client::ClientError;
use helmsmith_desktop::views::question::{ask_or_decline, Question};
use helmsmith_protocol::skill_packs::{
    FetchAnswer, FetchSkillPacksRequest, PackRef, SkillPackChoice, SkillPacks,
};

use super::{PushSkillPacks, ShellDispatcher, ShellServices, StateParts};
use crate::link::skill_packs::is_older;
use crate::link::{LinkError, SkillPackCommandsOf as _};
use crate::model::Action;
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

/// Provides the push of a Workspace's list ([`PushSkillPacks`]).
pub fn provide(parts: &StateParts<'_>, _: &mut App) {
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
