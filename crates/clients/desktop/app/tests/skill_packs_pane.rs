//! A Workspace's skill packs pushed to the runtime a headless shell shows,
//! through fake commands: the answer taken, the fetch question asked once
//! from it and answered, a refusal and an older daemon said in the
//! runtime's info area. The reads' actions are sent by the test itself, as
//! the link would send them.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use chrono::{FixedOffset, Utc};
use common::ui::open_shell_options;
use futures::future::{self, FutureExt as _};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::desktop_model::runtime_info::given_lines;
use helmsmith_desktop_app::app::link::{LinkError, SkillPackAnswer, SkillPackCommands};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::skill_packs::{
    FETCH_ID, NOT_NOW_ID, QUESTION_TEXT_ID,
};
use helmsmith_desktop_app::app::shell_state::{PushSkillPacks, ShellState, SkillPacksChosen};
use helmsmith_desktop_app::app::views::settings::skill_packs::row_id;
use helmsmith_desktop_app::register::runtime_info_parts;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    default_choices, FetchAnswer, FetchSkillPacksRequest, PackRef, PackTags, SkillCatalog,
    SkillPackChoice, SkillPackState, SkillPackStatus, SkillPacks,
};

/// What a fake command was asked.
#[derive(Debug, Clone, PartialEq)]
enum Call {
    Put(Vec<SkillPackChoice>),
    Answer(FetchSkillPacksRequest),
}

/// How a fake command answers.
#[derive(Debug, Clone)]
enum Reply {
    List(SkillPacks),
    Status(u16, &'static str, &'static str),
}

impl Reply {
    fn answer(self) -> Result<SkillPacks, LinkError> {
        match self {
            Reply::List(list) => Ok(list),
            status => status.fail(),
        }
    }

    /// A status's failure, as any command answers it; a list fails as a 500.
    fn fail<T>(self) -> Result<T, LinkError> {
        let (status, code, message) = match self {
            Reply::Status(status, code, message) => (status, code, message),
            Reply::List(_) => (500, "internal", "a list where a failure was asked"),
        };
        Err(LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        }))
    }
}

#[derive(Default)]
struct FakeSkillPacks {
    calls: RefCell<Vec<Call>>,
    puts: RefCell<VecDeque<Reply>>,
    answers: RefCell<VecDeque<Reply>>,
}

impl FakeSkillPacks {
    fn reply(queue: &RefCell<VecDeque<Reply>>) -> SkillPackAnswer<SkillPacks> {
        let reply = queue.borrow_mut().pop_front().unwrap_or(Reply::Status(
            500,
            "internal",
            "no answer queued",
        ));
        future::ready(reply.answer()).boxed_local()
    }
}

impl SkillPackCommands for FakeSkillPacks {
    fn refresh_skill_packs(&self) -> SkillPackAnswer<SkillPacks> {
        Self::reply(&RefCell::new(VecDeque::new()))
    }

    fn put_skill_packs(&self, packs: Vec<SkillPackChoice>) -> SkillPackAnswer<SkillPacks> {
        self.calls.borrow_mut().push(Call::Put(packs));
        Self::reply(&self.puts)
    }

    fn answer_skill_packs(&self, req: FetchSkillPacksRequest) -> SkillPackAnswer<SkillPacks> {
        self.calls.borrow_mut().push(Call::Answer(req));
        Self::reply(&self.answers)
    }

    fn skill_pack_tags(&self, _: String) -> SkillPackAnswer<PackTags> {
        future::ready(Ok(PackTags { tags: Vec::new() })).boxed_local()
    }

    fn skill_catalog(&self) -> SkillPackAnswer<SkillCatalog> {
        future::ready(Ok(SkillCatalog { packs: Vec::new() })).boxed_local()
    }

    fn skill_text(&self, _: String, _: String) -> SkillPackAnswer<FileText> {
        future::ready(Reply::Status(404, "skill_not_found", "This skill is not listed.").fail())
            .boxed_local()
    }
}

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: Rc<FakeSkillPacks>,
}

fn open(cx: &mut TestAppContext) -> Opened {
    open_choosing(cx, None)
}

/// [`open`], its Settings' changes of the list handed to `chosen`.
fn open_choosing(cx: &mut TestAppContext, chosen: Option<SkillPacksChosen>) -> Opened {
    let fake = Rc::new(FakeSkillPacks::default());
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            skill_pack_commands: Some(fake.clone()),
            runtime_name: Some("Laptop".into()),
            skill_packs_chosen: chosen,
            ..Default::default()
        },
        // Tall enough for Settings to draw the section under Agent defaults.
        (1200., 7750.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("{e}"));
}

/// Pushes the default list, as the app's root does at a connect.
fn push(cx: &mut TestAppContext, opened: &Opened) {
    let services = opened
        .shell
        .read_with(cx, |shell, _| shell.services().clone());
    let push = services
        .part::<PushSkillPacks>()
        .unwrap_or_else(|| panic!("the feature provides its push"));
    cx.update_window(opened.window.into(), |_, window, cx| {
        push(default_choices(), &services, window, cx);
    })
    .unwrap_or_else(|e| panic!("{e}"));
    frame(cx, opened.window);
}

