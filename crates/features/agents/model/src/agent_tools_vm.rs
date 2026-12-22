//! The active agent's tools on the rail, as a model: which tools there are, in the rail's
//! order, and whether each is bright or muted for the agent, with the sentence that says why.
//! Each tool keeps its own rule in [`tool_light`], so the rail, the shell and the panels
//! never ask which tool it is to decide whether it applies.
//!
//! Also when a shown panel reads the agent's folder again ([`ReadWatch`]), the Files
//! panel's tree as lines ([`tree_lines`]), and the words of the Changed files panel.

use std::collections::{HashMap, HashSet};

use helmsmith_protocol::agent::{Agent, AgentState, Repo};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, EntryKind, FolderListing,
};
use helmsmith_protocol::ids::AgentId;

pub use helmsmith_desktop_model::rail::{AgentTool, ToolLight};

/// A muted tool's hover, and a shown panel's line, with no active agent.
pub const NO_AGENT: &str = "Open an agent's chat to use its tools.";
/// A muted `Files` or `Changed files`, for an agent in a container or a sandbox.
pub const UNAVAILABLE: &str = "Not available yet for an agent in a container or a sandbox.";
/// A muted `Changed files`, for a repository without source control.
pub const NO_SOURCE_CONTROL: &str = "This repository was added without source control.";
/// A muted `Terminal`, for a flow run's step agent.
pub const FLOW_STEP: &str =
    "A flow run's step agent has no terminal: a commit made there would stop the run's publish.";
/// A muted `Intent`.
pub const NO_INTENT: &str = "This agent is not working on an intent.";
/// An empty changes list.
pub const NO_CHANGES: &str = "No changes yet.";
/// Under a folder cut at the daemon's bound.
pub const FOLDER_CUT: &str = "Only the first 2,000 entries are shown.";
/// Under a changes list cut at the daemon's bound.
pub const CHANGES_CUT: &str = "Only the first 1,000 changed files are shown.";
/// A read that failed, whatever the reason.
pub const READ_FAILED: &str = "Could not read the agent's files. Press ↻ to try again.";
/// The Intent panel's button.
pub const OPEN_IN_INTENTS: &str = "Open in Intents";
/// The refresh button's hover.
pub const REFRESH: &str = "Refresh";

/// What a tool's rule reads of the active agent.
pub struct ToolSubject<'a> {
    pub agent: &'a Agent,
    /// The agent's repository, as far as the app knows it.
    pub repo: Option<&'a Repo>,
    /// The app knows the intent the agent works on.
    pub intent_known: bool,
    /// The agent works on a flow run's step: its intent, as far as the app knows it, has a
    /// `FlowStep` origin.
    pub flow_step: bool,
}

/// Whether `tool` is bright for `subject`, the active agent; with none, every tool is
/// muted with [`NO_AGENT`]. When several reasons apply, the first in this order says
/// why: a container or a sandbox, then no source control, or a flow run's step.
pub fn tool_light(tool: AgentTool, subject: Option<&ToolSubject<'_>>) -> ToolLight {
    let Some(subject) = subject else {
        return ToolLight::Muted(NO_AGENT);
    };
    let readable = subject.agent.folder_is_readable();
    match tool {
        // Whatever the intent's state: a finished intent still lights it.
        AgentTool::Intent if subject.agent.intent_id.is_some() && subject.intent_known => {
            ToolLight::Bright
        }
        AgentTool::Intent => ToolLight::Muted(NO_INTENT),
        AgentTool::Files | AgentTool::ChangedFiles if !readable => ToolLight::Muted(UNAVAILABLE),
        AgentTool::Files => ToolLight::Bright,
        // A repository the app does not know is taken as one without source control.
        AgentTool::ChangedFiles if subject.repo.is_none_or(Repo::is_plain) => {
            ToolLight::Muted(NO_SOURCE_CONTROL)
        }
        AgentTool::ChangedFiles => ToolLight::Bright,
        AgentTool::Terminal if !subject.agent.terminal_applies() => ToolLight::Muted(UNAVAILABLE),
        AgentTool::Terminal if subject.flow_step => ToolLight::Muted(FLOW_STEP),
        AgentTool::Terminal => ToolLight::Bright,
    }
}

/// The path of `name` inside `folder`, both relative to the agent's folder, whose own path
/// is `""`.
pub fn child_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Whether the agent's turn ended between `before` and `after`: it left `Working` or
/// `Quiet` (a turn that goes quiet is still running).
pub fn turn_ended(before: AgentState, after: AgentState) -> bool {
    let running = |state| matches!(state, AgentState::Working | AgentState::Quiet);
    running(before) && !running(after)
}

