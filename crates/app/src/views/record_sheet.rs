//! The sheet of a sandboxed agent's records, opened from the record line of the bar above the
//! agent's chat or, when the bar holds a record it draws no line for, the sheet's title in the
//! line's place, for that bar's own agent. It lists the records the daemon keeps of the agent,
//! newest first and at most 100, each a row named by when its turn ended and its own line, and
//! reads the chosen one whole: what its tool records, what followed the turn, what the agent
//! was not given and which routes were not placed, whether its entries were cut, the tool's
//! note, then its entries, with `Denied only`. Under a blocked Docker Sandboxes host it says
//! the command that allows the host, when one can be given, with `Copy`, which copies the
//! command alone. The newest record is chosen when the list comes.
//!
//! A record's entries, up to the daemon's 5,000, are built once, when its answer comes, and
//! only those in view are drawn. Their box is as tall as 45% of the window, whatever the number
//! of entries, so each entry is laid out at the box's own width; in a window too short for the
//! whole sheet, the box gives up what the rest of the sheet needs, so `Close` stays in the
//! dialog. The box, which holds the columns' captions too, takes the keyboard: Up, Down, Page
//! Up, Page Down, Home and End scroll it, so an entry out of view, and its `Copy`, can be
//! reached without a pointer; Tab alone moves only through the entries in view.
//!
//! One record is read at a time: a new choice replaces the read in flight. An answer is kept
//! with the record it was asked for and drawn only while that record is still the chosen one,
//! so a late answer never reads as another record's. A read waits at most the shell's command
//! timeout and is given up when the link goes away. A read that finds the link lost (it has no
//! connection, it stopped, or the request could not be made or ended early) is kept as the
//! link's absence too, never as a sentence. While the link is away, or such a read is kept,
//! the sheet says the link is away; what failed for that is read again when the link returns,
//! and a record whose read failed is read again when its row is pressed. A failure the daemon
//! or the time limit gave is said, and not read again when the link returns.
//!
//! `Close` has the focus when the sheet opens; Escape closes it too. When the control that has
//! the keyboard is no longer drawn (a row's press or a read hides the record, a filter change
//! or the wheel scrolls an entry's `Copy` away), the keyboard goes to the entries' box if it is
//! drawn, or else to the sheet itself, so Escape and Tab never stop working.
//!
//! The app's log holds how many rows a read found and a failure's code, never a record's text.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Selectable as _, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, list, px, AnyElement, App, AppContext as _, ClipboardItem, Context, ElementId,
    FocusHandle, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke,
    ListAlignment, ListOffset, ListState, ParentElement as _, Pixels, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sandbox::{SandboxRecord, SandboxRecordRow};

use crate::desktop_model::words::COPY_LABEL;
use crate::link::sandboxes::SandboxCommandsOf;
use crate::link::LinkError;
use crate::model::Connection;
use crate::record_vm::{
    record_entries, record_header, row_label, EntryVm, COLUMNS, DENIED_ONLY_LABEL, ENTRIES_LABEL,
    NO_RECORDS_TEXT, SHEET_TITLE, TRUNCATED_TEXT,
};
use crate::sheet_vm::CLOSE_LABEL;
use crate::shell_state::{ConnectionEvent, ShellServices};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::pane_heading;
use crate::views::run_sheet::SHEET_WIDTH;

