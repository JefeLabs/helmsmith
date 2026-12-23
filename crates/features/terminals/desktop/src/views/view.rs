//! A terminal tab's screen and its link: the emulator, the socket on the daemon's terminal,
//! the one queue its input goes through, and the states a person sees.
//!
//! The log holds counts and codes only: never a byte of input or output, a size or a path.

use std::time::{Duration, Instant};

use std::cell::Cell;
use std::rc::Rc;

use futures::channel::mpsc::{channel, Sender};
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Render, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    UTF16Selection, Window,
};
use helmsmith_client::{ClientError, TerminalEvent, TerminalStreamError};
use helmsmith_desktop::link::LinkError;
use helmsmith_desktop::model::{Action, CenterTab, Connection};
use helmsmith_desktop::shell_state::{ShellDispatcher, ShellServices};
use helmsmith_desktop::theme_adapter::{region_paint, region_token_paint, Region};
use helmsmith_desktop::views::overlay;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{Terminal, TerminalKind, TerminalSize};
use helmsmith_protocol::terminal::{MAX_FRAME_BYTES, MAX_TERMINALS_PER_AGENT};
use helmsmith_terminals_model::{
    encode_key, encode_mouse, focus_report, grid_size_for, paste_bytes, wheel_as_keys, Copied,
    GridPoint, GridSize, KeyPress, MouseAction, MouseButton as TermButton, MouseMods, OptionAsMeta,
    Os, Palette, Rgb, Screen, SelectKind, TermMode,
};
use helmsmith_theme::tokens::Appearance;

use crate::grid::{paint_frame, paint_link, paint_marked};
use crate::keys::{
    CloseFind, Copy, Find, FindNext, FindPrevious, Paste, ScrollPageDown, ScrollPageUp,
    FIND_CONTEXT, KEY_CONTEXT,
};
use crate::link::{PipeError, TerminalCommandsOf as _, TerminalPipe};
use crate::metrics::{cell_metrics, CellMetrics};
use crate::search::{count_text, FindBar};

/// While it waits for its terminal.
pub const STARTING: &str = "Starting the terminal…";
/// While a sidekick waits for its terminal.
pub const SIDEKICK_STARTING: &str = "Starting Claude Code…";
/// A restored sidekick whose terminal had ended: a new one starts only when asked, since a new
/// Claude Code session is a cost.
pub const SIDEKICK_GONE: &str = "The earlier sidekick had ended. Press Enter to start a new one.";
/// A sidekick refused because the runtime's Claude Code is not ready (`sidekick_unavailable`).
pub const SIDEKICK_NOT_READY: &str = "Claude Code is not ready on this runtime.";
/// While the link is lost.
pub const RECONNECTING: &str = "Reconnecting…";
/// Another window took the terminal.
pub const TAKEN_OVER: &str = "This terminal is open in another window.";
/// The button that takes it back.
pub const USE_HERE: &str = "Use here";
/// A terminal that had ended was replaced.
pub const REPLACED: &str = "The earlier terminal had ended. This is a new one.";
/// The daemon dropped input.
pub const INPUT_DROPPED: &str = "Some input was not sent: the shell is not reading it.";
/// The runtime has too many terminals.
pub const TOO_MANY: &str = "This runtime has too many terminals open. Close one and try again.";
/// The agent's folder is gone.
pub const FOLDER_GONE: &str = "The agent's folder is gone.";
/// A flow run's step agent.
pub const FLOW_STEP: &str =
    "A flow run's step agent has no terminal: a commit made there would stop the run's publish.";
/// Any other refusal.
pub const COULD_NOT_START: &str = "The terminal could not start.";
/// A paste longer than one frame.
pub const PASTE_TOO_LONG: &str = "The paste was not sent: a terminal takes at most 64 KB at once.";

/// The most a program may put on the clipboard at once.
const MAX_COPY_BYTES: usize = 256 * 1024;

/// Lines a wheel's line scrolls.
const WHEEL_LINES: f32 = 3.0;

/// Element id of the bar above a terminal's grid.
pub const TERMINAL_BAR_ID: &str = "terminal-bar";
/// Element id of the bar's `Use here`.
pub const USE_HERE_ID: &str = "terminal-use-here";
/// Element id of the bar's `+`.
pub const NEW_TERMINAL_ID: &str = "terminal-new";
/// The `+` button's tooltip.
pub const NEW_TERMINAL: &str = "New terminal";
/// The `+` menu's item that opens a shell, and its text.
pub const NEW_SHELL_ID: &str = "terminal-new-shell";
pub const NEW_SHELL: &str = "New shell";
/// The `+` menu's item that opens a sidekick, and its text.
pub const NEW_SIDEKICK_ID: &str = "terminal-new-sidekick";
pub const NEW_SIDEKICK: &str = "Sidekick: Claude Code here";
/// The `+` button's tooltip at the cap.
pub const AT_MOST_FOUR: &str = "An agent has at most 4 terminals.";

/// Element id of agent `agent`'s terminal `slot`'s grid.
pub fn terminal_grid_id(agent: AgentId, slot: u8) -> ElementId {
    ElementId::Name(format!("terminal-grid-{agent}-{slot}").into())
}

/// Element id of the cells inside agent `agent`'s terminal `slot`'s grid, within its padding.
pub fn terminal_cells_id(agent: AgentId, slot: u8) -> ElementId {
    ElementId::Name(format!("terminal-cells-{agent}-{slot}").into())
}

/// The room between a terminal's text and its tab's edges: the left and right, and half of it
/// above. The theme has no token for it.
pub const TERMINAL_PADDING: Pixels = gpui_kit::px(8.);

/// The writes that may wait for a terminal's socket in the view: a socket that hangs holds no
/// more than these (and the client's own few).
const INPUT_FRAMES_WAITING: usize = 64;

/// The bytes of output fed in one turn, before the view draws once.
const DRAIN_BYTES: usize = 256 * 1024;

/// The pause after a turn that used its whole budget, while output keeps coming: the window
/// draws and takes keys (a `ctrl-c` among them) before the reader goes on.
const FLOOD_PAUSE: Duration = Duration::from_millis(4);

/// The waits before each reattach while connected: then every 5 s.
const RETRY_WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
];

/// The slot a CLI's view uses for its element ids: it is the chat tab's own view, never a
/// terminal tab, so it takes no slot of the agent's terminals.
pub const CLI_SLOT: u8 = u8::MAX;
/// A CLI refused (`cli_unavailable`) with no sentence of the daemon's.
pub const CLI_NOT_OPEN: &str = "CLI mode could not open.";
/// A sidekick refused while its folder is in CLI mode (`sidekick_in_cli`).
pub const SIDEKICK_IN_CLI: &str = helmsmith_protocol::cli::SIDEKICK_IN_CLI_SENTENCE;

