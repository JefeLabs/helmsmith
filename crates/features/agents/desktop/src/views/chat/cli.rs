//! An agent's CLI in its chat: the header's Chat | CLI toggle, the lock line every view that
//! does not hold the CLI shows, the line while an ended CLI's work is brought in, and the
//! drawing of the CLI in place of the transcript and the composer.
//!
//! The window that opened the CLI holds it ([`CliOwners`]): its chat tab of the agent draws
//! the CLI's terminal, and attaches again when the person comes back to it. Every other view
//! shows the transcript, and the lock line in the composer's place. Only when no window of
//! this app holds it is `Use here` offered.

use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, AppContext as _, ClickEvent, Context, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_terminals_desktop::link::TerminalCommandsOf as _;
use helmsmith_terminals_desktop::views::view::{TerminalState, TerminalView};

use super::{ChatView, Paint};
use crate::cli_owners::CliOwners;
use crate::cli_vm::{
    cli_toggle, lock_line, CliHold, CliSide, CliToggleVm, CHAT_SIDE, CLI_SIDE, IMPORTING,
    TRUST_HINT,
};
use crate::shell_state::agents::AgentsOf as _;

/// Element id of the toggle's Chat side.
pub const CHAT_CLI_TOGGLE_CHAT_ID: &str = "chat-cli-toggle-chat";
/// Element id of the toggle's CLI side.
pub const CHAT_CLI_TOGGLE_CLI_ID: &str = "chat-cli-toggle-cli";
/// Element id of the lock line.
pub const CHAT_CLI_LOCK_ID: &str = "chat-cli-lock";
/// Element id of `Use here`.
pub const CHAT_CLI_USE_HERE_ID: &str = "chat-cli-use-here";
/// Element id of the line while an ended CLI's work is brought in.
pub const CHAT_CLI_IMPORTING_ID: &str = "chat-cli-importing";
/// Element id of the hint above the CLI: Claude Code may ask in the terminal.
pub const CHAT_CLI_HINT_ID: &str = "chat-cli-hint";
/// Element id of the CLI drawn in the chat.
pub const CHAT_CLI_ID: &str = "chat-cli";

/// Element id of the `CLI` mark of the stored row `seq`, brought in from CLI.
pub fn cli_mark_id(seq: u64) -> ElementId {
    ("chat-cli-mark", seq).into()
}

/// How long after its open a CLI that ends by itself with a failure keeps its last screen in
/// view, so what it said can be read.
const FAILED_AT_ONCE: Duration = Duration::from_secs(10);

/// The CLI of one chat view.
#[derive(Default)]
pub(super) struct ChatCli {
    /// The CLI's terminal, drawn in this view while its window holds it.
    pub(super) view: Option<gpui_kit::Entity<TerminalView>>,
    /// The last refusal's sentence, shown on the toggle until the next press.
    pub(super) refused: Option<String>,
    /// Chat was pressed: the CLI ends, and its work is brought in.
    pub(super) closing: bool,
    pub(super) opened: Option<Instant>,
    pub(super) watch: Option<gpui_kit::Subscription>,
}

impl ChatView {
    /// Who holds the agent's CLI, as seen from this view's window.
    pub(super) fn cli_hold(&self, cx: &gpui_kit::App) -> CliHold {
        CliOwners::hold(self.agent, self.window, cx)
    }

    /// The toggle as the header draws it.
    pub(super) fn cli_toggle(&self, agent: &Agent, cx: &gpui_kit::App) -> CliToggleVm {
        cli_toggle(agent, self.cli_hold(cx), self.cli.refused.as_deref())
    }