/// The sheet's frame, drawn while the sheet is open.
pub const RECORD_SHEET_ID: &str = "record-sheet";
pub const RECORD_SHEET_TITLE_ID: &str = "record-sheet-title";
/// [`NO_RECORDS_TEXT`].
pub const RECORD_SHEET_EMPTY_ID: &str = "record-sheet-empty";
/// A failed read's sentence: the list's, or the chosen record's.
pub const RECORD_SHEET_ERROR_ID: &str = "record-sheet-error";
/// [`NOT_CONNECTED_TEXT`], drawn while the link is away or a read that found it lost is kept.
pub const RECORD_SHEET_OFFLINE_ID: &str = "record-sheet-offline";
/// What the chosen record's tool records.
pub const RECORD_SHEET_RECORDS_ID: &str = "record-sheet-records";
/// What the tool said followed the chosen record's turn.
pub const RECORD_SHEET_SAID_ID: &str = "record-sheet-said";
/// What the chosen record's agent was not given.
pub const RECORD_SHEET_HELD_BACK_ID: &str = "record-sheet-held-back";
/// [`TRUNCATED_TEXT`].
pub const RECORD_SHEET_TRUNCATED_ID: &str = "record-sheet-truncated";
/// The tool's note on the chosen record.
pub const RECORD_SHEET_NOTE_ID: &str = "record-sheet-note";
pub const DENIED_ONLY_ID: &str = "record-sheet-denied-only";
pub const RECORD_SHEET_CLOSE_ID: &str = "record-sheet-close";
const RECORD_SHEET_ROWS_ID: &str = "record-sheet-rows";
/// The box of the chosen record's entries.
pub const RECORD_SHEET_ENTRIES_ID: &str = "record-sheet-entries";

/// The most rows the sheet asks for: the daemon's most.
const MOST_ROWS: u32 = 100;
/// How tall the list of rows grows before it scrolls.
const ROWS_HEIGHT: f32 = 160.;
/// How far past the entries in view the entries are laid out.
const ENTRIES_OVERDRAW: f32 = 640.;
/// The entries' box's height, as a share of the window's.
const ENTRIES_SHARE: f32 = 0.45;
/// How far Up and Down scroll the entries.
const ENTRIES_STEP: f32 = 20.;

/// Record `id`'s row, a button named by its line.
pub fn record_row_id(id: i64) -> ElementId {
    ElementId::Name(format!("record-sheet-row-{id}").into())
}

/// The `n`th sentence about a route the chosen record's tool could not place.
pub fn record_unplaced_id(n: usize) -> ElementId {
    ElementId::Name(format!("record-sheet-unplaced-{n}").into())
}

/// The `n`th entry shown, its six values.
pub fn record_entry_id(n: usize) -> ElementId {
    ElementId::Name(format!("record-sheet-entry-{n}").into())
}

/// What the `n`th entry shown says of its blocked host.
pub fn record_blocked_id(n: usize) -> ElementId {
    ElementId::Name(format!("record-sheet-blocked-{n}").into())
}

/// `Copy` beside the `n`th entry's blocked sentence, when it gives a command.
pub fn record_blocked_copy_id(n: usize) -> ElementId {
    ElementId::Name(format!("record-sheet-blocked-copy-{n}").into())
}

/// Opens the sheet of `agent`'s records over the window: `agent` is the agent of the bar that
/// was pressed, which need not be the active tab's.
pub fn open(services: ShellServices, agent: AgentId, window: &mut Window, cx: &mut App) {
    tracing::debug!("a sandboxed agent's record sheet opens");
    let sheet = cx.new(|cx| RecordSheet::new(services, agent, window, cx));
    sheet.update(cx, |sheet, cx| sheet.read_rows(cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        if first_build.replace(false) {
            let close = sheet.read(cx).close_focus.clone();
            close.focus(window, cx);
        }
        let content = sheet.clone();
        dialog
            .width(px(SHEET_WIDTH))
            .close_button(false)
            // The sheet may be shorter than its content: its entries' box gives way.
            .content(move |body, _, _| body.min_h_0().child(content.clone()))
    });
}

#[cfg(feature = "test-support")]
thread_local! {
    static ENTRY_BUILDS: Cell<usize> = const { Cell::new(0) };
}

/// How many times this thread's record sheets built a record's entries. For tests.
#[cfg(feature = "test-support")]
pub fn entry_builds() -> usize {
    ENTRY_BUILDS.with(Cell::get)
}

/// Counts a build of a record's entries, for [`entry_builds`].
fn count_entry_build() {
    #[cfg(feature = "test-support")]
    ENTRY_BUILDS.with(|builds| builds.set(builds.get() + 1));
}

/// Why a read gave nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    /// The link was away, or the read found it lost: the offline line says so while this is
    /// kept or the link is away, and the read is made again when the link returns.
    Offline,
    /// The sentence said in the read's place.
    Said(String),
}

