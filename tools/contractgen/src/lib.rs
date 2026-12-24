use std::collections::{BTreeMap, BTreeSet};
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
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, DiffSide, EntryKind, FileDiff,
    FileText, FolderEntry, FolderListing,
};
use helmsmith_protocol::artifacts::{
    AgentSpending, Artifact, ArtifactBody, ArtifactFile, ArtifactKind, ArtifactSource, ArtifactUse,
    Artifacts, ArtifactsQuery, CheckResult, Finding, GivenFile, GivenManifest, MadeBy, Media,
    NewArtifact, RefusedFile, ReviewFindings, Severity, SpendingReport, Stored,
};
use helmsmith_protocol::chat::{
    AgUiMessage, AgUiRunInput, ByeReason, CHAT_VERSION, ChatFrame, LiveKind, TurnError, TurnOutcome,
};
use helmsmith_protocol::daemon::{
    DaemonInfo, ErrorBody, EventsQuery, Health, HostInfo, IdentifyQuery, IdentifyResponse,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::feedback::{
    FeedbackAttachment, FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets,
};
use helmsmith_protocol::flow::{
    DeleteFlowRequest, FlowErrorBody, FlowList, FlowPullRequest, FlowPullRequestAnswer, FlowRecord,
    SaveFlowRequest,
};
use helmsmith_protocol::flow_run::StepState;
use helmsmith_protocol::flow_run::{
    FlowRun, FlowRunList, FlowRunSettings, RetryFlowRunRequest, RunPullRequest,
    RunPullRequestAnswer, StartFlowRunRequest, StepDecisionRequest, StepMergeRequest,
};
use helmsmith_protocol::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
};
use helmsmith_protocol::ids::{
    ActionRunId, AgentId, FlowRunId, IntentId, MessageId, RepoId, TerminalId, WorkSessionId,
};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, ContainerSettings, CreateIntentRequest, CrewAs, EditItemRequest,
    FlowType, FlowTypeName, IdeaActionRequest, Intent, IntentKind, IntentState, IntentVersion,
    IsolationSettings, ListIntentsQuery, OperationCallOrigin, Patch, RecordIntentRequest,
    ReviewAction, RoutineRunOrigin, SetIntentProgramRequest,
};
use helmsmith_protocol::limits::{Limits, LimitsStatus};
use helmsmith_protocol::live::{
    EnumValue, LiveBatch, LiveClientFrame, LiveCode, LiveColumn, LiveData, LiveField,
    LiveFieldType, LivePoints, LiveReset, LiveSeries, LiveServerFrame, LiveState, LiveSubscription,
    LiveWindow, OrderKey, Shape, SourceDecl, Tone, Unit,
};
use helmsmith_protocol::monitor::{Alert, Monitor, Mute, NewMonitor, ShapeRecords};
use helmsmith_protocol::overrides::{PluginVocabulary, VocabularyOverrides};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::parts::{
    Approval, ApprovalState, ApprovalSubject, Ask, AskState, ContentBlock, EntryMeta, EntryStatus,
    FoldMeta, LinkMeta, LinkType, Notice, NoticeMeta, NoticeSeverity, Part, PartKind, PlanEntry,
    PlanForm, PlanPart, Priority, ResourceLink, StepPart, TaskPart, Thought, TodoCounts, TodoList,
    TodoMeta, ToolCall, ToolCallContent, ToolCallMeta, ToolKind, ToolStatus,
};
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
use helmsmith_protocol::queue::{QueueCap, QueueGroup, QueueGroups};
use helmsmith_protocol::references::{Reference, ReferenceAt, ReferenceKind};
use helmsmith_protocol::routine::{
    BusyWindow, ChangedBy, ClockTime, CutWhy, DayFacts, DayOfWeek, DueTime, EnabledRequest,
    MissedRuns, MissedTime, NewRoutine, OutcomeCounts, Routine, RoutineDue, RoutineErrorBody,
    RoutineField, RoutineProblem, RoutineRun, RoutineRunsPage, RoutineSchedule, RoutineWork,
    Routines, RunNowAnswer, RunNowRequest, RunOutcome, RunPreview, RunReason, RunState,
    RunsSeenRequest, SaveRoutine, ScheduleCheck, ScheduleCheckRequest, ScheduleCut, ScheduleDays,
    SchedulePreset, ScheduleRequest, ScheduleSpan, ScheduleWarning, StartedBy, WarningCode,
    WorkRun,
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
use helmsmith_protocol::skill_packs::{
    FetchAnswer, FetchSkillPacksRequest, PackRef, PackSkill, PackSkills, PackTag, PackTags,
    PackTagsRequest, PutSkillPacksRequest, RoleName, SkillCatalog, SkillPackChoice, SkillPackPin,
    SkillPackState, SkillPackStatus, SkillPacks,
};
use helmsmith_protocol::terminal::{
    OpenTerminalRequest, Terminal, TerminalClientFrame, TerminalKind, TerminalList,
    TerminalServerFrame, TerminalSize,
};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

mod routes;

const WIRE_SCHEMA_REL: &str = "crates/protocol/wire-schema.json";
const WIRE_TS_REL: &str = "web/src/generated/wire.ts";
const WIRE_GOLDEN_REL: &str = "crates/daemons/runtime/tests/fixtures/wire_golden.json";
const CHAT_SCHEMA_REL: &str = "crates/protocol/chat-schema.json";
const CHAT_TS_REL: &str = "web/src/generated/chat.ts";
const CHAT_GOLDEN_REL: &str = "crates/daemons/runtime/tests/fixtures/chat_golden.jsonl";
/// The route places: every route of the daemon's API is declared in a `.rs`
/// file directly in one of these folders, or in one of these files (a
/// feature's `routes.rs`). Each must exist.
const ROUTE_PLACES: [&str; 16] = [
    "crates/daemons/runtime/src/api",
    "crates/features/agents/service/src/routes",
    "crates/features/artifacts/service/src/routes.rs",
    "crates/features/feedback/service/src/routes",
    "crates/features/flows/service/src/routes",
    "crates/features/intents/service/src/routes",
    "crates/features/isolation/service/src/routes",
    "crates/features/live/service/src/routes",
    "crates/features/monitors/service/src/routes",
    "crates/features/operations/service/src/routes",
    "crates/features/plugins/service/src/routes",
    "crates/features/repositories/service/src/routes",
    "crates/features/routines/service/src/routes.rs",
    "crates/features/secrets/service/src/routes.rs",
    "crates/features/sign-ins/service/src/routes.rs",
    "crates/features/skill-packs/service/src/routes.rs",
];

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
    pub chat_schema: String,
    pub chat_ts: String,
    pub chat_golden: String,
}

