//! The turn's mapper: the part events Claude Code's lines make. A card is
//! made of several lines (a thought's start, its text, the line that gives
//! its length, its stop; a tool call's start, its input, its result), so
//! the line reader keeps one [`Cards`] for the turn and gives it every line,
//! after the line's other events. The to-do tools, the plan's file and a
//! new document make parts of their own: the to-do list, the plan and an
//! artifact.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use helmsmith_protocol::agent::TurnMode;
use helmsmith_protocol::parts::{
    EntryMeta, EntryStatus, FoldMeta, LinkMeta, LinkType, PlanEntry, PlanForm, PlanPart, Priority,
    ResourceLink, ToolCall, ToolStatus,
};
use serde_json::Value;

use super::{HarnessEvent, PartEvent, TodoChange};
use tools::{begun, makes_card, tool_call};

mod tools;

/// What the daemon knows of a turn before its first line. `Debug` prints
/// whether a folder is known, never it, and the mode's word.
#[derive(Clone, Default)]
pub struct TurnFacts {
    /// The program's configuration folder, when the daemon knows it.
    pub config_dir: Option<PathBuf>,
    /// The turn's mode, as the person sent it.
    pub mode: TurnMode,
    /// Whether links are made relative to the folder above the program's
    /// working folder (the set's `worktree/`), so a file in any copy of the
    /// set gets its link.
    pub links_from_set: bool,
}

impl fmt::Debug for TurnFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnFacts")
            .field("config_dir_known", &self.config_dir.is_some())
            .field("mode", &self.mode.word())
            .field("links_from_set", &self.links_from_set)
            .finish()
    }
}

/// A turn's cards: the part events Claude Code's lines make, in order.
/// `Debug` prints counts only.
pub struct Cards {
    facts: TurnFacts,
    /// The agent's folder, as the turn's init line gives it.
    folder: Option<PathBuf>,
    /// Whether this is a Plan turn: its facts' mode or its init line said so.
    plan_turn: bool,
    /// The thought a line began and no line has ended yet.
    thought: Option<RunningThought>,
    /// The tool calls begun whose result has not come, by tool use id.
    calls: HashMap<String, ToolCall>,
    /// The calls that make no card and give a part at their result, by
    /// tool use id.
    held: HashMap<String, Held>,
    /// The id the turn's plan goes by: its first plan call's.
    plan_id: Option<String>,
    /// The path of each artifact the turn wrote.
    artifacts: HashSet<String>,
    /// Whether the line being read holds a call whose input gave no part.
    call_not_shown: bool,
}

/// What a call that makes no card keeps for its result.
enum Held {
    /// A task to add: its words, and its words while it runs.
    Task {
        subject: String,
        active_form: Option<String>,
    },
    /// A task's new status.
    Status,
    /// The program's whole list.
    List,
    /// The plan's Markdown, from the Write that puts it in its file.
    Plan(String),
}

/// Where a Plan turn's Write of its plan goes ([`Cards::plan_file`]).
enum PlanFile {
    /// Into the configuration folder's `plans`: the plan alone, its path on
    /// no card.
    InPlans,
    /// Anywhere else: the plan, and a card of the Write with its path, as
    /// every Write has.
    Elsewhere,
}

/// What a running thought's lines have said of it so far.
struct RunningThought {
    /// Its block's index in its message: the stop of this index ends it.
    index: Option<u64>,
    /// Its length, as the `assistant` line that holds it gives it.
    duration_ms: Option<u64>,
    /// Whether any of its text was given.
    texted: bool,
}

impl fmt::Debug for Cards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cards")
            .field("facts", &self.facts)
            .field("folder_known", &self.folder.is_some())
            .field("plan_turn", &self.plan_turn)
            .field("thought_running", &self.thought.is_some())
            .field("calls_running", &self.calls.len())
            .field("held", &self.held.len())
            .field("artifacts", &self.artifacts.len())
            .finish_non_exhaustive()
    }
}

impl Cards {
    /// What the daemon told the mapper of its turn.
    #[cfg(test)]
    pub(super) fn facts(&self) -> &TurnFacts {
        &self.facts
    }

    /// A turn's mapper, before the turn's first line: a Plan turn already
    /// when its facts say so.
    pub fn new(facts: TurnFacts) -> Cards {
        let plan_turn = facts.mode == TurnMode::Plan;
        Cards {
            facts,
            folder: None,
            plan_turn,
            thought: None,
            calls: HashMap::new(),
            held: HashMap::new(),
            plan_id: None,
            artifacts: HashSet::new(),
            call_not_shown: false,
        }
    }