/// Whether `error` says the link was lost: it had no connection, it stopped, or the request
/// could not be made or ended before its whole answer came.
fn link_lost(error: &LinkError) -> bool {
    match error {
        LinkError::NotConnected | LinkError::Stopped => true,
        LinkError::Client(error) => error.is_connection_lost(),
    }
}

/// Why a read failed with `error`: the link's absence when it says the link was lost, else its
/// sentence. It is logged by code only.
fn failure_of(error: &LinkError) -> Failure {
    if link_lost(error) {
        tracing::debug!(error = %error.logged(), "a sandbox record read found the link lost");
        return Failure::Offline;
    }
    tracing::debug!(error = %error.logged(), "a sandbox record read failed");
    Failure::Said(shown_text(
        &command_error_text(error),
        MAX_SHOWN_MESSAGE_CHARS,
    ))
}

/// A read's answer, or why there is none; its failure is logged by code only.
fn answer_of<T>(outcome: CommandOutcome<T>) -> Result<T, Failure> {
    match outcome {
        CommandOutcome::Answered(answer) => Ok(answer),
        CommandOutcome::Error(e) => Err(failure_of(&e)),
        CommandOutcome::TimedOut => {
            tracing::debug!("the daemon did not answer a sandbox record read in time");
            Err(Failure::Said(DAEMON_SILENT_TEXT.to_owned()))
        }
        CommandOutcome::Disconnected => {
            tracing::debug!("a sandbox record read was given up: the link went away");
            Err(Failure::Offline)
        }
    }
}

/// What `failure` draws in its read's place: its sentence, or nothing for the link's absence,
/// which the offline line says.
fn failure_line(failure: &Failure, paint: &Paint) -> Option<AnyElement> {
    match failure {
        Failure::Offline => None,
        Failure::Said(text) => Some(line(RECORD_SHEET_ERROR_ID, text.clone(), paint.destructive)),
    }
}

/// `record` without its entries, as the record's view models read it.
fn row_of(record: &SandboxRecord) -> SandboxRecordRow {
    SandboxRecordRow {
        id: record.id,
        message_id: record.message_id,
        provider: record.provider,
        started_at: record.started_at,
        ended_at: record.ended_at,
        state: record.state,
        summary: record.summary.clone(),
    }
}

/// The colors the sheet paints with.
#[derive(Clone, Copy)]
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    destructive: Hsla,
    warn: Hsla,
    /// The entries' box's edge, and its ring while it has the keyboard.
    border: Hsla,
    ring: Hsla,
}

/// One line of the sheet under `id`, in `color`.
fn line(id: impl Into<ElementId>, text: impl Into<String>, color: Hsla) -> AnyElement {
    div()
        .id(id.into())
        .test_support()
        .w_full()
        .min_w_0()
        .child(Label::new(text.into()).text_xs().text_color(color))
        .into_any_element()
}

/// The columns' captions, over the entries.
fn captions(paint: &Paint) -> impl IntoElement {
    h_flex().w_full().gap_2().children(COLUMNS.map(|caption| {
        div()
            .flex_1()
            .min_w_0()
            .child(Label::new(caption).text_xs().text_color(paint.muted))
    }))
}

/// `Copy` of `command` beside the `n`th entry's blocked sentence.
fn copy_button(n: usize, command: String) -> Button {
    Button::new(record_blocked_copy_id(n))
        .label(COPY_LABEL)
        .ghost()
        .xsmall()
        .on_click(move |_, _, cx| {
            tracing::debug!("copying a command");
            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
        })
}

/// The `n`th entry shown: its six values, a denied one in the destructive color, and under a
/// blocked host its sentence, with `Copy` when it gives a command.
fn entry_element(n: usize, entry: &EntryVm, paint: &Paint) -> AnyElement {
    let color = if entry.denied {
        paint.destructive
    } else {
        paint.foreground
    };
    let values = [
        &entry.time,
        &entry.result,
        &entry.action,
        &entry.what,
        &entry.rule,
        &entry.reason,
    ]
    .map(Clone::clone);
    let blocked = entry.blocked.clone();
    let command = entry.command.clone();
    v_flex()
        .w_full()
        .min_w_0()
        .pb_1()
        .child(
            h_flex()
                .id(record_entry_id(n))
                .test_support()
                .w_full()
                .gap_2()
                .children(values.map(|value| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(value).text_xs().text_color(color))
                })),
        )
        .when_some(blocked, |this, sentence| {
            this.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(line(
                        record_blocked_id(n),
                        sentence,
                        color,
                    )))
                    .when_some(command, |this, command| this.child(copy_button(n, command))),
            )
        })
        .into_any_element()
}

