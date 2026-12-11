//! The Files panel: the active agent's folder as a tree, read from the agent's daemon one
//! folder at a time while the panel is shown.
//!
//! The panel reads the tree when [`ReadWatch`] says so (shown on an agent, on another agent,
//! or at the end of the agent's turn) and when `↻` is pressed, and a folder when it is
//! opened. Each read carries the agent and the round of reads it belongs to (a generation,
//! moved on by each read of the whole tree and when the panel stops reading); an answer of
//! another agent or an earlier round is dropped, so a late answer never replaces what is
//! drawn. A click on a file or a link selects it and reads nothing. The log holds counts
//! and codes only: never a path, a name or an id.

use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, TestSupportExt as _, Window,
};
use smithagents_client::ClientError;
use smithagents_core::agent_files::{EntryKind, FolderListing};
use smithagents_core::ids::AgentId;

use super::{active_tool_light, panel, refresh_button, tool_shown, FrameIds};
use super::{FILES_BAR_ID, FILES_REFRESH_ID, FILES_SENTENCE_ID, FILES_TITLE_ID};
use crate::agent_tools_vm::{
    tree_lines, AgentTool, FolderRead, ReadCue, ReadWatch, Seen, ToolLight, TreeLine, FOLDER_CUT,
    READ_FAILED,
};
use crate::link::LinkError;
use crate::shell::FILES_PANEL;
use crate::shell_state::ShellServices;
use crate::theme_adapter::token_paint;

const IDS: FrameIds = FrameIds {
    title: FILES_TITLE_ID,
    bar: FILES_BAR_ID,
    sentence: FILES_SENTENCE_ID,
};

/// Element id of the tree, which scrolls.
const TREE_ID: &str = "files-tree";
/// Element id prefix of the tree's lines, each `(FILES_ROW, its index)`.
const FILES_ROW: &str = "files-row";
/// How far each level of the tree is indented, past the panel's own inset.
const INDENT: f32 = 14.;
/// The panel's own inset, as its title's.
const INSET: f32 = 12.;

/// One read of a folder in flight: what its answer must match to be kept.
#[derive(Debug, Clone)]
struct Read {
    /// Its own number, which keys its task.
    id: u64,
    generation: u64,
    agent: AgentId,
    path: String,
}

/// The Files panel in the right dock.
pub struct FilesPanel {
    services: ShellServices,
    focus: FocusHandle,
    watch: ReadWatch,
    /// The agent the tree is of.
    agent: Option<AgentId>,
    /// The round of reads whose answers are taken.
    generation: u64,
    /// Each folder read, by its path (`""` for the agent's folder).
    folders: HashMap<String, FolderRead>,
    /// The folders opened, by their paths.
    open: HashSet<String>,
    /// The file or link last clicked.
    selected: Option<String>,
    /// The reads in flight, by their own numbers.
    reads: HashMap<u64, Task<()>>,
    next_read: u64,
    _subscriptions: Vec<Subscription>,
}

