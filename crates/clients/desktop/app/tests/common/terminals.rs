//! Terminal tabs as the shell's tests open them: a stand-in panel put where the center keeps
//! the terminal tabs, titled as the strip titles a terminal, saving itself as the app's
//! terminal panel does, and recording what made it and how often it was closed; and
//! [`FakeTerminals`], the app's own terminal tab's commands with no daemon.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, StreamExt as _};

use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState};
use gpui_kit::{
    div, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, TestAppContext, WeakEntity, Window,
};
use helmsmith_client::{ClientError, SentFrame, SentFrames, TerminalEvent, TerminalInput};
use helmsmith_desktop_app::app::desktop_model::center_tabs::terminal_title;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::CenterTab;
use helmsmith_desktop_app::app::registry::{
    SavedTerminal, TabPane, TerminalTabs, TerminalTabsInfo,
};
use helmsmith_desktop_app::app::shell_state::TabsState;
use helmsmith_desktop_app::app::terminals::{PipeError, TerminalCommands, TerminalPipe};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{Terminal, TerminalKind, TerminalSize};
use serde_json::json;

use super::tab_groups::TabsShell;

/// The name the stand-in saves itself under.
pub const STAND_IN_NAME: &str = "TerminalStandIn";

/// One terminal tab the stand-in made: its agent, its slot, the terminal it was given to
/// attach to (none for a new one), and the terminal it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    pub agent: AgentId,
    pub slot: u8,
    pub saved: Option<TerminalId>,
    pub terminal: TerminalId,
    pub kind: TerminalKind,
}

/// What the stand-in recorded.
#[derive(Default)]
pub struct Recorded {
    made: RefCell<Vec<Made>>,
    closed: Cell<usize>,
}

impl Recorded {
    /// Every tab made, in order.
    pub fn made(&self) -> Vec<Made> {
        self.made.borrow().clone()
    }

    /// How many tabs were closed.
    pub fn closed(&self) -> usize {
        self.closed.get()
    }
}

/// A terminal tab's panel that draws nothing.
pub struct StandIn {
    agent: AgentId,
    slot: u8,
    terminal: TerminalId,
    kind: TerminalKind,
    title: SharedString,
    /// The shell's tabs, to title a sidekick by its rank as the app does; without them, the
    /// title it was made with.
    tabs: Option<WeakEntity<TabsState>>,
    name: String,
    focus: FocusHandle,
}

impl Render for StandIn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl BasePanel for StandIn {
    fn panel_name(&self) -> &'static str {
        STAND_IN_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(STAND_IN_NAME);
        state.info = PanelInfo::panel(json!({
            "agent": self.agent.to_string(),
            "slot": self.slot,
            "terminal": self.terminal.to_string(),
            "kind": self.kind,
        }));
        state
    }
}

impl Panel for StandIn {
    fn tab_name(&self, cx: &App) -> Option<SharedString> {
        let Some(tabs) = self.tabs.as_ref().and_then(WeakEntity::upgrade) else {
            return Some(self.title.clone());
        };
        let tab = CenterTab::Terminal {
            agent: self.agent,
            slot: self.slot,
        };
        Some(tabs.read(cx).terminal_title(tab, &self.name).into())
    }
}

impl EventEmitter<PanelEvent> for StandIn {}

