//! flow-spec, in Rust: its flow file as serde types, read exactly as
//! flow-spec's TypeScript package reads it. The fixtures flow-spec ships
//! for other implementations are replayed by this crate's tests.
//!
//! The crate is pure: it does no I/O, starts nothing and reads only what
//! it embeds.
//!
//! **Key order.** JSON objects are read into maps that list their keys
//! in sorted order, where JavaScript keeps the order they were written in
//! (integer-like keys first). So when two sibling keys of one object are
//! both wrong, the first error reported may be the other one; and an
//! object quoted inside a message lists its keys sorted.

pub mod check;
pub mod error;
pub mod expression;
pub mod js;
pub mod output;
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
