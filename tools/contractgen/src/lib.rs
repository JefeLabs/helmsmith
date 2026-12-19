use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use helmsmith_protocol::action::{
    ActionBatch, ActionRun, ApproveBatch, ApproveRun, RunFilter, StartRunsRequest,
};
use helmsmith_protocol::agent::{
    AddRepoRequest, Agent, AgentCopy, AgentPatch, AgentProgram, AgentState, ChatMessage,
    CloseAgentRequest, CreateAgentRequest, DeliverAnswer, Delivery, Effort, Isolation,
    ListAgentsQuery, ListMessagesQuery, Repo, RepoMatch, RepoMatchQuery, Role, SendMessageRequest,
    SetSourceControlRequest, TurnMode,
};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, EntryKind, FolderEntry,
    FolderListing,
};
use helmsmith_protocol::daemon::{
    DaemonInfo, ErrorBody, EventsQuery, Health, HostInfo, IdentifyQuery, IdentifyResponse,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::feedback::{
    FeedbackAttachment, FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets,
};
use helmsmith_protocol::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
};
use helmsmith_protocol::ids::{AgentId, MessageId, RepoId, WorkSessionId};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, ContainerSettings, CreateIntentRequest, EditItemRequest,
    IdeaActionRequest, Intent, IntentKind, IntentState, IntentVersion, IsolationSettings,
    ListIntentsQuery, OperationCallOrigin, Patch, RecordIntentRequest, ReviewAction,
    SetIntentProgramRequest,
};
use helmsmith_protocol::limits::{Limits, LimitsStatus};
use helmsmith_protocol::monitor::{Alert, Monitor, Mute, NewMonitor, ShapeRecords};
use helmsmith_protocol::overrides::{PluginVocabulary, VocabularyOverrides};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::parts::PartKind;
use helmsmith_protocol::plugin::{
    Catalog, InstallAnswer, InstallPlan, ItemsPage, ItemsQuery, PluginStatus, RecordLinks,
    RecordLinksQuery, ResourceItem, ToolInfo, ValuesPage, ValuesQuery,
};
use helmsmith_protocol::program::{
    ContainerEngineStatus, EngineState, ImageState, ImageStatus, ProgramStatus, ProgramsStatus,
};
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallStarter, CallState, CallTarget, CapSetting, MonitorFollowUp,
    NewPromptOperation, OnAlert, OperationAppliesTo, OperationCall, OperationCallRequest,
    OperationCallsQuery, OperationCaps, OperationOutcome, OperationScope, OperationTarget,
    PromptOperation, PromptOperationOrigin,
};
use helmsmith_protocol::sandbox::{
    AgentSandbox, BoxPolicy, BoxSettings, RecordState, RecordSummary, RouteHeader, RouteKind,
    SandboxChoice, SandboxKind, SandboxRecord, SandboxRecordRow, SandboxSettings, SandboxState,
    SandboxStatus, SecretRoute, Unplaced, UnplacedRoute,
};
use helmsmith_protocol::secrets::{
    AgentVariable, CheckRequest, PointerInput, SecretStatus, SecretsOverview,
};
use helmsmith_protocol::sign_ins::{
    SignInAgentsRequest, SignInCheckRequest, SignInSettingsRequest, SignInsOverview,
};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

mod routes;

const WIRE_SCHEMA_REL: &str = "crates/core/wire-schema.json";
const WIRE_TS_REL: &str = "web/src/generated/wire.ts";
const WIRE_GOLDEN_REL: &str = "crates/server/tests/fixtures/wire_golden.json";
/// The route folders: every route of the daemon's API is declared in a
/// `.rs` file directly in one of them.
const ROUTE_DIRS: [&str; 1] = ["crates/server/src/api"];

/// The repository's folder: the nearest folder above `start` that holds
/// both `Cargo.lock` and a `Cargo.toml` with `[workspace]`.
#[must_use]
pub fn repo_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.join("Cargo.lock").is_file()
                && fs::read_to_string(dir.join("Cargo.toml"))
                    .is_ok_and(|text| text.contains("[workspace]"))
        })
        .map(Path::to_path_buf)
}

#[derive(Debug, Clone)]
pub struct GeneratedFiles {
    pub wire_schema: String,
    pub wire_ts: String,
    pub wire_golden: String,
}

const ALL_AGENT_STATES: [AgentState; 8] = [
    AgentState::Idle,
    AgentState::Working,
    AgentState::Quiet,
    AgentState::Done,
    AgentState::Blocked,
    AgentState::Waiting,
    AgentState::Stopped,
    AgentState::Dead,
];

const ALL_ROLES: [Role; 3] = [Role::User, Role::Assistant, Role::Tool];

const ALL_PART_KINDS: [PartKind; 7] = PartKind::ALL;

fn agent_state_wire(state: AgentState) -> &'static str {
    match state {
        AgentState::Idle => "idle",
        AgentState::Working => "working",
        AgentState::Quiet => "quiet",
        AgentState::Done => "done",
        AgentState::Blocked => "blocked",
        AgentState::Waiting => "waiting",
        AgentState::Stopped => "stopped",
        AgentState::Dead => "dead",
    }
}

fn role_wire(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn canonicalize(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize(v));
            }
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(canonicalize).collect()),
        other => other,
    }
}

