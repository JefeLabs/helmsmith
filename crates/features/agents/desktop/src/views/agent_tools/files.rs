//! The Files panel: the active agent's folder as a tree, read from the agent's daemon one
//! folder at a time while the panel is shown.
//!
//! The panel reads the tree (the agent's folder, then each open folder; a closed one is not
//! read) when [`ReadWatch`] says so (shown on an agent, on another agent, at the end of the
//! agent's turn, or each time the app connects to the daemon again) and when `↻` is
//! pressed, and a folder when it is opened. Each read carries the agent and the round of
//! reads it belongs to (a generation, moved on by each read of the whole tree and when the
//! panel stops reading); an answer of another agent or an earlier round is dropped, and so
//! is one of a folder read again meanwhile (only the newest read of each folder lands), so
//! a late answer never replaces what is drawn. A click on a file selects it and opens it in a
//! document tab; one on a link selects it and reads nothing. The log holds counts and codes only: never a path, a name or an id.

use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, TestSupportExt as _, Window,
};
use helmsmith_client::ClientError;
use helmsmith_protocol::agent_files::{DocumentRef, EntryKind, FolderListing};
use helmsmith_protocol::ids::AgentId;

use super::{drawn_agent, follow_on, panel, refresh_button, seen, Follows, FrameIds, RowPaint};
use super::{FILES_BAR_ID, FILES_REFRESH_ID, FILES_SENTENCE_ID, FILES_TITLE_ID};
use crate::agent_tools_vm::{
    copy_folder_names, is_copy_folder, tree_lines, AgentTool, FolderRead, ReadCue, ReadWatch,
    TreeLine, COPY_FOLDER, FOLDER_CUT, READ_FAILED,
};
use crate::link::LinkError;
use crate::model::Action;
use crate::shell::FILES_PANEL;
use crate::shell_state::{ShellDispatcher, ShellServices};

const IDS: FrameIds = FrameIds {
    title: FILES_TITLE_ID,
    bar: FILES_BAR_ID,
    sentence: FILES_SENTENCE_ID,
};
use crate::link::agent_tools::AgentToolCommandsOf;
use crate::shell_state::agents::AgentsOf;

/// Element id of the tree, which scrolls.
const TREE_ID: &str = "files-tree";
/// Element id prefix of the tree's entries, each `(FILES_ROW, its index among the entries)`.
const FILES_ROW: &str = "files-row";
/// Element id prefix of the lines that say a folder was cut or could not be read, each
/// `(FILES_NOTE, its index among those lines)`, so the entries' indexes run unbroken.
const FILES_NOTE: &str = "files-note";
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
    /// The number of each folder's newest read in flight, by its path: the answer of an
    /// older read of the same folder (closed and opened again meanwhile) is dropped.
    latest: HashMap<String, u64>,
    next_read: u64,
    _subscriptions: Vec<Subscription>,
}

impl FilesPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = follow_on(&services, cx);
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
            latest: HashMap::new(),
            next_read: 0,
            _subscriptions: subscriptions,
        }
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
            // An earlier read of this folder still out is no longer the newest.
            self.latest.remove(&path);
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
        self.latest.insert(read.path.clone(), id);
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.finish(read, answer, cx));
        });
        self.reads.insert(id, task);
    }

    /// Takes `read`'s answer, unless it is of another agent or an earlier round, or a newer
    /// read of the same folder is out.
    fn finish(
        &mut self,
        read: Read,
        answer: Result<FolderListing, LinkError>,
        cx: &mut Context<Self>,
    ) {
        self.reads.remove(&read.id);
        let newest = self.latest.get(&read.path) == Some(&read.id);
        if newest {
            self.latest.remove(&read.path);
        }
        if !newest || read.generation != self.generation || Some(read.agent) != self.agent {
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

    /// A click on the line of `path`: a folder opens (and is read) or closes; a file is
    /// selected and opens in a document tab of its own; a link is selected.
    fn click(&mut self, path: String, kind: EntryKind, cx: &mut Context<Self>) {
        match kind {
            EntryKind::Folder if self.open.contains(&path) => self.close(&path),
            EntryKind::Folder => {
                self.open.insert(path.clone());
                self.read_folder(path, cx);
            }
            EntryKind::File => {
                self.selected = Some(path.clone());
                if let Some(agent) = self.agent {
                    let document = DocumentRef::File { path };
                    let open = Action::OpenDocument { agent, document };
                    ShellDispatcher::dispatch(&self.services, open, cx);
                }
            }
            EntryKind::Link => self.selected = Some(path),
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
        let agent = drawn_agent(AgentTool::Files, &self.services, cx);
        if agent.is_none() || agent != self.agent {
            return None;
        }
        let paint = RowPaint::new(&self.services, cx);
        let copies = {
            let agents = self.services.agents().read(cx);
            agent
                .and_then(|agent| agents.agent(agent))
                .map(copy_folder_names)
                .unwrap_or_default()
        };
        // Entries and notes are numbered apart, so the entries' ids run unbroken.
        let (mut entries, mut notes) = (0, 0);
        let lines: Vec<AnyElement> = tree_lines(&self.folders, &self.open)
            .into_iter()
            .map(|line| {
                let next = match line {
                    TreeLine::Entry { .. } => &mut entries,
                    TreeLine::Cut { .. } | TreeLine::Failed { .. } => &mut notes,
                };
                let ix = *next;
                *next += 1;
                let is_copy = is_copy_folder(&copies, &line);
                self.line(ix, line, is_copy, &paint, cx)
            })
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

    /// A line of the tree: entry `ix`, with its icon, indented by its depth; or note `ix`,
    /// the line that says its folder was cut or could not be read. A working copy's folder
    /// (`is_copy`) has a repository's icon and says what it is.
    fn line(
        &self,
        ix: usize,
        line: TreeLine,
        is_copy: bool,
        paint: &RowPaint,
        cx: &Context<Self>,
    ) -> AnyElement {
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
            EntryKind::Folder if is_copy => IconName::FolderGit2,
            EntryKind::Folder if open => IconName::FolderOpen,
            EntryKind::Folder => IconName::Folder,
            EntryKind::File => IconName::File,
            EntryKind::Link => IconName::Link,
        };
        let row = h_flex()
            .id((FILES_ROW, ix))
            .role(Role::TreeItem)
            .test_support()
            .aria_label(name.clone())
            .aria_selected(selected)
            .aria_level(depth + 1)
            .when(kind == EntryKind::Folder, |row| row.aria_expanded(open))
            .when(is_copy, |row| row.aria_description(COPY_FOLDER))
            .flex_none()
            .w_full()
            .gap_1p5()
            .items_center()
            .py_0p5()
            .pr_3()
            .pl(indent(depth));
        paint
            .row(row, selected)
            .on_click(cx.listener(move |this, _, _, cx| this.click(path.clone(), kind, cx)))
            .child(Icon::new(icon).text_color(paint.muted))
            .child(div().min_w_0().truncate().text_sm().child(Label::new(name)))
            .into_any_element()
    }
}

impl Follows for FilesPanel {
    fn follow(&mut self, cx: &mut Context<Self>) {
        let seen = seen(AgentTool::Files, &self.services, cx);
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
                self.latest.clear();
            }
        }
        cx.notify();
    }
}

/// How far a line `depth` folders down starts.
fn indent(depth: usize) -> gpui_kit::Pixels {
    px(INSET + INDENT * depth as f32)
}

/// Note `ix` of the tree, `depth` folders down: `text`, in `colour`.
fn note(ix: usize, depth: usize, text: &'static str, colour: Hsla) -> AnyElement {
    div()
        .id((FILES_NOTE, ix))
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
