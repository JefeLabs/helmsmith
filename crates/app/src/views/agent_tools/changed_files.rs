//! The Changed files panel: what the active agent's branch changes since it left its base,
//! read from the agent's daemon while the panel is shown.
//!
//! The panel reads the list when [`ReadWatch`] says so (shown on an agent, on another agent,
//! or at the end of the agent's turn) and when `↻` is pressed: one read of the changes each
//! time. Each read carries the agent and its round (a generation, moved on by each read and
//! when the panel stops reading); an answer of another agent or an earlier round is dropped,
//! so a late answer never replaces what is drawn. A click on a file selects it and reads
//! nothing. The log holds counts and codes only: never a path, a branch or an id.

use std::collections::HashMap;

use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, Window,
};
use smithagents_core::agent_files::{ChangeStatus, ChangedFile, ChangesListing};
use smithagents_core::ids::AgentId;

use super::{active_tool_light, panel, refresh_button, tool_shown, FrameIds};
use super::{
    CHANGED_FILES_BAR_ID, CHANGED_FILES_REFRESH_ID, CHANGED_FILES_SENTENCE_ID,
    CHANGED_FILES_TITLE_ID,
};
use crate::agent_tools_vm::{
    against_line, change_counts, change_mark, changed_files_title, AgentTool, ReadCue, ReadWatch,
    Seen, ToolLight, CHANGES_CUT, NO_CHANGES, NO_SOURCE_CONTROL, READ_FAILED,
};
use crate::link::LinkError;
use crate::shell::CHANGED_FILES_PANEL;
use crate::shell_state::ShellServices;
use crate::theme_adapter::token_paint;

const IDS: FrameIds = FrameIds {
    title: CHANGED_FILES_TITLE_ID,
    bar: CHANGED_FILES_BAR_ID,
    sentence: CHANGED_FILES_SENTENCE_ID,
};

/// Element id of the list of changed files, which scrolls.
const LIST_ID: &str = "changed-files-list";
/// Element id prefix of the list's rows, each `(CHANGED_FILES_ROW, its index)`.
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
    Read(ChangesListing),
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
    /// The file last clicked, by its path and how it changed: a path can be deleted and
    /// added at once.
    selected: Option<(String, ChangeStatus)>,
    /// The reads in flight, by their own numbers.
    reads: HashMap<u64, Task<()>>,
    next_read: u64,
    _subscriptions: Vec<Subscription>,
}