/// The terminal's text when the shell ended. A CLI's is empty: its last screen stays, and the
/// chat draws its own line over it.
fn ended_text(kind: TerminalKind, code: Option<i32>) -> String {
    let what = match kind {
        TerminalKind::Shell => "shell",
        TerminalKind::Sidekick => "sidekick",
        TerminalKind::Cli => return String::new(),
    };
    match code {
        Some(code) => format!("The {what} ended (exit {code}). Press Enter to start a new one."),
        None => format!("The {what} ended. Press Enter to start a new one."),
    }
}

/// The sentence for a refusal of `open` or `attach`, by its code.
pub fn refusal_text(code: &str) -> &'static str {
    match code {
        "sidekick_unavailable" => SIDEKICK_NOT_READY,
        "terminal_limit" => TOO_MANY,
        "terminal_folder_gone" => FOLDER_GONE,
        "terminal_flow_step" => FLOW_STEP,
        "cli_unavailable" => CLI_NOT_OPEN,
        "sidekick_in_cli" => SIDEKICK_IN_CLI,
        _ => COULD_NOT_START,
    }
}

/// The daemon's refusal code in `error`, if the daemon answered.
fn refusal_code(error: &LinkError) -> Option<&str> {
    match error {
        LinkError::Client(ClientError::Api { code, .. }) => Some(code),
        _ => None,
    }
}

/// Whether an attach's refusal says the terminal is gone: any 404. Over a relay the upgrade's
/// answer can come without its body, and then its code is only `http_404`.
fn is_gone(error: &LinkError) -> bool {
    matches!(
        error,
        LinkError::Client(ClientError::Api { status: 404, .. })
    )
}

/// Where a terminal tab is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalState {
    /// Waiting for its terminal.
    Starting,
    /// Attached.
    Live,
    /// The link is lost; it attaches again when it can.
    Reconnecting,
    /// Another window has the terminal.
    TakenOver,
    /// The shell ended.
    Ended { code: Option<i32> },
    /// The daemon refused it.
    Failed(&'static str),
}

/// The link under the pointer while the link key is held.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HoveredLink {
    /// Its shown line.
    line: u16,
    cols: std::ops::Range<u16>,
    /// Where it goes.
    target: SharedString,
}

/// What goes to the terminal, in order.
enum Sent {
    Write(Vec<u8>),
    Resize(TerminalSize),
}

/// The socket a view holds, while it holds one.
struct Attached {
    /// Where its writes go, in order: at most [`INPUT_FRAMES_WAITING`] wait.
    queue: Sender<Sent>,
    /// A size the full queue could not take: the writer sends it before its next frame.
    pending_size: Rc<Cell<Option<TerminalSize>>>,
    _writer: Task<()>,
    _reader: Task<()>,
}

pub struct TerminalView {
    agent: AgentId,
    slot: u8,
    /// Whether it may open a terminal of its own: a CLI's view made to attach never does.
    opens: bool,
    /// The daemon's own sentence for the last refusal of an open or an attach.
    refusal: Option<String>,
    /// What it runs: a shell, or a sidekick.
    kind: TerminalKind,
    services: ShellServices,
    screen: Screen,
    palette: Palette,
    state: TerminalState,
    terminal: Option<TerminalId>,
    notice: Option<&'static str>,
    metrics: Option<CellMetrics>,
    /// The grid size last measured, at least 1 x 1.
    measured: Option<GridSize>,
    /// The size last given to the terminal.
    sent_size: Option<GridSize>,
    /// The replayed bytes still to come.
    replay_left: u64,
    /// Each socket gets a number; events of an older one are dropped.
    generation: u64,
    attached: Option<Attached>,
    /// An open or an attach in flight.
    busy: Option<Task<()>>,
    retry: Option<Task<()>>,
    retries: usize,
    /// The link's state as the view last saw it.
    link: Connection,
    sync_timer: Option<Task<()>>,
    /// Text the input method composes: drawn at the cursor, never sent.
    marked: Option<String>,
    /// Input was dropped since the queue last took some.
    dropping_input: bool,
    /// The grid has the keyboard.
    has_focus: bool,
    /// The clipboard writes of programs dropped so far.
    dropped_copies: u64,
    /// Where the grid was last laid out.
    grid_bounds: Option<Bounds<Pixels>>,
    /// A press that selects is held.
    selecting: bool,
    /// The press held opened a link.
    link_clicked: bool,
    /// The link under the pointer while the link key is held: its shown line and columns.
    hovered_link: Option<HoveredLink>,
    /// A wheel's turn not yet a whole line.
    wheel_rest: f32,
    /// The wheel's reports or keys this frame gathered, sent at the next.
    wheel_out: Vec<u8>,
    find: Option<FindBar>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl TerminalView {
    /// Agent `agent`'s terminal `slot` running `kind`: attached to `saved` at once, else a new
    /// terminal once it has a size.
    pub fn new(
        agent: AgentId,
        slot: u8,
        saved: Option<TerminalId>,
        kind: TerminalKind,
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus_in(&focus, window, |this, _, _| this.focus_changed(true)),
            cx.on_focus_out(&focus, window, |this, _, _, _| this.focus_changed(false)),
            // The `+` follows the agent's open terminal tabs.
            cx.observe(&services.tabs, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |this, _, cx| {
                this.connection_changed(cx)
            }),
            cx.observe(&services.appearance, |this, _, cx| {
                let palette = palette(&this.services, cx);
                this.palette = palette;
                this.screen.set_palette(palette);
                cx.notify();
            }),
        ];
        let palette = palette(&services, cx);
        let link = services.connection.read(cx).connection();
        let mut this = Self {
            agent,
            slot,
            opens: kind != TerminalKind::Cli || saved.is_none(),
            refusal: None,
            kind,
            services,
            screen: Screen::new(GridSize { cols: 80, rows: 24 }, palette),
            palette,
            state: TerminalState::Starting,
            terminal: saved,
            notice: None,
            metrics: None,
            measured: None,
            sent_size: None,
            replay_left: 0,
            generation: 0,
            attached: None,
            busy: None,
            retry: None,
            retries: 0,
            link,
            sync_timer: None,
            marked: None,
            dropping_input: false,
            has_focus: false,
            dropped_copies: 0,
            grid_bounds: None,
            selecting: false,
            link_clicked: false,
            hovered_link: None,
            wheel_rest: 0.0,
            wheel_out: Vec::new(),
            find: None,
            focus,
            _subscriptions: subscriptions,
        };
        if let Some(terminal) = saved {
            this.reattach(terminal, cx);
        }
        this
    }

    pub fn state(&self) -> &TerminalState {
        &self.state
    }

    pub fn terminal(&self) -> Option<TerminalId> {
        self.terminal
    }

    /// What it runs.
    pub fn kind(&self) -> TerminalKind {
        self.kind
    }

