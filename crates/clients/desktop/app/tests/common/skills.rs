//! The Skills view's tests' shell: a headless shell whose skill packs
//! commands are a fake that records each call and can hold its answers
//! until the test releases them, with a list of three packs, all ready, and
//! a catalogue of all three.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use futures::channel::oneshot;
use futures::future::{self, FutureExt as _};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::link::{LinkError, SkillPackAnswer, SkillPackCommands};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{ChromeState, FullViewAt, ShellState};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    default_choices, FetchSkillPacksRequest, PackSkill, PackSkills, PackTags, SkillCatalog,
    SkillPackChoice, SkillPackPin, SkillPackState, SkillPackStatus, SkillPacks, WorkRole,
};
use helmsmith_skill_packs_desktop::SKILLS_VIEW;

use super::steps::{frame, with_window};
use super::ui::open_shell_options;

/// The runtime's name the shell shows.
pub const RUNTIME: &str = "Laptop";
/// The added pack.
pub const SHOP: &str = "shop-pack";
pub const SHOP_COMMIT: &str = "5555555555555555555555555555555555555555";

/// What the fake was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Refresh,
    Catalog,
    Text(String, String),
}

/// How a read answers.
#[derive(Debug, Clone)]
pub enum Reply<T> {
    Answer(T),
    Status(u16, &'static str),
}

impl<T> Reply<T> {
    fn result(self) -> Result<T, LinkError> {
        match self {
            Reply::Answer(answer) => Ok(answer),
            Reply::Status(status, code) => Err(LinkError::Client(ClientError::Api {
                status,
                code: code.to_owned(),
                message: format!("{SHOP} checkout: refused"),
            })),
        }
    }
}

type Held<T> = RefCell<Vec<oneshot::Sender<Result<T, LinkError>>>>;
/// A held text read: the answer its skill had when it was asked, and where
/// it goes.
type HeldText = (
    Reply<FileText>,
    oneshot::Sender<Result<FileText, LinkError>>,
);

/// The fake commands.
pub struct FakeSkills {
    pub calls: RefCell<Vec<Call>>,
    pub catalog: RefCell<Reply<SkillCatalog>>,
    pub hold_catalog: Cell<bool>,
    held_catalogs: Held<SkillCatalog>,
    pub list: RefCell<Reply<SkillPacks>>,
    /// Each skill's text, by pack and skill; a skill not here is gone.
    pub texts: RefCell<HashMap<(String, String), Reply<FileText>>>,
    pub hold_text: Cell<bool>,
    held_texts: RefCell<Vec<HeldText>>,
}

impl Default for FakeSkills {
    fn default() -> Self {
        Self {
            calls: RefCell::default(),
            catalog: RefCell::new(Reply::Answer(catalog())),
            hold_catalog: Cell::new(false),
            held_catalogs: RefCell::default(),
            list: RefCell::new(Reply::Answer(list())),
            texts: RefCell::default(),
            hold_text: Cell::new(false),
            held_texts: RefCell::default(),
        }
    }
}

fn held<T: 'static>(held: &Held<T>) -> SkillPackAnswer<T> {
    let (send, receive) = oneshot::channel();
    held.borrow_mut().push(send);
    receive
        .map(|answer| answer.unwrap_or(Err(LinkError::Stopped)))
        .boxed_local()
}

impl FakeSkills {
    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    pub fn catalog_calls(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| **call == Call::Catalog)
            .count()
    }

    /// Answers every held catalogue read with the reply set now.
    pub fn release_catalogs(&self) {
        for send in self.held_catalogs.borrow_mut().drain(..) {
            let _ = send.send(self.catalog.borrow().clone().result());
        }
    }

    /// Answers every held text read, in the order asked, each with its
    /// skill's reply when it was asked.
    pub fn release_texts(&self) {
        for (reply, send) in self.held_texts.borrow_mut().drain(..) {
            let _ = send.send(reply.result());
        }
    }

    /// Answers the oldest held text read alone.
    pub fn release_first_text(&self) {
        let first = {
            let mut held = self.held_texts.borrow_mut();
            (!held.is_empty()).then(|| held.remove(0))
        };
        if let Some((reply, send)) = first {
            let _ = send.send(reply.result());
        }
    }

    pub fn set_text(&self, pack: &str, skill: &str, reply: Reply<FileText>) {
        self.texts
            .borrow_mut()
            .insert((pack.to_owned(), skill.to_owned()), reply);
    }

    fn text_reply(&self, key: &(String, String)) -> Reply<FileText> {
        self.texts
            .borrow()
            .get(key)
            .cloned()
            .unwrap_or(Reply::Status(404, "skill_not_found"))
    }
}

