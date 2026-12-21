//! flow-spec's flow file, as serde types. Each type mirrors the schema
//! artifact's definition of the same name, field for field, and refuses a
//! field the artifact does not name. A kind with no fields of its own is
//! an empty struct variant (`TriggerConfig::Manual {}`), since serde lets
//! a unit variant of a tagged enum through with any fields beside its
//! tag. An absent optional field stays
//! absent when written back, and a whole number is written as an integer,
//! so a file read and written again is the same JSON.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// Numbers are `f64`, as in JavaScript; a whole one is written as an
/// integer (`3600000`, never `3600000.0`).
pub(crate) mod number {
    use std::collections::BTreeMap;

    use serde::ser::SerializeMap;
    use serde::Serializer;

    /// The largest magnitude written as an integer: `i64`'s range.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;

    /// Writes `n`, as an integer when it is whole.
    ///
    /// # Errors
    ///
    /// The serializer's own error.
    pub fn serialize<S: Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
        let n = *n;
        if n.is_finite() && n.fract() == 0.0 && n.abs() < LIMIT {
            s.serialize_i64(n as i64)
        } else {
            s.serialize_f64(n)
        }
    }

    /// [`serialize`] for an optional number.
    ///
    /// # Errors
    ///
    /// The serializer's own error.
    pub fn serialize_option<S: Serializer>(n: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
        match n {
            Some(n) => serialize(n, s),
            None => s.serialize_none(),
        }
    }

    /// [`serialize`] for each value of a map.
    ///
    /// # Errors
    ///
    /// The serializer's own error.
    pub fn serialize_map<S: Serializer>(
        map: &BTreeMap<String, f64>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        struct Num(f64);
        impl serde::Serialize for Num {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                serialize(&self.0, s)
            }
        }
        let mut out = s.serialize_map(Some(map.len()))?;
        for (k, v) in map {
            out.serialize_entry(k, &Num(*v))?;
        }
        out.end()
    }
}

/// Reads an optional field whose present value may be `null`: a present
/// `null` is `Some(Value::Null)`, kept and written back; an absent field
/// is `None` (with `#[serde(default)]`).
///
/// # Errors
///
/// The deserializer's own error.
pub(crate) fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// A flow file: its flows, and the products a catalog may carry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Catalog {
    pub flows: Vec<FlowDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub products: Option<Vec<ProductDef>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FlowDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FlowKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<FlowOutputContract>,
    pub nodes: Vec<TaskStep>,
    pub edges: Vec<Edge>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlowKind {
    Work,
    JobDefinition,
    PostJob,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FlowOutputContract {
    AgentText {},
    JobIntent {},
    JobIntents {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "number::serialize_option"
        )]
        min: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "number::serialize_option"
        )]
        max: Option<f64>,
    },
    FlowSpec {},
    Structured {
        schema: Value,
    },
}

/// One node of a flow. Its `config` is read as the type its `kind` names,
/// and its kind is read back from its config ([`TaskStep::kind`]), so the
/// two never disagree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawTaskStep<Value>", into = "RawTaskStep<StepConfig>")]
pub struct TaskStep {
    pub id: String,
    pub config: StepConfig,
    pub input: Option<StepInput>,
    pub output: Option<NodeOutputContract>,
    pub effect: Option<Effect>,
    pub tags: Option<TaskStepTags>,
    pub policy: Option<TaskStepPolicy>,
    pub join_strategy: Option<JoinStrategy>,
    pub terminal: Option<Terminal>,
}

/// A step as it is on the wire, with its config not yet read by kind.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawTaskStep<C> {
    id: String,
    kind: StepKind,
    config: C,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input: Option<StepInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<NodeOutputContract>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effect: Option<Effect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tags: Option<TaskStepTags>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy: Option<TaskStepPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    join_strategy: Option<JoinStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal: Option<Terminal>,
}

fn read_config<T: DeserializeOwned>(config: Value) -> Result<T, String> {
    serde_json::from_value(config).map_err(|e| format!("config: {e}"))
}

impl TryFrom<RawTaskStep<Value>> for TaskStep {
    type Error = String;

    fn try_from(raw: RawTaskStep<Value>) -> Result<Self, String> {
        let config = match raw.kind {
            StepKind::Agent => StepConfig::Agent(Box::new(read_config(raw.config)?)),
            StepKind::Tool => StepConfig::Tool(read_config(raw.config)?),
            StepKind::Script => StepConfig::Script(read_config(raw.config)?),
            StepKind::Transform => StepConfig::Transform(read_config(raw.config)?),
            StepKind::Gate => StepConfig::Gate(read_config(raw.config)?),
            StepKind::Subflow => StepConfig::Subflow(read_config(raw.config)?),
            StepKind::Trigger => StepConfig::Trigger(read_config(raw.config)?),
            StepKind::Publish => StepConfig::Publish(read_config(raw.config)?),
        };
        Ok(TaskStep {
            id: raw.id,
            config,
            input: raw.input,
            output: raw.output,
            effect: raw.effect,
            tags: raw.tags,
            policy: raw.policy,
            join_strategy: raw.join_strategy,
            terminal: raw.terminal,
        })
    }
}

