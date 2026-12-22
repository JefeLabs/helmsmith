//! The Changed files panel: what the active agent's working copies change since they left
//! their base, read from the agent's daemon while the panel is shown. Each working copy of an
//! agent with a set has its own section, in the set's order: a heading that names the copy
//! and its base, then its rows or the one line that says why it has none. An agent with no
//! set draws its one copy's list with no heading.
//!
//! The panel reads the list when [`ReadWatch`] says so (shown on an agent, on another agent,
//! at the end of the agent's turn, or each time the app connects to the daemon again) and
//! when `↻` is pressed: one read of the changes each time. Each read carries the agent and
//! its round (a generation, moved on by each read and when the panel stops reading); an
//! answer of another agent or an earlier round is dropped, so a late answer (one that fails
//! after the connection came back, say) never replaces what is drawn. A click on a file
//! selects it and opens its diff in a document tab. The log holds counts and codes only:
//! never a path, a working copy's name, a branch or an id.

use std::collections::HashMap;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, Div, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window,
};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, DocumentRef,
};
use helmsmith_protocol::ids::AgentId;

use super::{drawn_agent, follow_on, panel, refresh_button, seen, Follows, FrameIds, RowPaint};
use super::{
    CHANGED_FILES_BAR_ID, CHANGED_FILES_COPY_ID, CHANGED_FILES_COPY_NOTE_ID,
    CHANGED_FILES_REFRESH_ID, CHANGED_FILES_SENTENCE_ID, CHANGED_FILES_TITLE_ID,
};
use crate::agent_tools_vm::{
    against_line, change_counts, change_mark, changed_files_title, changes_count, changes_view,
    copy_heading, copy_note, AgentTool, ChangesView, ReadCue, ReadWatch, CHANGES_CUT, NO_CHANGES,
    READ_FAILED,
};
use crate::link::LinkError;
use crate::model::Action;
use crate::shell::CHANGED_FILES_PANEL;
use crate::shell_state::{ShellDispatcher, ShellServices};

const IDS: FrameIds = FrameIds {
    title: CHANGED_FILES_TITLE_ID,
    bar: CHANGED_FILES_BAR_ID,
    sentence: CHANGED_FILES_SENTENCE_ID,
};
use crate::link::agent_tools::AgentToolCommandsOf;
use crate::shell_state::agents::AgentsOf;

/// Element id of the list of changed files, which scrolls.
const LIST_ID: &str = "changed-files-list";
/// Element id prefix of the list's rows, each `(CHANGED_FILES_ROW, its index)`, numbered
/// across the whole panel.
const CHANGED_FILES_ROW: &str = "changed-files-row";
/// The width of a row's mark, so the paths line up.
const MARK_WIDTH: f32 = 12.;

/// One read of the changes in flight: what its answer must match to be kept.
#[derive(Debug, Clone, Copy)]
struct Read {
    /// Its own number, which keys its task.
    id: u64,
    generation: u64,
    agent: AgentId,
}

/// What the panel holds of the agent's changes.
enum Held {
    Read(AgentChanges),
    Failed,
}

/// The Changed files panel in the right dock.
pub struct ChangedFilesPanel {
    services: ShellServices,
    focus: FocusHandle,
    watch: ReadWatch,
    /// The agent the list is of.
    agent: Option<AgentId>,
    /// The round of reads whose answers are taken.
    generation: u64,
    /// The last answer taken; nothing before the first.
    held: Option<Held>,
    /// The file last clicked, by its working copy's name, its path and how it changed: a
    /// path can be changed in two copies, or deleted and added at once in one.
    selected: Option<(String, String, ChangeStatus)>,
    /// The reads in flight, by their own numbers.
    reads: HashMap<u64, Task<()>>,
    next_read: u64,
    _subscriptions: Vec<Subscription>,
}