impl FilesPanel {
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
            folders: HashMap::new(),
            open: HashSet::new(),
            selected: None,
            reads: HashMap::new(),
            next_read: 0,
            _subscriptions: subscriptions,
        }
    }

    /// What the panel sees now: whether it is shown, whether Files applies to the active
    /// agent, and that agent and its state.
    fn seen(&self, cx: &App) -> Seen {
        let agent = self.services.agents.read(cx).active_agent();
        Seen {
            shown: tool_shown(AgentTool::Files, &self.services, cx),
            applies: active_tool_light(AgentTool::Files, &self.services, cx) == ToolLight::Bright,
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
                    self.folders.clear();
                    self.open.clear();
                    self.selected = None;
                }
                self.read_tree(cx);
            }
            ReadCue::Drop => {
                self.generation += 1;
                self.reads.clear();
            }
        }
        cx.notify();
    }

    /// Starts a new round: reads the agent's folder, then each open folder in path order.
    fn read_tree(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let mut open: Vec<String> = self.open.iter().cloned().collect();
        open.sort();
        for path in std::iter::once(String::new()).chain(open) {
            self.read_folder(path, cx);
        }
    }

    /// `↻`: the whole tree again, keeping what is drawn until the answers.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        tracing::debug!(open = self.open.len(), "the agent's folder read again");
        self.read_tree(cx);
        cx.notify();
    }

    /// Reads the folder at `path`. A folder held keeps its entries until the answer; one
    /// read for the first time draws nothing meanwhile.
    fn read_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(agent) = self.agent else {
            return;
        };
        if !matches!(self.folders.get(&path), Some(FolderRead::Read(_))) {
            self.folders.insert(path.clone(), FolderRead::Reading);
        }
        let commands = self.services.connection.read(cx).agent_tool_commands();
        let Some(answer) = commands.map(|commands| commands.files(agent, path.clone())) else {
            tracing::warn!("cannot read the agent's folder: not connected");
            self.folders.insert(path, FolderRead::Failed);
            return;
        };
        self.next_read += 1;
        let read = Read {
            id: self.next_read,
            generation: self.generation,
            agent,
            path,
        };
        let id = read.id;
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.finish(read, answer, cx));
        });
        self.reads.insert(id, task);
    }

    /// Takes `read`'s answer, unless it is of another agent or an earlier round.
    fn finish(
        &mut self,
        read: Read,
        answer: Result<FolderListing, LinkError>,
        cx: &mut Context<Self>,
    ) {
        self.reads.remove(&read.id);
        if read.generation != self.generation || Some(read.agent) != self.agent {
            tracing::debug!("an earlier read of the agent's folder was dropped");
            return;
        }
        match answer {
            Ok(listing) => self.keep(read.path, listing),
            Err(e) => self.fail(read.path, &e),
        }
        cx.notify();
    }

    /// Holds `listing` as the folder at `path`.
    fn keep(&mut self, path: String, listing: FolderListing) {
        let (entries, truncated) = (listing.entries.len(), listing.truncated);
        tracing::debug!(entries, truncated, "agent folder read");
        self.folders.insert(path, FolderRead::Read(listing));
    }

    /// The read of the folder at `path` failed with `error`. A folder answered
    /// `invalid_path` went away and closes without a word; any other failure is drawn where
    /// the folder's entries would be (for the agent's folder, alone).
    fn fail(&mut self, path: String, error: &LinkError) {
        if !path.is_empty() && went_away(error) {
            tracing::debug!(error = %error.logged(), "a folder of the agent's folder went away");
            self.close(&path);
            self.folders.remove(&path);
        } else {
            tracing::warn!(error = %error.logged(), "cannot read the agent's folder");
            self.folders.insert(path, FolderRead::Failed);
        }
    }

    /// A click on the line of `path`: a folder opens (and is read) or closes; a file or a
    /// link is selected.
    fn click(&mut self, path: String, kind: EntryKind, cx: &mut Context<Self>) {
        match kind {
            EntryKind::Folder if self.open.contains(&path) => self.close(&path),
            EntryKind::Folder => {
                self.open.insert(path.clone());
                self.read_folder(path, cx);
            }
            EntryKind::File | EntryKind::Link => self.selected = Some(path),
        }
        cx.notify();
    }

    /// Closes the folder at `path` and every folder open beneath it.
    fn close(&mut self, path: &str) {
        let beneath = format!("{path}/");
        self.open
            .retain(|open| open != path && !open.starts_with(&beneath));
    }

    /// The tree's lines, while Files applies to the active agent and the tree is of it.
    fn tree(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.services.agents.read(cx).active_agent().map(|a| a.id);
        let bright = active_tool_light(AgentTool::Files, &self.services, cx) == ToolLight::Bright;
        if !bright || active.is_none() || active != self.agent {
            return None;
        }
        let native = self.services.appearance.read(cx).shared_native_theme();
        let paint = LinePaint {
            muted: token_paint(native.as_deref(), "muted-foreground", cx),
            selected: token_paint(native.as_deref(), "accent", cx),
            selected_foreground: token_paint(native.as_deref(), "accent-foreground", cx),
            hover: token_paint(native.as_deref(), "muted", cx),
        };
        let lines: Vec<AnyElement> = tree_lines(&self.folders, &self.open)
            .into_iter()
            .enumerate()
            .map(|(ix, line)| self.line(ix, line, &paint, cx))
            .collect();
        Some(
            v_flex()
                .id(TREE_ID)
                .role(Role::Tree)
                .flex_1()
                .min_h_0()
                .w_full()
                .pb_2()
                .overflow_y_scroll()
                .children(lines)
                .into_any_element(),
        )
    }

    /// Line `ix` of the tree: an entry, with its icon, indented by its depth; or the line
    /// that says its folder was cut or could not be read.
    fn line(&self, ix: usize, line: TreeLine, paint: &LinePaint, cx: &Context<Self>) -> AnyElement {
        let (path, name, kind, depth, open) = match line {
            TreeLine::Entry {
                path,
                name,
                kind,
                depth,
                open,
            } => (path, name, kind, depth, open),
            TreeLine::Cut { depth } => return note(ix, depth, FOLDER_CUT, paint.muted),
            TreeLine::Failed { depth } => return note(ix, depth, READ_FAILED, paint.muted),
        };
        let selected = self.selected.as_deref() == Some(path.as_str());
        let icon = match kind {
            EntryKind::Folder if open => IconName::FolderOpen,
            EntryKind::Folder => IconName::Folder,
            EntryKind::File => IconName::File,
            EntryKind::Link => IconName::Link,
        };
        let hover = paint.hover;
        h_flex()
            .id((FILES_ROW, ix))
            .role(Role::TreeItem)
            .test_support()
            .aria_label(name.clone())
            .aria_selected(selected)
            .aria_level(depth + 1)
            .when(kind == EntryKind::Folder, |row| row.aria_expanded(open))
            .flex_none()
            .w_full()
            .gap_1p5()
            .items_center()
            .py_0p5()
            .pr_3()
            .pl(indent(depth))
            .when(selected, |row| {
                row.bg(paint.selected).text_color(paint.selected_foreground)
            })
            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
            .on_click(cx.listener(move |this, _, _, cx| this.click(path.clone(), kind, cx)))
            .child(Icon::new(icon).text_color(paint.muted))
            .child(div().min_w_0().truncate().text_sm().child(Label::new(name)))
            .into_any_element()
    }
}