impl TaskStep {
    /// The step's kind: the one its config is.
    pub fn kind(&self) -> StepKind {
        self.config.kind()
    }
}

impl From<TaskStep> for RawTaskStep<StepConfig> {
    fn from(step: TaskStep) -> Self {
        RawTaskStep {
            kind: step.kind(),
            id: step.id,
            config: step.config,
            input: step.input,
            output: step.output,
            effect: step.effect,
            tags: step.tags,
            policy: step.policy,
            join_strategy: step.join_strategy,
            terminal: step.terminal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Agent,
    Tool,
    Script,
    Transform,
    Gate,
    Subflow,
    Trigger,
    Publish,
}

/// A step's config, read as the type its step's `kind` names; written as
/// that type alone.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StepConfig {
    Agent(Box<AgentConfig>),
    Tool(ToolConfig),
    Script(ScriptConfig),
    Transform(TransformConfig),
    Gate(GateConfig),
    Subflow(SubflowConfig),
    Trigger(TriggerConfig),
    Publish(PublishConfig),
}

impl StepConfig {
    /// The step kind this config belongs to.
    pub fn kind(&self) -> StepKind {
        match self {
            StepConfig::Agent(_) => StepKind::Agent,
            StepConfig::Tool(_) => StepKind::Tool,
            StepConfig::Script(_) => StepKind::Script,
            StepConfig::Transform(_) => StepKind::Transform,
            StepConfig::Gate(_) => StepKind::Gate,
            StepConfig::Subflow(_) => StepKind::Subflow,
            StepConfig::Trigger(_) => StepKind::Trigger,
            StepConfig::Publish(_) => StepKind::Publish,
        }
    }
}

/// A step's input: one expression, or named expressions. As flow-spec
/// reads it, an object with a string `kind` is one expression.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StepInput {
    One(Expression),
    Named(BTreeMap<String, Expression>),
}