impl GeneratedFiles {
    /// Each file with its path from the repository's folder.
    fn by_path(self) -> [(&'static str, String); 6] {
        [
            (WIRE_SCHEMA_REL, self.wire_schema),
            (WIRE_TS_REL, self.wire_ts),
            (WIRE_GOLDEN_REL, self.wire_golden),
            (CHAT_SCHEMA_REL, self.chat_schema),
            (CHAT_TS_REL, self.chat_ts),
            (CHAT_GOLDEN_REL, self.chat_golden),
        ]
    }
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

const ALL_PART_KINDS: [PartKind; 11] = PartKind::ALL;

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
            AgUiMessage,
            AgUiRunInput,
            Agent,
            AgentChanges,
            AgentColor,
            AgentCopy,
            AgentDefaults,
            AgentPatch,
            AgentProgram,
            AgentSandbox,
            AgentSpending,
            AgentState,
            AgentVariable,
            Alert,
            AnswerInput,
            Approval,
            ApproveBatch,
            ApproveRun,
            Artifact,
            ArtifactBody,
            ArtifactFile,
            ArtifactKind,
            ArtifactSource,
            ArtifactUse,
            Artifacts,
            ArtifactsQuery,
            Ask,
            BoxPolicy,
            BoxSettings,
            BusyWindow,
            ByeReason,
            CallPreview,
            CallStarter,
            CallState,
            CallTarget,
            CapSetting,
            Catalog,
            ChangeStatus,
            ChangedBy,
            ChangedFile,
            ChatFrame,
            ChatMessage,
            CheckRequest,
            CheckResult,
            ClockTime,
            CloseAgentRequest,
            ClosesIssue,
            ContainerEngineStatus,
            ContainerSettings,
            CopyChanges,
            CopyState,
            CreateAgentRequest,
            CreateIntentRequest,
            CrewAs,
            CutWhy,
            DaemonInfo,
            DayFacts,
            DayOfWeek,
            DeleteFlowRequest,
            DeliverAnswer,
            Delivery,
            DiffSide,
            DueTime,
            EditItemRequest,
            Effort,
            EnabledRequest,
            EngineState,
            EntryKind,
            EnumValue,
            ErrorBody,
            Event,
            EventKind,
            EventsQuery,
            FeedbackAttachment,
            FeedbackOutcome,
            FeedbackRequest,
            FeedbackSettings,
            FeedbackTargets,
            FetchAnswer,
            FetchSkillPacksRequest,
            FileDiff,
            FileText,
            Finding,
            FlowErrorBody,
            FlowList,
            FlowPullRequest,
            FlowPullRequestAnswer,
            FlowRecord,
            FlowRun,
            FlowRunList,
            FlowRunSettings,
            FlowType,
            FlowTypeName,
            FolderEntry,
            FolderListing,
            GivenFile,
            GivenManifest,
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
            LiveBatch,
            LiveClientFrame,
            LiveCode,
            LiveColumn,
            LiveData,
            LiveField,
            LiveFieldType,
            LiveKind,
            LivePoints,
            LiveReset,
            LiveSeries,
            LiveServerFrame,
            LiveState,
            LiveSubscription,
            LiveWindow,
            MadeBy,
            Media,
            MissedRuns,
            MissedTime,
            Monitor,
            MonitorFollowUp,
            Mute,
            NewArtifact,
            NewMonitor,
            NewPromptOperation,
            NewRoutine,
            Notice,
            OnAlert,
            OpenPullRequest,
            OpenTerminalRequest,
            OperationAppliesTo,
            OperationCall,
            OperationCallOrigin,
            OperationCallRequest,
            OperationCallsQuery,
            OperationCaps,
            OperationOutcome,
            OperationScope,
            OperationTarget,
            OrderKey,
            OutcomeCounts,
            PackRef,
            PackSkill,
            PackSkills,
            PackTag,
            PackTags,
            PackTagsRequest,
            Patch,
            PlanPart,
            PluginStatus,
            PluginVocabulary,
            PointerInput,
            ProgramStatus,
            ProgramsStatus,
            PromptOperation,
            PromptOperationOrigin,
            PullRequestDraft,
            PutSkillPacksRequest,
            QueueCap,
            QueueGroup,
            QueueGroups,
            RecordIntentRequest,
            RecordLinks,
            RecordLinksQuery,
            RecordState,
            RecordSummary,
            Reference,
            ReferenceAt,
            ReferenceKind,
            RefusedFile,
            Repo,
            RepoHost,
            RepoHostState,
            RepoMatch,
            RepoMatchQuery,
            ResourceItem,
            ResourceLink,
            RetryFlowRunRequest,
            ReviewAction,
            ReviewFindings,
            Role,
            RoleName,
            RouteHeader,
            RouteKind,
            Routine,
            RoutineDue,
            RoutineErrorBody,
            RoutineField,
            RoutineProblem,
            RoutineRun,
            RoutineRunOrigin,
            RoutineRunsPage,
            RoutineSchedule,
            RoutineWork,
            Routines,
            RunFilter,
            RunNowAnswer,
            RunNowRequest,
            RunOutcome,
            RunPreview,
            RunPullRequest,
            RunPullRequestAnswer,
            RunReason,
            RunState,
            RunsSeenRequest,
            SandboxChoice,
            SandboxKind,
            SandboxRecord,
            SandboxRecordRow,
            SandboxSettings,
            SandboxState,
            SandboxStatus,
            SaveFlowRequest,
            SaveRoutine,
            ScheduleCheck,
            ScheduleCheckRequest,
            ScheduleCut,
            ScheduleDays,
            SchedulePreset,
            ScheduleRequest,
            ScheduleSpan,
            ScheduleWarning,
            SecretRoute,
            SecretStatus,
            SecretsOverview,
            SendMessageRequest,
            SetIntentProgramRequest,
            SetSourceControlRequest,
            Severity,
            Shape,
            ShapeRecords,
            SignInAgentsRequest,
            SignInCheckRequest,
            SignInSettingsRequest,
            SignInsOverview,
            SkillCatalog,
            SkillPackChoice,
            SkillPackPin,
            SkillPackState,
            SkillPackStatus,
            SkillPacks,
            SourceDecl,
            SpendingReport,
            StartFlowRunRequest,
            StartRunsRequest,
            StartedBy,
            StepDecisionRequest,
            StepMergeRequest,
            StepPart,
            Stored,
            TaskPart,
            Terminal,
            TerminalClientFrame,
            TerminalId,
            TerminalKind,
            TerminalList,
            TerminalServerFrame,
            TerminalSize,
            Thought,
            TodoList,
            Tone,
            ToolCall,
            ToolInfo,
            TurnError,
            TurnOutcome,
            Unit,
            Unplaced,
            UnplacedRoute,
            ValuesPage,
            ValuesQuery,
            VocabularyOverrides,
            WarningCode,
            WorkRun,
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

/// The `.route(` calls outside the route folders with two arguments that
/// are another type's method, by exact file and enclosing item. Any other
/// is refused as a route, and an entry whose item holds no such call is
/// refused too, so a moved or renamed call is seen.
const ALLOWED_ROUTE_CALLS: [(&str, &str); 1] = [
    // `services.feature_routes.route(action, cx)`: the app's own feature
    // routing, no daemon route.
    (
        "crates/clients/desktop/shell/src/shell_state/domains.rs",
        "impl ShellDispatcher::fn dispatch_all",
    ),
];

/// Every `.rs` file of every path package `cargo metadata` lists for the
/// workspace at `root` (its members and their path dependencies), each
/// with its path from `root` and its text; a crate's integration tests
/// (the `tests` folder beside its `Cargo.toml`), build output and hidden
/// folders left out. A route declared in any of them outside the route
/// folders is refused.
fn searched_files(root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--manifest-path",
        ])
        .arg(root.join("Cargo.toml"))
        .output()
        .map_err(|e| format!("failed to run cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let metadata = String::from_utf8(output.stdout)
        .map_err(|e| format!("cargo metadata printed no text: {e}"))?;
    let root = root
        .canonicalize()
        .map_err(|e| format!("failed to read {}: {e}", root.display()))?;
    let packages = path_packages(&metadata, &root)?;
    route_dirs_in_packages(&packages, &ROUTE_PLACES)?;
    let mut files = BTreeMap::new();
    for package in &packages {
        collect_rust_files(&root, package, &mut files)?;
    }
    Ok(files.into_iter().collect())
}

/// The folder of each path package (one with no `source`) in `cargo
/// metadata`'s output `metadata`, from `root`. A path package outside
/// `root`, or output this cannot read, is an error.
fn path_packages(metadata: &str, root: &Path) -> Result<Vec<PathBuf>, String> {
    let metadata: Value = serde_json::from_str(metadata)
        .map_err(|e| format!("cannot read cargo metadata's output: {e}"))?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata listed no packages")?;
    let mut folders = BTreeSet::new();
    for package in packages {
        if !package["source"].is_null() {
            continue;
        }
        let manifest = package["manifest_path"]
            .as_str()
            .ok_or_else(|| format!("cargo metadata gave a path package no manifest: {package}"))?;
        let folder = Path::new(manifest)
            .parent()
            .ok_or_else(|| format!("{manifest} has no folder"))?;
        // Cargo may name a folder through a link the root's path resolves
        // (`/var` for `/private/var`).
        let canonical = folder.canonicalize().ok();
        let from_root = folder
            .strip_prefix(root)
            .or_else(|e| {
                canonical
                    .as_deref()
                    .map_or(Err(e), |folder| folder.strip_prefix(root))
            })
            .map_err(|_| {
                format!(
                    "the path package {} is outside the repository, where it is not searched",
                    folder.display()
                )
            })?;
        folders.insert(from_root.to_path_buf());
    }
    if folders.is_empty() {
        return Err("cargo metadata listed no path packages".to_owned());
    }
    Ok(folders.into_iter().collect())
}

/// Every route folder lies in a searched package, or nothing would search
/// it.
fn route_dirs_in_packages(packages: &[PathBuf], route_dirs: &[&str]) -> Result<(), String> {
    let outside: Vec<&str> = route_dirs
        .iter()
        .copied()
        .filter(|dir| {
            !packages
                .iter()
                .any(|package| Path::new(dir).starts_with(package))
        })
        .collect();
    if outside.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the route folders {} lie in no package of the Cargo workspace",
            outside.join(", ")
        ))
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
    let routes = routes::routes_of(&searched_files(root)?, &ROUTE_PLACES, &ALLOWED_ROUTE_CALLS)?;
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
                in_cli: None,
                role: None,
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
                from_cli: false,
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
        busy: Some(0),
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

/// The chat schema: the frames, `ChatMessage` with its part typed by its
/// kind, and the parts' shapes, as one draft 2020-12 document.
fn build_chat_schema() -> Result<String, String> {
    let doc = schema_entry::<ChatFrame>()?;
    let mut out = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize chat-schema.json: {e}"))?;
    out.push('\n');
    Ok(out)
}

fn build_chat_ts() -> String {
    let kinds: Vec<&str> = ALL_PART_KINDS
        .iter()
        .copied()
        .map(PartKind::as_str)
        .collect();
    CHAT_TS_TEMPLATE
        .replace("__CHAT_VERSION__", CHAT_VERSION)
        .replace("__FRAME_TYPES__", &format_ts_union(&ChatFrame::TYPES))
        .replace("__PART_KINDS__", &format_ts_union(&kinds))
}

const CHAT_TS_TEMPLATE: &str = r#"// Code generated by `cargo run -p contractgen -- generate`; DO NOT EDIT.

// Helmsmith's chat protocol: its version, its frames' types and the kinds of
// part a `part` frame's message may hold. A kind not listed here is drawn as
// the row's plain text line.

export const CHAT_VERSION = "__CHAT_VERSION__" as const;

export const CHAT_FRAME_TYPES = [
__FRAME_TYPES__
] as const;

export type ChatFrameType = (typeof CHAT_FRAME_TYPES)[number];

export const CHAT_PART_KINDS = [
__PART_KINDS__
] as const;

export type ChatPartKind = (typeof CHAT_PART_KINDS)[number];
"#;

/// The ids of the chat golden: the agent's, and each row's by its number.
fn golden_agent() -> AgentId {
    AgentId(Uuid::from_u128(0x5555_5555_5555_4555_8555_5555_5555_0001))
}

fn golden_id(n: u128) -> MessageId {
    MessageId(Uuid::from_u128(
        0x6666_6666_6666_4666_8666_6666_6666_0000 + n,
    ))
}

/// A row of the chat golden: its number is its `seq` and picks its id.
fn golden_row(
    n: u64,
    role: Role,
    kind: Option<PartKind>,
    text: &str,
    part: Option<&Part>,
) -> Result<ChatMessage, String> {
    let offset = i64::try_from(n).map_err(|_| "row number overflow".to_owned())?;
    let part = part
        .map(Part::to_value)
        .transpose()
        .map_err(|e| e.to_string())?;
    let changes = part.is_some();
    Ok(ChatMessage {
        id: golden_id(u128::from(n)),
        agent_id: golden_agent(),
        seq: n,
        role,
        text: text.to_owned(),
        created_at: fixed_time(offset)?,
        mode: (role == Role::User).then_some(TurnMode::Agent),
        kind,
        part,
        open: false,
        rev: 0,
        updated_at: if changes {
            Some(fixed_time(offset)?)
        } else {
            None
        },
        from_cli: false,
    })
}

fn part_frame(message: ChatMessage) -> ChatFrame {
    ChatFrame::Part {
        message: Box::new(message),
    }
}

/// One small part of `kind`, with its row's plain line; `None` for a text,
/// which has no part, and for `Unknown`, which is never written.
fn golden_part(kind: PartKind) -> Option<(Part, &'static str)> {
    let fold = FoldMeta { more: false };
    Some(match kind {
        PartKind::Text | PartKind::Unknown => return None,
        PartKind::Thought => (
            Part::Thought(Thought {
                text: Some("Reading the tests first.".to_owned()),
                duration_ms: 6_000,
                estimated_tokens: Some(240),
                meta: fold,
            }),
            "Thought for 6 s",
        ),
        PartKind::ToolCall => (Part::ToolCall(golden_tool_call()), "Bash: cargo test"),
        PartKind::Plan => (
            Part::Plan(PlanPart {
                form: PlanForm::Markdown,
                plan_id: "toolu_02".to_owned(),
                content: "# Plan\n\n1. Run the tests.\n".to_owned(),
                path: None,
                meta: fold,
            }),
            "Plan",
        ),
        PartKind::Todo => (Part::Todo(golden_todo()), "To-do: 1 of 1 done"),
        PartKind::Artifact => (
            Part::Artifact(ResourceLink {
                link: LinkType::ResourceLink,
                uri: "file:///path/to/repo/report.md".to_owned(),
                name: "report.md".to_owned(),
                mime_type: Some("text/markdown".to_owned()),
                title: None,
                size: Some(12),
                meta: LinkMeta {
                    relative_path: "report.md".to_owned(),
                    more: false,
                },
            }),
            "Artifact: report.md",
        ),
        PartKind::Notice => (
            Part::Notice(Notice {
                title: "The branch is behind.".to_owned(),
                severity: NoticeSeverity::Info,
                meta: NoticeMeta {
                    source: "sandbox".to_owned(),
                    more: false,
                    cli: None,
                },
            }),
            "The branch is behind.",
        ),
        PartKind::Approval => (Part::Approval(golden_approval()), "Merge octo/alpha#12"),
        PartKind::Ask => (
            Part::Ask(Ask {
                question: "Which branch?".to_owned(),
                state: AskState::Waiting,
                meta: fold,
            }),
            "Which branch?",
        ),
        PartKind::Step => (
            Part::Step(StepPart {
                run_id: FlowRunId(Uuid::from_u128(0x7777_7777_7777_4777_8777_7777_7777_0002)),
                step: "review".to_owned(),
                kind: "agent".to_owned(),
                state: StepState::Running,
                attempt: 1,
                note: None,
                meta: fold,
            }),
            "review",
        ),
        PartKind::Task => (
            Part::Task(TaskPart {
                intent_id: IntentId(Uuid::from_u128(0x7777_7777_7777_4777_8777_7777_7777_0003)),
                title: "Add the export button".to_owned(),
                state: IntentState::Queued,
                meta: fold,
            }),
            "Add the export button",
        ),
    })
}

/// The chat golden's tool call: `cargo test`, completed.
fn golden_tool_call() -> ToolCall {
    ToolCall {
        tool_call_id: "toolu_01".to_owned(),
        title: "cargo test".to_owned(),
        kind: ToolKind::Execute,
        status: ToolStatus::Completed,
        raw_input: Some(serde_json::json!({"command": "cargo test"})),
        raw_output: None,
        content: vec![ToolCallContent::Content {
            content: ContentBlock::Text {
                text: "test result: ok. 12 passed".to_owned(),
            },
        }],
        locations: Vec::new(),
        meta: ToolCallMeta {
            tool: "Bash".to_owned(),
            more: false,
            ended_with_turn: false,
            diffs: Vec::new(),
            more_files: None,
            diffs_folded: None,
            sub_agent: None,
        },
    }
}

/// The chat golden's to-do list: one entry, done.
fn golden_todo() -> TodoList {
    TodoList {
        entries: vec![PlanEntry {
            content: "Run the tests".to_owned(),
            priority: Priority::Medium,
            status: EntryStatus::Completed,
            meta: EntryMeta {
                active_form: None,
                task_id: Some("1".to_owned()),
            },
        }],
        meta: TodoMeta {
            session_id: None,
            counts: TodoCounts {
                done: 1,
                in_progress: 0,
                all: 1,
            },
            more: false,
        },
    }
}

/// The chat golden's approval: an action run's, waiting.
fn golden_approval() -> Approval {
    Approval {
        subject: ApprovalSubject::ActionRun {
            id: ActionRunId(Uuid::from_u128(0x7777_7777_7777_4777_8777_7777_7777_0001)),
            plan_digest: Some("sha256:ab12".to_owned()),
        },
        title: "Merge octo/alpha#12".to_owned(),
        summary: "Merges the branch into main.".to_owned(),
        state: ApprovalState::Waiting,
        deadline: None,
        meta: FoldMeta { more: false },
    }
}

/// A turn's opening: the person's row `n`, then its `turn_started`.
fn golden_turn_start(n: u64, text: &str) -> Result<Vec<ChatFrame>, String> {
    Ok(vec![
        part_frame(golden_row(n, Role::User, Some(PartKind::Text), text, None)?),
        ChatFrame::TurnStarted {
            turn: golden_id(u128::from(n)),
            mode: TurnMode::Agent,
        },
    ])
}

/// A live text `n` as the daemon streams it: started, one delta, its row.
fn golden_text(n: u64, text: &str) -> Result<Vec<ChatFrame>, String> {
    let id = golden_id(u128::from(n));
    Ok(vec![
        ChatFrame::PartStarted {
            id,
            kind: LiveKind::Text,
        },
        ChatFrame::PartDelta {
            id,
            text: text.to_owned(),
        },
        part_frame(golden_row(
            n,
            Role::Assistant,
            Some(PartKind::Text),
            text,
            None,
        )?),
    ])
}

/// The chat golden, one frame a line: a turn with a thought, a text, a row
/// of every other written kind and a bare tool line, ending `completed`; a
/// turn ending `stopped`; one ending `failed`; then `bye`.
fn build_chat_golden() -> Result<String, String> {
    let mut frames = golden_turn_start(1, "Run the tests")?;
    let thought_id = golden_id(2);
    let Some((thought, thought_line)) = golden_part(PartKind::Thought) else {
        return Err("the golden has no thought".to_owned());
    };
    frames.extend([
        ChatFrame::PartStarted {
            id: thought_id,
            kind: LiveKind::Thought,
        },
        ChatFrame::PartDelta {
            id: thought_id,
            text: "Reading the tests first.".to_owned(),
        },
        ChatFrame::PartTokens {
            id: thought_id,
            estimated_tokens: 240,
        },
        part_frame(golden_row(
            2,
            Role::Tool,
            Some(PartKind::Thought),
            thought_line,
            Some(&thought),
        )?),
    ]);
    frames.extend(golden_text(3, "Let me run them.")?);
    let mut n = 4;
    for kind in ALL_PART_KINDS {
        if kind == PartKind::Thought {
            continue;
        }
        if let Some((part, line)) = golden_part(kind) {
            frames.push(part_frame(golden_row(
                n,
                Role::Tool,
                Some(kind),
                line,
                Some(&part),
            )?));
            n += 1;
        }
    }
    // A bare tool line: a row with no kind.
    frames.push(part_frame(golden_row(
        n,
        Role::Tool,
        None,
        "Bash: ls",
        None,
    )?));
    frames.push(ChatFrame::TurnEnded {
        turn: golden_id(1),
        outcome: TurnOutcome::Completed,
        error: None,
    });
    let second = n + 1;
    frames.extend(golden_turn_start(second, "Now the docs")?);
    frames.extend(golden_text(second + 1, "Reading")?);
    frames.push(ChatFrame::TurnEnded {
        turn: golden_id(u128::from(second)),
        outcome: TurnOutcome::Stopped,
        error: None,
    });
    let third = second + 2;
    frames.extend(golden_turn_start(third, "Try again")?);
    frames.push(ChatFrame::TurnEnded {
        turn: golden_id(u128::from(third)),
        outcome: TurnOutcome::Failed,
        error: Some(TurnError::turn_failed()),
    });
    frames.push(ChatFrame::Bye {
        reason: ByeReason::Lagged,
    });
    let mut out = String::new();
    for frame in &frames {
        let value = serde_json::to_value(frame)
            .map(canonicalize)
            .map_err(|e| format!("failed to serialize a chat golden frame: {e}"))?;
        let line = serde_json::to_string(&value)
            .map_err(|e| format!("failed to serialize a chat golden frame: {e}"))?;
        out.push_str(&line);
        out.push('\n');
    }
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
        chat_schema: build_chat_schema()?,
        chat_ts: build_chat_ts(),
        chat_golden: build_chat_golden()?,
    })
}