impl SkillPackCommands for FakeSkills {
    fn refresh_skill_packs(&self) -> SkillPackAnswer<SkillPacks> {
        self.calls.borrow_mut().push(Call::Refresh);
        future::ready(self.list.borrow().clone().result()).boxed_local()
    }

    fn put_skill_packs(&self, _: Vec<SkillPackChoice>) -> SkillPackAnswer<SkillPacks> {
        future::ready(self.list.borrow().clone().result()).boxed_local()
    }

    fn answer_skill_packs(&self, _: FetchSkillPacksRequest) -> SkillPackAnswer<SkillPacks> {
        future::ready(self.list.borrow().clone().result()).boxed_local()
    }

    fn skill_pack_tags(&self, _: String) -> SkillPackAnswer<PackTags> {
        future::ready(Ok(PackTags { tags: Vec::new() })).boxed_local()
    }

    fn skill_catalog(&self) -> SkillPackAnswer<SkillCatalog> {
        self.calls.borrow_mut().push(Call::Catalog);
        if self.hold_catalog.get() {
            return held(&self.held_catalogs);
        }
        future::ready(self.catalog.borrow().clone().result()).boxed_local()
    }

    fn skill_text(&self, pack: String, skill: String) -> SkillPackAnswer<FileText> {
        self.calls
            .borrow_mut()
            .push(Call::Text(pack.clone(), skill.clone()));
        let key = (pack, skill);
        if self.hold_text.get() {
            let (send, receive) = oneshot::channel();
            let reply = self.text_reply(&key);
            self.held_texts.borrow_mut().push((reply, send));
            return receive
                .map(|answer| answer.unwrap_or(Err(LinkError::Stopped)))
                .boxed_local();
        }
        future::ready(self.text_reply(&key).result()).boxed_local()
    }
}

/// The added pack's pin, on.
pub fn shop_choice() -> SkillPackChoice {
    SkillPackChoice {
        pin: SkillPackPin {
            pack: SHOP.to_owned(),
            address: "https://git.example.com/shop/shop-pack.git".to_owned(),
            version: "1.0.0".to_owned(),
            commit: SHOP_COMMIT.to_owned(),
        },
        on: true,
    }
}