impl Focusable for StandIn {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What a saved stand-in names: `{"agent", "slot", "terminal", "kind"}`.
pub fn stand_in_tab_in(info: &PanelInfo) -> Option<SavedTerminal> {
    let PanelInfo::Panel(info) = info else {
        return None;
    };
    let agent = info.get("agent")?.as_str()?.parse().ok()?;
    let slot = u8::try_from(info.get("slot")?.as_u64()?).ok()?;
    let terminal = info
        .get("terminal")
        .and_then(|terminal| terminal.as_str()?.parse().ok());
    let kind = info
        .get("kind")
        .and_then(|kind| serde_json::from_value(kind.clone()).ok())
        .unwrap_or_default();
    Some((agent, slot, terminal, kind))
}

/// Puts the stand-in where `slot` keeps the terminal tabs, titled by the names of `agents`;
/// what it records.
pub fn stand_in_terminals_at(slot: &TerminalTabs, agents: &[&Agent]) -> Rc<Recorded> {
    stand_in_terminals_titled(slot, agents, None)
}

/// [`stand_in_terminals_at`], each tab titled by `tabs` when they are given.
fn stand_in_terminals_titled(
    slot: &TerminalTabs,
    agents: &[&Agent],
    tabs: Option<WeakEntity<TabsState>>,
) -> Rc<Recorded> {
    let recorded = Rc::new(Recorded::default());
    let names: HashMap<AgentId, String> = agents
        .iter()
        .map(|agent| (agent.id, agent.name.clone()))
        .collect();
    let record = recorded.clone();
    let info = TerminalTabsInfo {
        name: STAND_IN_NAME,
        tab_in: stand_in_tab_in,
    };
    *slot.borrow_mut() = Some((
        info,
        Box::new(move |agent, slot, saved, kind, _, cx| {
            let terminal = saved.unwrap_or_else(TerminalId::new);
            record.made.borrow_mut().push(Made {
                agent,
                slot,
                saved,
                terminal,
                kind,
            });
            let name = names.get(&agent).cloned().unwrap_or_default();
            let title = terminal_title(&name, slot).into();
            let tabs = tabs.clone();
            let panel = cx.new(|cx| StandIn {
                agent,
                slot,
                terminal,
                kind,
                title,
                tabs,
                name,
                focus: cx.focus_handle(),
            });
            let closed = record.clone();
            TabPane::new(
                panel,
                Box::new(move |_| closed.closed.set(closed.closed.get() + 1)),
            )
        }),
    ));
    recorded
}

/// Puts the stand-in where `shell`'s center keeps the terminal tabs.
pub fn stand_in_terminals(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    agents: &[&Agent],
) -> Rc<Recorded> {
    let (slot, tabs) = cx.read(|cx| {
        let slot = shell.shell.read(cx).center_panel().read(cx).terminal_tabs();
        (slot, shell.state.read(cx).services().tabs.downgrade())
    });
    stand_in_terminals_titled(&slot, agents, Some(tabs))
}

/// What a terminal tab asked of the fake, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalCall {
    Open(AgentId, TerminalSize, TerminalKind),
    Attach(AgentId, TerminalId),
    Close(AgentId, TerminalId),
}

/// The answer the fake gives an attach.
pub enum AttachAnswer {
    /// A pipe whose events the test pushes.
    Pipe,
    /// A refusal: the daemon's code, with its status.
    Refused(u16, &'static str),
    /// A pipe whose input waits in one place, so a test that reads none makes the socket hang.
    Hung,
    /// A flood: an empty replay, then `chunks` chunks of 16 KiB of output, then `the end`,
    /// each ready the moment it is asked for, as from a socket a fast shell keeps full.
    Flood(usize),
}

/// A terminal's commands with no daemon: it records each call, answers an open with a new
/// terminal (or the refusal queued), and an attach with a pipe whose events the test pushes and
/// whose input the test reads.
#[derive(Default)]
pub struct FakeTerminals {
    calls: RefCell<Vec<TerminalCall>>,
    open_answers: RefCell<VecDeque<Result<(), (u16, &'static str)>>>,
    attach_answers: RefCell<VecDeque<AttachAnswer>>,
    /// The events of the last pipe given, to push.
    events: RefCell<Option<UnboundedSender<Result<TerminalEvent, PipeError>>>>,
    /// The input of the last pipe given, to read.
    sent: RefCell<Option<SentFrames>>,
}

impl FakeTerminals {
    pub fn calls(&self) -> Vec<TerminalCall> {
        self.calls.borrow().clone()
    }