/// The places in `entries` of the entries shown: all, or with `denied_only` the denied ones.
fn shown_entries(entries: &[EntryVm], denied_only: bool) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.denied || !denied_only)
        .map(|(n, _)| n)
        .collect()
}

/// A record read whole, ready to draw. Its head and its entries are built once, when its
/// answer comes, and only the entries in view are drawn.
struct ShownRecord {
    /// The head's lines, each with its id.
    head: Vec<(ElementId, String)>,
    /// Every entry, in the order kept.
    entries: Rc<Vec<EntryVm>>,
    /// The entries shown, by their place in `entries`.
    shown: Rc<Vec<usize>>,
    list: ListState,
}

impl ShownRecord {
    fn new(record: &SandboxRecord, denied_only: bool) -> Self {
        count_entry_build();
        let entries = record_entries(record.provider, &record.entries, false);
        let shown = shown_entries(&entries, denied_only);
        let list = ListState::new(shown.len(), ListAlignment::Top, px(ENTRIES_OVERDRAW));
        Self {
            head: head_lines(record),
            entries: Rc::new(entries),
            shown: Rc::new(shown),
            list,
        }
    }

    fn set_denied_only(&mut self, denied_only: bool) {
        self.shown = Rc::new(shown_entries(&self.entries, denied_only));
        self.list.reset(self.shown.len());
    }