/// The default packs and the shop pack, each in `state`.
pub fn list_in(state: SkillPackState) -> SkillPacks {
    let mut choices = default_choices();
    choices.push(shop_choice());
    SkillPacks {
        packs: choices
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

/// [`list_in`], all ready.
pub fn list() -> SkillPacks {
    list_in(SkillPackState::Ready)
}

pub fn skill(name: &str, roles: &[WorkRole]) -> PackSkill {
    PackSkill {
        name: name.to_owned(),
        description: Some(format!("Use when doing {name}.")),
        roles: roles.to_vec(),
    }
}

/// The entry of `choice`, read at its commit, with `skills`.
pub fn entry(choice: &SkillPackChoice, skills: Vec<PackSkill>) -> PackSkills {
    PackSkills {
        pack: choice.pin.pack.clone(),
        read: true,
        commit: Some(choice.pin.commit.clone()),
        description: Some(format!("Skills of {}.", choice.pin.pack)),
        skills,
    }
}

/// The catalogue of [`list`]: superpowers holds `brainstorming` and a
/// `checkout` of its own, mattpocock-skills `tdd`, and the shop pack
/// `checkout` (a builder's) and `refunds`.
pub fn catalog() -> SkillCatalog {
    let defaults = default_choices();
    let mut packs = Vec::new();
    if let [superpowers, mattpocock] = defaults.as_slice() {
        packs.push(entry(
            superpowers,
            vec![skill("brainstorming", &[]), skill("checkout", &[])],
        ));
        packs.push(entry(mattpocock, vec![skill("tdd", &[])]));
    }
    packs.push(entry(
        &shop_choice(),
        vec![
            skill("checkout", &[WorkRole::Builder]),
            skill("refunds", &[]),
        ],
    ));
    SkillCatalog { packs }
}

/// A shell open on the fake.
pub struct SkillsShell {
    pub window: WindowHandle<Root>,
    pub shell: Entity<Shell>,
    pub state: Entity<ShellState>,
    pub fake: Rc<FakeSkills>,
}

/// A connected shell, 1200 by 800, holding `agents`, its list [`list`].
pub fn open_with(cx: &mut TestAppContext, fake: FakeSkills, agents: Vec<Agent>) -> SkillsShell {
    let shell = open_seeded(cx, fake, agents, Vec::new());
    dispatch(cx, &shell, Action::SkillPacksLoaded(list()));
    shell
}

/// A connected shell, 1200 by 800, holding `agents`, built from a model
/// that took `actions` first; no list is sent after.
pub fn open_seeded(
    cx: &mut TestAppContext,
    fake: FakeSkills,
    agents: Vec<Agent>,
    actions: Vec<Action>,
) -> SkillsShell {
    let fake = Rc::new(fake);
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    for action in actions {
        model.apply(action);
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            skill_pack_commands: Some(fake.clone()),
            runtime_name: Some(RUNTIME.into()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    SkillsShell {
        window,
        shell,
        state,
        fake,
    }
}

/// [`open_with`] the default fake and no agents.
pub fn open(cx: &mut TestAppContext) -> SkillsShell {
    open_with(cx, FakeSkills::default(), Vec::new())
}

pub fn dispatch(cx: &mut TestAppContext, shell: &SkillsShell, action: Action) {
    shell
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, shell.window);
}

pub fn chrome(cx: &TestAppContext, shell: &SkillsShell) -> Entity<ChromeState> {
    shell
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone())
}

/// Opens the Skills view on its cards, as the chrome does.
pub fn show_skills(cx: &mut TestAppContext, shell: &SkillsShell) {
    chrome(cx, shell).update(cx, |chrome, cx| chrome.show_full_view(SKILLS_VIEW, cx));
    frame(cx, shell.window);
}

/// Where the open full view is.
pub fn at(cx: &TestAppContext, shell: &SkillsShell) -> (Option<&'static str>, FullViewAt) {
    chrome(cx, shell).read_with(cx, |chrome, _| (chrome.full_view(), chrome.full_view_at()))
}

/// Presses `key` in the window and lets what it started run.
pub fn press(cx: &mut TestAppContext, shell: &SkillsShell, key: &str) {
    with_window(cx, shell.window, |window, cx| window.press(key, cx));
    frame(cx, shell.window);
}

/// Whether the keyboard is inside `id`.
pub fn has_focus(cx: &mut TestAppContext, shell: &SkillsShell, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, shell.window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.focused() == Some(true))
    })
}

/// The texts drawn inside `id`.
pub fn texts(
    cx: &mut TestAppContext,
    shell: &SkillsShell,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    with_window(cx, shell.window, |window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

/// Every text drawn in the window.
pub fn all_texts(cx: &mut TestAppContext, shell: &SkillsShell) -> Vec<String> {
    with_window(cx, shell.window, |window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .map(|text| text.text().to_owned())
            .collect()
    })
}

/// The accessible name of `id`.
pub fn name(cx: &mut TestAppContext, shell: &SkillsShell, id: impl Into<ElementId>) -> String {
    let id = id.into();
    with_window(cx, shell.window, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

/// Where `id` is drawn.
pub fn bounds(
    cx: &mut TestAppContext,
    shell: &SkillsShell,
    id: impl Into<ElementId>,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id = id.into();
    with_window(cx, shell.window, |window, _| window.find(id).bounds())
}

/// A stand-in for the Workspace card, under which the full views are the
/// left menu's Configs list.
struct Card;

impl gpui_kit::Render for Card {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{InteractiveElement as _, ParentElement as _, TestSupportExt as _};
        gpui_kit::div()
            .id("stand-in-card")
            .test_support()
            .child("Studio")
    }
}

/// Gives the shell a Workspace card, as the app's root does.
pub fn with_card(cx: &mut TestAppContext, shell: &SkillsShell) {
    use gpui_kit::AppContext as _;
    let card = cx.new(|_| Card);
    shell
        .shell
        .update(cx, |shell, cx| shell.set_workspace_card(card.into(), cx));
    frame(cx, shell.window);
}