fn click(cx: &mut TestAppContext, opened: &Opened, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(opened.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap_or_else(|e| panic!("{e}"));
    frame(cx, opened.window);
}

fn press(cx: &mut TestAppContext, opened: &Opened, key: &str) {
    cx.update_window(opened.window.into(), |_, window, cx| window.press(key, cx))
        .unwrap_or_else(|e| panic!("{e}"));
    frame(cx, opened.window);
}

fn question_text(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    cx.update_window(opened.window.into(), |_, window, _| {
        window
            .try_find(QUESTION_TEXT_ID)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
    .unwrap_or_else(|e| panic!("{e}"))
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn calls(opened: &Opened) -> Vec<Call> {
    opened.fake.calls.borrow().clone()
}

fn info_notes(cx: &mut TestAppContext, opened: &Opened) -> Vec<String> {
    let zone = FixedOffset::east_opt(0).unwrap_or_else(|| panic!("UTC is an offset"));
    opened.state.read_with(cx, |state, _| {
        given_lines(&runtime_info_parts(), state.model(), Utc::now(), &zone).notes
    })
}

/// The defaults as the daemon answers them, each in `state`.
fn defaults_in(state: SkillPackState) -> SkillPacks {
    SkillPacks {
        packs: default_choices()
            .into_iter()
            .map(|choice| SkillPackStatus {
                choice,
                state,
                sentence: None,
                fetched_at: None,
            })
            .collect(),
    }
}

fn asked_pins() -> Vec<PackRef> {
    default_choices()
        .into_iter()
        .map(|choice| PackRef {
            pack: choice.pin.pack,
            address: choice.pin.address,
            commit: choice.pin.commit,
        })
        .collect()
}

const DESIGN_TEXT: &str = "Fetch 2 skill packs on Laptop? superpowers 7.0.2 and mattpocock-skills \
     1.3.1, from github.com. Packs give your Claude Code agents skills, and can run hooks in \
     their turns.";

#[gpui_kit::test]
fn a_push_s_answer_asks_once(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened
        .fake
        .puts
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
    push(cx, &opened);
    assert_eq!(calls(&opened), [Call::Put(default_choices())]);
    assert_eq!(question_text(cx, &opened).as_deref(), Some(DESIGN_TEXT));
    press(cx, &opened, "escape");
    assert_eq!(question_text(cx, &opened), None);
    // A read of the same list asks nothing.
    dispatch(
        cx,
        &opened,
        Action::SkillPacksLoaded(defaults_in(SkillPackState::NotAsked)),
    );
    assert_eq!(question_text(cx, &opened), None);
    assert_eq!(calls(&opened).len(), 1);
}

#[gpui_kit::test]
fn fetch_sends_exactly_the_packs_asked_about(cx: &mut TestAppContext) {
    let opened = open(cx);
    let fake = &opened.fake;
    fake.puts
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
    fake.answers
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::Fetching)));
    push(cx, &opened);
    click(cx, &opened, FETCH_ID);
    assert_eq!(
        calls(&opened)[1],
        Call::Answer(FetchSkillPacksRequest {
            answer: FetchAnswer::Fetch,
            packs: asked_pins(),
        })
    );
    assert_eq!(question_text(cx, &opened), None);
}

#[gpui_kit::test]
fn not_now_sends_not_now(cx: &mut TestAppContext) {
    let opened = open(cx);
    let fake = &opened.fake;
    fake.puts
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
    fake.answers
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::NotNow)));
    push(cx, &opened);
    click(cx, &opened, NOT_NOW_ID);
    assert_eq!(
        calls(&opened)[1],
        Call::Answer(FetchSkillPacksRequest {
            answer: FetchAnswer::NotNow,
            packs: asked_pins(),
        })
    );
}

#[gpui_kit::test]
fn closing_the_question_otherwise_sends_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened
        .fake
        .puts
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
    push(cx, &opened);
    // Enter on the focused Not now closes it, as Escape does: no answer.
    press(cx, &opened, "enter");
    assert_eq!(question_text(cx, &opened), None);
    assert_eq!(calls(&opened).len(), 1);
}

#[gpui_kit::test]
fn a_command_question_ignores_enter_on_its_confirm_button(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened
        .fake
        .puts
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
    push(cx, &opened);
    // The focus moves from Not now to Fetch; Enter there does nothing.
    press(cx, &opened, "tab");
    press(cx, &opened, "enter");
    assert_eq!(question_text(cx, &opened).as_deref(), Some(DESIGN_TEXT));
    assert_eq!(calls(&opened).len(), 1);
}