/// Regenerates all checked-in wire contract files under `root`.
///
/// # Errors
/// Returns an error if rendering or writing any generated file fails.
pub fn generate(root: &Path) -> Result<(), String> {
    let files = render_all(root)?;
    for (rel, content) in files.by_path() {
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
    for (rel, expected) in files.by_path() {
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
    const ROUTE_CODE: [&str; 17] = [
        "crates/daemons/runtime/src/api",
        "crates/features/agents/service/src/routes",
        "crates/features/artifacts/service/src/routes.rs",
        "crates/features/feedback/service/src/routes",
        "crates/features/flows/service/src/routes",
        "crates/features/intents/service/src/routes",
        "crates/features/isolation/service/src/routes",
        "crates/features/live/service/src/routes",
        "crates/features/monitors/service/src/routes",
        "crates/features/operations/service/src/routes",
        "crates/features/plugins/service/src/routes",
        "crates/features/repositories/service/src/routes",
        "crates/features/routines/service/src/routes.rs",
        "crates/features/secrets/service/src/routes.rs",
        "crates/features/sign-ins/service/src/routes.rs",
        "crates/features/skill-packs/service/src/routes.rs",
        "crates/client/src/api",
    ];

    fn workspace_root() -> PathBuf {
        repo_root(Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap_or_else(|| panic!("no Cargo workspace root above {}", env!("CARGO_PKG_NAME")))
    }

    /// Every `.rs` file under `dir`, but the handlers' own `tests.rs`; or
    /// `dir` itself when it is a file (a route place of one file).
    fn rust_sources(dir: &Path) -> Vec<String> {
        if dir.is_file() {
            return vec![fs::read_to_string(dir).unwrap()];
        }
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
        for source in rust_sources(&root.join("crates/protocol/src")) {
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

    #[test]
    fn the_wire_ts_lists_the_written_part_kinds_only() {
        let ts = build_wire_ts("hash");
        let start = ts.find("export const PART_KINDS = [").unwrap();
        let list = &ts[start..start + ts[start..].find("] as const;").unwrap()];
        assert!(list.contains("\"approval\""), "{list}");
        assert!(!list.contains("\"unknown\""), "{list}");
        assert_eq!(list.matches("\",").count(), PartKind::ALL.len(), "{list}");
    }

    /// `ChatMessage`'s schema is written by hand: it names each field the
    /// message writes, and requires those a message always holds.
    #[test]
    fn the_chat_message_schema_names_every_field_it_writes() {
        let schema = schema_entry::<ChatMessage>().unwrap();
        let named: BTreeSet<&str> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let row = golden_row(1, Role::User, Some(PartKind::Text), "hi", None).unwrap();
        let written = serde_json::to_value(&row).unwrap();
        let fields: BTreeSet<&str> = written
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(named, fields);
        // One `if` per written kind but `Unknown`.
        assert_eq!(
            schema["allOf"].as_array().unwrap().len(),
            PartKind::ALL.len()
        );
    }

    #[test]
    fn the_chat_ts_names_the_version_frames_and_kinds() {
        let ts = build_chat_ts();
        assert!(
            ts.contains("export const CHAT_VERSION = \"1.0-draft\" as const;"),
            "{ts}"
        );
        assert!(
            ts.contains(
                "export const CHAT_FRAME_TYPES = [\n  \"turn_started\",\n  \"part\",\n  \"part_started\",\n  \"part_delta\",\n  \"part_tokens\",\n  \"turn_ended\",\n  \"bye\",\n] as const;"
            ),
            "{ts}"
        );
        let start = ts.find("export const CHAT_PART_KINDS = [").unwrap();
        let list = &ts[start..start + ts[start..].find("] as const;").unwrap()];
        for kind in PartKind::ALL {
            assert!(list.contains(&format!("\"{}\"", kind.as_str())), "{list}");
        }
        assert!(!list.contains("\"unknown\""), "{list}");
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
                .any(|(path, _)| path == Path::new("crates/daemons/runtime/src/api/mod.rs")),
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
        let routes = routes::routes_of(&files, &ROUTE_PLACES, &ALLOWED_ROUTE_CALLS).unwrap();
        assert!(
            routes
                .iter()
                .any(|route| route.path == "/v1/health" && route.method == "GET"),
            "{routes:?}"
        );
    }

    /// The searched folders are every path package `cargo metadata`
    /// lists (the members and their path dependencies); a registry
    /// package is not one, and a path package outside the repository is
    /// refused.
    #[test]
    fn the_searched_folders_are_the_path_packages() {
        let root = Path::new("/repo");
        let metadata = r#"{"packages": [
            {"name": "server", "source": null, "manifest_path": "/repo/crates/server/Cargo.toml"},
            {"name": "serde", "source": "registry+https://example.invalid",
             "manifest_path": "/registry/serde/Cargo.toml"},
            {"name": "dep", "source": null, "manifest_path": "/repo/other/dep/Cargo.toml"}
        ]}"#;
        assert_eq!(
            path_packages(metadata, root),
            Ok(vec![
                PathBuf::from("crates/server"),
                PathBuf::from("other/dep")
            ])
        );
        let outside = r#"{"packages": [
            {"name": "far", "source": null, "manifest_path": "/elsewhere/far/Cargo.toml"}
        ]}"#;
        let error = path_packages(outside, root).err().unwrap_or_default();
        assert!(error.contains("/elsewhere/far"), "{error}");
        for wrong in [
            r#"{"packages": []}"#,
            r#"{"packages": [{"source": null}]}"#,
            "[]",
        ] {
            assert!(path_packages(wrong, root).is_err(), "{wrong}");
        }
    }

    /// A route folder must lie in a searched package, or nothing would
    /// search it.
    #[test]
    fn a_route_folder_outside_every_package_is_refused() {
        let packages = [
            PathBuf::from("crates/protocol"),
            PathBuf::from("crates/server"),
        ];
        assert_eq!(
            route_dirs_in_packages(&packages, &["crates/server/src/api"]),
            Ok(())
        );
        let error = route_dirs_in_packages(&packages, &["crates/serverx/src/api"])
            .err()
            .unwrap_or_default();
        assert!(error.contains("crates/serverx/src/api"), "{error}");
    }

    /// A member in a new top-level folder, and a path dependency that is
    /// no member, are searched, so a route either declares outside the
    /// route folders is refused; a crate that is neither is not searched.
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
        let package = |name: &str, more: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{more}")
        };
        // Each route place's package but the runtime's, empty: every route
        // place must lie in a searched package.
        let features: Vec<&str> = ROUTE_PLACES
            .iter()
            .filter_map(|place| place.split_once("/src").map(|(package, _)| package))
            .filter(|package| *package != "crates/daemons/runtime")
            .collect();
        let members: Vec<String> = ["crates/daemons/runtime", "apps/new"]
            .iter()
            .chain(&features)
            .map(|member| format!("\"{member}\""))
            .collect();
        write(
            "Cargo.toml",
            &format!(
                "[workspace]\nmembers = [{}]\nresolver = \"2\"\n",
                members.join(", ")
            ),
        );
        for (n, feature) in features.iter().enumerate() {
            write(
                &format!("{feature}/Cargo.toml"),
                &package(&format!("feature{n}"), ""),
            );
            write(&format!("{feature}/src/lib.rs"), "");
        }
        write(
            "crates/daemons/runtime/Cargo.toml",
            &package(
                "runtime",
                "\n[dependencies]\ndep = { path = \"../../../other/dep\" }\n",
            ),
        );
        write("crates/daemons/runtime/src/lib.rs", "");
        write(
            "crates/daemons/runtime/src/api/one.rs",
            r#"pub fn one() -> Router { Router::new().route("/v1/one", get(one)) }"#,
        );
        write("apps/new/Cargo.toml", &package("new", ""));
        write(
            "apps/new/src/lib.rs",
            r#"pub fn new() -> Router { Router::new().route("/v1/new", get(new)) }"#,
        );
        write("other/dep/Cargo.toml", &package("dep", ""));
        write(
            "other/dep/src/lib.rs",
            r#"pub fn dep() -> Router { Router::new().route("/v1/dep", get(dep)) }"#,
        );
        write("other/x/Cargo.toml", &package("x", ""));
        write("other/x/src/lib.rs", "pub fn f( {");
        let found = searched_files(&root);
        let removed = fs::remove_dir_all(&root);
        let files = found.unwrap();
        removed.unwrap();
        let paths: Vec<&Path> = files.iter().map(|(path, _)| path.as_path()).collect();
        for searched in ["apps/new/src/lib.rs", "other/dep/src/lib.rs"] {
            assert!(paths.contains(&Path::new(searched)), "{paths:?}");
        }
        assert!(
            !paths.iter().any(|path| path.starts_with("other/x")),
            "{paths:?}"
        );
        let error = routes::routes_of(&files, &ROUTE_PLACES, &[])
            .err()
            .unwrap_or_default();
        for refused in [
            "apps/new/src/lib.rs: fn new: declares",
            "other/dep/src/lib.rs: fn dep: declares",
        ] {
            assert!(error.contains(refused), "{error}");
        }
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