    /// The opens asked, in order.
    pub fn opens(&self) -> Vec<(AgentId, TerminalSize)> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                TerminalCall::Open(agent, size, _) => Some((agent, size)),
                _ => None,
            })
            .collect()
    }

    /// The kinds of the opens asked, in order.
    pub fn open_kinds(&self) -> Vec<TerminalKind> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                TerminalCall::Open(_, _, kind) => Some(kind),
                _ => None,
            })
            .collect()
    }

    /// The attaches asked, in order.
    pub fn attaches(&self) -> Vec<(AgentId, TerminalId)> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                TerminalCall::Attach(agent, id) => Some((agent, id)),
                _ => None,
            })
            .collect()
    }

    /// The closes asked, in order.
    pub fn closes(&self) -> Vec<(AgentId, TerminalId)> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                TerminalCall::Close(agent, id) => Some((agent, id)),
                _ => None,
            })
            .collect()
    }

    /// The next open is refused with `status` and `code`.
    pub fn refuse_open(&self, status: u16, code: &'static str) {
        self.open_answers
            .borrow_mut()
            .push_back(Err((status, code)));
    }

    /// The next attach answers `answer`.
    pub fn answer_attach(&self, answer: AttachAnswer) {
        self.attach_answers.borrow_mut().push_back(answer);
    }

    /// Pushes `event` on the last pipe given.
    pub fn push(&self, event: Result<TerminalEvent, PipeError>) {
        let events = self.events.borrow();
        let Some(events) = events.as_ref() else {
            panic!("no pipe was given");
        };
        let _ = events.unbounded_send(event);
    }

    /// Ends the last pipe's events with no word of why.
    pub fn end_events(&self) {
        self.events.borrow_mut().take();
    }

    /// What the last pipe's input sent since the last read, in order.
    pub fn sent(&self) -> Vec<SentFrame> {
        self.sent
            .borrow_mut()
            .as_mut()
            .map(SentFrames::drain)
            .unwrap_or_default()
    }

    /// The bytes the last pipe's input sent since the last read, each write on its own.
    pub fn written(&self) -> Vec<Vec<u8>> {
        self.sent()
            .into_iter()
            .filter_map(|frame| match frame {
                SentFrame::Input(bytes) => Some(bytes),
                SentFrame::Resize(_) => None,
            })
            .collect()
    }
}

fn refusal(status: u16, code: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status,
        code: code.to_owned(),
        message: String::new(),
    })
}

impl TerminalCommands for FakeTerminals {
    fn open(
        &self,
        agent: AgentId,
        size: TerminalSize,
        kind: TerminalKind,
    ) -> LocalBoxFuture<'static, Result<Terminal, LinkError>> {
        self.calls
            .borrow_mut()
            .push(TerminalCall::Open(agent, size, kind));
        let answer = match self.open_answers.borrow_mut().pop_front() {
            Some(Err((status, code))) => Err(refusal(status, code)),
            Some(Ok(())) | None => Ok(Terminal {
                id: TerminalId::new(),
                agent_id: agent,
                size,
                created_at: chrono::Utc::now(),
                attached: false,
                kind,
            }),
        };
        futures::future::ready(answer).boxed_local()
    }

    fn attach(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> LocalBoxFuture<'static, Result<TerminalPipe, LinkError>> {
        self.calls
            .borrow_mut()
            .push(TerminalCall::Attach(agent, terminal));
        let kind = self.attach_answers.borrow_mut().pop_front();
        let hung = matches!(kind, Some(AttachAnswer::Hung));
        let answer = match kind {
            Some(AttachAnswer::Refused(status, code)) => Err(refusal(status, code)),
            Some(AttachAnswer::Flood(chunks)) => {
                let (input, sent) = TerminalInput::for_test();
                *self.sent.borrow_mut() = Some(sent);
                let line = b"y\r\n".repeat(16 * 1024 / 3);
                let flood = std::iter::once(TerminalEvent::Replay {
                    cut: false,
                    bytes: 0,
                })
                .chain(std::iter::repeat_n(TerminalEvent::Bytes(line), chunks))
                .chain([TerminalEvent::Bytes(b"\r\nthe end".to_vec())])
                .map(Ok);
                Ok(TerminalPipe {
                    events: futures::stream::iter(flood)
                        .chain(futures::stream::pending())
                        .boxed_local(),
                    input,
                })
            }
            Some(AttachAnswer::Pipe | AttachAnswer::Hung) | None => {
                let (events, received) = unbounded();
                let (input, sent) = if hung {
                    TerminalInput::for_test_with(1)
                } else {
                    TerminalInput::for_test()
                };
                *self.events.borrow_mut() = Some(events);
                *self.sent.borrow_mut() = Some(sent);
                Ok(TerminalPipe {
                    events: received.boxed_local(),
                    input,
                })
            }
        };
        futures::future::ready(answer).boxed_local()
    }

    fn close(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.calls
            .borrow_mut()
            .push(TerminalCall::Close(agent, terminal));
        futures::future::ready(Ok(())).boxed_local()
    }
}
