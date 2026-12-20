//! The bar above an agent's chat: the agent's marks, **Open pull request…** when a pull
//! request is offered, **Deliver changes** for a container agent, and what the last delivery
//! said.
//!
//! The bar is drawn for an agent only when that agent has a mark ([`agent_marks`]) or is
//! offered a pull request ([`pull_request_offered`]). The shell has one bar, and each chat
//! panel draws it for its own agent ([`AgentBar::element_for`]) above its chat, whose
//! rectangle starts under it. The offer starts and ends with a hosts read or the intents load,
//! so the bar observes both, and the panels redraw when it changes. `Open pull request…` reads
//! the draft (the shell's command timeout) and opens the
//! form; while a draft is read, `Deliver changes` of that agent is held, so no push lands
//! after the form has named the delivery. `Deliver changes` pushes the agent's branch and waits as long
//! as a push may take (`CONTAINER_COMMAND_TIMEOUT`). The answer is kept for this session by
//! agent, so the line, the compare page and the note about uncommitted changes stay while
//! the agent's tab is open; an agent the app did not deliver from shows its stored delivery
//! (no link, no note).
//!
//! For a sandboxed agent the bar also says its last turn's record: where a Docker Sandboxes
//! worktree agent's work is, the record's line, what followed the turn, and what the agent
//! was not given. The record's line opens the sheet of every record of the bar's own agent
//! ([`record_sheet`]), and so does the sheet's title in the line's place, when the bar holds a
//! record it draws no line for.
//!
//! The newest record is read when the agent's tab is shown in any group and was not read
//! since its last turn ended, so a turn that ended behind another tab is read when its tab
//! returns. There is one read at a time, the active tab's agent's first, and none while the
//! link is away. A record is drawn as the last turn's only while no turn ended since it was
//! read, the link has not gone away and no snapshot came since; after a turn ends, only a
//! record newer than the one read before is drawn. When a turn's record was not stored, the
//! bar can draw the record of a turn before it, or no record line.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::agent::{Agent, DeliverAnswer, Isolation};
use helmsmith_protocol::hosts::PullRequestDraft;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sandbox::SandboxRecordRow;