    /// The daemon's own sentence for the last refusal of an open or an attach, if it gave one.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    pub fn notice(&self) -> Option<&'static str> {
        self.notice
    }

    /// The text of the bar above the grid: the state's, else the notice; none while live with
    /// nothing to say.
    pub fn bar_text(&self) -> Option<SharedString> {
        match &self.state {
            TerminalState::Starting => Some(match self.kind {
                TerminalKind::Shell | TerminalKind::Cli => STARTING.into(),
                TerminalKind::Sidekick => SIDEKICK_STARTING.into(),
            }),
            TerminalState::Reconnecting => Some(RECONNECTING.into()),
            TerminalState::TakenOver => Some(TAKEN_OVER.into()),
            TerminalState::Ended { code } => Some(ended_text(self.kind, *code).into()),
            TerminalState::Failed(text) => Some((*text).into()),
            // A link under the pointer with the link key held says where it goes before a
            // click opens it.
            TerminalState::Live => match &self.hovered_link {
                Some(link) => Some(link.target.clone()),
                None => self.notice.map(SharedString::from),
            },
        }
    }

    /// For tests: the screen's text, one line per row, right-trimmed.
    pub fn screen_text(&self) -> String {
        let frame = self.screen.frame();
        let lines: Vec<String> = frame
            .rows
            .iter()
            .map(|row| {
                let line: String = row
                    .iter()
                    .filter(|cell| !cell.style.spacer)
                    .map(|cell| {
                        let mut text = cell.ch.to_string();
                        if let Some(extra) = &cell.extra {
                            text.push_str(extra);
                        }
                        text
                    })
                    .collect();
                line.trim_end().to_owned()
            })
            .collect();
        lines.join("\n")
    }

    /// The screen, for drawing and for the input handlers.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The tab this view is: a CLI's is its agent's chat.
    pub fn tab(&self) -> CenterTab {
        if self.kind == TerminalKind::Cli {
            return CenterTab::Chat(self.agent);
        }
        CenterTab::Terminal {
            agent: self.agent,
            slot: self.slot,
        }
    }

    /// Agent `agent`'s CLI, in its chat tab: attached to `saved` at once, else a new CLI once
    /// it has a size. One made to attach never opens one of its own.
    pub fn new_cli(
        agent: AgentId,
        saved: Option<TerminalId>,
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(
            agent,
            CLI_SLOT,
            saved,
            TerminalKind::Cli,
            services,
            window,
            cx,
        )
    }

    fn set_state(&mut self, state: TerminalState, cx: &mut Context<Self>) {
        if self.state != state {
            tracing::debug!(agent = %self.agent, state = state_name(&state), "terminal state");
            self.state = state;
        }
        cx.notify();
    }

    /// Opens a new terminal of the size measured, then attaches to it; nothing until the grid
    /// has a size, or while an open is in flight.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if !self.opens {
            return;
        }
        let Some(size) = self.measured else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let commands = self.services.connection.read(cx).terminal_commands();
        let Some(opening) =
            commands.map(|commands| commands.open(self.agent, wire_size(size), self.kind))
        else {
            self.lost(cx);
            return;
        };
        self.set_state(TerminalState::Starting, cx);
        self.busy = Some(cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.opened(opened, size, cx);
            });
        }));
    }

    fn opened(
        &mut self,
        opened: Result<Terminal, LinkError>,
        size: GridSize,
        cx: &mut Context<Self>,
    ) {
        match opened {
            Ok(terminal) => {
                tracing::info!(agent = %self.agent, terminal_id = %terminal.id, "terminal opened");
                self.terminal = Some(terminal.id);
                // The size it opened with is the size it has.
                self.sent_size = Some(size);
                self.reattach(terminal.id, cx);
            }
            Err(error) => self.refused(&error, cx),
        }
    }

    /// Attaches to `terminal`, letting any socket before go.
    pub fn reattach(&mut self, terminal: TerminalId, cx: &mut Context<Self>) {
        self.attached = None;
        self.retry = None;
        let commands = self.services.connection.read(cx).terminal_commands();
        let Some(attaching) = commands.map(|commands| commands.attach(self.agent, terminal)) else {
            self.lost(cx);
            return;
        };
        if self.state != TerminalState::Reconnecting && self.state != TerminalState::TakenOver {
            self.set_state(TerminalState::Starting, cx);
        }
        self.busy = Some(cx.spawn(async move |this, cx| {
            let attached = attaching.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.attached(terminal, attached, cx);
            });
        }));
    }

    fn attached(
        &mut self,
        terminal: TerminalId,
        attached: Result<TerminalPipe, LinkError>,
        cx: &mut Context<Self>,
    ) {
        if self.terminal != Some(terminal) {
            return;
        }
        match attached {
            Ok(pipe) => self.hold(pipe, cx),
            Err(error) if is_gone(&error) => self.gone(cx),
            Err(error) if refusal_code(&error).is_some() => self.refused(&error, cx),
            Err(error) => {
                tracing::warn!(agent = %self.agent, error = %error.logged(), "cannot attach a terminal");
                self.lost(cx);
            }
        }
    }

    /// The terminal the tab named had ended. A shell's is replaced at once, with the notice; a
    /// sidekick's is not started again unasked, since a new Claude Code session is a cost: it
    /// waits for Enter.
    fn gone(&mut self, cx: &mut Context<Self>) {
        self.terminal = None;
        // A CLI that ended is never started again by itself: its end is the chat's.
        if self.kind == TerminalKind::Cli {
            tracing::info!(agent = %self.agent, "the CLI had ended");
            self.opens = false;
            self.set_state(TerminalState::Ended { code: None }, cx);
            return;
        }
        if self.kind == TerminalKind::Sidekick {
            tracing::info!(agent = %self.agent, "the sidekick had ended; waiting for Enter");
            self.set_state(TerminalState::Failed(SIDEKICK_GONE), cx);
            return;
        }
        tracing::info!(agent = %self.agent, "the terminal had ended; starting a new one");
        self.notice = Some(REPLACED);
        // A tab not measured yet opens it once it has a size.
        self.set_state(TerminalState::Starting, cx);
        self.start(cx);
    }

    fn refused(&mut self, error: &LinkError, cx: &mut Context<Self>) {
        if let LinkError::Client(ClientError::Api { message, .. }) = error {
            self.refusal = Some(message.clone());
        }
        match refusal_code(error) {
            Some(code) => {
                tracing::warn!(agent = %self.agent, code = %helmsmith_protocol::text::line(code, 64), "a terminal was refused");
                self.set_state(TerminalState::Failed(refusal_text(code)), cx);
            }
            None => {
                tracing::warn!(agent = %self.agent, error = %error.logged(), "cannot open a terminal");
                self.lost(cx);
            }
        }
    }

    /// Holds `pipe`: its events read into the screen, its input fed from one queue in order.
    fn hold(&mut self, pipe: TerminalPipe, cx: &mut Context<Self>) {
        self.generation += 1;
        self.retries = 0;
        // A synchronized update's timer belongs to the socket before: the new one's screen is
        // reset by its replay, and arms its own.
        self.sync_timer = None;
        let generation = self.generation;
        let TerminalPipe { mut events, input } = pipe;
        let (queue, mut sent) = channel::<Sent>(INPUT_FRAMES_WAITING);
        let pending_size: Rc<Cell<Option<TerminalSize>>> = Rc::default();
        let waiting_size = pending_size.clone();
        let writer = cx.spawn(async move |_, _| {
            while let Some(next) = sent.next().await {
                // A size the queue could not take goes first: a size is never lost.
                if let Some(size) = waiting_size.take() {
                    if input.resize(size).await.is_err() {
                        return;
                    }
                }
                let written = match next {
                    Sent::Write(bytes) => input.write(bytes).await,
                    Sent::Resize(size) => input.resize(size).await,
                };
                if written.is_err() {
                    return;
                }
            }
        });
        let reader = cx.spawn(async move |this, cx| {
            while let Some(first) = events.next().await {
                let mut bytes = event_bytes(&first);
                let mut batch = vec![first];
                while bytes < DRAIN_BYTES {
                    match events.next().now_or_never() {
                        Some(Some(event)) => {
                            bytes += event_bytes(&event);
                            batch.push(event);
                        }
                        _ => break,
                    }
                }
                if this
                    .update(cx, |this, cx| this.on_events(generation, batch, cx))
                    .is_err()
                {
                    return;
                }
                // A flood never runs out: the reader gives the window its turn before it reads
                // on, so it draws, and a key typed meanwhile reaches the shell.
                if bytes >= DRAIN_BYTES {
                    cx.background_executor().timer(FLOOD_PAUSE).await;
                }
            }
            // A socket that ends with no word of why: lost.
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation && this.attached.is_some() {
                    this.lost(cx);
                }
            });
        });
        self.attached = Some(Attached {
            queue,
            pending_size,
            _writer: writer,
            _reader: reader,
        });
        // Every attach gives the terminal this tab's size: another window may have given it its
        // own meanwhile (a takeover), and a saved terminal was last some other size.
        if let Some(size) = self.measured {
            self.send_size(size);
        }
    }

    /// Applies a batch of events in order, then draws once.
    pub fn on_events(
        &mut self,
        generation: u64,
        batch: Vec<Result<TerminalEvent, PipeError>>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation || self.attached.is_none() {
            return;
        }
        for event in batch {
            if !self.apply(event, cx) {
                break;
            }
        }
        // An open find bar's matches are found again once a drain, never once a chunk.
        self.screen.update_search();
        self.arm_sync_timer(cx);
        cx.notify();
    }

    /// Applies one event; whether the socket goes on.
    fn apply(&mut self, event: Result<TerminalEvent, PipeError>, cx: &mut Context<Self>) -> bool {
        match event {
            Ok(TerminalEvent::Replay { bytes, .. }) => {
                self.screen.reset();
                self.replay_left = bytes;
                if bytes == 0 {
                    self.screen.end_replay();
                }
                self.state = TerminalState::Live;
            }
            Ok(TerminalEvent::Bytes(bytes)) => self.feed(&bytes, cx),
            Ok(TerminalEvent::InputDropped { .. }) => self.notice = Some(INPUT_DROPPED),
            Ok(TerminalEvent::Ended { code }) => {
                tracing::info!(agent = %self.agent, code = ?code, "the shell ended");
                self.attached = None;
                self.state = TerminalState::Ended { code };
                return false;
            }
            Err(PipeError::Stream(TerminalStreamError::TakenOver)) => {
                tracing::info!(agent = %self.agent, "the terminal was taken over");
                self.attached = None;
                self.state = TerminalState::TakenOver;
                return false;
            }
            Err(error) => {
                tracing::warn!(agent = %self.agent, error = %error.logged(), "a terminal's socket ended");
                self.lost(cx);
                return false;
            }
        }
        true
    }

    /// Feeds output: the replay's part drawn with no answer, the rest live.
    fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let replayed = usize::try_from(self.replay_left)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let (old, live) = bytes.split_at(replayed);
        if !old.is_empty() {
            self.screen.feed_replay(old);
            self.replay_left -= old.len() as u64;
            if self.replay_left == 0 {
                self.screen.end_replay();
            }
        }
        if !live.is_empty() {
            self.screen.feed(live);
            self.answer(cx);
        }
    }

    /// Sends what the terminal asked to answer, and puts what a program copied on the
    /// clipboard.
    fn answer(&mut self, cx: &mut Context<Self>) {
        let replies = self.screen.take_replies();
        if !replies.is_empty() {
            self.write(replies);
        }
        if let Some(copied) = self.screen.take_copied() {
            if self.may_copy(&copied, cx) {
                copy(copied, cx);
            } else {
                self.dropped_copies += 1;
                tracing::info!(
                    agent = %self.agent,
                    dropped = self.dropped_copies,
                    "a program's clipboard write was dropped"
                );
            }
        }
    }

    /// Whether a program may write the clipboard: only from the tab that is shown and has the
    /// keyboard, and only up to 256 KiB. A replay never gets here: its copies are dropped by
    /// the screen.
    fn may_copy(&self, copied: &Copied, cx: &App) -> bool {
        let shown = self.services.tabs.read(cx).active_tab() == Some(self.tab());
        self.has_focus && shown && copied.text.len() <= MAX_COPY_BYTES
    }

    /// Queues `bytes` for the terminal, after everything queued before. Past the queue's bound
    /// (a socket that hangs), they are dropped whole, and the tab says so.
    pub fn write(&mut self, bytes: Vec<u8>) {
        if self.queue(bytes) {
            if self.dropping_input {
                // The queue took input again: what was lost is said no more.
                self.dropping_input = false;
                if self.notice == Some(INPUT_DROPPED) {
                    self.notice = None;
                }
            }
        } else if self.attached.is_some() && !self.dropping_input {
            tracing::info!(agent = %self.agent, "input was dropped: the terminal's queue is full");
            self.dropping_input = true;
            self.notice = Some(INPUT_DROPPED);
        }
    }

    /// Queues `bytes` that a later event makes again (motion and wheel reports): past the
    /// queue's bound they are dropped first, and nothing is said.
    fn write_quietly(&mut self, bytes: Vec<u8>) {
        self.queue(bytes);
    }

    /// Whether the queue took `bytes`.
    fn queue(&mut self, bytes: Vec<u8>) -> bool {
        let Some(attached) = &mut self.attached else {
            return false;
        };
        attached.queue.try_send(Sent::Write(bytes)).is_ok()
    }

    /// Queues a size; a full queue keeps it for the writer, so a size is never dropped.
    fn send_size(&mut self, size: GridSize) {
        if let Some(attached) = &mut self.attached {
            match attached.queue.try_send(Sent::Resize(wire_size(size))) {
                Ok(()) => {}
                Err(error) if error.is_full() => {
                    attached.pending_size.set(Some(wire_size(size)));
                }
                Err(_) => return,
            }
            self.sent_size = Some(size);
        }
    }

    /// After a drain, while a synchronized update is open, one timer draws it at its deadline.
    fn arm_sync_timer(&mut self, cx: &mut Context<Self>) {
        if self.sync_timer.is_some() {
            return;
        }
        let Some(deadline) = self.screen.sync_deadline() else {
            return;
        };
        let wait = deadline.saturating_duration_since(Instant::now());
        self.sync_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.sync_timer = None;
                if this.screen.sync_deadline().is_some() {
                    this.screen.flush_sync();
                    this.screen.update_search();
                    this.answer(cx);
                    cx.notify();
                }
            });
        }));
    }

    /// The link is lost: the socket goes, and the tab attaches again when it can.
    fn lost(&mut self, cx: &mut Context<Self>) {
        self.attached = None;
        if self.state == TerminalState::TakenOver
            || matches!(self.state, TerminalState::Ended { .. })
        {
            return;
        }
        self.set_state(TerminalState::Reconnecting, cx);
        self.schedule_retry(cx);
    }

    /// Tries again after a wait, while connected: 1 s, 2 s, then every 5 s.
    fn schedule_retry(&mut self, cx: &mut Context<Self>) {
        let wait = RETRY_WAITS[self.retries.min(RETRY_WAITS.len() - 1)];
        self.retries += 1;
        self.retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.retry = None;
                let connected =
                    this.services.connection.read(cx).connection() == Connection::Connected;
                if this.state == TerminalState::Reconnecting && connected {
                    this.again(cx);
                }
            });
        }));
    }

    /// Attaches again to the terminal it had, or opens one when it had none.
    fn again(&mut self, cx: &mut Context<Self>) {
        match self.terminal {
            Some(terminal) => self.reattach(terminal, cx),
            None => self.start(cx),
        }
    }

    /// The link changed: a link that is reconnecting drops a live socket, since a hung one
    /// never errors; once connected again, the tab attaches again.
    fn connection_changed(&mut self, cx: &mut Context<Self>) {
        let now = self.services.connection.read(cx).connection();
        // Only a change of the link counts: the connection's state is told of much else.
        if std::mem::replace(&mut self.link, now) == now {
            return;
        }
        match now {
            Connection::Reconnecting if self.attached.is_some() => {
                tracing::info!(agent = %self.agent, "the link is reconnecting; letting the terminal's socket go");
                self.attached = None;
                self.set_state(TerminalState::Reconnecting, cx);
            }
            Connection::Connected
                if self.state == TerminalState::Reconnecting && self.busy.is_none() =>
            {
                self.again(cx);
            }
            _ => {}
        }
    }

    /// The grid was laid out at `bounds`: its size is measured, a new terminal opens once it
    /// has one, and a changed size goes to the terminal. A size of 0 sends nothing.
    fn measure(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let metrics = cell_metrics(window, cx);
        self.metrics = Some(metrics);
        self.grid_bounds = Some(bounds);
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let (cell_w, cell_h) = (f32::from(metrics.width), f32::from(metrics.height));
        if width < cell_w || height < cell_h || cell_w <= 0.0 || cell_h <= 0.0 {
            return;
        }
        let size = grid_size_for(width, height, cell_w, cell_h);
        if self.measured == Some(size) {
            return;
        }
        self.measured = Some(size);
        self.screen.resize(size, metrics.whole_pixels());
        if self.terminal.is_none() && self.state == TerminalState::Starting {
            self.start(cx);
        } else if self.sent_size != Some(size) {
            self.send_size(size);
        }
    }

    /// A key in the grid. `Enter` in an ended or refused terminal starts a new one in the same
    /// tab (a refusal such as too many terminals may have passed). While
    /// the input method composes, every key is its own. Else a key that sends bytes of its
    /// own sends them, scrolls to the live screen and drops the selection; a key that types
    /// text is left to the input handler.
    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let over = matches!(
            self.state,
            TerminalState::Ended { .. } | TerminalState::Failed(_)
        );
        if over && keystroke.key == "enter" && self.kind != TerminalKind::Cli {
            self.terminal = None;
            self.notice = None;
            self.set_state(TerminalState::Starting, cx);
            self.start(cx);
            cx.stop_propagation();
            return;
        }
        if self.marked.is_some() {
            return;
        }
        let press = KeyPress {
            key: &keystroke.key,
            key_char: keystroke.key_char.as_deref(),
            ctrl: keystroke.modifiers.control,
            alt: keystroke.modifiers.alt,
            shift: keystroke.modifiers.shift,
            platform: keystroke.modifiers.platform,
            alt_side: if keystroke.modifiers.alt {
                crate::keys::alt_side()
            } else {
                None
            },
        };
        let os = if cfg!(target_os = "macos") {
            Os::MacOs(option_as_meta(
                self.services
                    .appearance
                    .read(cx)
                    .appearance_settings()
                    .option_as_meta,
            ))
        } else {
            Os::Other
        };
        if let Some(bytes) = encode_key(&press, self.screen.mode(), os) {
            self.typed(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// Sends what the person typed: the view goes back to the live screen and the selection
    /// goes.
    fn typed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.write(bytes);
        self.screen.scroll_to_bottom();
        self.screen.clear_selection();
        cx.notify();
    }

    /// The grid took or lost the keyboard: told to a program that asked.
    fn focus_changed(&mut self, focused: bool) {
        self.has_focus = focused;
        if let Some(report) = focus_report(focused, self.screen.mode()) {
            self.write(report);
        }
    }

    /// Scrolls the scrollback by a screen less one line: up when `up`.
    fn page(&mut self, up: bool, cx: &mut Context<Self>) {
        let rows = i32::from(self.screen.size().rows.saturating_sub(1).max(1));
        self.screen.scroll_lines(if up { -rows } else { rows });
        cx.notify();
    }

    /// The cursor's cell within the grid at `origin`.
    fn cursor_bounds(&self, origin: gpui_kit::Point<Pixels>) -> Option<Bounds<Pixels>> {
        let metrics = self.metrics?;
        let cursor = self.screen.cursor()?;
        Some(Bounds::new(
            gpui_kit::point(
                origin.x + metrics.width * f32::from(cursor.col),
                origin.y + metrics.height * f32::from(cursor.line),
            ),
            gpui_kit::size(metrics.width, metrics.height),
        ))
    }

    /// `Use here`: takes the terminal back from the other window.
    fn use_here(&mut self, cx: &mut Context<Self>) {
        if let Some(terminal) = self.terminal {
            self.reattach(terminal, cx);
        }
    }
}