fn schema_entry<T: schemars::JsonSchema>() -> Result<Value, String> {
    let schema = schemars::schema_for!(T);
    serde_json::to_value(schema)
        .map(canonicalize)
        .map_err(|e| format!("failed to serialize schema: {e}"))
}

/// Builds the array of `(name, schema)` pairs from the type names, so each
/// wire type is named once and the array's length is never written out.
macro_rules! schema_entries {
    ($($name:ident),* $(,)?) => {
        [$((stringify!($name), schema_entry::<$name>())),*]
    };
}

/// Hands every wire type's name to the macro `$then`. This is the one list of
/// the wire's types. Keep it in name order, one name a line (so two branches
/// that add types merge cleanly). Rustfmt does not format a macro body: keep
/// the indentation by hand.
macro_rules! wire_types {
    ($then:ident) => {
        $then! {
            ActionBatch,
            ActionRun,
            AddRepoRequest,
            Agent,
            AgentChanges,
            AgentColor,
            AgentCopy,
            AgentDefaults,
            AgentPatch,
            AgentProgram,
            AgentSandbox,
            AgentState,
            AgentVariable,
            Alert,
            AnswerInput,
            ApproveBatch,
            ApproveRun,
            BoxPolicy,
            BoxSettings,
            CallPreview,
            CallStarter,
            CallState,
            CallTarget,
            CapSetting,
            Catalog,
            ChangeStatus,
            ChangedFile,
            ChatMessage,
            CheckRequest,
            CloseAgentRequest,
            ClosesIssue,
            ContainerEngineStatus,
            ContainerSettings,
            CopyChanges,
            CopyState,
            CreateAgentRequest,
            CreateIntentRequest,
            DaemonInfo,
            DeliverAnswer,
            Delivery,
            EditItemRequest,
            Effort,
            EngineState,
            EntryKind,
            ErrorBody,
            Event,
            EventKind,
            EventsQuery,
            FeedbackAttachment,
            FeedbackOutcome,
            FeedbackRequest,
            FeedbackSettings,
            FeedbackTargets,
            FolderEntry,
            FolderListing,
            Health,
            HostInfo,
            IdeaActionRequest,
            IdentifyQuery,
            IdentifyResponse,
            ImageState,
            ImageStatus,
            InstallAnswer,
            InstallPlan,
            Intent,
            IntentKind,
            IntentState,
            IntentVersion,
            Isolation,
            IsolationSettings,
            ItemsPage,
            ItemsQuery,
            Limits,
            LimitsStatus,
            ListAgentsQuery,
            ListIntentsQuery,
            ListMessagesQuery,
            Monitor,
            MonitorFollowUp,
            Mute,
            NewMonitor,
            NewPromptOperation,
            OnAlert,
            OpenPullRequest,
            OperationAppliesTo,
            OperationCall,
            OperationCallOrigin,
            OperationCallRequest,
            OperationCallsQuery,
            OperationCaps,
            OperationOutcome,
            OperationScope,
            OperationTarget,
            Patch,
            PluginStatus,
            PluginVocabulary,
            PointerInput,
            ProgramStatus,
            ProgramsStatus,
            PromptOperation,
            PromptOperationOrigin,
            PullRequestDraft,
            RecordIntentRequest,
            RecordLinks,
            RecordLinksQuery,
            RecordState,
            RecordSummary,
            Repo,
            RepoHost,
            RepoHostState,
            RepoMatch,
            RepoMatchQuery,
            ResourceItem,
            ReviewAction,
            Role,
            RouteHeader,
            RouteKind,
            RunFilter,
            SandboxChoice,
            SandboxKind,
            SandboxRecord,
            SandboxRecordRow,
            SandboxSettings,
            SandboxState,
            SandboxStatus,
            SecretRoute,
            SecretStatus,
            SecretsOverview,
            SendMessageRequest,
            SetIntentProgramRequest,
            SetSourceControlRequest,
            ShapeRecords,
            SignInAgentsRequest,
            SignInCheckRequest,
            SignInSettingsRequest,
            SignInsOverview,
            StartRunsRequest,
            ToolInfo,
            Unplaced,
            UnplacedRoute,
            ValuesPage,
            ValuesQuery,
            VocabularyOverrides,
        }
    };
}

fn collect_schemas() -> Result<BTreeMap<String, Value>, String> {
    let mut schemas = BTreeMap::new();
    let entries = wire_types!(schema_entries);
    for (name, schema) in entries {
        if schemas.insert(name.to_owned(), schema?).is_some() {
            return Err(format!("{name} is in the wire's schemas twice"));
        }
    }
    Ok(schemas)
}

/// Every `.rs` file of the Cargo workspace's members (the root
/// `Cargo.toml`'s `members`), each with its path from `root` and its text;
/// a crate's integration tests (the `tests` folder beside its
/// `Cargo.toml`), build output and hidden folders left out. A route
/// declared in any of them outside the route folders is refused.
fn searched_files(root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let manifest_path = root.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed to read {}: {e}", manifest_path.display()))?;
    let members = workspace_members(&manifest)?;
    route_dirs_in_members(&members, &ROUTE_DIRS)?;
    let mut files = BTreeMap::new();
    for member in &members {
        collect_rust_files(root, Path::new(member), &mut files)?;
    }
    Ok(files.into_iter().collect())
}