    /// The captions and the entries shown, those in view drawn, in a box `height` tall, or
    /// less when the dialog has less room, its edge `edge`. The box's height never comes from
    /// the entries: the list lays each entry out at the box's width only once it has the box,
    /// so a height it measured would be of entries laid out on one line. The box takes the
    /// keyboard with `focus`, and `on_key` hears its keys.
    fn entries_element(
        &self,
        height: Pixels,
        paint: Paint,
        edge: Hsla,
        focus: &FocusHandle,
        on_key: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let entries = self.entries.clone();
        let shown = self.shown.clone();
        v_flex()
            .id(RECORD_SHEET_ENTRIES_ID)
            .test_support()
            .role(Role::List)
            .aria_label(ENTRIES_LABEL)
            .track_focus(focus)
            .on_key_down(on_key)
            .w_full()
            .min_w_0()
            .h(height)
            .p_1()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(edge)
            .child(captions(&paint))
            .child(
                list(self.list.clone(), move |n, _, _| {
                    match shown.get(n).and_then(|&place| entries.get(place)) {
                        Some(entry) => entry_element(n, entry, &paint),
                        None => div().into_any_element(),
                    }
                })
                .w_full()
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    /// Scrolls the entries by `keystroke`: a step with Up or Down, a view with Page Up or Page
    /// Down, to the first or the last with Home or End. Whether it was one of those keys.
    fn scroll_by_key(&self, keystroke: &Keystroke) -> bool {
        let held = &keystroke.modifiers;
        if held.platform || held.control || held.alt {
            return false;
        }
        let view = self.list.viewport_bounds().size.height;
        let page = (view - px(ENTRIES_STEP)).max(px(ENTRIES_STEP));
        match keystroke.key.as_str() {
            "down" => self.list.scroll_by(px(ENTRIES_STEP)),
            "up" => self.list.scroll_by(px(-ENTRIES_STEP)),
            "pagedown" => self.list.scroll_by(page),
            "pageup" => self.list.scroll_by(-page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to_end(),
            _ => return false,
        }
        true
    }
}

/// What the dialog draws.
struct RecordSheet {
    services: ShellServices,
    /// The agent of the bar that was pressed.
    agent: AgentId,
    /// The list's read and what it gave; `None` while it is out.
    rows_read: CommandSlot,
    rows: Option<Result<Vec<SandboxRecordRow>, Failure>>,
    /// The record chosen, by its id.
    chosen: Option<i64>,
    /// The read of a record, keyed by the record it was asked for.
    record_read: CommandSlot<i64>,
    /// The last record read's answer, with the record it was asked for: drawn only while that
    /// record is the chosen one.
    record: Option<(i64, Result<ShownRecord, Failure>)>,
    denied_only: bool,
    /// The entries' box's: it takes the keyboard, which scrolls it.
    entries_focus: FocusHandle,
    /// The sheet's own, not a tab stop: where the keyboard goes when the control that had it
    /// is no longer drawn and the entries' box is not drawn either.
    sheet_focus: FocusHandle,
    close_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl RecordSheet {
    fn new(
        services: ShellServices,
        agent: AgentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            // A focused control in the sheet stops being drawn: a row's press or a read hides
            // the record, a filter change or the wheel scrolls an entry's `Copy` away. The
            // keyboard then goes back to the closest of its holders still drawn, the entries'
            // box or the sheet, so Escape and Tab still work. The holder is found now, while
            // the loss is known, and given the keyboard once the frame is done: so the move
            // draws its own frame (the box's ring shows at once), and it wins over a listener
            // that moves the keyboard at once, as the shell's fallback, whichever hears the
            // loss first.
            cx.on_focus_lost(window, |this, window, cx| {
                let Some(target) = window.focus_lost_restore_target(cx) else {
                    return;
                };
                if target != this.entries_focus && target != this.sheet_focus {
                    return;
                }
                cx.defer_in(window, move |_, window, cx| {
                    tracing::debug!("the record sheet's focused control is gone; keeping the keyboard in the sheet");
                    target.focus(window, cx);
                });
            }),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    match event {
                        ConnectionEvent::Dropped => {
                            this.rows_read.give_up();
                            this.record_read.give_up();
                        }
                        ConnectionEvent::Connected => this.link_returned(cx),
                    }
                    cx.notify();
                },
            ),
        ];
        Self {
            services,
            agent,
            rows_read: CommandSlot::new(),
            rows: None,
            chosen: None,
            record_read: CommandSlot::new(),
            record: None,
            denied_only: false,
            entries_focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            close_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Whether the link is connected and can read sandbox records.
    fn linked(&self, cx: &App) -> bool {
        let conn = self.services.connection.read(cx);
        conn.connection() == Connection::Connected && conn.sandbox_commands().is_some()
    }

    /// The link's sandbox reads, while it is connected.
    fn connected<R>(
        &self,
        cx: &App,
        read: impl FnOnce(&dyn crate::link::SandboxCommands) -> R,
    ) -> (Option<R>, std::time::Duration) {
        let conn = self.services.connection.read(cx);
        let connected = conn.connection() == Connection::Connected;
        let commands = conn.sandbox_commands().filter(|_| connected);
        (commands.map(read), conn.command_timeout())
    }

    /// Whether a read is kept as the link's absence and drawn: the list's, or the chosen
    /// record's. The offline line is drawn then, even while the link still reads as connected.
    fn lost_kept(&self) -> bool {
        let rows = matches!(self.rows, Some(Err(Failure::Offline)));
        let record = matches!(
            &self.record,
            Some((id, Err(Failure::Offline))) if self.chosen == Some(*id)
        );
        rows || record
    }

    /// Reads again, once the link is back, what failed for the link's absence: the list, or
    /// else the chosen record. What is read again is no longer kept as that absence.
    fn link_returned(&mut self, cx: &mut Context<Self>) {
        if matches!(self.rows, Some(Err(Failure::Offline))) {
            self.rows = None;
            self.read_rows(cx);
            return;
        }
        if let (Some(chosen), Some((id, Err(Failure::Offline)))) = (self.chosen, &self.record) {
            if *id == chosen {
                self.record = None;
                self.read_record(chosen, cx);
            }
        }
    }

    /// Reads the agent's rows, newest first.
    fn read_rows(&mut self, cx: &mut Context<Self>) {
        let agent = self.agent;
        let (read, timeout) =
            self.connected(cx, |commands| commands.sandbox_records(agent, MOST_ROWS));
        let Some(read) = read else {
            self.rows = Some(Err(Failure::Offline));
            return;
        };
        self.rows_read.spawn(
            |this| &mut this.rows_read,
            (),
            timeout,
            read,
            cx,
            |this, (), outcome, cx| this.rows_read_ended(outcome, cx),
        );
    }

    /// Keeps the rows and chooses the newest.
    fn rows_read_ended(
        &mut self,
        outcome: CommandOutcome<Vec<SandboxRecordRow>>,
        cx: &mut Context<Self>,
    ) {
        let rows = answer_of(outcome);
        if let Ok(rows) = &rows {
            tracing::debug!(rows = rows.len(), "sandbox records read");
        }
        let newest = rows
            .as_ref()
            .ok()
            .and_then(|rows| rows.first())
            .map(|row| row.id);
        self.rows = Some(rows);
        if let Some(id) = newest {
            self.choose(id, cx);
        }
        cx.notify();
    }

    /// Chooses record `id` and reads it whole, in place of any record read in flight. The row
    /// already chosen is read again only when its read failed and none is out.
    fn choose(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.chosen == Some(id) {
            let failed = matches!(&self.record, Some((kept, Err(_))) if *kept == id);
            if !failed || self.record_read.is_busy() {
                return;
            }
            self.record = None;
        }
        self.chosen = Some(id);
        self.read_record(id, cx);
    }

    /// Reads record `id` whole, in place of any record read in flight.
    fn read_record(&mut self, id: i64, cx: &mut Context<Self>) {
        let agent = self.agent;
        let (read, timeout) = self.connected(cx, |commands| commands.sandbox_record(agent, id));
        let Some(read) = read else {
            self.record_read.cancel();
            self.record = Some((id, Err(Failure::Offline)));
            cx.notify();
            return;
        };
        self.record_read.spawn(
            |this| &mut this.record_read,
            id,
            timeout,
            read,
            cx,
            |this, id, outcome, cx| {
                let shown =
                    answer_of(outcome).map(|record| ShownRecord::new(&record, this.denied_only));
                this.record = Some((id, shown));
                cx.notify();
            },
        );
    }

    fn set_denied_only(&mut self, denied_only: bool, cx: &mut Context<Self>) {
        self.denied_only = denied_only;
        if let Some((_, Ok(shown))) = &mut self.record {
            shown.set_denied_only(denied_only);
        }
        cx.notify();
    }

    fn paint(&self, cx: &App) -> Paint {
        let native = self.services.appearance.read(cx).native_theme();
        Paint {
            foreground: token_paint(native, "popover-foreground", cx),
            muted: token_paint(native, "muted-foreground", cx),
            destructive: token_paint(native, "destructive", cx),
            warn: token_paint(native, "status-warn", cx),
            border: token_paint(native, "border", cx),
            ring: token_paint(native, "ring", cx),
        }
    }

    /// Each row, newest first, the chosen one marked.
    fn row_list(&self, rows: &[SandboxRecordRow], cx: &Context<Self>) -> AnyElement {
        let offset = *self.services.connection.read(cx).now().offset();
        v_flex()
            .id(RECORD_SHEET_ROWS_ID)
            .w_full()
            .max_h(px(ROWS_HEIGHT))
            // Only the entries' box gives way to a short window.
            .flex_shrink_0()
            .overflow_y_scroll()
            .children(rows.iter().map(|row| {
                let id = row.id;
                Button::new(record_row_id(id))
                    .label(row_label(row, offset))
                    .ghost()
                    .small()
                    .selected(self.chosen == Some(id))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(id, cx)))
            }))
            .into_any_element()
    }

    /// The chosen record whole, once its own answer came, its entries' box `entries_height`
    /// tall at most. The box takes the keyboard, ringed while it has it, and its keys scroll
    /// it: an entry out of view, and its `Copy`, are reached that way.
    fn chosen_record(
        &self,
        entries_height: Pixels,
        paint: &Paint,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (id, answer) = self.record.as_ref()?;
        if self.chosen != Some(*id) {
            return None;
        }
        let record = match answer {
            Ok(record) => record,
            Err(failure) => return failure_line(failure, paint),
        };
        let edge = if self.entries_focus.is_focused(window) {
            paint.ring
        } else {
            paint.border
        };
        let entries = record.entries_element(
            entries_height,
            *paint,
            edge,
            &self.entries_focus,
            cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.scroll_entries(&event.keystroke) {
                    // A key pressed on an entry's `Copy` may scroll it out of view, where it is
                    // not drawn: the box takes the keyboard, so it is never stranded.
                    this.entries_focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        );
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .min_h_0()
                .gap_1()
                .children(
                    record
                        .head
                        .iter()
                        .map(|(id, text)| line(id.clone(), text.clone(), paint.muted)),
                )
                .child(
                    Checkbox::new(DENIED_ONLY_ID)
                        .label(DENIED_ONLY_LABEL)
                        .small()
                        .checked(self.denied_only)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_denied_only(*checked, cx)
                        })),
                )
                .child(entries)
                .into_any_element(),
        )
    }

    /// Scrolls the chosen record's entries by `keystroke`; whether it was a key that scrolls.
    fn scroll_entries(&self, keystroke: &Keystroke) -> bool {
        match &self.record {
            Some((id, Ok(shown))) if self.chosen == Some(*id) => shown.scroll_by_key(keystroke),
            _ => false,
        }
    }

    /// Under the title: the list's failure, its emptiness, or the rows and the chosen record.
    fn body(
        &self,
        entries_height: Pixels,
        paint: &Paint,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        match &self.rows {
            None => Vec::new(),
            Some(Err(failure)) => failure_line(failure, paint).into_iter().collect(),
            Some(Ok(rows)) if rows.is_empty() => {
                vec![line(RECORD_SHEET_EMPTY_ID, NO_RECORDS_TEXT, paint.muted)]
            }
            Some(Ok(rows)) => {
                let mut body = vec![self.row_list(rows, cx)];
                body.extend(self.chosen_record(entries_height, paint, window, cx));
                body
            }
        }
    }
}