/// The key that opens a link with a click: command on macOS, ctrl elsewhere.
fn link_key(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

fn term_button(button: MouseButton) -> Option<TermButton> {
    match button {
        MouseButton::Left => Some(TermButton::Left),
        MouseButton::Middle => Some(TermButton::Middle),
        MouseButton::Right => Some(TermButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

fn mouse_mods(modifiers: &Modifiers) -> MouseMods {
    MouseMods {
        shift: modifiers.shift,
        alt: modifiers.alt,
        ctrl: modifiers.control,
    }
}

/// The mouse, the clipboard and find.
impl TerminalView {
    /// The shown cell under `position`, column then line, clamped to the grid.
    fn cell_at(&self, position: gpui_kit::Point<Pixels>) -> Option<(u16, u16)> {
        let (bounds, metrics) = (self.grid_bounds?, self.metrics?);
        let size = self.screen.size();
        let cell = |offset: Pixels, side: Pixels, count: u16| {
            let index = (f32::from(offset) / f32::from(side)).floor().max(0.0);
            let last = f32::from(count.saturating_sub(1));
            // Clamped to the grid just above.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let index = index.min(last) as u16;
            index
        };
        Some((
            cell(position.x - bounds.origin.x, metrics.width, size.cols),
            cell(position.y - bounds.origin.y, metrics.height, size.rows),
        ))
    }

    /// The grid's place of shown cell `(col, line)`.
    fn grid_point(&self, (col, line): (u16, u16)) -> GridPoint {
        let offset = i32::try_from(self.screen.display_offset()).unwrap_or(i32::MAX);
        GridPoint {
            line: i32::from(line) - offset,
            col,
        }
    }

    /// Whether the program asked for the mouse and shift does not take it back.
    fn reports_mouse(&self, modifiers: &Modifiers) -> bool {
        self.screen.mode().intersects(TermMode::MOUSE_MODE) && !modifiers.shift
    }

    fn report(
        &mut self,
        button: TermButton,
        action: MouseAction,
        at: (u16, u16),
        modifiers: &Modifiers,
    ) {
        let mode = self.screen.mode();
        if let Some(bytes) = encode_mouse(button, action, at, mouse_mods(modifiers), mode) {
            match action {
                MouseAction::Drag | MouseAction::Move => self.write_quietly(bytes),
                MouseAction::Press | MouseAction::Release => self.write(bytes),
            }
        }
    }

    /// A press: a link opened with the link key held, a report the program asked for, else
    /// a selection: one click by cell, two by word, three by line.
    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(at) = self.cell_at(event.position) else {
            return;
        };
        // Only a web link ever opens: `link_at` gives no other. A click of the link key
        // anywhere else is an ordinary click (ctrl-click on Linux reaches a program).
        let link = (link_key(&event.modifiers) && event.button == MouseButton::Left)
            .then(|| self.screen.link_at(self.grid_point(at)))
            .flatten();
        if let Some(link) = link {
            tracing::debug!("a terminal link opened");
            cx.open_url(&link);
            self.link_clicked = true;
            return;
        }
        if self.reports_mouse(&event.modifiers) {
            if let Some(button) = term_button(event.button) {
                self.report(button, MouseAction::Press, at, &event.modifiers);
            }
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        let kind = match event.click_count {
            0 | 1 => SelectKind::Simple,
            2 => SelectKind::Word,
            _ => SelectKind::Line,
        };
        self.screen.select(self.grid_point(at), kind);
        self.selecting = true;
        cx.notify();
    }

    /// A move: reported as a drag or a motion when asked, else it extends a held selection;
    /// and a link under the pointer shows while the link key is held.
    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(at) = self.cell_at(event.position) else {
            return;
        };
        let hovered = link_key(&event.modifiers)
            .then(|| self.screen.link_span(self.grid_point(at)))
            .flatten()
            .map(|(target, cols)| HoveredLink {
                line: at.1,
                cols,
                target: target.into(),
            });
        if hovered != self.hovered_link {
            self.hovered_link = hovered;
            cx.notify();
        }
        if self.reports_mouse(&event.modifiers) {
            match event.pressed_button.and_then(term_button) {
                Some(button) => self.report(button, MouseAction::Drag, at, &event.modifiers),
                None => self.report(TermButton::Left, MouseAction::Move, at, &event.modifiers),
            }
            return;
        }
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            self.screen.extend_selection(self.grid_point(at));
            cx.notify();
        }
    }

    /// A release: reported when asked; a selection is kept, and copies nothing by itself.
    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        self.selecting = false;
        // The release of a link's click is the link's: no program heard its press.
        if std::mem::take(&mut self.link_clicked) {
            return;
        }
        let Some(at) = self.cell_at(event.position) else {
            return;
        };
        if self.reports_mouse(&event.modifiers) {
            if let Some(button) = term_button(event.button) {
                self.report(button, MouseAction::Release, at, &event.modifiers);
            }
        }
        cx.notify();
    }

    /// The wheel: reported when asked; else arrow keys in a full-screen program that wants
    /// them, else the scrollback scrolls. A line of the wheel is three lines; a pixel delta
    /// counts by the cell's height.
    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(metrics) = self.metrics else {
            return;
        };
        let turned = match event.delta {
            ScrollDelta::Lines(delta) => delta.y * WHEEL_LINES,
            ScrollDelta::Pixels(delta) => f32::from(delta.y) / f32::from(metrics.height),
        };
        let total = self.wheel_rest + turned;
        let whole = total.trunc();
        self.wheel_rest = total - whole;
        // A wheel turned up (a positive delta) goes up the scrollback: negative lines.
        #[allow(clippy::cast_possible_truncation)]
        let lines = (-whole).clamp(-10_000.0, 10_000.0) as i32;
        if lines == 0 {
            return;
        }
        if self.reports_mouse(&event.modifiers) {
            let at = self.cell_at(event.position).unwrap_or((0, 0));
            let button = if lines < 0 {
                TermButton::WheelUp
            } else {
                TermButton::WheelDown
            };
            let mode = self.screen.mode();
            let mods = mouse_mods(&event.modifiers);
            if let Some(report) = encode_mouse(button, MouseAction::Press, at, mods, mode) {
                let reports = report.repeat(usize::try_from(lines.unsigned_abs()).unwrap_or(0));
                self.wheel_out(reports, cx);
            }
            return;
        }
        match wheel_as_keys(lines, self.screen.mode()) {
            Some(keys) => self.wheel_out(keys, cx),
            None => {
                self.screen.scroll_lines(lines);
                cx.notify();
            }
        }
    }

    /// Keeps a wheel's reports or keys for the next frame, which sends all a frame gathered as
    /// one write, of at most a frame's bytes: a fast wheel never fills the shell's input.
    fn wheel_out(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let room = MAX_FRAME_BYTES.saturating_sub(self.wheel_out.len());
        self.wheel_out.extend(bytes.into_iter().take(room));
        cx.notify();
    }

    /// Sends what the wheel gathered since the last frame, as one write.
    fn send_wheel(&mut self) {
        let gathered = std::mem::take(&mut self.wheel_out);
        if !gathered.is_empty() {
            self.write_quietly(gathered);
        }
    }

    /// `Copy`: the selection to the clipboard; nothing without one.
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.screen.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// `Paste`: the clipboard's text, as the program asked for pastes, sent as one write; a
    /// paste longer than a frame is not sent, and the tab says so.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        // A clipboard over twice a frame is refused before it is copied again to be encoded:
        // only text made almost all of ESC bytes or line ends could shrink that far, and such a
        // paste is refused with the rest.
        let mode = self.screen.mode();
        let bytes = (text.len() <= 2 * MAX_FRAME_BYTES).then(|| paste_bytes(&text, mode));
        let Some(bytes) = bytes.filter(|bytes| bytes.len() <= MAX_FRAME_BYTES) else {
            tracing::info!(agent = %self.agent, "a paste too long for one frame was not sent");
            self.notice = Some(PASTE_TOO_LONG);
            cx.notify();
            return;
        };
        self.typed(bytes, cx);
    }

    /// `Find`: the find bar, its field focused.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            let input = find.input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let bar = FindBar::new(window, cx, |input: &Entity<InputState>, window, cx| {
            cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.find_typed(cx),
                    // `enter` and `shift-enter` go on to the find bar's own `FindNext` and
                    // `FindPrevious`.
                    InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
                },
            )
        });
        self.find = Some(bar);
        cx.notify();
    }

    /// The find bar's text changed: the matches are found again, and the first is shown.
    fn find_typed(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let text = find.text(cx);
        let count = self.screen.search(&text);
        let at = (count > 0).then(|| self.screen.next_match(true)).flatten();
        if let Some(find) = &mut self.find {
            find.count = count_text(at);
        }
        cx.notify();
    }

    /// The next match, or the one before.
    fn find_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        let at = self.screen.next_match(forward);
        if let Some(find) = &mut self.find {
            find.count = count_text(at);
        }
        cx.notify();
    }

    /// The find bar goes, its matches with it, and the keyboard goes back to the grid.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.screen.clear_search();
        self.focus.focus(window, cx);
        cx.notify();
    }
}