/// Every route folder lies in a member, or nothing would search it.
fn route_dirs_in_members(members: &[String], route_dirs: &[&str]) -> Result<(), String> {
    let outside: Vec<&str> = route_dirs
        .iter()
        .copied()
        .filter(|dir| {
            !members
                .iter()
                .any(|member| Path::new(dir).starts_with(member))
        })
        .collect();
    if outside.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the route folders {} lie in no member of the Cargo workspace",
            outside.join(", ")
        ))
    }
}

/// The `members` of the `[workspace]` table of the Cargo manifest
/// `manifest`: a list of plain paths, with comments and blank lines
/// between them. Anything else (a glob, a key it cannot read, a list
/// that does not end) is an error, so no member is ever left out.
fn workspace_members(manifest: &str) -> Result<Vec<String>, String> {
    let mut in_workspace = false;
    let mut list = None;
    for (at, line) in manifest.lines().enumerate() {
        let code = line.split('#').next().unwrap_or_default().trim();
        if code.starts_with('[') && !code.starts_with("[[") && code.ends_with(']') {
            in_workspace = code == "[workspace]";
            continue;
        }
        let is_members = code
            .strip_prefix("members")
            .is_some_and(|rest| rest.trim_start().starts_with('='));
        if in_workspace && is_members {
            let rest: String = manifest.lines().skip(at).collect::<Vec<_>>().join("\n");
            let after_equals = rest.split_once('=').map_or("", |(_, after)| after);
            list = Some(read_members(after_equals)?);
            break;
        }
    }
    match list {
        Some(members) if !members.is_empty() => Ok(members),
        _ => Err("the root Cargo.toml's [workspace] lists no members".to_owned()),
    }
}

/// The paths of the TOML array `text` starts with (after whitespace).
fn read_members(text: &str) -> Result<Vec<String>, String> {
    let unreadable = |why: &str| format!("the root Cargo.toml's workspace members: {why}");
    let mut rest = text
        .trim_start()
        .strip_prefix('[')
        .ok_or_else(|| unreadable("not a list"))?;
    let mut members = Vec::new();
    let mut after_entry = false;
    loop {
        rest = rest.trim_start();
        if let Some(comment) = rest.strip_prefix('#') {
            rest = comment.split_once('\n').map_or("", |(_, next)| next);
        } else if rest.starts_with(']') {
            return Ok(members);
        } else if let Some(next) = rest.strip_prefix(',') {
            if !after_entry {
                return Err(unreadable("a comma with no member before it"));
            }
            after_entry = false;
            rest = next;
        } else if let Some(quoted) = rest.strip_prefix('"') {
            if after_entry {
                return Err(unreadable("two members with no comma between them"));
            }
            let (member, next) = quoted
                .split_once('"')
                .ok_or_else(|| unreadable("a member that does not end"))?;
            if member.contains(['*', '?', '[', ']', '{', '}', '\\']) {
                return Err(unreadable(&format!(
                    "{member} is a glob or an escape, which this reader does not expand"
                )));
            }
            members.push(member.to_owned());
            after_entry = true;
            rest = next;
        } else if rest.is_empty() {
            return Err(unreadable("the list does not end"));
        } else {
            return Err(unreadable(&format!(
                "cannot read {:?}",
                rest.lines().next().unwrap_or_default()
            )));
        }
    }
}

fn collect_rust_files(
    root: &Path,
    dir: &Path,
    files: &mut BTreeMap<PathBuf, String>,
) -> Result<(), String> {
    let full = root.join(dir);
    let entries =
        fs::read_dir(&full).map_err(|e| format!("failed to read {}: {e}", full.display()))?;
    let is_crate = full.join("Cargo.toml").is_file();
    for entry in entries {
        let entry = entry.map_err(|e| format!("failed to read {}: {e}", full.display()))?;
        let name = entry.file_name();
        let path = dir.join(&name);
        let kind = entry
            .file_type()
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let name = name.to_string_lossy();
        if kind.is_dir() {
            let left_out = name.starts_with('.')
                || name == "target"
                || name == "node_modules"
                || (is_crate && name == "tests");
            if !left_out {
                collect_rust_files(root, &path, files)?;
            }
        } else if kind.is_file() && name.ends_with(".rs") {
            let text = fs::read_to_string(root.join(&path))
                .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
            files.insert(path, text);
        }
    }
    Ok(())
}

fn build_wire_schema(root: &Path) -> Result<String, String> {
    let routes = routes::routes_of(&searched_files(root)?, &ROUTE_DIRS)?;
    let schemas = collect_schemas()?;

    let doc = canonicalize(serde_json::json!({
        "protocol": helmsmith_protocol::PROTOCOL,
        "routes": routes,
        "schemas": schemas,
    }));
    let mut out = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize wire-schema.json: {e}"))?;
    out.push('\n');
    Ok(out)
}