impl ChangedFilesPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = follow_on(&services, cx);
        Self {
            services,
            focus: cx.focus_handle(),
            watch: ReadWatch::default(),
            agent: None,
            generation: 0,
            held: None,
            selected: None,
            reads: HashMap::new(),
            next_read: 0,
            _subscriptions: subscriptions,
        }
    }

    /// Starts a new round: reads the agent's changes. The list held stays drawn until the
    /// answer.
    fn read(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let Some(agent) = self.agent else {
            return;
        };
        let commands = self.services.connection.read(cx).agent_tool_commands();
        let Some(answer) = commands.map(|commands| commands.changes(agent)) else {
            tracing::warn!("cannot read the agent's changes: not connected");
            self.held = Some(Held::Failed);
            return;
        };
        self.next_read += 1;
        let read = Read {
            id: self.next_read,
            generation: self.generation,
            agent,
        };
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.finish(read, answer, cx));
        });
        self.reads.insert(read.id, task);
    }

    /// `↻`: the changes again, keeping what is drawn until the answer.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        tracing::debug!("the agent's changes read again");
        self.read(cx);
        cx.notify();
    }

    /// Takes `read`'s answer, unless it is of another agent or an earlier round.
    fn finish(
        &mut self,
        read: Read,
        answer: Result<AgentChanges, LinkError>,
        cx: &mut Context<Self>,
    ) {
        self.reads.remove(&read.id);
        if read.generation != self.generation || Some(read.agent) != self.agent {
            tracing::debug!("an earlier read of the agent's changes was dropped");
            return;
        }
        match answer {
            Ok(answer) => self.keep(answer),
            Err(e) => self.fail(&e),
        }
        cx.notify();
    }

    /// Holds `answer` as the agent's changes. The log has its counts alone: the copies, the
    /// files drawn, and the copies cut, read past their time, gone or unreadable.
    fn keep(&mut self, answer: AgentChanges) {
        let copies = answer.copies.len();
        let files = changes_count(&answer);
        let count =
            |which: fn(&CopyChanges) -> bool| answer.copies.iter().filter(|c| which(c)).count();
        let truncated = count(|copy| copy.truncated);
        let timed_out = count(|copy| copy.state == CopyState::TimedOut);
        let gone = count(|copy| copy.state == CopyState::Gone);
        let unreadable = count(|copy| copy.state == CopyState::Unreadable);
        tracing::debug!(
            copies,
            files,
            truncated,
            timed_out,
            gone,
            unreadable,
            "agent changes read"
        );
        self.held = Some(Held::Read(answer));
    }

    /// The read failed with `error`: the panel says so, whatever the reason.
    fn fail(&mut self, error: &LinkError) {
        tracing::warn!(error = %error.logged(), "cannot read the agent's changes");
        self.held = Some(Held::Failed);
    }

    /// A click on the row of `file` in the working copy `copy`: it is selected, and its diff
    /// opens in a document tab of its own (a renamed file's with its old path).
    fn click(&mut self, copy: String, file: &ChangedFile, cx: &mut Context<Self>) {
        self.selected = Some((copy.clone(), file.path.clone(), file.status));
        if let Some(agent) = self.agent {
            let document = DocumentRef::Diff {
                copy,
                path: file.path.clone(),
                from: file.from.clone(),
            };
            let open = Action::OpenDocument { agent, document };
            ShellDispatcher::dispatch(&self.services, open, cx);
        }
        cx.notify();
    }

    /// What is drawn of what the panel holds: only while Changed files applies to the active
    /// agent and the list is of it.
    fn shown(&self, cx: &App) -> Option<&Held> {
        let agent = drawn_agent(AgentTool::ChangedFiles, &self.services, cx);
        if agent.is_none() || agent != self.agent {
            return None;
        }
        self.held.as_ref()
    }

    /// Whether the agent the list is of has a set; `false` once the app no longer holds it.
    fn has_set(&self, cx: &App) -> bool {
        let agents = self.services.agents().read(cx);
        self.agent
            .and_then(|agent| agents.agent(agent))
            .is_some_and(|agent| agent.has_set)
    }

    /// Below the header: what [`changes_view`] makes of the answer held, or the one line
    /// that says the read failed.
    fn body(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let paint = RowPaint::new(&self.services, cx);
        let answer = match self.shown(cx) {
            None => return Vec::new(),
            Some(Held::Failed) => return vec![note(READ_FAILED, paint.muted)],
            Some(Held::Read(answer)) => answer,
        };
        match changes_view(answer, self.has_set(cx)) {
            ChangesView::Line(text) => vec![note(text, paint.muted)],
            ChangesView::One(copy) => self.one(copy, &paint, cx),
            ChangesView::Sections(copies) => vec![self.sections(copies, &paint, cx)],
        }
    }

    /// An agent with no set: the base its one copy's changes are counted against, then its
    /// rows and the line that says the list was cut, or [`NO_CHANGES`].
    fn one(&self, copy: &CopyChanges, paint: &RowPaint, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut parts: Vec<AnyElement> = copy
            .base
            .as_deref()
            .map(|base| note(against_line(base), paint.muted))
            .into_iter()
            .collect();
        if copy.files.is_empty() {
            parts.push(note(NO_CHANGES, paint.muted));
            return parts;
        }
        let rows = self.rows(copy, 0, paint, cx);
        parts.push(list().children(rows).into_any_element());
        parts
    }

    /// An agent with a set: a section per copy, in the answer's order, in one list that
    /// scrolls. The rows are numbered across the sections.
    fn sections(&self, copies: &[CopyChanges], paint: &RowPaint, cx: &Context<Self>) -> AnyElement {
        let mut sections = Vec::with_capacity(copies.len());
        let mut first_row = 0;
        for (i, copy) in copies.iter().enumerate() {
            sections.push(self.section(i, copy, first_row, paint, cx));
            if copy_note(copy).is_none() {
                first_row += copy.files.len();
            }
        }
        list().children(sections).into_any_element()
    }

    /// Copy `i`'s section: its heading, then the one line that says why it has no rows, or
    /// its rows numbered from `first_row`.
    fn section(
        &self,
        i: usize,
        copy: &CopyChanges,
        first_row: usize,
        paint: &RowPaint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let heading = SharedString::from(copy_heading(&copy.name, copy.base.as_deref()));
        let body = match copy_note(copy) {
            Some(text) => vec![copy_line(i, text, paint.muted)],
            None => self.rows(copy, first_row, paint, cx),
        };
        let hover = heading.clone();
        v_flex()
            .flex_none()
            .w_full()
            .when(i > 0, |section| section.mt_2())
            .child(
                div()
                    .id((CHANGED_FILES_COPY_ID, i))
                    // A node needs an id and a role to reach assistive technology.
                    .role(Role::Heading)
                    .test_support()
                    .aria_label(heading.clone())
                    // A long name cuts the base off the line: the hover shows it whole.
                    .tooltip(move |window, cx| {
                        let hover = hover.clone();
                        Tooltip::element(move |_, _| Label::new(hover.clone())).build(window, cx)
                    })
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_0p5()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(plain(heading)),
            )
            .children(body)
            .into_any_element()
    }

    /// `copy`'s rows, numbered from `first_row`, then the line that says its list was cut.
    fn rows(
        &self,
        copy: &CopyChanges,
        first_row: usize,
        paint: &RowPaint,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = copy
            .files
            .iter()
            .enumerate()
            .map(|(ix, file)| self.row(first_row + ix, &copy.name, file, paint, cx))
            .collect();
        if copy.truncated {
            rows.push(note(CHANGES_CUT, paint.muted));
        }
        rows
    }

    /// Row `ix`: `file`'s mark, its path and its counts; a renamed file's old path is its
    /// hover text. `file` is of the working copy named `copy`.
    fn row(
        &self,
        ix: usize,
        copy: &str,
        file: &ChangedFile,
        paint: &RowPaint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let selected = self.selected.as_ref().is_some_and(|(name, path, status)| {
            name == copy && *path == file.path && *status == file.status
        });
        let (copy, clicked) = (copy.to_owned(), file.clone());
        let row = h_flex()
            .id((CHANGED_FILES_ROW, ix))
            .role(Role::ListItem)
            .test_support()
            .aria_label(file.path.clone())
            .aria_selected(selected)
            .flex_none()
            .w_full()
            .gap_2()
            .items_center()
            .py_0p5()
            .px_3();
        paint
            .row(row, selected)
            .when_some(file.from.clone(), |row, from| {
                let from = SharedString::from(from);
                row.aria_description(from.clone())
                    .tooltip(move |window, cx| {
                        let from = from.clone();
                        Tooltip::element(move |_, _| Label::new(from.clone())).build(window, cx)
                    })
            })
            .on_click(cx.listener(move |this, _, _, cx| this.click(copy.clone(), &clicked, cx)))
            .child(
                div()
                    .flex_none()
                    .w(px(MARK_WIDTH))
                    .text_sm()
                    .text_color(paint.muted)
                    .child(Label::new(change_mark(file.status))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(Label::new(file.path.clone())),
            )
            .children(change_counts(file).map(|counts| {
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(paint.muted)
                    .child(Label::new(counts))
            }))
            .into_any_element()
    }
}