    /// The part events of `line`, given after the line's other events; then
    /// [`HarnessEvent::CallNotShown`] when the line held a call whose input
    /// gave no part.
    pub fn line(&mut self, line: &Value) -> Vec<HarnessEvent> {
        // A sub-agent's lines are marked with the id of the tool call that
        // started it: they are not this agent's reply, and make no card.
        if line.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
            return Vec::new();
        }
        let events = match str_at(line, "type") {
            Some("stream_event") => match line.get("event") {
                Some(event) => self.stream_event(event),
                None => Vec::new(),
            },
            Some("system") if str_at(line, "subtype") == Some("thinking_tokens") => {
                thinking_tokens(line)
            }
            Some("system") if str_at(line, "subtype") == Some("init") => {
                self.init(line);
                Vec::new()
            }
            Some("assistant") => self.assistant(line),
            Some("user") => self.user(line),
            _ => Vec::new(),
        };
        let not_shown =
            std::mem::take(&mut self.call_not_shown).then_some(HarnessEvent::CallNotShown);
        events
            .into_iter()
            .map(HarnessEvent::Part)
            .chain(not_shown)
            .collect()
    }

    /// The init line: the agent's folder, and whether this is a Plan turn,
    /// which the turn's facts may have said already. The folder is the line's
    /// `cwd`, or its parent when the turn's links are made from the set's
    /// folder: the path as the program reported it, so it matches the paths
    /// its tools give whatever links that path goes through. A `cwd` with no
    /// folder above it, or only the empty one, gives none.
    fn init(&mut self, line: &Value) {
        let cwd = str_at(line, "cwd").map(Path::new);
        self.folder = if self.facts.links_from_set {
            cwd.and_then(Path::parent)
                .filter(|p| !p.as_os_str().is_empty())
        } else {
            cwd
        }
        .map(Path::to_path_buf);
        self.plan_turn =
            self.facts.mode == TurnMode::Plan || str_at(line, "permissionMode") == Some("plan");
    }

    /// A thinking block's start, text and stop; a tool call's start.
    fn stream_event(&mut self, event: &Value) -> Vec<PartEvent> {
        let index = event.get("index").and_then(Value::as_u64);
        match str_at(event, "type") {
            Some("content_block_start") => match event.get("content_block") {
                Some(block) => self.block_started(block, index),
                None => Vec::new(),
            },
            Some("content_block_delta") => match event.get("delta") {
                Some(delta) => self.thinking_delta(delta),
                None => Vec::new(),
            },
            // The thought is let go at its stop: each message counts its
            // blocks from 0 again, so a later block of the same index (a
            // tool call's) ends nothing.
            Some("content_block_stop")
                if self
                    .thought
                    .as_ref()
                    .is_some_and(|thought| thought.index == index) =>
            {
                let duration_ms = self.thought.take().and_then(|thought| thought.duration_ms);
                vec![PartEvent::ThoughtEnded { duration_ms }]
            }
            _ => Vec::new(),
        }
    }

    /// A block's start: a thought's begins; a tool call's is made
    /// `pending`, its tool's name for its title, and kept by its id, save a
    /// call whose start a Plan turn holds ([`Cards::holds_start`]).
    fn block_started(&mut self, block: &Value, index: Option<u64>) -> Vec<PartEvent> {
        match str_at(block, "type") {
            Some("thinking") => {
                self.thought = Some(RunningThought {
                    index,
                    duration_ms: None,
                    texted: false,
                });
                vec![PartEvent::ThoughtStarted]
            }
            Some("tool_use") => {
                let (Some(id), Some(tool)) = (str_at(block, "id"), str_at(block, "name")) else {
                    return Vec::new();
                };
                if !makes_card(tool) || self.holds_start(tool) {
                    return Vec::new();
                }
                let call = begun(id, tool);
                self.calls.insert(id.to_owned(), call.clone());
                vec![tool_call(call)]
            }
            _ => Vec::new(),
        }
    }

    /// Whether a Plan turn holds the start of a call of `tool` for its
    /// input, whose path says whether the call is of the configuration
    /// folder's `plans`, which makes no card: a Write's, and, when that
    /// folder is known, each other file tool's ([`path_key`]).
    fn holds_start(&self, tool: &str) -> bool {
        let plans_known = self.facts.config_dir.is_some();
        self.plan_turn && (tool == "Write" || (plans_known && path_key(tool).is_some()))
    }

    /// A `thinking_delta`'s text, when it has any; a `signature_delta` and
    /// every other delta give nothing.
    fn thinking_delta(&mut self, delta: &Value) -> Vec<PartEvent> {
        if str_at(delta, "type") != Some("thinking_delta") {
            return Vec::new();
        }
        match str_at(delta, "thinking") {
            Some(text) if !text.is_empty() => {
                if let Some(thought) = &mut self.thought {
                    thought.texted = true;
                }
                vec![PartEvent::ThoughtText {
                    text: text.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// An `assistant` line: the running thought's block, then the input of
    /// each of its tool calls, in the line's order. A call whose input gives
    /// no part (a call that makes no card, or one kept for its result) is
    /// marked for [`HarnessEvent::CallNotShown`].
    fn assistant(&mut self, line: &Value) -> Vec<PartEvent> {
        let blocks = line
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let mut events = self.thinking_block(line, blocks);
        for block in blocks
            .iter()
            .filter(|block| str_at(block, "type") == Some("tool_use"))
        {
            match self.tool_use(block) {
                Some(event) => events.push(event),
                None => self.call_not_shown = true,
            }
        }
        events
    }

    /// A `tool_use` block's input: a to-do call is kept for its result,
    /// save a TodoWrite, whose list is given now; the plan is kept for its
    /// result or given now; a Plan turn's other file tool's call of the
    /// configuration folder's `plans` ([`Cards::of_plans`]) makes no card,
    /// and its result gives nothing; any other call runs, a Plan turn's
    /// Write of its plan outside that folder too.
    fn tool_use(&mut self, block: &Value) -> Option<PartEvent> {
        let (id, tool) = (str_at(block, "id")?, str_at(block, "name")?);
        let input = block.get("input").unwrap_or(&Value::Null);
        let held = match tool {
            "TaskCreate" => Held::Task {
                subject: str_at(input, "subject")?.to_owned(),
                active_form: str_at(input, "activeForm").map(str::to_owned),
            },
            "TaskUpdate" => Held::Status,
            "TaskList" => Held::List,
            "TodoWrite" => return todo_write(input),
            "ExitPlanMode" if self.plan_turn => {
                let content = str_at(input, "plan")?.to_owned();
                return Some(self.plan(id, content));
            }
            "Write" if self.plan_turn => return self.plan_turn_write(block, id, input),
            _ if self.plan_turn && self.of_plans(tool, input) => return None,
            _ => return self.call_input(block),
        };
        self.held.insert(id.to_owned(), held);
        None
    }

    /// A Plan turn's Write: of its plan ([`Cards::plan_file`]), the plan
    /// kept for its result, and a card too unless the file is in the
    /// configuration folder's `plans`; of any other file, a card. A Write of
    /// no text is no plan, and is a card as any Write is, save one into the
    /// configuration folder's `plans`, whose path goes on no card.
    fn plan_turn_write(&mut self, block: &Value, id: &str, input: &Value) -> Option<PartEvent> {
        let file = self.plan_file(input);
        match (file, str_at(input, "content")) {
            (Some(file), Some(content)) => {
                self.plan_id.get_or_insert_with(|| id.to_owned());
                self.held
                    .insert(id.to_owned(), Held::Plan(content.to_owned()));
                match file {
                    PlanFile::InPlans => None,
                    PlanFile::Elsewhere => self.call_input(block),
                }
            }
            (Some(PlanFile::InPlans), None) => None,
            (Some(PlanFile::Elsewhere) | None, _) => self.call_input(block),
        }
    }

    /// Where a Plan turn's Write of `input` puts its plan, when it writes
    /// one: a file in the configuration folder's `plans`, when that folder is
    /// known, is the plan alone, and its path (a home path) is put on no
    /// card; any other Markdown file, wherever it is (a project may keep its
    /// plans in its own folder), is the plan and is shown as a Write card
    /// with its path, so no file a Plan turn changes is hidden. With the
    /// folder unknown, every Markdown file is shown so.
    fn plan_file(&self, input: &Value) -> Option<PlanFile> {
        let path = Path::new(str_at(input, "file_path")?);
        if self.in_plans(input, "file_path") {
            Some(PlanFile::InPlans)
        } else if is_markdown(path) {
            Some(PlanFile::Elsewhere)
        } else {
            None
        }
    }

    /// Whether a call of `tool` with `input`, a file tool other than a
    /// Write, is of the configuration folder's `plans` ([`Cards::in_plans`],
    /// at its [`path_key`]).
    fn of_plans(&self, tool: &str, input: &Value) -> bool {
        tool != "Write" && path_key(tool).is_some_and(|key| self.in_plans(input, key))
    }

    /// Whether the path `input` gives at `key` is the configuration
    /// folder's `plans` or inside it; never when that folder is not known.
    fn in_plans(&self, input: &Value, key: &str) -> bool {
        let Some(path) = str_at(input, key) else {
            return false;
        };
        self.facts
            .config_dir
            .as_ref()
            .is_some_and(|config| is_inside(Path::new(path), &config.join("plans")))
    }

    /// The plan part of `content`, under the turn's plan id (`id` when the
    /// turn has none yet). It has no path: a plan's Write outside the known
    /// `plans` folder (or any plan Write when that folder is unknown) shows
    /// its path on its own card; one inside it, and an `ExitPlanMode` plan,
    /// has no card at all.
    fn plan(&mut self, id: &str, content: String) -> PartEvent {
        let plan_id = self.plan_id.get_or_insert_with(|| id.to_owned()).clone();
        PartEvent::Plan(Box::new(PlanPart {
            form: PlanForm::Markdown,
            plan_id,
            content,
            path: None,
            meta: FoldMeta { more: false },
        }))
    }

    /// The running thought's block of an `assistant` line: its length is
    /// kept for the thought's stop, and its text is given when none of it
    /// streamed (a version that writes it only here).
    fn thinking_block(&mut self, line: &Value, blocks: &[Value]) -> Vec<PartEvent> {
        let Some(thought) = &mut self.thought else {
            return Vec::new();
        };
        let Some(block) = blocks
            .iter()
            .find(|block| str_at(block, "type") == Some("thinking"))
        else {
            return Vec::new();
        };
        if let Some(duration_ms) = line.get("thinking_duration_ms").and_then(Value::as_u64) {
            thought.duration_ms = Some(duration_ms);
        }
        match str_at(block, "thinking") {
            Some(text) if !thought.texted && !text.is_empty() => {
                thought.texted = true;
                vec![PartEvent::ThoughtText {
                    text: text.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// A `user` line's tool results, each matched to its call by id. The
    /// line's `tool_use_result` is a result's only when the line holds that
    /// one result; the plan needs none, its text kept from its Write's input.
    fn user(&mut self, line: &Value) -> Vec<PartEvent> {
        let results: Vec<&Value> = line
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|block| str_at(block, "type") == Some("tool_result"))
                    .collect()
            })
            .unwrap_or_default();
        let tool_use_result = match results.len() {
            1 => line.get("tool_use_result"),
            _ => None,
        };
        results
            .into_iter()
            .flat_map(|result| self.result(result, tool_use_result))
            .collect()
    }

    /// A `tool_result` block: its call's end, then the artifact a Write
    /// made; then a held call's part when it did not fail. A plan's Write
    /// shown as a card gives its card's end and the plan, never an artifact.
    fn result(&mut self, result: &Value, tool_use_result: Option<&Value>) -> Vec<PartEvent> {
        let Some(id) = str_at(result, "tool_use_id") else {
            return Vec::new();
        };
        let held = self.held.remove(id);
        let ended = self.call_ended(result, tool_use_result);
        let artifact = match (&ended, &held) {
            (Some(PartEvent::ToolCall(call)), None) => self.artifact(call, tool_use_result),
            _ => None,
        };
        let failed = result.get("is_error").and_then(Value::as_bool) == Some(true);
        let part = held
            .filter(|_| !failed)
            .and_then(|held| self.held_result(id, held, tool_use_result));
        ended.into_iter().chain(artifact).chain(part).collect()
    }

    /// The part a held call's result gives: the plan, from the text its
    /// input gave; or, from `result`, the result's own object, a task added,
    /// a task's status when it changed to one the list knows, or the
    /// program's whole list. A to-do call whose result has no object of its
    /// own (one of several results on a line) gives nothing.
    fn held_result(&mut self, id: &str, held: Held, result: Option<&Value>) -> Option<PartEvent> {
        let change = match held {
            Held::Plan(content) => return Some(self.plan(id, content)),
            Held::Task {
                subject,
                active_form,
            } => TodoChange::Added {
                task_id: str_at(result?.get("task")?, "id")?.to_owned(),
                content: subject,
                active_form,
            },
            Held::Status => {
                let result = result?;
                if result.get("success").and_then(Value::as_bool) != Some(true) {
                    return None;
                }
                TodoChange::Status {
                    task_id: str_at(result, "taskId")?.to_owned(),
                    status: entry_status(result.pointer("/statusChange/to")?)?,
                }
            }
            Held::List => TodoChange::Resync(
                result?
                    .get("tasks")?
                    .as_array()?
                    .iter()
                    .filter_map(listed_task)
                    .collect(),
            ),
        };
        Some(PartEvent::Todo(change))
    }

    /// The artifact a Write that ended well made: a new document in the
    /// agent's folder, or one the turn made before, written again. Its path
    /// is kept for a later write.
    fn artifact(&mut self, call: &ToolCall, tool_use_result: Option<&Value>) -> Option<PartEvent> {
        if call.meta.tool != "Write" || call.status != ToolStatus::Completed {
            return None;
        }
        let result = tool_use_result?;
        let path = str_at(result, "filePath")?;
        if str_at(result, "type") != Some("create") && !self.artifacts.contains(path) {
            return None;
        }
        let link = link_of(path, self.folder.as_deref()?, str_at(result, "content"))?;
        self.artifacts.insert(path.to_owned());
        Some(PartEvent::Artifact(Box::new(link)))
    }
}

/// A `system` `thinking_tokens` line's estimate of the running thought.
fn thinking_tokens(line: &Value) -> Vec<PartEvent> {
    line.get("estimated_tokens")
        .and_then(Value::as_u64)
        .map(|estimated| PartEvent::ThinkingTokens { estimated })
        .into_iter()
        .collect()
}

/// The string at `key` of `v`.
fn str_at<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

/// A TodoWrite's list: each of its entries with words and a status the
/// list knows.
fn todo_write(input: &Value) -> Option<PartEvent> {
    let todos = input.get("todos")?.as_array()?;
    let entries = todos
        .iter()
        .filter_map(|todo| {
            entry(
                str_at(todo, "content")?,
                todo.get("status")?,
                str_at(todo, "activeForm"),
                None,
            )
        })
        .collect();
    Some(PartEvent::Todo(TodoChange::Replaced(entries)))
}

/// An entry of the program's own list (`TaskList`'s), by its task id; its
/// `blockedBy` is not kept.
fn listed_task(task: &Value) -> Option<PlanEntry> {
    entry(
        str_at(task, "subject")?,
        task.get("status")?,
        None,
        Some(str_at(task, "id")?),
    )
}

/// A to-do entry of medium priority, when `status` is one the list knows.
fn entry(
    content: &str,
    status: &Value,
    active_form: Option<&str>,
    task_id: Option<&str>,
) -> Option<PlanEntry> {
    Some(PlanEntry {
        content: content.to_owned(),
        priority: Priority::Medium,
        status: entry_status(status)?,
        meta: EntryMeta {
            active_form: active_form.map(str::to_owned),
            task_id: task_id.map(str::to_owned),
        },
    })
}

/// A to-do status in the program's words: `pending`, `in_progress` or
/// `completed`.
fn entry_status(status: &Value) -> Option<EntryStatus> {
    match status.as_str()? {
        "pending" => Some(EntryStatus::Pending),
        "in_progress" => Some(EntryStatus::InProgress),
        "completed" => Some(EntryStatus::Completed),
        _ => None,
    }
}

/// The link to the file at `path`, when it is a document inside `folder`;
/// `content` is its text.
fn link_of(path: &str, folder: &Path, content: Option<&str>) -> Option<ResourceLink> {
    let file = Path::new(path);
    if !is_inside(file, folder) {
        return None;
    }
    Some(ResourceLink {
        link: LinkType::ResourceLink,
        uri: format!("file://{path}"),
        name: file.file_name()?.to_str()?.to_owned(),
        mime_type: Some(mime_of(file)?.to_owned()),
        title: None,
        size: content.and_then(|text| u64::try_from(text.len()).ok()),
        meta: LinkMeta {
            relative_path: file.strip_prefix(folder).ok()?.to_str()?.to_owned(),
            more: false,
        },
    })
}

/// The input key holding the path a file tool's call is of: a Write's, an
/// Edit's, a MultiEdit's and a Read's file, at `file_path`; a Grep's, a
/// Glob's and an LS's folder or file, at `path`. `None` for any other tool:
/// a command or a prompt that names a path is shown as written.
fn path_key(tool: &str) -> Option<&'static str> {
    match tool {
        "Write" | "Edit" | "MultiEdit" | "Read" => Some("file_path"),
        "Grep" | "Glob" | "LS" => Some("path"),
        _ => None,
    }
}

/// Whether `path` is inside `folder`, read by path component, so
/// `/work/app2` is not inside `/work/app`; a path with a `..` component is
/// never inside. Neither is read on the disk.
fn is_inside(path: &Path, folder: &Path) -> bool {
    !path
        .components()
        .any(|component| component == Component::ParentDir)
        && path.starts_with(folder)
}

/// A document's media type, by its file's extension in any case; `None`
/// for a file that is no document.
fn mime_of(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "md" | "markdown" => "text/markdown",
        "html" | "htm" => "text/html",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "csv" => "text/csv",
        _ => return None,
    })
}

/// Whether `path` names a Markdown file (`.md` or `.markdown`, in any case,
/// as [`mime_of`] reads them).
fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        })
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::parts::EntryStatus::{Completed, InProgress};
    use helmsmith_protocol::parts::{
        EntryStatus, PlanPart, Priority, ResourceLink, ToolCallContent, ToolStatus,
    };
    use serde_json::{json, Value};

    use super::*;
    use crate::harness::claude::ClaudeLines;
    use crate::harness::run::RunParser;
    use crate::harness::TodoChange;
    use crate::program_hold::RunEnd;

    /// The text of the fixture `name`.
    fn fixture(name: &str) -> String {
        let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    pub(super) fn lines_of(name: &str) -> Vec<Value> {
        fixture(name)
            .lines()
            .enumerate()
            .map(|(n, line)| {
                serde_json::from_str(line).unwrap_or_else(|e| panic!("{name}:{n}: {e}"))
            })
            .collect()
    }

    /// The part events of `lines`, through one [`Cards`].
    pub(super) fn cards_of_lines(lines: &[Value]) -> Vec<HarnessEvent> {
        let mut cards = Cards::new(TurnFacts::default());
        lines.iter().flat_map(|line| cards.line(line)).collect()
    }

    /// The part events of every line of the fixture `name`, through one
    /// [`Cards`].
    pub(super) fn cards_of(name: &str) -> Vec<HarnessEvent> {
        cards_of_lines(&lines_of(name))
    }

    /// Every event of the fixture `name` through [`ClaudeLines`], so a part
    /// event is seen among the line's other events.
    fn parts_of(name: &str) -> Vec<HarnessEvent> {
        let mut lines = ClaudeLines::new(TurnFacts::default());
        fixture(name)
            .lines()
            .enumerate()
            .flat_map(|(n, line)| {
                lines
                    .line(line)
                    .unwrap_or_else(|e| panic!("{name}:{n}: {e}"))
            })
            .collect()
    }

    fn part(event: PartEvent) -> HarnessEvent {
        HarnessEvent::Part(event)
    }

    /// The text of every `ThoughtText`, joined.
    fn thought_texts(events: &[HarnessEvent]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtText { text }) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The duration of every `ThoughtEnded`, in order.
    fn ended(events: &[HarnessEvent]) -> Vec<Option<u64>> {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtEnded { duration_ms }) => Some(*duration_ms),
                _ => None,
            })
            .collect()
    }

    /// The thinking fixture's lines from its thought's start to its stop:
    /// the counts, the deltas, the signature, the `assistant` line.
    fn thinking_lines() -> Vec<Value> {
        let lines = lines_of("claude_cards_thinking.jsonl");
        let at = |kind: &str| {
            lines
                .iter()
                .position(|line| line["event"]["type"] == kind)
                .unwrap_or_else(|| panic!("no {kind}"))
        };
        lines[at("content_block_start")..=at("content_block_stop")].to_vec()
    }

    /// Every tool call of `events`, in order.
    pub(super) fn tool_calls(events: &[HarnessEvent]) -> impl Iterator<Item = &ToolCall> {
        events.iter().filter_map(|e| match e {
            HarnessEvent::Part(PartEvent::ToolCall(call)) => Some(call.as_ref()),
            _ => None,
        })
    }

    /// The last of each tool call `events` give, in the order their ids
    /// first came.
    pub(super) fn last_call_by_id(events: &[HarnessEvent]) -> Vec<ToolCall> {
        let mut calls: Vec<ToolCall> = Vec::new();
        for call in tool_calls(events) {
            match calls
                .iter_mut()
                .find(|kept| kept.tool_call_id == call.tool_call_id)
            {
                Some(kept) => *kept = call.clone(),
                None => calls.push(call.clone()),
            }
        }
        calls
    }

    /// `lines` as a sub-agent's: each marked with the tool call that
    /// started it.
    fn as_sub_agent(lines: &[Value]) -> Vec<Value> {
        lines
            .iter()
            .cloned()
            .map(|mut line| {
                line["parent_tool_use_id"] = json!("toolu_fx_09");
                line
            })
            .collect()
    }

    /// The part events of `lines`, through one [`Cards`] given `facts`.
    fn cards_of_with_lines(lines: &[Value], facts: TurnFacts) -> Vec<HarnessEvent> {
        let mut cards = Cards::new(facts);
        lines.iter().flat_map(|line| cards.line(line)).collect()
    }

    /// The part events of every line of the fixture `name`, through one
    /// [`Cards`] given `facts`.
    fn cards_of_with(name: &str, facts: TurnFacts) -> Vec<HarnessEvent> {
        cards_of_with_lines(&lines_of(name), facts)
    }

    /// Every to-do change of `events`, in order.
    fn todo_changes(events: &[HarnessEvent]) -> Vec<TodoChange> {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::Todo(change)) => Some(change.clone()),
                _ => None,
            })
            .collect()
    }

    /// The task id and status of each `Status` change of `changes`.
    fn statuses(changes: &[TodoChange]) -> Vec<(&str, EntryStatus)> {
        changes
            .iter()
            .filter_map(|change| match change {
                TodoChange::Status { task_id, status } => Some((task_id.as_str(), *status)),
                _ => None,
            })
            .collect()
    }

    /// Every plan of `events`, in order.
    fn plans_of(events: &[HarnessEvent]) -> Vec<&PlanPart> {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::Plan(plan)) => Some(plan.as_ref()),
                _ => None,
            })
            .collect()
    }

    /// Every artifact of `events`, in order.
    fn artifacts_of(events: &[HarnessEvent]) -> Vec<ResourceLink> {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::Artifact(link)) => Some(link.as_ref().clone()),
                _ => None,
            })
            .collect()
    }

    /// The tool of each card of `events`, in the order the cards first
    /// came.
    fn tools_of(events: &[HarnessEvent]) -> Vec<String> {
        last_call_by_id(events)
            .into_iter()
            .map(|call| call.meta.tool)
            .collect()
    }

    /// The id of the fixture `name`'s first call of `tool`.
    fn tool_use_id_of(name: &str, tool: &str) -> String {
        lines_of(name)
            .iter()
            .filter(|line| line["type"] == "assistant")
            .filter_map(|line| line["message"]["content"].as_array())
            .flatten()
            .find(|block| block["type"] == "tool_use" && block["name"] == tool)
            .and_then(|block| block["id"].as_str())
            .unwrap_or_else(|| panic!("{name} has no {tool} call"))
            .to_owned()
    }

    /// A part event's part as JSON, every field as it would be stored;
    /// `null` for an event that holds no words.
    fn part_json(event: &HarnessEvent) -> Value {
        let HarnessEvent::Part(part) = event else {
            return Value::Null;
        };
        match part {
            PartEvent::ToolCall(call) => serde_json::to_value(call),
            PartEvent::Plan(plan) => serde_json::to_value(plan),
            PartEvent::Artifact(link) => serde_json::to_value(link),
            PartEvent::Todo(TodoChange::Replaced(entries) | TodoChange::Resync(entries)) => {
                serde_json::to_value(entries)
            }
            PartEvent::Todo(TodoChange::Added {
                task_id,
                content,
                active_form,
            }) => Ok(json!([task_id, content, active_form])),
            PartEvent::Todo(TodoChange::Status { task_id, .. }) => Ok(json!(task_id)),
            PartEvent::ThoughtText { text } => Ok(json!(text)),
            PartEvent::ThoughtStarted
            | PartEvent::ThinkingTokens { .. }
            | PartEvent::ThoughtEnded { .. } => Ok(Value::Null),
        }
        .unwrap_or_else(|e| panic!("{e}"))
    }

    /// The plan fixture's lines with its init line's mode changed to
    /// `bypassPermissions`: no Plan turn.
    fn not_plan_mode() -> Vec<Value> {
        let mut lines = lines_of("claude_cards_plan.jsonl");
        for line in &mut lines {
            if line["type"] == "system" && line["subtype"] == "init" {
                line["permissionMode"] = json!("bypassPermissions");
            }
        }
        lines
    }

    /// An init line, written here in the recorded shape: the turn's folder
    /// and its mode.
    fn init_line(cwd: &str, mode: &str) -> Value {
        json!({"type": "system", "subtype": "init", "cwd": cwd, "permissionMode": mode,
            "session_id": "session-fx-99"})
    }

    /// An `assistant` line holding one call of `tool` with `input`.
    fn call_line(id: &str, tool: &str, input: Value) -> Value {
        json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
            {"type": "tool_use", "id": id, "name": tool, "input": input},
        ]}})
    }

    /// A `user` line holding the result of the call `id`, an error when
    /// `failed`, with its `tool_use_result`.
    fn result_line(id: &str, failed: bool, tool_use_result: Value) -> Value {
        json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "content": "Done", "is_error": failed},
        ]}, "tool_use_result": tool_use_result})
    }

    /// A Write's lines, written here in the recorded shapes: its start, its
    /// input, and its result, of `kind` `create` or `update`.
    fn write_lines(id: &str, path: &str, content: &str, kind: &str) -> [Value; 3] {
        [
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": id, "name": "Write", "input": {}}}}),
            call_line(id, "Write", json!({"file_path": path, "content": content})),
            result_line(
                id,
                false,
                json!({"type": kind, "filePath": path, "content": content,
                    "structuredPatch": [], "originalFile": null, "userModified": false}),
            ),
        ]
    }

    /// A call's lines, written here in the recorded shapes: its start, its
    /// input, and its result with `tool_use_result`.
    fn call_lines(id: &str, tool: &str, input: Value, tool_use_result: Value) -> [Value; 3] {
        [
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": id, "name": tool, "input": {}}}}),
            call_line(id, tool, input),
            result_line(id, false, tool_use_result),
        ]
    }

    /// A Plan turn in `/work/app` that writes its plan into `plan`, then
    /// edits it, edits it again with a call of several edits, and reads it;
    /// then edits and reads `other`.
    fn plan_file_edited_and_read(plan: &str, other: &str) -> Vec<Value> {
        let edit = |id: &str, path: &str| {
            call_lines(
                id,
                "Edit",
                json!({"file_path": path, "old_string": "one", "new_string": "two"}),
                json!({"filePath": path, "oldString": "one", "newString": "two",
                    "originalFile": "# Plan\n\nStep one.\n", "structuredPatch": [
                        {"oldStart": 3, "oldLines": 1, "newStart": 3, "newLines": 1,
                            "lines": ["-Step one.", "+Step two."]}],
                    "userModified": false, "replaceAll": false}),
            )
        };
        let read = |id: &str, path: &str| {
            call_lines(
                id,
                "Read",
                json!({"file_path": path}),
                json!({"type": "text", "file": {"filePath": path,
                    "content": "# Plan\n\nStep two.\n", "numLines": 3, "startLine": 1,
                    "totalLines": 3}}),
            )
        };
        let edits = json!([{"old_string": "two", "new_string": "three"}]);
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(write_lines(
            "toolu_fx_93",
            plan,
            "# Plan\n\nStep one.\n",
            "create",
        ));
        lines.extend(edit("toolu_fx_94", plan));
        lines.extend(call_lines(
            "toolu_fx_95",
            "MultiEdit",
            json!({"file_path": plan, "edits": edits}),
            json!({"filePath": plan, "edits": edits,
                "originalFile": "# Plan\n\nStep two.\n", "structuredPatch": [
                    {"oldStart": 3, "oldLines": 1, "newStart": 3, "newLines": 1,
                        "lines": ["-Step two.", "+Step three."]}],
                "userModified": false}),
        ));
        lines.extend(read("toolu_fx_96", plan));
        lines.extend(edit("toolu_fx_97", other));
        lines.extend(read("toolu_fx_98", other));
        lines
    }

    /// A Plan turn whose plan goes into a folder of the project, as a
    /// project's own plans folder puts it.
    fn plan_turn_write_inside() -> Vec<Value> {
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(write_lines(
            "toolu_fx_83",
            "/work/app/plans-here/a-plan.md",
            "# Plan\n",
            "create",
        ));
        lines
    }

    /// The configuration folder the plan fixture names.
    fn config() -> TurnFacts {
        TurnFacts {
            config_dir: Some("/config".into()),
            ..TurnFacts::default()
        }
    }

    #[test]
    fn a_summarized_thought_starts_streams_counts_and_ends_with_its_duration() {
        let events = cards_of("claude_cards_thinking.jsonl");
        assert_eq!(events.first(), Some(&part(PartEvent::ThoughtStarted)));
        let text: String = thought_texts(&events);
        assert_eq!(
            text.len(),
            232,
            "the deltas once, not the assistant line's copy too"
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. })))
                .count(),
            18,
            "one for each delta that holds text, as it streams"
        );
        assert!(
            events
                .iter()
                .filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. })))
                .count()
                >= 2
        );
        assert_eq!(ended(&events), [Some(1809)]);
        let at_end = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. })))
            .unwrap();
        assert!(!events[at_end..]
            .iter()
            .any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. }))));
    }

    #[test]
    fn a_thought_with_no_text_keeps_its_count_and_duration() {
        let events = cards_of("claude_cards_thinking_omitted.jsonl");
        assert_eq!(thought_texts(&events), "");
        assert_eq!(ended(&events), [Some(880)]);
        assert!(events
            .iter()
            .any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. }))));
    }

    #[test]
    fn unrecorded_a_thought_whose_text_comes_only_on_the_assistant_line() {
        let lines = [
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": ""}}}),
            json!({"type": "assistant", "parent_tool_use_id": null, "thinking_duration_ms": 1200,
                "message": {"content": [{"type": "thinking", "thinking": "Why", "signature": "sig"}]}}),
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_stop", "index": 0}}),
        ];
        assert_eq!(
            cards_of_lines(&lines),
            [
                part(PartEvent::ThoughtStarted),
                part(PartEvent::ThoughtText { text: "Why".into() }),
                part(PartEvent::ThoughtEnded {
                    duration_ms: Some(1200)
                }),
            ]
        );
    }

    #[test]
    fn each_message_s_thought_ends_once_though_indexes_start_again() {
        // Three of the six messages open with a thought at index 0; the other three open with
        // an Edit, a text and a Read at index 0, after a thought at index 0 has stopped.
        let marks: Vec<&str> = cards_of("claude_cards_edits.jsonl")
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtStarted) => Some("start"),
                HarnessEvent::Part(PartEvent::ThoughtEnded { .. }) => Some("end"),
                _ => None,
            })
            .collect();
        assert_eq!(marks, ["start", "end", "start", "end", "start", "end"]);
    }

    #[test]
    fn a_sub_agent_s_thinking_gives_nothing() {
        assert!(
            !cards_of_lines(&thinking_lines()).is_empty(),
            "the main agent's lines make a thought"
        );
        assert!(cards_of_lines(&as_sub_agent(&thinking_lines())).is_empty());
    }

    #[test]
    fn text_and_thought_events_keep_the_order_of_their_lines() {
        let events = parts_of("claude_cards_thinking.jsonl");
        let ended = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. })))
            .unwrap();
        let text = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::AssistantText { .. }))
            .unwrap();
        assert!(ended < text);
    }

    #[test]
    fn a_turn_s_facts_and_cards_print_no_folder() {
        let facts = TurnFacts {
            config_dir: Some("/config-s3cr3t".into()),
            ..TurnFacts::default()
        };
        let mut cards = Cards::new(facts.clone());
        cards.line(&thinking_lines()[0]);
        for printed in [format!("{facts:?}"), format!("{cards:?}")] {
            assert!(printed.contains("config_dir_known: true"), "{printed}");
            assert!(!printed.contains("s3cr3t"), "the folder is printed");
        }
    }

    #[test]
    fn the_to_do_turn_adds_two_tasks_and_moves_them_to_done() {
        let todos = todo_changes(&cards_of("claude_cards_todo.jsonl"));
        assert_eq!(todos.len(), 6);
        assert!(
            matches!(&todos[0], TodoChange::Added { task_id, active_form: Some(_), .. } if task_id == "1")
        );
        assert!(
            matches!(&todos[0], TodoChange::Added { content, active_form: Some(a), .. }
                if content == "Add sub and mul to calc.py" && a == "Adding sub and mul"),
            "the task's subject and its words while it runs"
        );
        assert!(matches!(&todos[1], TodoChange::Added { task_id, .. } if task_id == "2"));
        assert_eq!(
            statuses(&todos[2..]),
            [
                ("1", InProgress),
                ("1", Completed),
                ("2", InProgress),
                ("2", Completed)
            ]
        );
    }

    #[test]
    fn a_resumed_turn_resyncs_its_list_then_adds_to_it() {
        let todos = todo_changes(&cards_of("claude_cards_todo_resume.jsonl"));
        let TodoChange::Resync(entries) = &todos[0] else {
            panic!("the TaskList first")
        };
        assert_eq!(
            entries
                .iter()
                .map(|e| (e.meta.task_id.as_deref(), e.status))
                .collect::<Vec<_>>(),
            [(Some("1"), Completed), (Some("2"), Completed)]
        );
        assert_eq!(
            entries
                .iter()
                .map(|e| e.content.as_str())
                .collect::<Vec<_>>(),
            ["Add sub and mul to calc.py", "Verify calc imports"]
        );
        assert!(entries
            .iter()
            .all(|e| e.meta.active_form.is_none() && e.priority == Priority::Medium));
        assert!(matches!(&todos[1], TodoChange::Added { task_id, .. } if task_id == "3"));
    }

    #[test]
    fn unrecorded_todo_write_replaces_the_list() {
        // written here: an assistant line with TodoWrite {todos: [{content, status: "in_progress", activeForm}]}
        let lines = [call_line(
            "toolu_fx_70",
            "TodoWrite",
            json!({"todos": [{"content": "Add sub", "status": "in_progress",
                "activeForm": "Adding sub"}]}),
        )];
        assert!(
            matches!(&todo_changes(&cards_of_lines(&lines))[..], [TodoChange::Replaced(e)] if e.len() == 1)
        );
        assert!(
            matches!(&todo_changes(&cards_of_lines(&lines))[..], [TodoChange::Replaced(e)]
                if e[0].content == "Add sub" && e[0].status == InProgress
                    && e[0].meta.active_form.as_deref() == Some("Adding sub")),
            "the entry's words, status and words while it runs"
        );
    }

    #[test]
    fn a_plan_turn_s_plan_write_is_the_plan_and_its_path_is_in_no_part() {
        let events = cards_of_with(
            "claude_cards_plan.jsonl",
            TurnFacts {
                config_dir: Some("/config".into()),
                ..TurnFacts::default()
            },
        );
        let plans: Vec<&PlanPart> = plans_of(&events);
        assert_eq!(plans.len(), 1);
        assert_eq!(
            (plans[0].path.clone(), plans[0].plan_id.clone()),
            (None, tool_use_id_of("claude_cards_plan.jsonl", "Write"))
        );
        assert!(plans[0].content.starts_with('#'));
        assert_eq!(
            tools_of(&events),
            ["Bash"],
            "no card for the plan's Write or the ToolSearch"
        );
        assert!(events
            .iter()
            .all(|e| !format!("{:?}", part_json(e)).contains("/config")));
        let first_line = plans[0].content.lines().next().unwrap_or_default();
        assert!(
            tool_calls(&events).all(|call| !json!(call).to_string().contains(first_line)),
            "the plan's text is on no card"
        );
        // the control: where the same Write is a card, the same scans find its path and its
        // text, in its diffs and its Diff
        let control = cards_of_with_lines(&not_plan_mode(), config());
        assert!(control
            .iter()
            .any(|e| format!("{:?}", part_json(e)).contains("/config")));
        assert!(tool_calls(&control).any(|call| json!(call).to_string().contains(first_line)));
        let write = tool_calls(&control)
            .filter(|call| call.meta.tool == "Write")
            .last()
            .unwrap_or_else(|| panic!("no Write card"));
        assert!(write.meta.diffs[0].path.starts_with("/config/plans/"));
        assert!(write.content.iter().any(|item| matches!(item,
            ToolCallContent::Diff(diff) if diff.path.starts_with("/config/plans/")
                && diff.new_text == plans[0].content)));
    }

    /// The path of each location of `call`.
    fn paths_of(call: &ToolCall) -> Vec<&str> {
        call.locations.iter().map(|l| l.path.as_str()).collect()
    }

    #[test]
    fn where_the_folder_is_unknown_or_spelled_otherwise_the_plan_s_write_is_a_card_too() {
        // the recorded plan: its Write is shown too, with its path
        for facts in [
            TurnFacts::default(),
            TurnFacts {
                config_dir: Some("/elsewhere/config".into()),
                ..TurnFacts::default()
            },
        ] {
            let events = cards_of_with("claude_cards_plan.jsonl", facts);
            assert_eq!(plans_of(&events).len(), 1);
            assert_eq!(tools_of(&events), ["Bash", "Write"]);
            let calls = last_call_by_id(&events);
            assert!(paths_of(&calls[1])[0].starts_with("/config/plans/"));
        }
    }

    #[test]
    fn a_plan_turn_s_markdown_write_in_the_agent_s_folder_is_the_plan_and_a_card() {
        // written here: a Plan turn's Write of Markdown inside the folder, as a project's own
        // plans folder puts it: the plan, and a card with its path and its diff, and no
        // artifact, whether the folder is known or not
        for facts in [TurnFacts::default(), config()] {
            let inside = cards_of_with_lines(&plan_turn_write_inside(), facts);
            let plans = plans_of(&inside);
            assert_eq!(
                plans
                    .iter()
                    .map(|p| (p.content.as_str(), p.path.as_deref()))
                    .collect::<Vec<_>>(),
                [("# Plan\n", None)]
            );
            assert_eq!(tools_of(&inside), ["Write"]);
            assert!(artifacts_of(&inside).is_empty(), "no artifact");
            let card = &last_call_by_id(&inside)[0];
            assert_eq!(card.status, ToolStatus::Completed);
            assert_eq!(paths_of(card), ["/work/app/plans-here/a-plan.md"]);
            assert_eq!(card.meta.diffs[0].path, "/work/app/plans-here/a-plan.md");
            // the card's end, then the plan
            let ended = inside.iter().position(|e| {
                matches!(e, HarnessEvent::Part(PartEvent::ToolCall(call))
                    if call.status == ToolStatus::Completed)
            });
            let plan = inside
                .iter()
                .position(|e| matches!(e, HarnessEvent::Part(PartEvent::Plan(_))));
            assert_eq!(plan, ended.map(|at| at + 1));
        }
    }

    #[test]
    fn a_plan_turn_s_file_is_its_plan_without_an_init_line() {
        // written here: a Write of a plan file in a stream with no init line, so only the
        // daemon's facts say the turn is Plan; into the configuration folder's plans, and into
        // a folder of the project, as a project's own plans folder puts it
        let facts = |mode| TurnFacts { mode, ..config() };
        for (path, plan_turn_cards) in [
            ("/config/plans/x.md", &[][..]),
            ("/work/app/plans-here/x.md", &["Write"][..]),
        ] {
            let lines = write_lines("toolu_fx_108", path, "# Plan\n", "create");
            assert!(lines.iter().all(|line| line["subtype"] != "init"));
            let planned = cards_of_with_lines(&lines, facts(TurnMode::Plan));
            assert_eq!(
                plans_of(&planned)
                    .iter()
                    .map(|p| p.content.as_str())
                    .collect::<Vec<_>>(),
                ["# Plan\n"],
                "{path}"
            );
            assert_eq!(tools_of(&planned), plan_turn_cards, "{path}");
            let worked = cards_of_with_lines(&lines, facts(TurnMode::Agent));
            assert!(
                plans_of(&worked).is_empty(),
                "{path}: an Agent turn's Write"
            );
            assert_eq!(tools_of(&worked), ["Write"], "{path}");
        }
    }

    #[test]
    fn unrecorded_a_plan_turn_s_write_of_claude_md_is_shown_with_its_path() {
        // written here: a Plan turn that writes the project's CLAUDE.md, the configuration
        // folder known, then a Markdown write that failed
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(write_lines(
            "toolu_fx_89",
            "/work/app/CLAUDE.md",
            "Run the tests first.\n",
            "update",
        ));
        let events = cards_of_with_lines(&lines, config());
        assert_eq!(tools_of(&events), ["Write"]);
        let card = &last_call_by_id(&events)[0];
        assert_eq!(
            (card.title.as_str(), card.status),
            ("/work/app/CLAUDE.md", ToolStatus::Completed)
        );
        assert_eq!(paths_of(card), ["/work/app/CLAUDE.md"]);
        assert_eq!(
            plans_of(&events).len(),
            1,
            "a Plan turn's Markdown is its plan too"
        );
        lines.extend(write_lines(
            "toolu_fx_90",
            "/work/app/docs/x.md",
            "y\n",
            "create",
        ));
        if let Some(last) = lines.last_mut() {
            last["message"]["content"][0]["is_error"] = json!(true);
        }
        let events = cards_of_with_lines(&lines, config());
        let calls = last_call_by_id(&events);
        assert_eq!(
            calls.iter().map(|c| c.status).collect::<Vec<_>>(),
            [ToolStatus::Completed, ToolStatus::Failed]
        );
        assert_eq!(plans_of(&events).len(), 1, "the failed write is no plan");
    }

    #[test]
    fn outside_a_plan_turn_a_write_into_the_plans_folder_is_a_card() {
        // the plan fixture's lines with permissionMode "bypassPermissions"
        let events = cards_of_with_lines(
            &not_plan_mode(),
            TurnFacts {
                config_dir: Some("/config".into()),
                ..TurnFacts::default()
            },
        );
        assert!(plans_of(&events).is_empty());
        assert_eq!(tools_of(&events), ["Bash", "Write"]);
    }

    #[test]
    fn unrecorded_a_plan_turn_s_other_write_is_a_card_made_at_its_input() {
        // written here: a Plan turn's Write of a file that is not Markdown
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(write_lines(
            "toolu_fx_84",
            "/work/app/notes.txt",
            "x\n",
            "create",
        ));
        let events = cards_of_lines(&lines);
        assert!(plans_of(&events).is_empty());
        assert_eq!(
            tool_calls(&events).map(|c| c.status).collect::<Vec<_>>(),
            [ToolStatus::InProgress, ToolStatus::Completed],
            "no card at its start, whose path is not known yet"
        );
    }

    #[test]
    fn unrecorded_a_plan_turn_s_markdown_write_with_no_text_is_a_card_and_no_plan() {
        // written here: a Plan turn's Write whose input holds no string content, refused by the
        // program, outside the plans folder and then inside it
        let refused_write = |id: &str, path: &str| {
            [
                call_line(id, "Write", json!({"file_path": path})),
                result_line(id, true, json!("Error: content is required")),
            ]
        };
        for facts in [TurnFacts::default(), config()] {
            let mut lines = vec![init_line("/work/app", "plan")];
            lines.extend(refused_write("toolu_fx_91", "/work/app/CLAUDE.md"));
            let events = cards_of_with_lines(&lines, facts);
            assert!(plans_of(&events).is_empty(), "no plan");
            let calls = last_call_by_id(&events);
            assert_eq!(tools_of(&events), ["Write"], "the write is shown");
            assert_eq!(
                (calls[0].status, paths_of(&calls[0])),
                (ToolStatus::Failed, vec!["/work/app/CLAUDE.md"])
            );
        }
        // inside the configuration folder's plans its path is still put on no card
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(refused_write("toolu_fx_92", "/config/plans/p.md"));
        let events = cards_of_with_lines(&lines, config());
        assert!(plans_of(&events).is_empty() && tools_of(&events).is_empty());
    }

    #[test]
    fn unrecorded_a_plan_turn_s_edits_and_read_of_its_plan_file_make_no_card() {
        // written here: a later Plan turn's Edit, MultiEdit and Read of the plan it wrote into
        // the configuration folder's plans: the plan, and no card of the three from their
        // start on
        let lines = plan_file_edited_and_read("/config/plans/p.md", "/work/app/notes.md");
        let events = cards_of_with_lines(&lines, config());
        let plans = plans_of(&events);
        assert_eq!(
            plans.iter().map(|p| p.content.as_str()).collect::<Vec<_>>(),
            ["# Plan\n\nStep one.\n"],
            "one plan, from the Write"
        );
        let ids: Vec<String> = tool_calls(&events)
            .map(|call| call.tool_call_id.clone())
            .collect();
        for id in ["toolu_fx_93", "toolu_fx_94", "toolu_fx_95", "toolu_fx_96"] {
            assert!(!ids.iter().any(|kept| kept == id), "{id} made a card");
        }
        assert!(events
            .iter()
            .all(|e| !format!("{:?}", part_json(e)).contains("/config")));
    }

    /// A Plan turn in `/work/app` that searches the folder `/config/plans`
    /// with a Grep, lists it with an LS, finds a file in it with a Glob, then
    /// searches `/work/app`.
    fn plans_folder_searched() -> Vec<Value> {
        let mut lines = vec![init_line("/work/app", "plan")];
        for (id, tool, input, result) in [
            (
                "toolu_fx_103",
                "Grep",
                json!({"pattern": "Step", "path": "/config/plans"}),
                json!({"mode": "files_with_matches", "filenames": ["/config/plans/p.md"],
                    "numFiles": 1}),
            ),
            (
                "toolu_fx_104",
                "LS",
                json!({"path": "/config/plans"}),
                json!("- /config/plans/\n  - p.md\n"),
            ),
            (
                "toolu_fx_105",
                "Glob",
                json!({"pattern": "*.md", "path": "/config/plans/p.md"}),
                json!({"filenames": ["/config/plans/p.md"], "durationMs": 1, "numFiles": 1,
                    "truncated": false}),
            ),
            (
                "toolu_fx_106",
                "Grep",
                json!({"pattern": "Step", "path": "/work/app"}),
                json!({"mode": "files_with_matches", "filenames": [], "numFiles": 0}),
            ),
        ] {
            lines.extend(call_lines(id, tool, input, result));
        }
        lines
    }

    #[test]
    fn unrecorded_a_plan_turn_s_search_and_listing_of_the_plans_folder_make_no_card() {
        // written here: the folder known, a Grep, an LS and a Glob whose path is the plans
        // folder or a file in it make no card from their start on; the search elsewhere does
        let events = cards_of_with_lines(&plans_folder_searched(), config());
        let ids: Vec<String> = tool_calls(&events)
            .map(|call| call.tool_call_id.clone())
            .collect();
        for id in ["toolu_fx_103", "toolu_fx_104", "toolu_fx_105"] {
            assert!(!ids.iter().any(|kept| kept == id), "{id} made a card");
        }
        assert_eq!(tools_of(&events), ["Grep"]);
        assert_eq!(paths_of(&last_call_by_id(&events)[0]), ["/work/app"]);
        assert!(events
            .iter()
            .all(|e| !format!("{:?}", part_json(e)).contains("/config")));
    }

    #[test]
    fn unrecorded_where_the_folder_is_unknown_a_plan_turn_s_searches_are_cards() {
        // written here: the same lines with no configuration folder known show every call
        let events = cards_of_with_lines(&plans_folder_searched(), TurnFacts::default());
        assert_eq!(
            last_call_by_id(&events)
                .iter()
                .map(|c| (c.meta.tool.as_str(), c.status, paths_of(c)))
                .collect::<Vec<_>>(),
            [
                ("Grep", ToolStatus::Completed, vec!["/config/plans"]),
                ("LS", ToolStatus::Completed, vec!["/config/plans"]),
                ("Glob", ToolStatus::Completed, vec!["/config/plans/p.md"]),
                ("Grep", ToolStatus::Completed, vec!["/work/app"]),
            ]
        );
        assert_eq!(
            first_statuses(&events),
            [ToolStatus::Pending; 4],
            "no start held"
        );
    }

    #[test]
    fn unrecorded_where_the_folder_is_unknown_a_plan_turn_s_edits_and_read_are_cards() {
        // written here: the same lines with no configuration folder known show every call
        let lines = plan_file_edited_and_read("/config/plans/p.md", "/work/app/notes.md");
        let events = cards_of_with_lines(&lines, TurnFacts::default());
        assert_eq!(plans_of(&events).len(), 1);
        let calls = last_call_by_id(&events);
        assert_eq!(
            calls
                .iter()
                .map(|c| (c.meta.tool.as_str(), c.status, paths_of(c)))
                .collect::<Vec<_>>(),
            [
                ("Write", ToolStatus::Completed, vec!["/config/plans/p.md"]),
                ("Edit", ToolStatus::Completed, vec!["/config/plans/p.md"]),
                (
                    "MultiEdit",
                    ToolStatus::Completed,
                    vec!["/config/plans/p.md"]
                ),
                ("Read", ToolStatus::Completed, vec!["/config/plans/p.md"]),
                ("Edit", ToolStatus::Completed, vec!["/work/app/notes.md"]),
                ("Read", ToolStatus::Completed, vec!["/work/app/notes.md"]),
            ]
        );
        // no start held but the Write's, whose file may be the plan's
        use ToolStatus::{InProgress, Pending};
        assert_eq!(
            first_statuses(&events),
            [InProgress, Pending, Pending, Pending, Pending, Pending]
        );
    }

    /// The status of the first event of each tool call of `events`, in the
    /// order their ids first came: `pending` for a call begun at its start.
    fn first_statuses(events: &[HarnessEvent]) -> Vec<ToolStatus> {
        let mut seen: Vec<&str> = Vec::new();
        tool_calls(events)
            .filter(|call| {
                let first = !seen.contains(&call.tool_call_id.as_str());
                seen.push(&call.tool_call_id);
                first
            })
            .map(|call| call.status)
            .collect()
    }

    #[test]
    fn unrecorded_a_plan_turn_whose_first_act_is_a_read_of_its_plan_file_began() {
        // written here: a later Plan turn whose first act is a Read of its plan, then a failure
        // that is no refusal and no limit: the Read makes no card, and still tells the run
        // watch, through the turn's masking, that the program was at work
        let read = call_lines(
            "toolu_fx_107",
            "Read",
            json!({"file_path": "/config/plans/p.md"}),
            json!({}),
        );
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(read.into_iter().take(2));
        let events = cards_of_with_lines(&lines, config());
        assert!(tool_calls(&events).next().is_none(), "no card");
        assert!(events.iter().all(|e| !format!("{e:?}").contains("/config")
            && !format!("{:?}", part_json(e)).contains("/config")));
        assert_eq!(
            run_end_on_failure(events),
            RunEnd::Answered,
            "the run began"
        );
    }

    #[test]
    fn a_turn_whose_first_act_is_a_tool_search_began() {
        // the to-do resume recording, through every line of the line reader up to the
        // ToolSearch's result, which makes no part; then a failure written here that is no
        // refusal and no limit: the program used a tool, so the run began
        let mut reader = ClaudeLines::new(TurnFacts::default());
        let mut events = Vec::new();
        for (n, line) in fixture("claude_cards_todo_resume.jsonl")
            .lines()
            .enumerate()
        {
            events.extend(reader.line(line).unwrap_or_else(|e| panic!("{n}: {e}")));
            let value: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{n}: {e}"));
            if str_at(&value, "type") == Some("user") {
                break;
            }
        }
        assert!(
            !events.iter().any(|e| matches!(e, HarnessEvent::Part(_))),
            "no part so far"
        );
        assert_eq!(
            run_end_on_failure(events),
            RunEnd::Answered,
            "the run began"
        );
    }

    /// How the program hold reads a run of `events` that then fails with no
    /// refusal and no limit, the events passing through the turn's masking
    /// as a turn's do.
    fn run_end_on_failure(mut events: Vec<HarnessEvent>) -> RunEnd {
        use futures::executor::block_on;
        use futures::stream::{self, StreamExt};
        use helmsmith_plugin_host::Secret;

        use crate::program_hold::RunWatch;
        use crate::secrets::{masked_events, AgentEnv, Masker};
        events.push(HarnessEvent::Failed {
            message: "boom".into(),
        });
        let masker = Masker::new(&AgentEnv::new(vec![(
            "API_KEY".into(),
            Secret::new("s3cr3t-value-99"),
        )]));
        let masked: Vec<HarnessEvent> =
            block_on(masked_events(stream::iter(events).boxed(), masker).collect());
        let mut watch = RunWatch::default();
        watch.streaming();
        for event in &masked {
            watch.see(event);
        }
        watch.failed()
    }

    #[test]
    fn unrecorded_a_plan_turn_s_edit_and_read_of_another_file_are_cards() {
        // written here: in the same Plan turn, the folder known, an Edit and a Read of a file
        // outside the plans folder are shown with their path, the Edit with its diff
        let lines = plan_file_edited_and_read("/config/plans/p.md", "/work/app/notes.md");
        let events = cards_of_with_lines(&lines, config());
        let calls = last_call_by_id(&events);
        assert_eq!(
            calls
                .iter()
                .map(|c| (c.meta.tool.as_str(), c.status, paths_of(c)))
                .collect::<Vec<_>>(),
            [
                ("Edit", ToolStatus::Completed, vec!["/work/app/notes.md"]),
                ("Read", ToolStatus::Completed, vec!["/work/app/notes.md"]),
            ]
        );
        assert_eq!(calls[0].meta.diffs.len(), 1, "the Edit's patch");
        assert!(calls[0].content.iter().any(|item| matches!(item,
            ToolCallContent::Diff(diff) if diff.path == "/work/app/notes.md")));
    }

    #[test]
    fn unrecorded_exit_plan_mode_gives_the_plan_at_its_input() {
        // written here: a version that offers ExitPlanMode, in a Plan turn
        let lines = [
            init_line("/work/app", "plan"),
            call_line(
                "toolu_fx_85",
                "ExitPlanMode",
                json!({"plan": "# Plan\n\n1. Add it\n"}),
            ),
        ];
        let events = cards_of_lines(&lines);
        assert_eq!(
            plans_of(&events)
                .iter()
                .map(|p| (p.plan_id.as_str(), p.content.as_str(), p.path.as_deref()))
                .collect::<Vec<_>>(),
            [("toolu_fx_85", "# Plan\n\n1. Add it\n", None)]
        );
        assert!(tools_of(&events).is_empty());
    }

    #[test]
    fn unrecorded_a_later_plan_write_keeps_the_first_s_id_and_a_failed_one_gives_nothing() {
        // written here: three writes of the plan's file in one Plan turn, the last failed
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(write_lines(
            "toolu_fx_86",
            "/config/plans/p.md",
            "# One\n",
            "create",
        ));
        lines.extend(write_lines(
            "toolu_fx_87",
            "/config/plans/p.md",
            "# Two\n",
            "update",
        ));
        lines.extend(write_lines(
            "toolu_fx_88",
            "/config/plans/p.md",
            "# Three\n",
            "update",
        ));
        if let Some(last) = lines.last_mut() {
            last["message"]["content"][0]["is_error"] = json!(true);
        }
        let events = cards_of_with_lines(&lines, config());
        assert_eq!(
            plans_of(&events)
                .iter()
                .map(|p| (p.plan_id.as_str(), p.content.as_str()))
                .collect::<Vec<_>>(),
            [("toolu_fx_86", "# One\n"), ("toolu_fx_86", "# Two\n")]
        );
        assert!(tools_of(&events).is_empty());
    }

    /// An `assistant` line holding a Bash call, `ls`, under `bash` and a
    /// call of `tool` with `input` under `id`, then one `user` line holding
    /// both results, the second an error when `failed`: such a line gives
    /// neither result its `tool_use_result`.
    fn two_results_on_one_line(id: &str, tool: &str, input: Value, failed: bool) -> [Value; 2] {
        let bash = "toolu_fx_97";
        [
            json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
                {"type": "tool_use", "id": bash, "name": "Bash", "input": {"command": "ls"}},
                {"type": "tool_use", "id": id, "name": tool, "input": input},
            ]}}),
            json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
                {"type": "tool_result", "tool_use_id": bash, "content": "a.txt"},
                {"type": "tool_result", "tool_use_id": id, "content": "Done", "is_error": failed},
            ]}, "tool_use_result": {"stdout": "a.txt", "stderr": "", "interrupted": false}}),
        ]
    }

    #[test]
    fn unrecorded_a_plan_write_whose_result_shares_its_line_is_still_the_plan() {
        // written here: a Plan turn's plan Write and a Bash, their results on one line; then
        // the same with the Write failed
        let plan_write = json!({"file_path": "/config/plans/p.md", "content": "# Plan\n"});
        for (failed, plans) in [(false, vec!["# Plan\n"]), (true, vec![])] {
            let mut lines = vec![init_line("/work/app", "plan")];
            lines.extend(two_results_on_one_line(
                "toolu_fx_98",
                "Write",
                plan_write.clone(),
                failed,
            ));
            let events = cards_of_with_lines(&lines, config());
            assert_eq!(
                plans_of(&events)
                    .iter()
                    .map(|p| p.content.as_str())
                    .collect::<Vec<_>>(),
                plans,
                "failed: {failed}"
            );
            assert_eq!(tools_of(&events), ["Bash"], "failed: {failed}");
        }
    }

    #[test]
    fn unrecorded_a_plan_written_elsewhere_whose_result_shares_its_line_is_the_plan_and_a_card() {
        // written here: a Plan turn's Write of a new Markdown file in the agent's folder and a
        // Bash, their results on one line: the Write's card ends with no diff, the line giving
        // its result no object; then the plan; and no artifact. The line's object is the
        // Bash's, then the Write's own: neither result is given it
        let write = json!({"type": "create", "filePath": "/work/app/plan.md",
            "content": "# Plan\n", "structuredPatch": [], "originalFile": null});
        let [call, mut result] = two_results_on_one_line(
            "toolu_fx_99",
            "Write",
            json!({"file_path": "/work/app/plan.md", "content": "# Plan\n"}),
            false,
        );
        let bash = result["tool_use_result"].clone();
        for object in [bash, write] {
            result["tool_use_result"] = object;
            let lines = [init_line("/work/app", "plan"), call.clone(), result.clone()];
            let events = cards_of_with_lines(&lines, config());
            let plans = plans_of(&events);
            assert_eq!(
                plans.iter().map(|p| p.content.as_str()).collect::<Vec<_>>(),
                ["# Plan\n"]
            );
            assert!(artifacts_of(&events).is_empty(), "no artifact");
            let calls = last_call_by_id(&events);
            assert_eq!(tools_of(&events), ["Bash", "Write"]);
            assert_eq!(calls[1].status, ToolStatus::Completed);
            assert!(calls[1].meta.diffs.is_empty(), "no patch");
            assert!(
                !calls[1]
                    .content
                    .iter()
                    .any(|item| matches!(item, ToolCallContent::Diff(_))),
                "no diff"
            );
            // the Write's end, then the plan
            let ended = events.iter().position(|e| {
                matches!(e, HarnessEvent::Part(PartEvent::ToolCall(call))
                    if call.tool_call_id == "toolu_fx_99" && call.status == ToolStatus::Completed)
            });
            let plan = events
                .iter()
                .position(|e| matches!(e, HarnessEvent::Part(PartEvent::Plan(_))));
            assert_eq!(plan, ended.map(|at| at + 1));
        }
    }

    #[test]
    fn unrecorded_a_to_do_call_whose_result_shares_its_line_changes_nothing() {
        // written here: a to-do change needs its result's object, which a line of several
        // results gives none of them: a kept limit
        let mut lines = vec![init_line("/work/app", "bypassPermissions")];
        lines.extend(two_results_on_one_line(
            "toolu_fx_100",
            "TaskCreate",
            json!({"subject": "Add it", "activeForm": "Adding it"}),
            false,
        ));
        assert!(todo_changes(&cards_of_lines(&lines)).is_empty());
    }

    #[test]
    fn unrecorded_a_plan_turn_s_markdown_write_is_read_by_either_extension() {
        // written here: a Plan turn's Write of a new `.markdown` file in the agent's folder: the
        // plan and a card, and no artifact, as for `.md`
        let mut lines = vec![init_line("/work/app", "plan")];
        lines.extend(write_lines(
            "toolu_fx_101",
            "/work/app/plans-here/a-plan.markdown",
            "# Plan\n",
            "create",
        ));
        let events = cards_of_with_lines(&lines, config());
        assert_eq!(
            plans_of(&events)
                .iter()
                .map(|p| p.content.as_str())
                .collect::<Vec<_>>(),
            ["# Plan\n"]
        );
        assert_eq!(tools_of(&events), ["Write"]);
        assert!(artifacts_of(&events).is_empty(), "no artifact");
        let names = [
            "a.md",
            "a.markdown",
            "A.MD",
            "A.Markdown",
            "a.txt",
            "a.mdx",
            "md",
        ];
        assert_eq!(
            names.map(|name| is_markdown(Path::new(name))),
            [true, true, true, true, false, false, false]
        );
    }

    #[test]
    fn unrecorded_a_to_do_call_that_did_not_succeed_gives_nothing() {
        // written here: a TaskUpdate that did not succeed, one to a status the list has no
        // word for, and a TaskCreate whose result is an error
        let lines = [
            call_line(
                "toolu_fx_71",
                "TaskUpdate",
                json!({"taskId": "1", "status": "completed"}),
            ),
            result_line(
                "toolu_fx_71",
                false,
                json!({"success": false, "taskId": "1",
                    "statusChange": {"from": "pending", "to": "completed"}}),
            ),
            call_line(
                "toolu_fx_72",
                "TaskUpdate",
                json!({"taskId": "1", "status": "deleted"}),
            ),
            result_line(
                "toolu_fx_72",
                false,
                json!({"success": true, "taskId": "1",
                    "statusChange": {"from": "pending", "to": "deleted"}}),
            ),
            call_line(
                "toolu_fx_73",
                "TaskCreate",
                json!({"subject": "Add it", "activeForm": "Adding it"}),
            ),
            result_line(
                "toolu_fx_73",
                true,
                json!({"task": {"id": "3", "subject": "Add it"}}),
            ),
        ];
        assert!(todo_changes(&cards_of_lines(&lines)).is_empty());
    }

    #[test]
    fn a_new_document_in_the_folder_is_an_artifact_and_an_overwrite_is_not() {
        let links = artifacts_of(&cards_of("claude_cards_edits.jsonl"));
        assert_eq!(links.len(), 1, "notes.md is new; existing.md was there");
        assert_eq!(
            (
                links[0].name.as_str(),
                links[0].uri.as_str(),
                links[0].mime_type.as_deref()
            ),
            (
                "notes.md",
                "file:///work/app/notes.md",
                Some("text/markdown")
            )
        );
        assert_eq!(links[0].meta.relative_path, "notes.md");
        assert_eq!(links[0].size, Some(38), "the new file's bytes");
    }

    #[test]
    fn a_new_document_s_artifact_comes_after_its_card() {
        let events = cards_of("claude_cards_edits.jsonl");
        let at = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::Artifact(_))));
        let ended = events.iter().position(|e| {
            matches!(e, HarnessEvent::Part(PartEvent::ToolCall(call))
                if call.meta.tool == "Write" && call.status == ToolStatus::Completed)
        });
        assert_eq!(at, ended.map(|ended| ended + 1));
    }

    #[test]
    fn a_turn_of_a_set_links_a_new_file_in_another_copy() {
        // Only a Write that made a file gives a link (`artifact`): one in shop-api's copy, the
        // program started in shop-web's.
        let made = |links_from_set| {
            let mut lines = vec![init_line("/w/shop-web", "bypassPermissions")];
            lines.extend(write_lines(
                "toolu_fx_201",
                "/w/shop-api/README.md",
                "# api\n",
                "create",
            ));
            artifacts_of(&cards_of_with_lines(
                &lines,
                TurnFacts {
                    links_from_set,
                    ..TurnFacts::default()
                },
            ))
        };
        let links = made(true);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].meta.relative_path, "shop-api/README.md");
        assert_eq!(links[0].uri, "file:///w/shop-api/README.md");
        // Without the flag the folder is shop-web's copy, and a file outside it makes no link.
        assert!(made(false).is_empty());
    }

    #[test]
    fn a_working_folder_of_one_relative_name_gives_no_set_folder() {
        // Its parent is the empty path, which every path would be inside: no folder, no link.
        let mut lines = vec![init_line("shop-web", "bypassPermissions")];
        lines.extend(write_lines(
            "toolu_fx_202",
            "/elsewhere/README.md",
            "# elsewhere\n",
            "create",
        ));
        let events = cards_of_with_lines(
            &lines,
            TurnFacts {
                links_from_set: true,
                ..TurnFacts::default()
            },
        );
        let links = artifacts_of(&events);
        assert!(links.is_empty(), "{links:?}");
    }

    #[test]
    fn unrecorded_a_heredoc_s_new_document_is_no_artifact() {
        // written here, not recorded: a Bash result in the recorded shape, its keys only, whose
        // shell edit creates a document in the agent's folder
        let shell_result = json!({"stdout": "", "stderr": "", "interrupted": false,
            "isImage": false, "noOutputExpected": false,
            "bashEditDiff": {"files": [{"filePath": "/work/app/notes.md", "hunks": [
                {"oldStart": 0, "oldLines": 0, "newStart": 1, "newLines": 1,
                    "lines": ["+# Notes"]}], "created": true}], "moreFiles": 0}});
        let lines = [
            init_line("/work/app", "bypassPermissions"),
            call_line(
                "toolu_fx_96",
                "Bash",
                json!({"command": "cat > notes.md <<'EOF'\n# Notes\nEOF"}),
            ),
            result_line("toolu_fx_96", false, shell_result),
        ];
        let events = cards_of_lines(&lines);
        let calls = last_call_by_id(&events);
        assert_eq!(tools_of(&events), ["Bash"]);
        assert_eq!(
            calls[0]
                .meta
                .diffs
                .iter()
                .map(|d| d.path.as_str())
                .collect::<Vec<_>>(),
            ["/work/app/notes.md"],
            "the shell's edit is read"
        );
        assert!(artifacts_of(&events).is_empty(), "no artifact");
    }

    #[test]
    fn unrecorded_an_edit_of_a_document_the_turn_made_is_no_artifact_again() {
        // written here: a Write that creates a document in the agent's folder, then an Edit of
        // it, its result in the recorded shape: one artifact, the Write's; only a Write's
        // result makes one
        let path = "/work/app/notes.md";
        let mut lines = vec![init_line("/work/app", "bypassPermissions")];
        lines.extend(write_lines("toolu_fx_101", path, "# Notes\n", "create"));
        lines.extend(call_lines(
            "toolu_fx_102",
            "Edit",
            json!({"file_path": path, "old_string": "Notes", "new_string": "Notes, edited"}),
            json!({"filePath": path, "oldString": "Notes", "newString": "Notes, edited",
                "originalFile": "# Notes\n", "structuredPatch": [
                    {"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1,
                        "lines": ["-# Notes", "+# Notes, edited"]}],
                "userModified": false, "replaceAll": false}),
        ));
        let events = cards_of_lines(&lines);
        assert_eq!(tools_of(&events), ["Write", "Edit"]);
        assert_eq!(
            artifacts_of(&events)
                .iter()
                .map(|link| link.uri.as_str())
                .collect::<Vec<_>>(),
            ["file:///work/app/notes.md"],
            "one artifact, the Write's"
        );
    }

    #[test]
    fn unrecorded_a_write_outside_the_folder_or_of_no_document_or_that_failed_is_no_artifact() {
        // written here: four new files that are no artifact, then one in a folder of the
        // project that is
        let mut lines = vec![init_line("/work/app", "bypassPermissions")];
        for (id, path) in [
            ("toolu_fx_74", "/work/app2/notes.md"),
            ("toolu_fx_75", "/work/app/../notes.md"),
            ("toolu_fx_76", "/work/app/notes.txt"),
            ("toolu_fx_77", "/work/app/failed.md"),
        ] {
            lines.extend(write_lines(id, path, "x\n", "create"));
        }
        if let Some(last) = lines.last_mut() {
            last["message"]["content"][0]["is_error"] = json!(true);
        }
        let events = cards_of_lines(&lines);
        assert_eq!(tools_of(&events).len(), 4, "each is a card");
        assert!(artifacts_of(&events).is_empty());
        lines.extend(write_lines(
            "toolu_fx_78",
            "/work/app/docs/report.html",
            "<p>x</p>\n",
            "create",
        ));
        let events = cards_of_lines(&lines);
        assert_eq!(
            artifacts_of(&events)
                .iter()
                .map(|l| (
                    l.name.as_str(),
                    l.meta.relative_path.as_str(),
                    l.mime_type.as_deref()
                ))
                .collect::<Vec<_>>(),
            [("report.html", "docs/report.html", Some("text/html"))]
        );
    }

    #[test]
    fn the_folder_is_tested_by_component() {
        assert!(is_inside(
            Path::new("/work/app/docs/x.md"),
            Path::new("/work/app")
        ));
        assert!(!is_inside(
            Path::new("/work/app2/x.md"),
            Path::new("/work/app")
        ));
        assert!(!is_inside(
            Path::new("/work/app/../x.md"),
            Path::new("/work/app")
        ));
        assert!(!is_inside(
            Path::new("/config/plans/p.md"),
            Path::new("/config/plans/..")
        ));
    }

    #[test]
    fn each_document_s_extension_names_its_type() {
        let names = [
            "a.md",
            "a.markdown",
            "a.html",
            "a.htm",
            "a.pdf",
            "a.png",
            "a.jpg",
            "a.jpeg",
            "a.gif",
            "a.webp",
            "a.svg",
            "a.csv",
            "A.PNG",
            "a.txt",
            "a.py",
            "md",
        ];
        assert_eq!(
            names.map(|name| mime_of(Path::new(name))),
            [
                Some("text/markdown"),
                Some("text/markdown"),
                Some("text/html"),
                Some("text/html"),
                Some("application/pdf"),
                Some("image/png"),
                Some("image/jpeg"),
                Some("image/jpeg"),
                Some("image/gif"),
                Some("image/webp"),
                Some("image/svg+xml"),
                Some("text/csv"),
                Some("image/png"),
                None,
                None,
                None,
            ]
        );
    }

    #[test]
    fn unrecorded_a_later_write_of_an_artifact_sends_its_new_size() {
        // written here from a Write result's recorded create and update shapes: notes.md
        // created (12 bytes), then updated (40)
        let mut lines = vec![init_line("/work/app", "bypassPermissions")];
        lines.extend(write_lines(
            "toolu_fx_81",
            "/work/app/notes.md",
            "# Notes\n\nOne",
            "create",
        ));
        lines.extend(write_lines(
            "toolu_fx_82",
            "/work/app/notes.md",
            &"x".repeat(40),
            "update",
        ));
        let events = cards_of_lines(&lines);
        assert_eq!(
            artifacts_of(&events)
                .iter()
                .map(|l| l.size)
                .collect::<Vec<_>>(),
            [Some(12), Some(40)]
        );
        let links = artifacts_of(&events);
        let uris: Vec<&str> = links.iter().map(|l| l.uri.as_str()).collect();
        assert_eq!(
            uris, ["file:///work/app/notes.md"; 2],
            "one row, kept by its uri"
        );
    }
}