fn hash_schema(schema_json: &str) -> String {
    let digest = Sha256::digest(schema_json.as_bytes());
    let mut hash = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

fn format_ts_union(items: &[&str]) -> String {
    items
        .iter()
        .map(|s| format!("  \"{s}\","))
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_wire_ts(schema_hash: &str) -> String {
    let state_words: Vec<&str> = ALL_AGENT_STATES
        .iter()
        .copied()
        .map(agent_state_wire)
        .collect();
    let role_words: Vec<&str> = ALL_ROLES.iter().copied().map(role_wire).collect();
    let part_kind_words: Vec<&str> = ALL_PART_KINDS
        .iter()
        .copied()
        .map(PartKind::as_str)
        .collect();
    let program_words: Vec<&str> = AgentProgram::ALL
        .iter()
        .copied()
        .map(AgentProgram::adapter)
        .collect();
    let isolation_words: Vec<&str> = Isolation::ALL
        .iter()
        .copied()
        .map(Isolation::word)
        .collect();
    let event_types: Vec<&str> = EventKind::TYPES.to_vec();
    let turn_modes = TurnMode::ALL
        .map(|mode| format!("\"{}\"", mode.word()))
        .join(" | ");
    let efforts = Effort::ALL
        .map(|effort| format!("\"{}\"", effort.word()))
        .join(" | ");

    WIRE_TS_TEMPLATE
        .replace("__PROTOCOL__", &helmsmith_protocol::PROTOCOL.to_string())
        .replace("__SCHEMA_HASH__", schema_hash)
        .replace("__STATES__", &format_ts_union(&state_words))
        .replace("__ROLES__", &format_ts_union(&role_words))
        .replace("__PART_KINDS__", &format_ts_union(&part_kind_words))
        .replace("__PROGRAMS__", &format_ts_union(&program_words))
        .replace("__ISOLATIONS__", &format_ts_union(&isolation_words))
        .replace("__EVENTS__", &format_ts_union(&event_types))
        .replace("__TURN_MODES__", &turn_modes)
        .replace("__EFFORTS__", &efforts)
}

const WIRE_TS_TEMPLATE: &str = r#"// Code generated by `cargo run -p contractgen -- generate`; DO NOT EDIT.

export const PROTOCOL = __PROTOCOL__ as const;
export const WIRE_SCHEMA_HASH = "__SCHEMA_HASH__" as const;

export const AGENT_STATES = [
__STATES__
] as const;

export type AgentState = (typeof AGENT_STATES)[number];

const AGENT_STATE_SET: ReadonlySet<string> = new Set(AGENT_STATES);

export function isAgentState(value: unknown): value is AgentState {
  return typeof value === "string" && AGENT_STATE_SET.has(value);
}

export const ROLES = [
__ROLES__
] as const;

export type Role = (typeof ROLES)[number];

const ROLE_SET: ReadonlySet<string> = new Set(ROLES);

export function isRole(value: unknown): value is Role {
  return typeof value === "string" && ROLE_SET.has(value);
}

export const PART_KINDS = [
__PART_KINDS__
] as const;

export type PartKind = (typeof PART_KINDS)[number];

const PART_KIND_SET: ReadonlySet<string> = new Set(PART_KINDS);

export function isPartKind(value: unknown): value is PartKind {
  return typeof value === "string" && PART_KIND_SET.has(value);
}

export const AGENT_PROGRAMS = [
__PROGRAMS__
] as const;

export type AgentProgram = (typeof AGENT_PROGRAMS)[number];

const AGENT_PROGRAM_SET: ReadonlySet<string> = new Set(AGENT_PROGRAMS);

export function isAgentProgram(value: unknown): value is AgentProgram {
  return typeof value === "string" && AGENT_PROGRAM_SET.has(value);
}

export const ISOLATIONS = [
__ISOLATIONS__
] as const;

export type Isolation = (typeof ISOLATIONS)[number];

const ISOLATION_SET: ReadonlySet<string> = new Set(ISOLATIONS);

export function isIsolation(value: unknown): value is Isolation {
  return typeof value === "string" && ISOLATION_SET.has(value);
}

export const EVENT_TYPES = [
__EVENTS__
] as const;

export type KnownEventType = (typeof EVENT_TYPES)[number];

export interface AgentColor {
  l: number;
  c: number;
  h: number;
}

export interface Delivery {
  commit: string;
  branch: string;
  remote: string;
  at: string;
}

export interface AgentCopy {
  repo_id: string;
  name: string;
  branch: string | null;
  base: string | null;
}

export interface AgentSandbox {
  provider: "strands_box" | "docker_sandboxes";
  policy?: "open" | "scoped" | "locked" | null;
}

export interface Agent {
  id: string;
  name: string;
  color: AgentColor;
  repo_id: string;
  worktree_path: string;
  branch: string | null;
  harness_session_id: string | null;
  state: AgentState;
  created_at: string;
  closed_at: string | null;
  intent_id?: string | null;
  program?: AgentProgram;
  isolation?: Isolation;
  delivery?: Delivery | null;
  sandbox?: AgentSandbox | null;
  model?: string | null;
  effort?: __EFFORTS__ | null;
  work_session_id?: string | null;
  working_copies?: AgentCopy[];
  has_set?: boolean;
}

export type TurnMode = __TURN_MODES__;

export interface ChatMessage {
  id: string;
  agent_id: string;
  seq: number;
  role: Role;
  text: string;
  created_at: string;
  mode?: TurnMode | null;
  kind?: PartKind | null;
  part?: unknown;
  open?: boolean;
  rev?: number;
  updated_at?: string | null;
}

export type EventKind =
  | { type: "agent_created"; data: Agent }
  | { type: "agent_updated"; data: Agent }
  | { type: "agent_closed"; data: { agent_id: string } }
  | { type: "message_appended"; data: ChatMessage }
  | { type: "message_updated"; data: ChatMessage }
  | { type: "turn_delta"; data: { agent_id: string; text: string } }
  | { type: string; data: unknown };

export interface Event {
  seq: number;
  at: string;
  kind: EventKind;
}

export interface ApiErrorBody {
  error: string;
  message: string;
}

export interface HostInfo {
  os: string;
  arch: string;
  user_home: string | null;
}

export interface Health {
  version: string;
  protocol: number;
  schema_hash?: string | null;
  pid: number;
  instance_id: string;
  latest_seq: number;
  running_agents: number;
  ws_clients: number;
  git?: boolean | null;
  host?: HostInfo | null;
}
"#;

fn fixed_time(offset_secs: i64) -> Result<DateTime<Utc>, String> {
    DateTime::from_timestamp(1_700_000_000 + offset_secs, 0)
        .ok_or_else(|| "invalid fixed timestamp".to_owned())
}

fn build_golden_agents() -> Result<Vec<Agent>, String> {
    let repo_id = RepoId(Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111));
    let other_repo_id = RepoId(Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1112));
    let session_id = WorkSessionId(Uuid::from_u128(0x4444_4444_4444_4444_8444_4444_4444_0001));
    let agent_base = Uuid::from_u128(0x2222_2222_2222_4222_8222_2222_2222_0000).as_u128();
    let palette = helmsmith_protocol::palette::palette();
    let color = *palette
        .first()
        .ok_or_else(|| "embedded palette is empty".to_owned())?;

    ALL_AGENT_STATES
        .iter()
        .enumerate()
        .map(|(i, state)| -> Result<Agent, String> {
            let id = AgentId(Uuid::from_u128(agent_base + i as u128 + 1));
            let closed_at = if matches!(state, AgentState::Dead | AgentState::Stopped) {
                Some(fixed_time(60)?)
            } else {
                None
            };
            Ok(Agent {
                id,
                name: format!("Mercury {}", i + 1),
                color,
                repo_id,
                worktree_path: std::path::PathBuf::from("/tmp/repo/worktree"),
                branch: Some("feature/wire-contract".to_owned()),
                harness_session_id: None,
                state: *state,
                created_at: fixed_time(0)?,
                closed_at,
                intent_id: None,
                program: AgentProgram::ClaudeCode,
                isolation: if *state == AgentState::Done {
                    Isolation::Container
                } else {
                    Isolation::Worktree
                },
                delivery: if *state == AgentState::Done {
                    Some(Delivery {
                        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
                        branch: "feature/wire-contract".to_owned(),
                        remote: "https://example.test/octo/alpha".to_owned(),
                        at: fixed_time(120)?,
                    })
                } else {
                    None
                },
                sandbox: if *state == AgentState::Idle {
                    Some(AgentSandbox {
                        provider: SandboxKind::StrandsBox,
                        policy: Some(BoxPolicy::Scoped),
                    })
                } else {
                    None
                },
                model: (*state == AgentState::Working).then(|| "sonnet".to_owned()),
                effort: (*state == AgentState::Working).then_some(Effort::High),
                work_session_id: (*state == AgentState::Working).then_some(session_id),
                working_copies: if *state == AgentState::Working {
                    vec![
                        golden_copy(repo_id, "alpha"),
                        golden_copy(other_repo_id, "beta"),
                    ]
                } else {
                    vec![golden_copy(repo_id, "repo")]
                },
                has_set: *state == AgentState::Working,
            })
        })
        .collect()
}