/// The colours of the tree's lines.
struct LinePaint {
    muted: Hsla,
    selected: Hsla,
    selected_foreground: Hsla,
    hover: Hsla,
}

/// How far a line `depth` folders down starts.
fn indent(depth: usize) -> gpui_kit::Pixels {
    px(INSET + INDENT * depth as f32)
}

/// Line `ix` of the tree, `depth` folders down: `text`, in `colour`.
fn note(ix: usize, depth: usize, text: &'static str, colour: Hsla) -> AnyElement {
    div()
        .id((FILES_ROW, ix))
        .test_support()
        .flex_none()
        .w_full()
        .py_0p5()
        .pr_3()
        .pl(indent(depth))
        .text_sm()
        .text_color(colour)
        .child(Label::new(text))
        .into_any_element()
}

/// Whether the daemon refused the path: the folder is gone, or is no longer one it lists.
fn went_away(error: &LinkError) -> bool {
    matches!(error, LinkError::Client(ClientError::Api { code, .. }) if code == "invalid_path")
}

agent_tool_panel!(FilesPanel, AgentTool::Files, FILES_PANEL);

impl Render for FilesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let refresh = refresh_button(FILES_REFRESH_ID)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let tree = self.tree(cx);
        panel(
            FILES_PANEL,
            &self.focus,
            AgentTool::Files,
            (&IDS, AgentTool::Files.label().into()),
            Some(refresh),
            &self.services,
            cx,
        )
        .children(tree)
    }
}