/// The head of `record`, each line with its id: what its tool records, what followed the turn,
/// what was held back and not placed, whether its entries were cut, and the tool's note.
fn head_lines(record: &SandboxRecord) -> Vec<(ElementId, String)> {
    let head = record_header(&row_of(record));
    let mut lines: Vec<(ElementId, String)> =
        vec![(RECORD_SHEET_RECORDS_ID.into(), head.records.to_owned())];
    lines.extend(
        head.notes
            .said
            .map(|text| (RECORD_SHEET_SAID_ID.into(), text)),
    );
    lines.extend(
        head.notes
            .held_back
            .map(|text| (RECORD_SHEET_HELD_BACK_ID.into(), text)),
    );
    lines.extend(
        head.notes
            .unplaced
            .into_iter()
            .enumerate()
            .map(|(n, text)| (record_unplaced_id(n), text)),
    );
    if head.truncated {
        lines.push((RECORD_SHEET_TRUNCATED_ID.into(), TRUNCATED_TEXT.to_owned()));
    }
    lines.extend(head.note.map(|text| (RECORD_SHEET_NOTE_ID.into(), text)));
    lines
}

impl Render for RecordSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = self.paint(cx);
        let entries_height = window.viewport_size().height * ENTRIES_SHARE;
        let close = Button::new(RECORD_SHEET_CLOSE_ID)
            .label(CLOSE_LABEL)
            .outline()
            .track_focus(&self.close_focus)
            .on_click(cx.listener(|_, _, window, cx| window.close_dialog(cx)));
        v_flex()
            .id(RECORD_SHEET_ID)
            .test_support()
            .track_focus(&self.sheet_focus)
            // The keyboard can land here when a focused control goes: named, so assistive
            // tools say the sheet rather than the whole window.
            .role(Role::Group)
            .aria_label(SHEET_TITLE)
            .w_full()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .child(
                pane_heading(RECORD_SHEET_TITLE_ID, SHEET_TITLE, paint.foreground)
                    .w_full()
                    .min_w_0(),
            )
            .when(!self.linked(cx) || self.lost_kept(), |sheet| {
                sheet.child(line(
                    RECORD_SHEET_OFFLINE_ID,
                    NOT_CONNECTED_TEXT,
                    paint.warn,
                ))
            })
            .children(self.body(entries_height, &paint, window, cx))
            .child(h_flex().w_full().justify_end().child(close))
    }
}