/// A golden agent's working copy of `repo_id`, on the golden branch from `main`.
fn golden_copy(repo_id: RepoId, name: &str) -> AgentCopy {
    AgentCopy {
        repo_id,
        name: name.to_owned(),
        branch: Some("feature/wire-contract".to_owned()),
        base: Some("main".to_owned()),
    }
}

fn build_golden_messages(agent_id: AgentId) -> Result<Vec<ChatMessage>, String> {
    ALL_ROLES
        .iter()
        .enumerate()
        .map(|(i, role)| -> Result<ChatMessage, String> {
            let offset = i64::try_from(i).map_err(|_| "role index overflow".to_owned())?;
            Ok(ChatMessage {
                id: MessageId(Uuid::from_u128(
                    0x3333_3333_3333_4333_8333_3333_3333_0001 + i as u128,
                )),
                agent_id,
                seq: (i + 1) as u64,
                role: *role,
                text: format!("message for {}", role_wire(*role)),
                created_at: fixed_time(offset + 10)?,
                mode: None,
                kind: None,
                part: None,
                open: false,
                rev: 0,
                updated_at: None,
            })
        })
        .collect()
}

fn build_wire_golden(schema_hash: &str) -> Result<String, String> {
    let agents = build_golden_agents()?;
    let agent_id = agents[0].id;
    let messages = build_golden_messages(agent_id)?;

    let events = vec![
        Event {
            seq: 10,
            at: fixed_time(100)?,
            kind: EventKind::AgentUpdated(agents[1].clone()),
        },
        Event {
            seq: 11,
            at: fixed_time(101)?,
            kind: EventKind::MessageAppended(messages[1].clone()),
        },
        Event {
            seq: 12,
            at: fixed_time(102)?,
            kind: EventKind::TurnDelta {
                agent_id,
                text: "partial".to_owned(),
            },
        },
        Event {
            seq: 13,
            at: fixed_time(103)?,
            kind: EventKind::AgentClosed { agent_id },
        },
    ];

    let error = ErrorBody {
        error: "not_found".to_owned(),
        message: "agent not found".to_owned(),
    };

    let health = Health {
        version: helmsmith_protocol::VERSION.to_owned(),
        protocol: helmsmith_protocol::PROTOCOL,
        schema_hash: Some(schema_hash.to_owned()),
        pid: 4242,
        instance_id: "instance-golden".to_owned(),
        latest_seq: 13,
        running_agents: 1,
        ws_clients: 0,
        git: Some(true),
        host: Some(HostInfo {
            os: "macos".to_owned(),
            arch: "aarch64".to_owned(),
            user_home: Some("/Users/example".to_owned()),
        }),
    };

    let doc = serde_json::json!({
        "agents": agents,
        "messages": messages,
        "events": events,
        "error": error,
        "health": health,
    });
    let mut out = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize golden fixture: {e}"))?;
    out.push('\n');
    Ok(out)
}