/// What a panel that reads the agent's folder sees at one moment. It may read while it is
/// shown, its tool applies and there is an active agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// The panel is on screen.
    pub shown: bool,
    /// Its tool is bright for the active agent.
    pub applies: bool,
    /// The active agent.
    pub agent: Option<AgentId>,
    /// How many of the active agent's turns the app has seen end. A count, not the agent's
    /// state: two changes told at once (a turn's end and the next turn's start) still move it.
    pub turns_ended: u64,
    /// How many times the app has connected to the daemon. A count, not the connection: a
    /// connection lost and back told at once still moves it.
    pub connects: u64,
}

impl Seen {
    fn readable(&self) -> bool {
        self.shown && self.applies && self.agent.is_some()
    }
}

/// What a panel does about what it now sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadCue {
    Nothing,
    /// Read again; `cleared`: the list held is of another agent, and is cleared first.
    Read {
        cleared: bool,
    },
    /// Stop the reads in flight.
    Drop,
}

/// Says when a panel reads the agent's folder: when it can read again (shown, its tool
/// applies, an active agent), when the active agent changes while it can, and, while it
/// can, when that agent's turn ends or the app connects to the daemon again (a turn may
/// have ended while the link was away, and a read that failed may now succeed). Nothing is
/// read while it cannot; the list it holds stays.
#[derive(Debug, Default)]
pub struct ReadWatch {
    /// What the panel saw last.
    last: Option<Seen>,
    /// The agent the list held is of, from the last read.
    held: Option<AgentId>,
}

impl ReadWatch {
    /// What to do now that the panel sees `now`.
    pub fn next(&mut self, now: Seen) -> ReadCue {
        let before = self.last.replace(now);
        let was = before.filter(Seen::readable);
        let cue = match (was, now.readable()) {
            (None, false) => ReadCue::Nothing,
            (Some(_), false) => ReadCue::Drop,
            (None, true) => ReadCue::Read {
                cleared: self.held != now.agent,
            },
            (Some(before), true) if before.agent != now.agent => ReadCue::Read { cleared: true },
            (Some(before), true)
                if before.turns_ended != now.turns_ended || before.connects != now.connects =>
            {
                ReadCue::Read { cleared: false }
            }
            (Some(_), true) => ReadCue::Nothing,
        };
        if matches!(cue, ReadCue::Read { .. }) {
            self.held = now.agent;
        }
        cue
    }
}

/// One folder of the tree, as the panel holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderRead {
    /// Read for the first time: nothing to draw yet.
    Reading,
    Read(FolderListing),
    Failed,
}

/// One line of the Files panel's tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeLine {
    /// An entry, `depth` folders down.
    Entry {
        path: String,
        name: String,
        kind: EntryKind,
        depth: usize,
        open: bool,
    },
    /// The folder above was cut at the daemon's bound.
    Cut { depth: usize },
    /// The folder above could not be read.
    Failed { depth: usize },
}

/// The tree's lines: the root's entries (its folders are keyed by their paths, the root's
/// is `""`), and beneath each folder in `open` its own entries one level deeper; a cut
/// folder's last line is [`TreeLine::Cut`], a failed one's only line [`TreeLine::Failed`].
/// A folder read for the first time draws nothing.
pub fn tree_lines(folders: &HashMap<String, FolderRead>, open: &HashSet<String>) -> Vec<TreeLine> {
    let mut lines = Vec::new();
    push_folder(&mut lines, folders, open, "", 0);
    lines
}

/// Pushes the lines of the folder at `path`, `depth` folders down, and of each open folder
/// in it.
fn push_folder(
    lines: &mut Vec<TreeLine>,
    folders: &HashMap<String, FolderRead>,
    open: &HashSet<String>,
    path: &str,
    depth: usize,
) {
    let listing = match folders.get(path) {
        Some(FolderRead::Read(listing)) => listing,
        Some(FolderRead::Failed) => return lines.push(TreeLine::Failed { depth }),
        Some(FolderRead::Reading) | None => return,
    };
    for entry in &listing.entries {
        let child = child_path(path, &entry.name);
        let opened = entry.kind == EntryKind::Folder && open.contains(&child);
        lines.push(TreeLine::Entry {
            path: child.clone(),
            name: entry.name.clone(),
            kind: entry.kind,
            depth,
            open: opened,
        });
        if opened {
            push_folder(lines, folders, open, &child, depth + 1);
        }
    }
    if listing.truncated {
        lines.push(TreeLine::Cut { depth });
    }
}

/// A working copy's folder in Files, for a screen reader.
pub const COPY_FOLDER: &str = "Working copy";

/// The folder names of `agent`'s working copies, in the set's order; none for an agent with no set.
pub fn copy_folder_names(agent: &Agent) -> Vec<String> {
    if !agent.has_set {
        return Vec::new();
    }
    agent
        .working_copies
        .iter()
        .map(|copy| copy.name.clone())
        .collect()
}