    /// The agents domain changed: a CLI that ended is let go (one that failed at once keeps
    /// its last screen until Chat is pressed), and the holder's tab, made again, attaches to
    /// the CLI it holds.
    pub(super) fn follow_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = self.services.agents().read(cx).agent(self.agent).cloned() else {
            return;
        };
        match agent.in_cli {
            None => {
                self.cli.closing = false;
                if self.cli_hold(cx) == CliHold::Here {
                    CliOwners::release(self.agent, cx);
                }
                let failed_at_once = self.cli.view.as_ref().is_some_and(|view| {
                    matches!(view.read(cx).state(), TerminalState::Ended { code: Some(code) } if *code != 0)
                        && self
                            .cli
                            .opened
                            .is_some_and(|opened| opened.elapsed() < FAILED_AT_ONCE)
                });
                if !failed_at_once {
                    self.cli.view = None;
                    self.cli.watch = None;
                }
            }
            Some(terminal) => {
                if self.cli.view.is_none() && self.cli_hold(cx) == CliHold::Here {
                    self.attach_cli(terminal, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// The CLI side was pressed: a new CLI opens in this window, which holds it. A refusal
    /// keeps the chat and puts the daemon's sentence on the toggle.
    pub(super) fn press_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cli.refused = None;
        CliOwners::take(self.agent, self.window, cx);
        let (agent, services) = (self.agent, self.services.clone());
        let view = cx.new(|cx| TerminalView::new_cli(agent, None, services, window, cx));
        self.watch_cli(&view, cx);
        self.cli.view = Some(view);
        self.cli.opened = Some(Instant::now());
        cx.notify();
    }

    /// The Chat side was pressed by the holder: the CLI ends, and its work is brought into
    /// the chat. A CLI that already ended is let go at once.
    pub(super) fn press_chat(&mut self, cx: &mut Context<Self>) {
        let in_cli = self
            .services
            .agents()
            .read(cx)
            .agent(self.agent)
            .and_then(|agent| agent.in_cli);
        let Some(terminal) = in_cli else {
            self.cli.view = None;
            self.cli.watch = None;
            cx.notify();
            return;
        };
        self.cli.closing = true;
        let closing = self
            .services
            .connection
            .read(cx)
            .terminal_commands()
            .map(|commands| commands.close(self.agent, terminal));
        if let Some(closing) = closing {
            cx.spawn(async move |_, _| {
                let _ = closing.await;
            })
            .detach();
        }
        cx.notify();
    }

    /// `Use here`: no window of this app holds the CLI, so this one takes it.
    pub(super) fn use_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = self
            .services
            .agents()
            .read(cx)
            .agent(self.agent)
            .and_then(|agent| agent.in_cli)
        else {
            return;
        };
        if self.cli_hold(cx) != CliHold::Nobody {
            return;
        }
        CliOwners::take(self.agent, self.window, cx);
        self.attach_cli(terminal, window, cx);
        cx.notify();
    }

    fn attach_cli(
        &mut self,
        terminal: helmsmith_protocol::ids::TerminalId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (agent, services) = (self.agent, self.services.clone());
        let view = cx.new(|cx| TerminalView::new_cli(agent, Some(terminal), services, window, cx));
        self.watch_cli(&view, cx);
        self.cli.view = Some(view);
    }

    /// Follows the CLI's view: a refused open gives its sentence to the toggle and lets the
    /// view go.
    fn watch_cli(&mut self, view: &gpui_kit::Entity<TerminalView>, cx: &mut Context<Self>) {
        self.cli.watch = Some(cx.observe(view, |this, view, cx| {
            let refused = match view.read(cx).state() {
                TerminalState::Failed(text) => Some(
                    view.read(cx)
                        .refusal()
                        .map_or_else(|| (*text).to_owned(), str::to_owned),
                ),
                _ => None,
            };
            if let Some(sentence) = refused {
                this.cli.refused = Some(sentence);
                this.cli.view = None;
                this.cli.watch = None;
                CliOwners::release(this.agent, cx);
                cx.notify();
            }
        }));
    }

    /// The holder's CLI, in place of the transcript and the composer: the hint that Claude
    /// Code may ask in the terminal, its terminal, and the importing line while its end is
    /// brought in.
    pub(super) fn cli_body(&self, paint: &Paint) -> Option<AnyElement> {
        let view = self.cli.view.clone()?;
        Some(
            v_flex()
                .id(CHAT_CLI_ID)
                .test_support()
                .flex_1()
                .min_h_0()
                .w_full()
                .when(!self.cli.closing, |this| {
                    this.child(hint(paint.muted_foreground))
                })
                .child(div().flex_1().min_h_0().child(view))
                .when(self.cli.closing, |this| {
                    this.child(importing(paint.muted_foreground))
                })
                .into_any_element(),
        )
    }

    /// What stands in the composer's place while the agent is in CLI and this view does not
    /// hold it: the lock line, with `Use here` when no window holds it.
    pub(super) fn cli_lock(
        &self,
        agent: &Agent,
        cx: &mut Context<Self>,
        paint: &Paint,
    ) -> AnyElement {
        let nobody = self.cli_hold(cx) == CliHold::Nobody;
        h_flex()
            .flex_none()
            .w_full()
            .gap_2()
            .px_4()
            .py_3()
            .items_center()
            .child(
                Label::new(lock_line(&agent.name))
                    .id(CHAT_CLI_LOCK_ID)
                    .text_sm()
                    .text_color(paint.muted_foreground),
            )
            .when(nobody, |this| {
                this.child(
                    Button::new(CHAT_CLI_USE_HERE_ID)
                        .label(helmsmith_terminals_desktop::views::view::USE_HERE)
                        .small()
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.use_here(window, cx);
                        })),
                )
            })
            .into_any_element()
    }

    /// The toggle's two sides.
    pub(super) fn cli_toggle_element(
        &self,
        vm: &CliToggleVm,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tooltip = vm.tooltip.clone();
        let side = |id: &'static str, text: &'static str, on: bool, enabled: bool| {
            let button = Button::new(id).label(text).xsmall().disabled(!enabled);
            let button = if on { button.primary() } else { button.ghost() };
            match &tooltip {
                Some(tip) if !enabled || id == CHAT_CLI_TOGGLE_CLI_ID => {
                    button.tooltip(tip.clone())
                }
                _ => button,
            }
        };
        let chat = side(
            CHAT_CLI_TOGGLE_CHAT_ID,
            CHAT_SIDE,
            vm.side == CliSide::Chat,
            vm.chat_enabled,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if this.cli_hold(cx) == CliHold::Here {
                this.press_chat(cx);
            }
        }));
        let cli = side(
            CHAT_CLI_TOGGLE_CLI_ID,
            CLI_SIDE,
            vm.side == CliSide::Cli,
            vm.cli_enabled,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.press_cli(window, cx);
        }));
        h_flex()
            .flex_none()
            .gap_1()
            .child(chat)
            .child(cli)
            .into_any_element()
    }
}

/// The hint above an open CLI: Claude Code may ask, as it does in any terminal, to trust a
/// folder, and is answered there.
fn hint(color: gpui_kit::Hsla) -> impl IntoElement {
    h_flex().flex_none().w_full().px_4().py_1().child(
        Label::new(TRUST_HINT)
            .id(CHAT_CLI_HINT_ID)
            .text_xs()
            .text_color(color),
    )
}

/// The line while an ended CLI's work is brought into the chat.
pub(super) fn importing(color: gpui_kit::Hsla) -> impl IntoElement {
    h_flex().flex_none().w_full().px_4().py_3().child(
        Label::new(IMPORTING)
            .id(CHAT_CLI_IMPORTING_ID)
            .text_sm()
            .text_color(color),
    )
}

/// The CLI mark under a row brought in from CLI.
pub(super) fn cli_mark(seq: u64, color: gpui_kit::Hsla) -> AnyElement {
    Label::new(CLI_SIDE)
        .id(cli_mark_id(seq))
        .text_xs()
        .text_color(color)
        .into_any_element()
}