#[gpui_kit::test]
fn a_409_pushes_again_and_may_ask_again(cx: &mut TestAppContext) {
    let opened = open(cx);
    let fake = &opened.fake;
    {
        let mut puts = fake.puts.borrow_mut();
        puts.push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
        puts.push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
    }
    fake.answers.borrow_mut().push_back(Reply::Status(
        409,
        "not_approved",
        "The skill packs changed. Look at them again.",
    ));
    push(cx, &opened);
    click(cx, &opened, FETCH_ID);
    let seen = calls(&opened);
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(seen[2], Call::Put(default_choices()));
    assert_eq!(question_text(cx, &opened).as_deref(), Some(DESIGN_TEXT));
}

#[gpui_kit::test]
fn an_older_daemon_is_asked_nothing_and_says_so(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened
        .fake
        .puts
        .borrow_mut()
        .push_back(Reply::Status(404, "not_found", "no such route"));
    push(cx, &opened);
    dispatch(cx, &opened, Action::SkillPacksOlder);
    assert_eq!(question_text(cx, &opened), None);
    assert!(info_notes(cx, &opened)
        .contains(&"This runtime's daemon is older: upgrade it to use skill packs.".to_owned()));
}

#[gpui_kit::test]
fn a_refused_list_is_said_in_the_runtime_s_info_area(cx: &mut TestAppContext) {
    let opened = open(cx);
    opened.fake.puts.borrow_mut().push_back(Reply::Status(
        422,
        "invalid",
        "Two packs are named superpowers.",
    ));
    push(cx, &opened);
    assert_eq!(question_text(cx, &opened), None);
    assert!(info_notes(cx, &opened).contains(
        &"This runtime did not take the skill packs: Two packs are named superpowers.".to_owned()
    ));
}

#[gpui_kit::test]
fn a_reread_does_not_clear_a_refusal_but_a_pushed_answer_does(cx: &mut TestAppContext) {
    let opened = open(cx);
    let line = "This runtime did not take the skill packs: Two packs are named superpowers.";
    {
        let mut puts = opened.fake.puts.borrow_mut();
        puts.push_back(Reply::Status(
            422,
            "invalid",
            "Two packs are named superpowers.",
        ));
        puts.push_back(Reply::List(defaults_in(SkillPackState::Ready)));
    }
    push(cx, &opened);
    dispatch(
        cx,
        &opened,
        Action::SkillPacksLoaded(defaults_in(SkillPackState::Ready)),
    );
    assert!(info_notes(cx, &opened).contains(&line.to_owned()));
    push(cx, &opened);
    assert!(!info_notes(cx, &opened).contains(&line.to_owned()));
    assert_eq!(question_text(cx, &opened), None, "nothing to ask");
}

fn label(cx: &mut TestAppContext, opened: &Opened, id: ElementId) -> Option<String> {
    cx.update_window(opened.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
    .unwrap_or_else(|e| panic!("{e}"))
}

#[gpui_kit::test]
fn settings_shows_each_pack_with_the_runtime_s_line_and_hands_a_change_to_the_app(
    cx: &mut TestAppContext,
) {
    let chosen: Rc<RefCell<Vec<Option<Vec<SkillPackChoice>>>>> = Rc::default();
    let hook: SkillPacksChosen = {
        let chosen = chosen.clone();
        Rc::new(move |packs, _, _| chosen.borrow_mut().push(packs))
    };
    let opened = open_choosing(cx, Some(hook));
    let mut held = defaults_in(SkillPackState::NotAsked);
    held.packs[0].state = SkillPackState::Ready;
    dispatch(cx, &opened, Action::SkillPacksLoaded(held));
    assert_eq!(
        label(cx, &opened, row_id(0, "line")).as_deref(),
        Some("Fetched on Laptop.")
    );
    assert_eq!(
        label(cx, &opened, row_id(1, "line")).as_deref(),
        Some("Not fetched on Laptop.")
    );
    click(cx, &opened, row_id(1, "on"));
    let mut off = default_choices();
    off[1].on = false;
    assert_eq!(*chosen.borrow(), [Some(off)]);
    // Fetch on a row sends Fetch for that pack's pin alone.
    opened
        .fake
        .answers
        .borrow_mut()
        .push_back(Reply::List(defaults_in(SkillPackState::Fetching)));
    click(cx, &opened, row_id(1, "fetch"));
    assert_eq!(
        calls(&opened),
        [Call::Answer(FetchSkillPacksRequest {
            answer: FetchAnswer::Fetch,
            packs: vec![asked_pins()[1].clone()],
        })]
    );
}

#[gpui_kit::test]
fn a_push_while_the_question_is_open_stacks_no_second_one(cx: &mut TestAppContext) {
    let opened = open(cx);
    {
        let mut puts = opened.fake.puts.borrow_mut();
        for _ in 0..3 {
            puts.push_back(Reply::List(defaults_in(SkillPackState::NotAsked)));
        }
    }
    push(cx, &opened);
    push(cx, &opened);
    assert_eq!(question_text(cx, &opened).as_deref(), Some(DESIGN_TEXT));
    press(cx, &opened, "escape");
    assert_eq!(question_text(cx, &opened), None, "one question was open");
    push(cx, &opened);
    assert_eq!(question_text(cx, &opened).as_deref(), Some(DESIGN_TEXT));
}