/// Whether `line` is a folder at the root named as one of `copies`.
pub fn is_copy_folder(copies: &[String], line: &TreeLine) -> bool {
    matches!(
        line,
        TreeLine::Entry { name, kind: EntryKind::Folder, depth: 0, .. } if copies.contains(name)
    )
}

/// The Changed files panel's title: its label, and the count of the files it holds while
/// there are any (none held, or none changed: the label alone).
pub fn changed_files_title(count: Option<usize>) -> String {
    let label = AgentTool::ChangedFiles.label();
    match count {
        Some(count) if count > 0 => format!("{label} {count}"),
        _ => label.to_owned(),
    }
}

/// The line that names the branch the changes are counted against.
pub fn against_line(base: &str) -> String {
    format!("Against {base}")
}

/// Under a copy's heading: its read ran past its time.
pub const COPY_TIMED_OUT: &str = "Took too long to read. Press ↻ to try again.";
/// Under a copy's heading: its folder is not there.
pub const COPY_GONE: &str = "This working copy is no longer on disk.";
/// Under a copy's heading: its place is there, but git could not read it as a working copy.
pub const COPY_UNREADABLE: &str = "This working copy could not be read.";

/// A copy's heading: `{name} · Against {base}`, or `{name}` with no base.
pub fn copy_heading(name: &str, base: Option<&str>) -> String {
    match base {
        Some(base) => format!("{name} \u{b7} {}", against_line(base)),
        None => name.to_owned(),
    }
}

/// The one line a copy's section draws in place of its rows; `None` for a copy read with files.
/// An unreadable copy draws the daemon's note when it has one, which says why.
pub fn copy_note(copy: &CopyChanges) -> Option<&str> {
    match copy.state {
        CopyState::TimedOut => Some(COPY_TIMED_OUT),
        CopyState::Gone => Some(COPY_GONE),
        CopyState::Unreadable => Some(copy.note.as_deref().unwrap_or(COPY_UNREADABLE)),
        CopyState::Read if !copy.git => Some(NO_SOURCE_CONTROL),
        CopyState::Read if copy.files.is_empty() => Some(NO_CHANGES),
        CopyState::Read => None,
    }
}

/// What Changed files draws of an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesView<'a> {
    /// One line alone.
    Line(&'a str),
    /// An agent with no set, its one copy read: the line naming its base, then its rows, with
    /// no heading.
    One(&'a CopyChanges),
    /// An agent with a set: a section per copy, in the answer's order.
    Sections(&'a [CopyChanges]),
}

/// What Changed files draws of `answer`. An agent with a set (`has_set`, a set of one copy
/// too) draws a section per copy. An agent with no set draws its one copy with no heading:
/// the daemon's note when it is unreadable with one, [`READ_FAILED`] when it was not read
/// otherwise, [`NO_SOURCE_CONTROL`] without source control, else its list. An answer with no
/// copies draws [`NO_CHANGES`] alone.
pub fn changes_view(answer: &AgentChanges, has_set: bool) -> ChangesView<'_> {
    if has_set {
        return if answer.copies.is_empty() {
            ChangesView::Line(NO_CHANGES)
        } else {
            ChangesView::Sections(&answer.copies)
        };
    }
    match answer.copies.first() {
        None => ChangesView::Line(NO_CHANGES),
        Some(CopyChanges {
            state: CopyState::Unreadable,
            note: Some(note),
            ..
        }) => ChangesView::Line(note),
        Some(copy) if copy.state != CopyState::Read => ChangesView::Line(READ_FAILED),
        Some(copy) if !copy.git => ChangesView::Line(NO_SOURCE_CONTROL),
        Some(copy) => ChangesView::One(copy),
    }
}

/// The title's count: the files drawn, summed. Those of a copy whose section draws a line
/// in place of its rows ([`copy_note`]: not read, or without source control) are not.
pub fn changes_count(answer: &AgentChanges) -> usize {
    answer
        .copies
        .iter()
        .filter(|copy| copy_note(copy).is_none())
        .map(|copy| copy.files.len())
        .sum()
}

/// A changed file's mark: `A` added, `M` changed, `D` deleted, `R` renamed.
pub fn change_mark(status: ChangeStatus) -> &'static str {
    match status {
        ChangeStatus::Added => "A",
        ChangeStatus::Modified => "M",
        ChangeStatus::Deleted => "D",
        ChangeStatus::Renamed => "R",
    }
}

/// A changed file's lines added and removed (`+12 −3`), `binary` for a binary file, and
/// nothing when the daemon did not count them (a nested repository).
pub fn change_counts(file: &ChangedFile) -> Option<String> {
    if file.binary {
        return Some("binary".to_owned());
    }
    let (added, removed) = file.added.zip(file.removed)?;
    Some(format!("+{added} \u{2212}{removed}"))
}