impl<'de> Deserialize<'de> for StepInput {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let one = value.get("kind").is_some_and(Value::is_string);
        if one {
            serde_json::from_value(value)
                .map(StepInput::One)
                .map_err(serde::de::Error::custom)
        } else {
            serde_json::from_value(value)
                .map(StepInput::Named)
                .map_err(serde::de::Error::custom)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AgentConfig {
    pub agent: AgentDef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AgentDef {
    pub id: String,
    pub role: String,
    pub adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts: Option<Accepts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_on: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skillz: Option<Skillz>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap: Option<Vec<BootstrapStep>>,
}

/// The models an agent accepts: one list, or named sets of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Accepts {
    List(Vec<String>),
    Sets(BTreeMap<String, Vec<String>>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Skillz {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrations: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflows: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BootstrapStep {
    pub run: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ToolConfig {
    pub tool_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ScriptConfig {
    pub language: ScriptLanguage,
    pub source: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "number::serialize_option"
    )]
    pub timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<BTreeMap<String, SecretRef>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptLanguage {
    Bash,
    Node,
    Python,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SecretRef {
    pub credential_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TransformConfig {
    pub expression: Expression,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GateConfig {
    pub assertions: Vec<Assertion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Assertion {
    pub expression: Expression,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SubflowConfig {
    pub flow_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TriggerConfig {
    Webhook {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<HttpMethod>,
    },
    Schedule {
        cron: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tz: Option<String>,
    },
    Manual {},
    Event {
        event_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matcher: Option<Expression>,
    },
    Message {
        channel: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HttpMethod {
    #[serde(rename = "GET")]
    Get,
    #[serde(rename = "POST")]
    Post,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PublishConfig {
    PushAndOpenPr {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<bool>,
    },
    MergePr {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<MergeMethod>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_branch: Option<bool>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TaskStepTags {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalTag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend: Option<SuspendTag>,
    #[serde(rename = "loop", default, skip_serializing_if = "Option::is_none")]
    pub loop_tag: Option<LoopTag>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ApprovalTag {
    pub assignee_role: String,
    #[serde(serialize_with = "number::serialize")]
    pub sla_ms: f64,
    pub concurrency: ApprovalConcurrency,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steering_inputs: Option<SteeringInputSchema>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalConcurrency {
    Pessimistic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SteeringInputSchema {
    pub fields: Vec<SteeringField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SteeringField {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SteeringType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SteeringType {
    String,
    Number,
    Boolean,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SuspendTag {
    pub trigger: SuspendTrigger,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SuspendTrigger {
    Timer {
        #[serde(serialize_with = "number::serialize")]
        duration_ms: f64,
    },
    Event {
        event_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matcher: Option<Expression>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LoopTag {
    pub source: LoopSource,
    pub path: Expression,
    pub mode: LoopMode,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "number::serialize_option"
    )]
    pub concurrency: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recursive: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoopSource {
    Collection,
    Directory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoopMode {
    Sequential,
    Parallel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TaskStepPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<RetryPolicy>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "number::serialize_option"
    )]
    pub timeout: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<OnError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnError {
    Propagate,
    Continue,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RetryPolicy {
    #[serde(serialize_with = "number::serialize")]
    pub max_attempts: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backoff: Option<BackoffPolicy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BackoffPolicy {
    Fixed {
        #[serde(serialize_with = "number::serialize")]
        ms: f64,
    },
    Exponential {
        #[serde(serialize_with = "number::serialize")]
        base_ms: f64,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "number::serialize_option"
        )]
        multiplier: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "number::serialize_option"
        )]
        max_ms: Option<f64>,
    },
}

/// When a step with several incoming edges runs: `"all"`, `"any"` or
/// `{ "nOfM": n }`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawJoin", into = "RawJoin")]
pub enum JoinStrategy {
    All,
    Any,
    NOfM { n_of_m: f64 },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(untagged)]
enum RawJoin {
    Named(JoinName),
    NOfM(NOfM),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum JoinName {
    All,
    Any,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NOfM {
    #[serde(rename = "nOfM", serialize_with = "number::serialize")]
    n_of_m: f64,
}

impl From<RawJoin> for JoinStrategy {
    fn from(raw: RawJoin) -> Self {
        match raw {
            RawJoin::Named(JoinName::All) => JoinStrategy::All,
            RawJoin::Named(JoinName::Any) => JoinStrategy::Any,
            RawJoin::NOfM(NOfM { n_of_m }) => JoinStrategy::NOfM { n_of_m },
        }
    }
}

impl From<JoinStrategy> for RawJoin {
    fn from(join: JoinStrategy) -> Self {
        match join {
            JoinStrategy::All => RawJoin::Named(JoinName::All),
            JoinStrategy::Any => RawJoin::Named(JoinName::Any),
            JoinStrategy::NOfM { n_of_m } => RawJoin::NOfM(NOfM { n_of_m }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    Pure,
    Idempotent,
    SideEffecting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Terminal {
    Success,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum NodeOutputContract {
    Text {},
    Json {
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        schema: Option<Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Edge {
    Sequence {
        from: String,
        to: String,
    },
    Conditional {
        from: String,
        to: String,
        condition: Expression,
    },
    Fallback {
        from: String,
        to: String,
    },
    Error {
        from: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<Vec<String>>,
    },
    Reject {
        from: String,
        to: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "number::serialize_option"
        )]
        max_attempts: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_max_attempts: Option<OnMaxAttempts>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum OnMaxAttempts {
    Fail {},
    Escalate { to: String },
}

/// flow-spec's expression language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Expression {
    Jsonpath {
        path: String,
    },
    Js {
        expression: String,
    },
    Literal {
        value: Value,
    },
    Compare {
        lhs: Box<Expression>,
        op: CompareOp,
        rhs: Box<Expression>,
    },
    All {
        exprs: Vec<Expression>,
    },
    Any {
        exprs: Vec<Expression>,
    },
    Not {
        expr: Box<Expression>,
    },
    Exists {
        expr: Box<Expression>,
    },
    Object {
        fields: BTreeMap<String, Expression>,
    },
    Array {
        items: Vec<Expression>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompareOp {
    #[serde(rename = "==")]
    Eq,
    #[serde(rename = "!=")]
    Ne,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "in")]
    In,
    #[serde(rename = "contains")]
    Contains,
    #[serde(rename = "startsWith")]
    StartsWith,
    #[serde(rename = "endsWith")]
    EndsWith,
    #[serde(rename = "matches")]
    Matches,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repos: Option<Vec<ProductRepo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_sources: Option<Vec<ContextSourceDef>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductRepo {
    pub name: String,
    pub clone_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ContextSourceDef {
    #[serde(rename = "type")]
    pub kind: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedder_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedder_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "number::serialize_option"
    )]
    pub embedder_dim: Option<f64>,
}