/// The parts the view draws.
impl TerminalView {
    /// The bar above the grid: the state's text or the notice, with `Use here` when taken over.
    fn bar(&self, muted: gpui_kit::Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        // A CLI's bar offers neither: its chat decides who holds it, and it opens no other.
        let cli = self.kind == TerminalKind::Cli;
        let taken = self.state == TerminalState::TakenOver && !cli;
        let text = self.bar_text();
        let next = self.next_slot(cx);
        let (agent, services) = (self.agent, self.services.clone());
        let plus = Button::new(NEW_TERMINAL_ID)
            .icon(IconName::Plus)
            .ghost()
            .xsmall()
            .disabled(next.is_none())
            .tooltip(if next.is_some() {
                NEW_TERMINAL
            } else {
                AT_MOST_FOUR
            });
        // The menu opens a shell or a sidekick in the lowest free slot; at four, the `+` is
        // disabled and opens no menu.
        let new = overlay::dropdown_menu(plus, move |menu, _, _| {
            let Some(slot) = next else {
                return menu;
            };
            let item = |id: &'static str, text: &'static str, kind: TerminalKind| {
                let services = services.clone();
                PopupMenuItem::element(move |_, _| Label::new(text).id(id)).on_click(
                    move |_, _, cx| {
                        let open = Action::OpenTerminal { agent, slot, kind };
                        ShellDispatcher::dispatch(&services, open, cx);
                    },
                )
            };
            menu.item(item(NEW_SHELL_ID, NEW_SHELL, TerminalKind::Shell))
                .item(item(NEW_SIDEKICK_ID, NEW_SIDEKICK, TerminalKind::Sidekick))
        });
        h_flex()
            .id(TERMINAL_BAR_ID)
            .test_support()
            .when_some(text.clone(), |bar, text| bar.aria_label(text))
            .flex_none()
            .w_full()
            .gap_2()
            .items_center()
            .px_3()
            .py_1()
            .text_sm()
            .text_color(muted)
            .child(div().flex_1().min_w_0().truncate().children(text))
            .when(taken, |bar| {
                bar.child(
                    Button::new(USE_HERE_ID)
                        .label(USE_HERE)
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.use_here(cx))),
                )
            })
            .when(!cli, |bar| bar.child(new))
    }

    /// The lowest slot of the agent's with no open tab, below the most an agent has.
    fn next_slot(&self, cx: &App) -> Option<u8> {
        let open = self.services.tabs.read(cx).tabs_of(self.agent);
        (0..MAX_TERMINALS_PER_AGENT)
            .filter_map(|slot| u8::try_from(slot).ok())
            .find(|slot| {
                !open.contains(&CenterTab::Terminal {
                    agent: self.agent,
                    slot: *slot,
                })
            })
    }

    /// The grid's canvas: it measures the grid as it is laid out, then paints the frame.
    fn grid_canvas(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let (entity, focus) = (cx.entity(), self.focus.clone());
        canvas(
            move |bounds, window, cx| {
                view.update(cx, |this, cx| {
                    this.measure(bounds, window, cx);
                    this.send_wheel();
                    let metrics = this.metrics?;
                    let focused = this.focus.is_focused(window);
                    let marked = this.marked.clone();
                    let link = this
                        .hovered_link
                        .as_ref()
                        .map(|link| (link.line, link.cols.clone()));
                    Some((
                        this.screen.frame(),
                        metrics,
                        this.palette,
                        focused,
                        (marked, link),
                    ))
                })
                .ok()
                .flatten()
            },
            move |bounds, painted, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                if let Some((frame, metrics, palette, focused, (marked, link))) = painted {
                    paint_frame(&frame, bounds, metrics, &palette, focused, window, cx);
                    if let Some((line, cols)) = link {
                        paint_link(line, cols, bounds, metrics, &palette, window);
                    }
                    if let Some(marked) = marked {
                        paint_marked(&frame, &marked, bounds, metrics, &palette, window, cx);
                    }
                }
            },
        )
        .size_full()
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let (surface, _) = region_paint(native, Region::Center, cx);
        let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
        let bar = self.bar(muted, cx);
        let grid = self.grid_canvas(cx);
        let find = self.find.as_ref().map(|find| {
            div()
                .key_context(FIND_CONTEXT)
                .on_action(cx.listener(|this, _: &FindNext, _, cx| this.find_next(true, cx)))
                .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.find_next(false, cx)))
                .on_action(
                    cx.listener(|this, _: &CloseFind, window, cx| this.close_find(window, cx)),
                )
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.close_find(window, cx)))
                .child(find.element())
        });
        let pointing = self.hovered_link.is_some();
        let down = |this: &mut Self,
                    event: &MouseDownEvent,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            this.mouse_down(event, window, cx);
        };
        let up = |this: &mut Self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.mouse_up(event, cx);
        };
        v_flex()
            .size_full()
            .bg(surface)
            .child(bar)
            .children(find)
            .child(
                div()
                    .id(terminal_grid_id(self.agent, self.slot))
                    .test_support()
                    .track_focus(&self.focus)
                    .key_context(KEY_CONTEXT)
                    .when(pointing, |grid| grid.cursor(CursorStyle::PointingHand))
                    .on_action(cx.listener(|this, _: &ScrollPageUp, _, cx| this.page(true, cx)))
                    .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| this.page(false, cx)))
                    .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy_selection(cx)))
                    .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
                    .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(window, cx)))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        this.key_down(event, cx);
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(down))
                    .on_mouse_down(MouseButton::Right, cx.listener(down))
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        this.mouse_move(event, cx);
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(up))
                    .on_mouse_up(MouseButton::Right, cx.listener(up))
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                        this.wheel(event, cx);
                    }))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // The text keeps off the tab's edges; the cells are measured inside.
                    .pl(TERMINAL_PADDING)
                    .pr(TERMINAL_PADDING)
                    .pt(TERMINAL_PADDING / 2.)
                    .child(
                        div()
                            .id(terminal_cells_id(self.agent, self.slot))
                            .test_support()
                            .size_full()
                            .child(grid),
                    ),
            )
    }
}

