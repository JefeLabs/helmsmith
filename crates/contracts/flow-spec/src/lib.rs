//! flow-spec, in Rust: its flow file as serde types, read exactly as
//! flow-spec's TypeScript package reads it. The fixtures flow-spec ships
//! for other implementations are replayed by this crate's tests.
//!
//! The crate is pure: it does no I/O, starts nothing and reads only what
//! it embeds.
//!
//! **Key order.** JSON objects keep their keys in the order they were
//! written, as JavaScript does: this crate turns on serde_json's
//! `preserve_order` itself, so every build answers the same. Checks visit
//! sibling keys in flow-spec's order, and an object quoted in a message
//! reads as `JSON.stringify` writes it. What still differs:
//! - **Integer-like keys** (`"2"`, `"10"`): JavaScript lists them first,
//!   in ascending order; here they keep their written place. So when two
//!   sibling keys of one object are both wrong, one of them integer-like,
//!   the first error reported may be the other one, and a quoted object
//!   may list them elsewhere.
//! - **The typed values** write fields in the types' order (a tagged
//!   kind such as an edge's `type` first), and their maps (`env`,
//!   `secrets`, a step's named `input`, `accepts`' sets, a run's
//!   `attempts`, an `object` expression's `fields`) in sorted order. So
//!   does what an `object` constructor makes.

pub mod check;
pub mod error;
pub mod expression;
pub mod js;
pub mod output;
pub mod place;
pub mod run;
pub mod run_table;
pub mod schema;
pub mod shape;
pub mod types;
pub mod validate;

pub use error::CatalogError;
pub use types::{
    Accepts, AgentConfig, AgentDef, ApprovalConcurrency, ApprovalTag, Assertion, BackoffPolicy,
    BootstrapStep, Catalog, CompareOp, ContextSourceDef, Edge, Effect, Expression, FlowDef,
    FlowKind, FlowOutputContract, GateConfig, HttpMethod, JoinStrategy, LoopMode, LoopSource,
    LoopTag, MergeMethod, NodeOutputContract, OnError, OnMaxAttempts, ProductDef, ProductRepo,
    PublishConfig, RetryPolicy, ScriptConfig, ScriptLanguage, SecretRef, Skillz, SteeringField,
    SteeringInputSchema, SteeringType, StepConfig, StepInput, StepKind, SubflowConfig, SuspendTag,
    SuspendTrigger, TaskStep, TaskStepPolicy, TaskStepTags, Terminal, ToolConfig, TransformConfig,
    TriggerConfig,
};