/// Renders all generated wire contract files without modifying disk.
///
/// # Errors
/// Returns an error if the server routes cannot be parsed or schemas fail to serialize.
pub fn render_all(root: &Path) -> Result<GeneratedFiles, String> {
    let wire_schema = build_wire_schema(root)?;
    let schema_hash = hash_schema(&wire_schema);
    let wire_ts = build_wire_ts(&schema_hash);
    let wire_golden = build_wire_golden(&schema_hash)?;
    Ok(GeneratedFiles {
        wire_schema,
        wire_ts,
        wire_golden,
    })
}

/// Regenerates all checked-in wire contract files under `root`.
///
/// # Errors
/// Returns an error if rendering or writing any generated file fails.
pub fn generate(root: &Path) -> Result<(), String> {
    let files = render_all(root)?;
    for (rel, content) in [
        (WIRE_SCHEMA_REL, files.wire_schema),
        (WIRE_TS_REL, files.wire_ts),
        (WIRE_GOLDEN_REL, files.wire_golden),
    ] {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
        }
        fs::write(&path, content)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Verifies that all checked-in wire contract files match `render_all(root)`.
///
/// # Errors
/// Returns an error if any generated file is missing, unreadable, or out of date.
pub fn check(root: &Path) -> Result<(), String> {
    let files = render_all(root)?;
    let mut stale = Vec::new();
    for (rel, expected) in [
        (WIRE_SCHEMA_REL, files.wire_schema),
        (WIRE_TS_REL, files.wire_ts),
        (WIRE_GOLDEN_REL, files.wire_golden),
    ] {
        let path = root.join(rel);
        let actual = fs::read_to_string(&path)
            .map_err(|e| format!("missing or unreadable {rel} ({}): {e}", path.display()))?;
        if actual != expected {
            stale.push(rel);
        }
    }
    if !stale.is_empty() {
        return Err(format!(
            "generated wire contract files are out of date ({}); run `cargo run -p contractgen -- generate`",
            stale.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::*;

    /// Core types that derive `JsonSchema` and that the routes' code names,
    /// but that never cross the wire themselves.
    const OFF_THE_WIRE: [&str; 1] = [
        // The typed filter both sides build `GET /v1/intents`' query from
        // and read it into; the query on the wire is `ListIntentsQuery`.
        "IntentFilter",
    ];

    /// The folders whose code reads and writes the routes' bodies: the
    /// daemon's handlers and the client's calls.
    const ROUTE_CODE: [&str; 2] = ["crates/server/src/api", "crates/client/src/api"];

    fn workspace_root() -> PathBuf {
        repo_root(Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap_or_else(|| panic!("no Cargo workspace root above {}", env!("CARGO_PKG_NAME")))
    }

    /// Every `.rs` file under `dir`, but the handlers' own `tests.rs`.
    fn rust_sources(dir: &Path) -> Vec<String> {
        let mut sources = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources.extend(rust_sources(&path));
            } else if path.extension().is_some_and(|e| e == "rs")
                && path.file_name().is_some_and(|n| n != "tests.rs")
            {
                sources.push(fs::read_to_string(&path).unwrap());
            }
        }
        sources
    }

    /// The public types of `helmsmith-protocol` whose attributes derive
    /// `JsonSchema`.
    fn core_schema_types(root: &Path) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for source in rust_sources(&root.join("crates/core/src")) {
            let mut attrs = String::new();
            let mut depth = 0i32;
            for line in source.lines().map(str::trim) {
                if depth > 0 || line.starts_with("#[") {
                    attrs.push_str(line);
                    depth += line.chars().fold(0, |d, c| match c {
                        '[' => d + 1,
                        ']' => d - 1,
                        _ => d,
                    });
                    continue;
                }
                if line.starts_with("//") {
                    continue;
                }
                if attrs.contains("JsonSchema") {
                    let item = ["pub struct ", "pub enum ", "pub type "]
                        .iter()
                        .find_map(|kw| line.strip_prefix(kw));
                    if let Some(item) = item {
                        let end = item
                            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .unwrap_or(item.len());
                        names.insert(item[..end].to_owned());
                    }
                }
                attrs.clear();
            }
        }
        names
    }

    /// Where the path at the start of `rest` ends: after its `{...}` group
    /// when it has one, else at the first character a path does not hold.
    fn path_end(rest: &str) -> usize {
        let mut depth = 0usize;
        for (i, c) in rest.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                c if depth > 0 || c.is_alphanumeric() || c == '_' || c == ':' => {}
                _ => return i,
            }
        }
        rest.len()
    }

    /// The names every `helmsmith_protocol::` path in `source` brings in: a
    /// path's last segment, or each name of its `{...}` group.
    fn core_names(source: &str) -> BTreeSet<String> {
        const PREFIX: &str = "helmsmith_protocol::";
        let mut names = BTreeSet::new();
        for (at, _) in source.match_indices(PREFIX) {
            let rest = &source[at + PREFIX.len()..];
            let path = &rest[..path_end(rest)];
            let words = path.split(|c: char| !(c.is_alphanumeric() || c == '_'));
            for word in words.filter(|w| w.starts_with(|c: char| c.is_ascii_uppercase())) {
                names.insert(word.to_owned());
            }
        }
        names
    }

    /// A route's body or query whose type changes without the wire's hash
    /// changing is a break nobody sees: every core type with a schema that
    /// the routes' code names is in the hashed document, as a schema of its
    /// own or as a definition inside one.
    #[test]
    fn every_schema_type_the_routes_name_is_in_the_hashed_document() {
        let root = workspace_root();
        let schemas = collect_schemas().unwrap();
        let mut hashed: BTreeSet<&str> = schemas.keys().map(String::as_str).collect();
        for schema in schemas.values() {
            if let Some(defs) = schema.get("$defs").and_then(Value::as_object) {
                hashed.extend(defs.keys().map(String::as_str));
            }
        }
        let schema_types = core_schema_types(&root);
        assert!(
            schema_types.contains("ActionRun") && schema_types.contains("Intent"),
            "the scan of core's sources found its types: {schema_types:?}"
        );

        let mut named = BTreeSet::new();
        for dir in ROUTE_CODE {
            let sources = rust_sources(&root.join(dir));
            assert!(!sources.is_empty(), "{dir} holds the routes' code");
            for source in sources {
                named.extend(core_names(&source));
            }
        }
        assert!(named.contains("CreateIntentRequest"), "{named:?}");

        let missing: Vec<&str> = named
            .iter()
            .map(String::as_str)
            .filter(|n| schema_types.contains(*n))
            .filter(|n| !hashed.contains(n) && !OFF_THE_WIRE.contains(n))
            .collect();
        assert!(
            missing.is_empty(),
            "the routes use these core types, but the wire's hash does not cover their \
             schemas; add each to `collect_schemas`: {missing:?}"
        );
    }

    #[test]
    fn the_wire_ts_names_every_isolation_and_the_agent_s_later_members() {
        let ts = build_wire_ts("hash");
        assert!(
            ts.contains(
                "export const ISOLATIONS = [\n  \"folder\",\n  \"worktree\",\n  \"container\",\n] as const;"
            ),
            "{ts}"
        );
        assert!(
            ts.contains("export function isIsolation(value: unknown): value is Isolation {"),
            "{ts}"
        );
        assert!(
            ts.contains(
                "  isolation?: Isolation;\n  delivery?: Delivery | null;\n  sandbox?: AgentSandbox | null;\n  model?: string | null;\n  effort?: \"low\" | \"medium\" | \"high\" | \"xhigh\" | \"max\" | null;\n  work_session_id?: string | null;\n  working_copies?: AgentCopy[];\n  has_set?: boolean;\n}"
            ),
            "{ts}"
        );
        assert!(
            ts.contains(
                "export interface AgentSandbox {\n  provider: \"strands_box\" | \"docker_sandboxes\";\n  policy?: \"open\" | \"scoped\" | \"locked\" | null;\n}\n\nexport interface Agent {"
            ),
            "{ts}"
        );
        assert!(!ts.contains("__ISOLATIONS__"));
    }

    #[test]
    fn the_wire_ts_names_the_turn_modes_and_a_message_s_mode() {
        let ts = build_wire_ts("hash");
        assert!(
            ts.contains("export type TurnMode = \"ask\" | \"plan\" | \"agent\";"),
            "{ts}"
        );
        // a message's mode follows its time, and its part's members end it
        assert!(
            ts.contains(
                "  created_at: string;\n  mode?: TurnMode | null;\n  kind?: PartKind | null;\n  part?: unknown;\n  open?: boolean;\n  rev?: number;\n  updated_at?: string | null;\n}"
            ),
            "{ts}"
        );
    }

    /// Every route of this repository is in a route folder, and the
    /// daemon's own are read.
    #[test]
    fn this_repository_s_routes_are_read_from_its_route_folders() {
        let root = workspace_root();
        let files = searched_files(&root).unwrap();
        assert!(
            files
                .iter()
                .any(|(path, _)| path == Path::new("crates/server/src/api/mod.rs")),
            "the search found the route folder's files"
        );
        // Their test servers declare routes of their own.
        let integration_test = |path: &Path| {
            path.ancestors().any(|dir| {
                dir.file_name().is_some_and(|name| name == "tests")
                    && dir
                        .parent()
                        .is_some_and(|krate| root.join(krate).join("Cargo.toml").is_file())
            })
        };
        let searched_tests: Vec<&PathBuf> = files
            .iter()
            .map(|(path, _)| path)
            .filter(|path| integration_test(path))
            .collect();
        assert!(
            searched_tests.is_empty(),
            "a crate's integration tests are not searched: {searched_tests:?}"
        );
        let routes = routes::routes_of(&files, &ROUTE_DIRS).unwrap();
        assert!(
            routes
                .iter()
                .any(|route| route.path == "/v1/health" && route.method == "GET"),
            "{routes:?}"
        );
    }

    /// The searched folders are the Cargo workspace's members, read from
    /// the root `Cargo.toml`; anything the reader does not understand is
    /// an error, never a member less.
    #[test]
    fn the_searched_folders_are_the_workspace_s_members() {
        let manifest = r#"
[package]
members = ["not/this"]

[workspace]
# a comment, with "quotes" and [brackets]
members = [
    # shared
    "crates/core", "tools/contractgen", # after an entry

    # a new top-level folder
    "apps/new",
]
resolver = "2"

[workspace.dependencies]
members = ["nor/this"]
"#;
        assert_eq!(
            workspace_members(manifest),
            Ok(vec![
                "crates/core".to_owned(),
                "tools/contractgen".to_owned(),
                "apps/new".to_owned(),
            ])
        );
        for (wrong, says) in [
            ("[workspace]\nmembers = [\"crates/*\"]\n", "glob"),
            ("[workspace]\nresolver = \"2\"\n", "no members"),
            ("[workspace]\nmembers = [\"a\" \"b\"]\n", "members"),
            ("[workspace]\nmembers = [a]\n", "members"),
            ("[workspace]\nmembers = [\"a\",\n", "members"),
            ("[workspace]\nmembers = []\n", "no members"),
            ("[package]\nname = \"x\"\n", "no members"),
        ] {
            let error = workspace_members(wrong).err().unwrap_or_default();
            assert!(error.contains(says), "{wrong:?}: {error}");
        }
    }

    /// A route folder must lie in a member, or nothing would search it.
    #[test]
    fn a_route_folder_outside_every_member_is_refused() {
        let members = ["crates/core".to_owned(), "crates/server".to_owned()];
        assert_eq!(
            route_dirs_in_members(&members, &["crates/server/src/api"]),
            Ok(())
        );
        let error = route_dirs_in_members(&members, &["crates/serverx/src/api"])
            .err()
            .unwrap_or_default();
        assert!(error.contains("crates/serverx/src/api"), "{error}");
    }

    /// A member in a new top-level folder is searched, so a route it
    /// declares outside the route folders is refused; a crate that is no
    /// member is not searched.
    #[test]
    fn a_new_member_s_route_file_is_found() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "contractgen-new-member-{}-{nanos}",
            std::process::id()
        ));
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/server\", \"apps/new\"]\n",
        );
        write("crates/server/Cargo.toml", "");
        write(
            "crates/server/src/api/one.rs",
            r#"pub fn one() -> Router { Router::new().route("/v1/one", get(one)) }"#,
        );
        write("apps/new/Cargo.toml", "");
        write(
            "apps/new/src/lib.rs",
            r#"pub fn new() -> Router { Router::new().route("/v1/new", get(new)) }"#,
        );
        write("other/x/Cargo.toml", "");
        write("other/x/src/lib.rs", "pub fn f( {");
        let found = searched_files(&root);
        let removed = fs::remove_dir_all(&root);
        let files = found.unwrap();
        removed.unwrap();
        let paths: Vec<&Path> = files.iter().map(|(path, _)| path.as_path()).collect();
        assert!(
            paths.contains(&Path::new("apps/new/src/lib.rs")),
            "{paths:?}"
        );
        assert!(
            !paths.iter().any(|path| path.starts_with("other")),
            "{paths:?}"
        );
        let error = routes::routes_of(&files, &ROUTE_DIRS)
            .err()
            .unwrap_or_default();
        assert!(
            error.contains("apps/new/src/lib.rs declares a route outside the route folders"),
            "{error}"
        );
    }

    #[test]
    fn every_schema_is_kept_under_its_own_type_name() {
        for (name, schema) in collect_schemas().unwrap() {
            assert_eq!(
                schema["title"],
                name.as_str(),
                "{name}'s schema is another type's"
            );
        }
    }

    #[test]
    fn a_type_kept_off_the_wire_is_still_a_core_schema_type() {
        let schema_types = core_schema_types(&workspace_root());
        for name in OFF_THE_WIRE {
            assert!(
                schema_types.contains(name),
                "{name} is no longer a core schema type"
            );
        }
    }

    /// One folder's changes are read into `ChangesListing` by the daemon; the wire carries
    /// each copy's in `AgentChanges`, and names no type that is off it.
    #[test]
    fn changes_listing_is_off_the_wire() {
        let schemas = collect_schemas().unwrap();
        assert!(!schemas.contains_key("ChangesListing"));
        assert!(schemas.contains_key("AgentChanges"));
        assert!(!core_schema_types(&workspace_root()).contains("ChangesListing"));
        let files = render_all(&workspace_root()).unwrap();
        assert!(
            !files.wire_schema.contains("ChangesListing"),
            "not even in a doc string"
        );
    }
}
