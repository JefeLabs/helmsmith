//! flow-spec, in Rust: its flow file as serde types, read exactly as
//! flow-spec's TypeScript package reads it. The fixtures flow-spec ships
//! for other implementations are replayed by this crate's tests.
//!
//! The crate is pure: it does no I/O, starts nothing and reads only what
//! it embeds.

pub mod error;
pub mod types;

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