/// The name of `state` for the log.
fn state_name(state: &TerminalState) -> &'static str {
    match state {
        TerminalState::Starting => "starting",
        TerminalState::Live => "live",
        TerminalState::Reconnecting => "reconnecting",
        TerminalState::TakenOver => "taken over",
        TerminalState::Ended { .. } => "ended",
        TerminalState::Failed(_) => "failed",
    }
}

/// The Settings choice as the key encoder reads it.
fn option_as_meta(choice: helmsmith_theme::state::OptionAsMeta) -> OptionAsMeta {
    use helmsmith_theme::state::OptionAsMeta as Choice;
    match choice {
        Choice::Off => OptionAsMeta::Off,
        Choice::Left => OptionAsMeta::Left,
        Choice::Right => OptionAsMeta::Right,
        Choice::Both => OptionAsMeta::Both,
    }
}

/// The bytes an event carries, for the drain's limit.
fn event_bytes(event: &Result<TerminalEvent, PipeError>) -> usize {
    match event {
        Ok(TerminalEvent::Bytes(bytes)) => bytes.len(),
        _ => 0,
    }
}

fn wire_size(size: GridSize) -> TerminalSize {
    TerminalSize {
        cols: size.cols,
        rows: size.rows,
    }
}

/// Puts what a program copied on the clipboard: the primary selection when it named it, on
/// Linux.
fn copy(copied: Copied, cx: &mut App) {
    let item = ClipboardItem::new_string(copied.text);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if copied.primary {
        cx.write_to_primary(item);
        return;
    }
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    let _ = copied.primary;
    cx.write_to_clipboard(item);
}