use crate::agent_rows_vm::{agent_marks, AgentMark};
use crate::deliver_vm::{
    can_deliver, delivery_vm, DeliveryVm, DELIVERING_LABEL, DELIVER_FAILED, DELIVER_LABEL,
    OPEN_COMPARE_LABEL, UNCOMMITTED_TEXT,
};
use crate::link::agents::AgentCommandsOf;
use crate::link::hosts::HostCommandsOf;
use crate::link::sandboxes::SandboxCommandsOf;
use crate::model::Connection;
use crate::pull_request_vm::{pull_request_offered, OPEN_PULL_REQUEST_LABEL, PULL_REQUEST_FAILED};
use crate::record_vm::{place_line, record_line, record_notes, SHEET_TITLE};
use crate::shell_state::agents::{view_reads, AgentsOf};
use crate::shell_state::hosts::HostsOf;
use crate::shell_state::{ConnectionEvent, ShellServices, WorkspaceAgentsEvent};
use crate::theme_adapter::{region_token_paint, Region};
use crate::view_models::{CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::agents::{notify_link_error_in_one_line, notify_unreachable};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::{pull_request_form, record_sheet};

/// Element id of the bar.
pub const AGENT_BAR_ID: &str = "agent-bar";
/// Element id of the Deliver button.
pub const DELIVER_ID: &str = "deliver-changes";
/// Element id of the line that says what was delivered.
pub const DELIVERED_LINE_ID: &str = "delivered-line";
/// Element id of the note about changes left behind.
pub const UNCOMMITTED_LINE_ID: &str = "uncommitted-line";
/// Element id of the compare page's button.
pub const OPEN_COMPARE_ID: &str = "open-compare-page";
/// Element id of `Open pull request…`.
pub const OPEN_PULL_REQUEST_ID: &str = "open-pull-request";
/// Element id of the line that says where a Docker Sandboxes worktree agent's work is.
pub const AGENT_BAR_PLACE_ID: &str = "agent-bar-place";
/// Element id of the line the agent's last turn's record gives it.
pub const AGENT_BAR_RECORD_LINE_ID: &str = "agent-bar-record-line";
/// Element id of the button that opens the agent's records when the bar holds one but draws no
/// line for its last turn.
pub const AGENT_BAR_RECORDS_ID: &str = "agent-bar-records";
/// Element id of what the tool said followed the last turn.
pub const AGENT_BAR_RECORD_SAID_ID: &str = "agent-bar-record-said";
/// Element id of what the last turn's agent was not given.
pub const AGENT_BAR_HELD_BACK_ID: &str = "agent-bar-held-back";

/// Element id of the `n`th sentence about a route the last turn's tool could not place.
pub fn agent_bar_unplaced_id(n: usize) -> ElementId {
    ElementId::Name(format!("agent-bar-unplaced-{n}").into())
}

/// Element id of `mark` in the bar.
pub fn agent_bar_mark_id(mark: AgentMark) -> ElementId {
    ElementId::Name(format!("agent-bar-mark-{}", mark.word()).into())
}

/// Whether a pull request is offered for `agent`: its repository's host, its intent and
/// whether the intents are loaded, as [`pull_request_offered`] reads them.
fn offer_of(services: &ShellServices, agent: &Agent, cx: &App) -> bool {
    let reads = view_reads(services);
    let intent = agent
        .intent_id
        .and_then(|id| reads.as_ref()?.intent(id, cx));
    let loaded = reads.is_some_and(|reads| reads.intents_loaded(cx));
    let hosts = services.hosts().read(cx);
    pull_request_offered(agent, hosts.host_of(agent.repo_id), intent, loaded)
}

/// `agent` when the bar is drawn for it (it has a mark, or a pull request is offered), with
/// whether one is offered.
pub(crate) fn bar_agent(
    services: &ShellServices,
    agent: AgentId,
    cx: &App,
) -> Option<(Agent, bool)> {
    let agent = services.agents().read(cx).agent(agent)?;
    let offered = offer_of(services, agent, cx);
    (offered || !agent_marks(agent).is_empty()).then(|| (agent.clone(), offered))
}

/// What the bar holds of a sandboxed agent's records.
struct KeptRecord {
    /// The newest row the last read that was answered found.
    row: Option<SandboxRecordRow>,
    /// How many of the agent's turns had ended when that read began.
    at: u64,
    /// No row up to this id is the last turn's: the newest row read before the agent's last
    /// turn ended. A first read has none.
    floor: Option<i64>,
    /// The link went away, a snapshot came, or a read failed since `row` was read.
    stale: bool,
    /// The last read failed: it is made again once the agents change or the link returns.
    failed: bool,
}

impl KeptRecord {
    /// The row drawn as the last turn's record of an agent that has ended `turns` turns: none
    /// while it is stale or a turn ended since it was read, and none that is not newer than
    /// the row before the last turn ended.
    fn drawn(&self, turns: u64) -> Option<&SandboxRecordRow> {
        if self.stale || self.at != turns {
            return None;
        }
        self.row
            .as_ref()
            .filter(|row| self.floor.is_none_or(|floor| row.id > floor))
    }

    /// Whether an agent that has ended `turns` turns is to be read again.
    fn wanted(&self, turns: u64) -> bool {
        !self.failed && (self.stale || self.at != turns)
    }
}

pub struct AgentBar {
    services: ShellServices,
    /// The Deliver in flight, keyed by its agent; the button is disabled while it runs.
    slot: CommandSlot<AgentId>,
    /// The draft being read, keyed by its agent.
    drafting: CommandSlot<AgentId>,
    /// The last answer of this session for each agent.
    answers: HashMap<AgentId, DeliverAnswer>,
    /// The read of a sandboxed agent's newest record, keyed by its agent and how many of its
    /// turns had ended when the read began.
    record_read: CommandSlot<(AgentId, u64)>,
    /// What each sandboxed agent's reads found.
    records: HashMap<AgentId, KeptRecord>,
    /// The agent of each group's shown tab, as the tabs' area last arranged them.
    shown: Vec<AgentId>,
    _subscriptions: Vec<Subscription>,
}

impl AgentBar {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![
            cx.observe(&services.agents(), |this, agents, cx| {
                // What a closed agent delivered is not kept: its id may come back.
                this.answers
                    .retain(|id, _| agents.read(cx).agent(*id).is_some());
                this.retry_records(cx);
            }),
            // The bar shows the active agent's records.
            cx.observe(&services.tabs, |this, _, cx| this.retry_records(cx)),
            // A snapshot may hold turns that ended while the link was away.
            cx.subscribe(
                &services.agents(),
                |this, _, event: &WorkspaceAgentsEvent, cx| {
                    if matches!(event, WorkspaceAgentsEvent::SnapshotApplied) {
                        this.records_stale();
                        this.sync_records(cx);
                        cx.notify();
                    }
                },
            ),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            // The offer of a pull request starts and ends with a hosts read or the intents
            // load, with no change of the agents.
            cx.observe(&services.hosts(), |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Dropped => this.link_dropped(cx),
                    // The link sends its snapshot before it says it is connected, so what
                    // the snapshot asked for is read now.
                    ConnectionEvent::Connected => this.retry_records(cx),
                },
            ),
        ];
        // The intents' load, through the intents the bar is given.
        if let Some(reads) = view_reads(&services) {
            subscriptions.push(reads.intents.observe(cx, |_, cx| cx.notify()));
        }
        Self {
            services,
            slot: CommandSlot::new(),
            drafting: CommandSlot::new(),
            answers: HashMap::new(),
            record_read: CommandSlot::new(),
            records: HashMap::new(),
            shown: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Takes `shown`, the agent of each group's shown tab, and reads those not read since
    /// their last turn ended.
    pub fn set_shown(&mut self, shown: Vec<AgentId>, cx: &mut Context<Self>) {
        if shown != self.shown {
            self.shown = shown;
            self.sync_records(cx);
        }
    }

    /// The link went away. A delivery's or a draft's answer may never come: the bar stops
    /// waiting and says so. A record's read is given up, and what was read is stale: turns may
    /// end while the link is away. Nothing is read until it returns.
    fn link_dropped(&mut self, cx: &mut Context<Self>) {
        self.slot.give_up();
        self.drafting.give_up();
        self.record_read.give_up();
        self.records_stale();
        cx.notify();
    }

    /// Makes again each record read that failed, with the rest that are wanted: once the
    /// agents change, and when the link returns.
    fn retry_records(&mut self, cx: &mut Context<Self>) {
        for kept in self.records.values_mut() {
            kept.failed = false;
        }
        self.sync_records(cx);
        cx.notify();
    }

    /// Marks every record read stale: none is drawn until its agent is read again.
    fn records_stale(&mut self) {
        for kept in self.records.values_mut() {
            kept.stale = true;
        }
    }

    /// Reads, one at a time, the newest record of each shown sandboxed agent not read since its
    /// last turn ended, or whose record read is stale: the active tab's agent first, then each
    /// group's shown one. An agent whose turn ended is read again: the daemon keeps the turn's
    /// record before it says the turn ended. A read in flight is never replaced; the next is
    /// chosen when it ends. Nothing is read while the link is away.
    fn sync_records(&mut self, cx: &mut Context<Self>) {
        let agents = self.services.agents().read(cx);
        self.records.retain(|id, _| agents.has_agent(*id));
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        if self.record_read.is_busy() || !connected {
            return;
        }
        let next = self
            .services
            .tabs
            .read(cx)
            .active_agent()
            .into_iter()
            .chain(self.shown.iter().copied())
            .filter_map(|id| agents.agent(id))
            .filter(|agent| agent.sandbox.is_some())
            .map(|agent| (agent.id, agents.turns_ended(agent.id)))
            .find(|(id, turns)| self.records.get(id).is_none_or(|kept| kept.wanted(*turns)));
        let Some((id, turns)) = next else {
            return;
        };
        let (read, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.sandbox_commands()
                    .map(|commands| commands.sandbox_records(id, 1)),
                conn.command_timeout(),
            )
        };
        // With no link nothing is read; the next change of the agents tries again.
        let Some(read) = read else {
            return;
        };
        self.record_read.spawn(
            |this| &mut this.record_read,
            (id, turns),
            timeout,
            read,
            cx,
            |this, (id, at), outcome, cx| this.finish_record_read(id, at, outcome, cx),
        );
    }

    /// Keeps the newest record of `id`, read when `at` of its turns had ended (none when it
    /// has none). An answer that comes after a turn ended is not kept, and the agent is read
    /// again. A failed read leaves no record drawn and is made again once the agents change or
    /// the link returns.
    fn finish_record_read(
        &mut self,
        id: AgentId,
        at: u64,
        outcome: CommandOutcome<Vec<SandboxRecordRow>>,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(rows) => self.record_answered(id, at, rows, cx),
            CommandOutcome::Error(e) => {
                tracing::debug!(error = %e.logged(), "sandbox record not read");
                self.record_failed(id, at);
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::debug!("the daemon did not answer a sandbox record's read in time");
                self.record_failed(id, at);
            }
        }
        self.sync_records(cx);
        cx.notify();
    }

    /// Keeps the newest of `rows`, read of `id` when `at` of its turns had ended, unless the
    /// agent closed or a turn ended since. An answer that comes once the link has gone away is
    /// taken as a failed read, made again when the link returns: turns may end unseen.
    fn record_answered(
        &mut self,
        id: AgentId,
        at: u64,
        rows: Vec<SandboxRecordRow>,
        cx: &Context<Self>,
    ) {
        let agents = self.services.agents().read(cx);
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        if !agents.has_agent(id) {
            tracing::debug!(agent = %id, "a sandbox record came after its agent closed");
        } else if agents.turns_ended(id) != at {
            tracing::debug!(agent = %id, "a turn ended while its sandbox record was read");
        } else if !connected {
            self.record_failed(id, at);
        } else {
            self.keep_record(id, at, rows.into_iter().next());
        }
    }

    /// Keeps `row`, the newest record of `id` read when `at` of its turns had ended. When a
    /// turn ended since the last row kept, that row and every one before it are an earlier
    /// turn's.
    fn keep_record(&mut self, id: AgentId, at: u64, row: Option<SandboxRecordRow>) {
        let floor = match self.records.get(&id) {
            Some(before) if before.at != at => {
                before.floor.max(before.row.as_ref().map(|row| row.id))
            }
            Some(before) => before.floor,
            None => None,
        };
        let kept = KeptRecord {
            row,
            at,
            floor,
            stale: false,
            failed: false,
        };
        self.records.insert(id, kept);
    }

    /// Notes that a read of `id`, begun when `at` of its turns had ended, failed: what was
    /// read before is no longer drawn.
    fn record_failed(&mut self, id: AgentId, at: u64) {
        let kept = self.records.entry(id).or_insert(KeptRecord {
            row: None,
            at,
            floor: None,
            stale: true,
            failed: true,
        });
        kept.stale = true;
        kept.failed = true;
    }

    /// Why a press of `Open pull request…` for `id` sends nothing, as a fixed word. The offer
    /// can end between the last frame and a press; the harness draws a frame before it
    /// delivers a press, so no test reaches this.
    fn press_refused(&self, id: AgentId, cx: &App) -> Option<&'static str> {
        let offered = self
            .services
            .agents()
            .read(cx)
            .agent(id)
            .is_some_and(|agent| offer_of(&self.services, agent, cx));
        if !offered {
            Some("not offered")
        } else if self.slot.key() == Some(&id) {
            Some("delivery running")
        } else {
            None
        }
    }

    /// Reads the draft of `id`'s pull request (the shell's command timeout) and opens its form.
    fn open_pull_request(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        if self.drafting.is_busy() {
            tracing::debug!(agent = %id, "a draft is already being read");
            return;
        }
        if let Some(why) = self.press_refused(id, cx) {
            tracing::debug!(agent = %id, why, "a pull request press was refused");
            return;
        }
        let (draft, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.host_commands()
                    .map(|commands| commands.agent_pull_request_draft(id)),
                conn.command_timeout(),
            )
        };
        let Some(draft) = draft else {
            notify_unreachable(PULL_REQUEST_FAILED, NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(agent = %id, "reading an agent's pull request draft");
        self.drafting.spawn_in(
            |this| &mut this.drafting,
            id,
            timeout,
            draft,
            window,
            cx,
            |this, id, outcome, window, cx| this.finish_draft(id, outcome, window, cx),
        );
    }

    fn finish_draft(
        &mut self,
        id: AgentId,
        outcome: CommandOutcome<PullRequestDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(draft) => {
                if self.services.agents().read(cx).agent(id).is_some() {
                    pull_request_form::open(self.services.clone(), draft, window, cx);
                } else {
                    tracing::debug!(agent = %id, "a draft came after its agent closed");
                }
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(agent = %id, error = %e.logged(), "cannot draft an agent's pull request");
                notify_link_error_in_one_line(
                    &self.services.chrome,
                    PULL_REQUEST_FAILED,
                    &e,
                    window,
                    cx,
                );
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(agent = %id, "the daemon did not answer a pull request draft in time");
                notify_unreachable(PULL_REQUEST_FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
        cx.notify();
    }

    /// Whether a press of `Deliver changes` for `id` may go on. Two presses can land before the
    /// next frame disables the button, and an agent can start a turn between its last frame and
    /// a press: both are checked again here. A draft of this agent being read holds the
    /// delivery back, so no push lands after the form has named it; the harness draws a frame
    /// before it delivers a press, so no test reaches that check.
    fn may_deliver(&self, id: AgentId, cx: &Context<Self>) -> bool {
        if self.slot.is_busy() {
            tracing::debug!(agent = %id, "a deliver is already in flight");
            return false;
        }
        if self.drafting.key() == Some(&id) {
            tracing::debug!(agent = %id, "a deliver was pressed while the agent's draft is read");
            return false;
        }
        let deliverable = self
            .services
            .agents()
            .read(cx)
            .agent(id)
            .is_some_and(can_deliver);
        if !deliverable {
            tracing::debug!(agent = %id, "an agent that cannot deliver now was pressed");
        }
        deliverable
    }

    /// Sends `Deliver changes` for `id` and waits for it: as long as a push may take, and no less
    /// than the shell's command timeout.
    fn deliver(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_deliver(id, cx) {
            return;
        }
        let (deliver, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.agent_commands()
                    .map(|commands| commands.deliver_agent(id)),
                CONTAINER_COMMAND_TIMEOUT.max(conn.command_timeout()),
            )
        };
        let Some(deliver) = deliver else {
            notify_unreachable(DELIVER_FAILED, NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(agent = %id, "delivering an agent");
        self.slot.spawn_in(
            |this| &mut this.slot,
            id,
            timeout,
            deliver,
            window,
            cx,
            |this, id, outcome, window, cx| this.finish_deliver(id, outcome, window, cx),
        );
    }

    fn finish_deliver(
        &mut self,
        id: AgentId,
        outcome: CommandOutcome<DeliverAnswer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(answer) => {
                tracing::debug!(agent = %id, uncommitted = answer.uncommitted, "agent delivered");
                self.answers.insert(id, answer);
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(agent = %id, error = %e.logged(), "cannot deliver an agent");
                notify_link_error_in_one_line(
                    &self.services.chrome,
                    DELIVER_FAILED,
                    &e,
                    window,
                    cx,
                );
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(agent = %id, "the daemon did not answer a deliver in time");
                notify_unreachable(DELIVER_FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
        cx.notify();
    }

    /// `Open pull request…`: off while any draft is read or a delivery of this agent runs
    /// (so the delivery the form names is not about to change), loading while its own draft
    /// is read.
    fn open_pull_request_button(&self, agent: &Agent, cx: &Context<Self>) -> Button {
        let id = agent.id;
        Button::new(OPEN_PULL_REQUEST_ID)
            .label(OPEN_PULL_REQUEST_LABEL)
            .outline()
            .small()
            .loading(self.drafting.key() == Some(&id))
            .disabled(self.drafting.is_busy() || self.slot.key() == Some(&id))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_pull_request(id, window, cx);
            }))
    }

    /// `Deliver changes`: every container agent shows it; it can be pressed while the agent is
    /// idle or done, nothing is in flight and no draft of this agent is read.
    fn deliver_button(&self, agent: &Agent, cx: &Context<Self>) -> Button {
        let delivering = self.slot.key() == Some(&agent.id);
        let id = agent.id;
        Button::new(DELIVER_ID)
            .label(if delivering {
                DELIVERING_LABEL
            } else {
                DELIVER_LABEL
            })
            .outline()
            .small()
            .loading(delivering)
            .disabled(
                self.slot.is_busy() || !can_deliver(agent) || self.drafting.key() == Some(&id),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.deliver(id, window, cx)))
    }

    /// The row of marks, `Open pull request…` when `offered`, and `Deliver changes` for a
    /// container agent.
    fn top_row(&self, agent: &Agent, offered: bool, cx: &Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .children(agent_marks(agent).into_iter().map(move |mark| {
                        div()
                            .id(agent_bar_mark_id(mark))
                            .test_support()
                            .px_1p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(border)
                            .child(Label::new(mark.label()).text_xs().text_color(muted))
                    })),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .when(offered, |this| {
                        this.child(self.open_pull_request_button(agent, cx))
                    })
                    .when(agent.isolation == Isolation::Container, |this| {
                        this.child(self.deliver_button(agent, cx))
                    }),
            )
    }

    /// What the bar says of a sandboxed agent, under the top row: where a Docker Sandboxes
    /// worktree agent's work is, then its last turn's record: the line, which opens the sheet
    /// of the agent's records, what followed the turn, what the agent was not given and each
    /// route its tool could not place. When the bar holds a record it draws no line for (the
    /// last turn kept none, or a read since failed), the sheet's title in the line's place opens
    /// the sheet; while a read is wanted, neither is drawn. `None` for an agent with no sandbox,
    /// and while there is nothing to say.
    fn record_lines(&self, agent: &Agent, cx: &Context<Self>) -> Option<impl IntoElement> {
        agent.sandbox?;
        let agents = self.services.agents().read(cx);
        let repo = agents.repos().iter().find(|repo| repo.id == agent.repo_id);
        let native = self.services.appearance.read(cx).native_theme();
        let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
        let line = |id: ElementId, text: String| muted_line(id, text, muted).into_any_element();
        let mut lines: Vec<AnyElement> = Vec::new();
        lines.extend(place_line(agent, repo).map(|text| line(AGENT_BAR_PLACE_ID.into(), text)));
        let turns = agents.turns_ended(agent.id);
        let kept = self.records.get(&agent.id);
        let drawn = kept.and_then(|kept| kept.drawn(turns));
        if drawn.is_none() && kept.is_some_and(|kept| kept.row.is_some() && !kept.wanted(turns)) {
            lines.push(Self::sheet_button(
                agent.id,
                AGENT_BAR_RECORDS_ID,
                SHEET_TITLE.to_owned(),
                muted,
                cx,
            ));
        }
        if let Some(record) = drawn {
            lines.push(Self::sheet_button(
                agent.id,
                AGENT_BAR_RECORD_LINE_ID,
                record_line(record),
                muted,
                cx,
            ));
            let notes = record_notes(record);
            lines.extend(
                notes
                    .said
                    .map(|text| line(AGENT_BAR_RECORD_SAID_ID.into(), text)),
            );
            lines.extend(
                notes
                    .held_back
                    .map(|text| line(AGENT_BAR_HELD_BACK_ID.into(), text)),
            );
            lines.extend(
                notes
                    .unplaced
                    .into_iter()
                    .enumerate()
                    .map(|(n, text)| line(agent_bar_unplaced_id(n), text)),
            );
        }
        if lines.is_empty() {
            return None;
        }
        Some(v_flex().w_full().gap_0p5().children(lines))
    }

    /// The line `id` that reads `text` (the record line, or the sheet's title in its place), in
    /// `color` and starting where the lines under it do: a button that opens the sheet of the
    /// records of `bars_own_agent`, the agent this bar is drawn for, in whichever group its
    /// panel is. The active tab's agent can be another, as when the button is pressed from the
    /// keyboard. A line wider than the panel is cut short; its name stays whole.
    fn sheet_button(
        bars_own_agent: AgentId,
        id: &'static str,
        text: String,
        color: Hsla,
        cx: &Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .min_w_0()
            .child(
                Button::new(id)
                    .child(
                        Label::new(text.clone())
                            .min_w_0()
                            .text_xs()
                            .text_color(color)
                            .truncate(),
                    )
                    .accessibility_label(text)
                    .ghost()
                    .xsmall()
                    .px_0()
                    .flex_shrink_1()
                    .min_w_0()
                    .text_color(color)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        record_sheet::open(this.services.clone(), bars_own_agent, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// What the last delivery said, under the top row.
    fn delivery_lines(&self, vm: DeliveryVm, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let DeliveryVm {
            line,
            compare,
            uncommitted,
        } = vm;
        v_flex()
            .w_full()
            .gap_0p5()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(DELIVERED_LINE_ID)
                            .test_support()
                            .min_w_0()
                            .child(Label::new(line).text_xs().text_color(muted)),
                    )
                    .when_some(compare, |this, url| {
                        this.child(
                            Button::new(OPEN_COMPARE_ID)
                                .label(OPEN_COMPARE_LABEL)
                                .ghost()
                                .small()
                                .on_click(move |_, _, cx| {
                                    tracing::debug!("opening a compare page");
                                    cx.open_url(&url);
                                }),
                        )
                    }),
            )
            .when(uncommitted, |this| {
                this.child(
                    div()
                        .id(UNCOMMITTED_LINE_ID)
                        .test_support()
                        .child(Label::new(UNCOMMITTED_TEXT).text_xs().text_color(muted)),
                )
            })
    }

    /// The bar for `agent`, or `None` when it is not drawn for that agent (no mark and no pull
    /// request offered, or an agent the agents domain does not hold). It only builds the
    /// element.
    pub fn element_for(
        &mut self,
        agent: AgentId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (agent, offered) = bar_agent(&self.services, agent, cx)?;
        let delivery = delivery_vm(&agent, self.answers.get(&agent.id));
        let bar = v_flex()
            .id(AGENT_BAR_ID)
            .test_support()
            .flex_none()
            .w_full()
            .gap_1()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(self.top_row(&agent, offered, cx))
            .when_some(self.record_lines(&agent, cx), |this, lines| {
                this.child(lines)
            })
            .when_some(delivery, |this, vm| this.child(self.delivery_lines(vm, cx)));
        Some(bar.into_any_element())
    }
}

/// One line of the bar under `id`, in `color`.
fn muted_line(id: ElementId, text: String, color: Hsla) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .min_w_0()
        .child(Label::new(text).text_xs().text_color(color))
}