impl ChangedFilesPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&services.agents, |this, _, cx| this.follow(cx)),
            cx.observe(&services.chrome, |this, _, cx| this.follow(cx)),
            cx.observe(&services.intents, |this, _, cx| this.follow(cx)),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
        ];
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

    /// What the panel sees now: whether it is shown, whether Changed files applies to the
    /// active agent, and that agent and its state.
    fn seen(&self, cx: &App) -> Seen {
        let agent = self.services.agents.read(cx).active_agent();
        Seen {
            shown: tool_shown(AgentTool::ChangedFiles, &self.services, cx),
            applies: active_tool_light(AgentTool::ChangedFiles, &self.services, cx)
                == ToolLight::Bright,
            agent: agent.map(|agent| agent.id),
            state: agent.map(|agent| agent.state),
        }
    }

    /// Reads, or stops reading, as what the panel sees asks; then redraws.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let seen = self.seen(cx);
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
        answer: Result<ChangesListing, LinkError>,
        cx: &mut Context<Self>,
    ) {
        self.reads.remove(&read.id);
        if read.generation != self.generation || Some(read.agent) != self.agent {
            tracing::debug!("an earlier read of the agent's changes was dropped");
            return;
        }
        match answer {
            Ok(listing) => self.keep(listing),
            Err(e) => self.fail(&e),
        }
        cx.notify();
    }

    /// Holds `listing` as the agent's changes.
    fn keep(&mut self, listing: ChangesListing) {
        let (files, truncated) = (listing.files.len(), listing.truncated);
        tracing::debug!(files, truncated, "agent changes read");
        self.held = Some(Held::Read(listing));
    }

    /// The read failed with `error`: the panel says so, whatever the reason.
    fn fail(&mut self, error: &LinkError) {
        tracing::warn!(error = %error.logged(), "cannot read the agent's changes");
        self.held = Some(Held::Failed);
    }

    /// A click on the row of `path`, changed as `status`: it is selected.
    fn click(&mut self, path: String, status: ChangeStatus, cx: &mut Context<Self>) {
        self.selected = Some((path, status));
        cx.notify();
    }

    /// What is drawn of what the panel holds: only while Changed files applies to the active
    /// agent and the list is of it.
    fn shown(&self, cx: &App) -> Option<&Held> {
        let active = self.services.agents.read(cx).active_agent().map(|a| a.id);
        let bright =
            active_tool_light(AgentTool::ChangedFiles, &self.services, cx) == ToolLight::Bright;
        if !bright || active.is_none() || active != self.agent {
            return None;
        }
        self.held.as_ref()
    }

    /// Below the header: the base the changes are counted against, then the rows and the
    /// line that says the list was cut; or the one line that says there is no list.
    fn body(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let native = self.services.appearance.read(cx).shared_native_theme();
        let paint = RowPaint {
            muted: token_paint(native.as_deref(), "muted-foreground", cx),
            selected: token_paint(native.as_deref(), "accent", cx),
            selected_foreground: token_paint(native.as_deref(), "accent-foreground", cx),
            hover: token_paint(native.as_deref(), "muted", cx),
        };
        let listing = match self.shown(cx) {
            None => return Vec::new(),
            Some(Held::Failed) => return vec![note(READ_FAILED, paint.muted)],
            Some(Held::Read(listing)) if !listing.git => {
                return vec![note(NO_SOURCE_CONTROL, paint.muted)]
            }
            Some(Held::Read(listing)) => listing,
        };
        let mut parts: Vec<AnyElement> = listing
            .base
            .as_deref()
            .map(|base| note(against_line(base), paint.muted))
            .into_iter()
            .collect();
        if listing.files.is_empty() {
            parts.push(note(NO_CHANGES, paint.muted));
            return parts;
        }
        let rows = listing
            .files
            .iter()
            .enumerate()
            .map(|(ix, file)| self.row(ix, file, &paint, cx));
        parts.push(
            v_flex()
                .id(LIST_ID)
                .role(Role::List)
                .flex_1()
                .min_h_0()
                .w_full()
                .pb_2()
                .overflow_y_scroll()
                .children(rows)
                .when(listing.truncated, |list| {
                    list.child(note(CHANGES_CUT, paint.muted))
                })
                .into_any_element(),
        );
        parts
    }

    /// Row `ix`: `file`'s mark, its path and its counts; a renamed file's old path is its
    /// hover text.
    fn row(
        &self,
        ix: usize,
        file: &ChangedFile,
        paint: &RowPaint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let selected = self
            .selected
            .as_ref()
            .is_some_and(|(path, status)| *path == file.path && *status == file.status);
        let (path, status) = (file.path.clone(), file.status);
        let hover = paint.hover;
        h_flex()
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
            .px_3()
            .when(selected, |row| {
                row.bg(paint.selected).text_color(paint.selected_foreground)
            })
            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
            .when_some(file.from.clone(), |row, from| {
                let from = SharedString::from(from);
                row.aria_description(from.clone())
                    .tooltip(move |window, cx| {
                        let from = from.clone();
                        Tooltip::element(move |_, _| Label::new(from.clone())).build(window, cx)
                    })
            })
            .on_click(cx.listener(move |this, _, _, cx| this.click(path.clone(), status, cx)))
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

/// The colours of the list's rows.
struct RowPaint {
    muted: Hsla,
    selected: Hsla,
    selected_foreground: Hsla,
    hover: Hsla,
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
            Some(Held::Read(listing)) => Some(listing.files.len()),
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