impl Follows for ChangedFilesPanel {
    fn follow(&mut self, cx: &mut Context<Self>) {
        let seen = seen(AgentTool::ChangedFiles, &self.services, cx);
        match self.watch.next(seen) {
            ReadCue::Nothing => {}
            ReadCue::Read { cleared } => {
                if cleared {
                    self.agent = seen.agent;
                    self.held = None;
                    self.selected = None;
                }
                self.read(cx);
            }
            ReadCue::Drop => {
                self.generation += 1;
                self.reads.clear();
            }
        }
        cx.notify();
    }
}

/// The list of changed files, which scrolls.
fn list() -> Stateful<Div> {
    v_flex()
        .id(LIST_ID)
        .role(Role::List)
        .flex_1()
        .min_h_0()
        .w_full()
        .pb_2()
        .overflow_y_scroll()
}

/// A line of the panel's own: `text`, in `colour`.
fn note(text: impl Into<SharedString>, colour: Hsla) -> AnyElement {
    div()
        .flex_none()
        .w_full()
        .px_3()
        .pb_2()
        .text_sm()
        .text_color(colour)
        .child(Label::new(text.into()))
        .into_any_element()
}

/// The one line under copy `i`'s heading: `text`, in `colour`, named by it.
fn copy_line(i: usize, text: &str, colour: Hsla) -> AnyElement {
    let text = SharedString::from(text.to_owned());
    div()
        .id((CHANGED_FILES_COPY_NOTE_ID, i))
        .role(Role::Label)
        .test_support()
        .aria_label(text.clone())
        .flex_none()
        .w_full()
        .px_3()
        .pb_2()
        .text_sm()
        .text_color(colour)
        .child(plain(text))
        .into_any_element()
}

/// `text` as plain text, which is not in the accessibility tree: the node around it is named
/// by it, so a screen reader reads it once. Its box is recorded for the tests' text queries,
/// as a kit `Label` records its own.
fn plain(text: SharedString) -> impl IntoElement {
    div().child(text.clone()).test_text(text)
}

agent_tool_panel!(
    ChangedFilesPanel,
    AgentTool::ChangedFiles,
    CHANGED_FILES_PANEL
);

impl Render for ChangedFilesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let refresh = refresh_button(CHANGED_FILES_REFRESH_ID)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let count = match self.shown(cx) {
            Some(Held::Read(answer)) => Some(changes_count(answer)),
            _ => None,
        };
        let body = self.body(cx);
        panel(
            CHANGED_FILES_PANEL,
            &self.focus,
            AgentTool::ChangedFiles,
            (&IDS, changed_files_title(count).into()),
            Some(refresh),
            &self.services,
            cx,
        )
        .children(body)
    }
}