/// The terminal's colours from the theme: the center's surface and text, `primary` for the
/// cursor and `selection`, and the light or dark 16.
pub fn palette(services: &ShellServices, cx: &App) -> Palette {
    let native = services.appearance.read(cx).native_theme();
    let (background, foreground) = region_paint(native, Region::Center, cx);
    // Read through the center's region, as every view reads a token.
    let cursor = region_token_paint(native, Region::Center, "primary", cx);
    let selection = region_token_paint(native, Region::Center, "selection", cx);
    let dark = native.is_none_or(|native| native.appearance == Appearance::Dark);
    let rgb = |color: gpui_kit::Hsla| {
        let rgba = color.to_rgb();
        let channel = |value: f32| {
            let value = (value * 255.0).round().clamp(0.0, 255.0);
            // In 0..=255 just above.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let channel = value as u8;
            channel
        };
        Rgb(channel(rgba.r), channel(rgba.g), channel(rgba.b))
    };
    Palette::for_theme(
        dark,
        rgb(foreground),
        rgb(background),
        rgb(cursor),
        rgb(selection),
    )
}

/// Makes `tab` the active tab: a press anywhere in the panel does it.
pub fn activate(services: &ShellServices, tab: CenterTab, cx: &mut App) {
    if services.tabs.read(cx).active_tab() == Some(tab) {
        return;
    }
    if let CenterTab::Terminal { agent, slot } = tab {
        let kind = services.tabs.read(cx).terminal_kind(tab);
        ShellDispatcher::dispatch(services, Action::OpenTerminal { agent, slot, kind }, cx);
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let marked: Vec<u16> = self.marked.as_ref()?.encode_utf16().collect();
        let end = range.end.min(marked.len());
        let start = range.start.min(end);
        *adjusted = Some(start..end);
        Some(String::from_utf16_lossy(&marked[start..end]))
    }

    /// An empty range at the end of the marked text.
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self
            .marked
            .as_ref()
            .map_or(0, |marked| marked.encode_utf16().count());
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.marked
            .as_ref()
            .map(|marked| 0..marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    /// Typed or committed text: sent, and the marked text dropped.
    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        if !text.is_empty() {
            self.typed(text.as_bytes().to_vec(), cx);
        }
        cx.notify();
    }

    /// Text the input method composes: kept and drawn, never sent.
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    /// The cursor's cell, so the candidate window sits at the cursor.
    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds(element_bounds.origin)
    }

    fn character_index_for_point(
        &mut self,
        _: gpui_kit::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod cli_tests {
    use helmsmith_protocol::terminal::TerminalKind;

    use super::{ended_text, refusal_text, CLI_NOT_OPEN, SIDEKICK_IN_CLI};

    #[test]
    fn the_sidekick_in_cli_refusal_has_its_sentence() {
        assert_eq!(
            refusal_text("sidekick_in_cli"),
            "A sidekick cannot open while this folder is in CLI mode."
        );
        assert_eq!(SIDEKICK_IN_CLI, refusal_text("sidekick_in_cli"));
        assert_eq!(refusal_text("cli_unavailable"), CLI_NOT_OPEN);
    }

    #[test]
    fn a_cli_s_end_says_nothing_of_its_own() {
        assert_eq!(ended_text(TerminalKind::Cli, Some(2)), "");
        assert!(ended_text(TerminalKind::Shell, None).contains("Press Enter"));
    }
}
