//! What Helmsmith runs of flow-spec, feature by feature, and why a flow
//! will not run here.
//!
//! [`RUN_TABLE`] must decide every key of flow-spec's schema artifact:
//! each property of each definition (`AgentDef.bootstrap`) and each
//! named value (`TriggerConfig.kind=schedule`) either runs, runs with a
//! stated meaning, is refused with a sentence, is moot, is not part of a
//! flow file, or is a run's own record. The coverage test walks the
//! artifact. A key flow-spec adds or removes fails that test by name
//! until it is decided here (run, given a meaning, or refused) and the
//! test's list of known keys is updated.
//!
//! [`not_run_here`] gives, for one checked flow, every reason it will not
//! run on this runtime, each with its sentence.

use serde::Serialize;

use crate::check::CheckedFlow;
use crate::types::{
    AgentDef, FlowDef, FlowKind, FlowOutputContract, PublishConfig, StepConfig, TaskStep,
    TriggerConfig,
};

/// Why a flow, or one of its steps, is not run by Helmsmith.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotRunId {
    TriggerSchedule,
    TriggerIngress,
    AgentAdapter,
    AgentProgramLater,
    AgentProgramMissing,
    AgentFallback,
    AgentConfig,
    AgentSkillz,
    AgentBootstrap,
    MergePr,
    StepCommand,
    StepSubflow,
    TagLoop,
    TagSuspend,
    FlowMakesWork,
    ExpressionJs,
}

/// Every [`NotRunId`].
pub const ALL_NOT_RUN_IDS: [NotRunId; 16] = [
    NotRunId::TriggerSchedule,
    NotRunId::TriggerIngress,
    NotRunId::AgentAdapter,
    NotRunId::AgentProgramLater,
    NotRunId::AgentProgramMissing,
    NotRunId::AgentFallback,
    NotRunId::AgentConfig,
    NotRunId::AgentSkillz,
    NotRunId::AgentBootstrap,
    NotRunId::MergePr,
    NotRunId::StepCommand,
    NotRunId::StepSubflow,
    NotRunId::TagLoop,
    NotRunId::TagSuspend,
    NotRunId::FlowMakesWork,
    NotRunId::ExpressionJs,
];

impl NotRunId {
    /// The id as it is written: `trigger-schedule`, ….
    pub fn as_str(self) -> &'static str {
        match self {
            NotRunId::TriggerSchedule => "trigger-schedule",
            NotRunId::TriggerIngress => "trigger-ingress",
            NotRunId::AgentAdapter => "agent-adapter",
            NotRunId::AgentProgramLater => "agent-program-later",
            NotRunId::AgentProgramMissing => "agent-program-missing",
            NotRunId::AgentFallback => "agent-fallback",
            NotRunId::AgentConfig => "agent-config",
            NotRunId::AgentSkillz => "agent-skillz",
            NotRunId::AgentBootstrap => "agent-bootstrap",
            NotRunId::MergePr => "merge-pr",
            NotRunId::StepCommand => "step-command",
            NotRunId::StepSubflow => "step-subflow",
            NotRunId::TagLoop => "tag-loop",
            NotRunId::TagSuspend => "tag-suspend",
            NotRunId::FlowMakesWork => "flow-makes-work",
            NotRunId::ExpressionJs => "expression-js",
        }
    }

    /// The sentence a person reads, with `{adapter}`, `{program}` or
    /// `{key}` where [`NotRun::message`] fills one in.
    pub fn sentence(self) -> &'static str {
        match self {
            NotRunId::TriggerSchedule => "A scheduled flow is not run by Helmsmith yet.",
            NotRunId::TriggerIngress => {
                "Helmsmith starts a flow from an intent. It never listens for webhooks, events or messages."
            }
            NotRunId::AgentAdapter => "Helmsmith has no program for {adapter}.",
            NotRunId::AgentProgramLater => "Helmsmith does not run {program} yet.",
            NotRunId::AgentProgramMissing => "This runtime has no {program}.",
            NotRunId::AgentFallback => {
                "Moving to another model when a turn fails is not run by Helmsmith yet."
            }
            NotRunId::AgentConfig => {
                "Helmsmith reads only model and effort from an agent's config, not {key}."
            }
            NotRunId::AgentSkillz => {
                "Skills named in a flow are not run by Helmsmith yet. Choose skill packs in Settings."
            }
            NotRunId::AgentBootstrap => {
                "Commands before an agent's first turn are not run by Helmsmith yet."
            }
            NotRunId::MergePr => "Helmsmith never merges a pull request. Merging stays your step.",
            NotRunId::StepCommand => "Tool and script steps are not run by Helmsmith yet.",
            NotRunId::StepSubflow => "Subflows are not run by Helmsmith yet.",
            NotRunId::TagLoop => "Loops are not run by Helmsmith yet.",
            NotRunId::TagSuspend => {
                "Pauses that wait for a time or an event are not run by Helmsmith yet."
            }
            NotRunId::FlowMakesWork => "A flow that makes new work is not run by Helmsmith yet.",
            NotRunId::ExpressionJs => {
                "JavaScript expressions are not run. Compose compare, all, any, not and exists."
            }
        }
    }
}

/// One reason a flow will not run here: the step it belongs to (`None`
/// for the flow itself) and the sentence, filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotRun {
    pub id: NotRunId,
    pub step: Option<String>,
    pub message: String,
}

impl NotRun {
    fn new(id: NotRunId, step: Option<&str>) -> NotRun {
        NotRun::filled(id, step, "", "")
    }

    /// `id`'s sentence with `{name}` replaced by `value`.
    fn filled(id: NotRunId, step: Option<&str>, name: &str, value: &str) -> NotRun {
        let message = if name.is_empty() {
            id.sentence().to_owned()
        } else {
            id.sentence().replace(&format!("{{{name}}}"), value)
        };
        NotRun {
            id,
            step: step.map(str::to_owned),
            message,
        }
    }
}

/// An agent program Helmsmith runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    ClaudeCode,
    Agy,
}

impl Program {
    /// The flow-spec adapter id that names this program.
    pub fn adapter(self) -> &'static str {
        match self {
            Program::ClaudeCode => "claude-code-cli",
            Program::Agy => "agy-cli",
        }
    }

    /// The program's name, as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Program::ClaudeCode => "Claude Code",
            Program::Agy => "agy",
        }
    }

    /// The program a flow-spec adapter id names, if Helmsmith runs it.
    pub fn for_adapter(adapter: &str) -> Option<Program> {
        [Program::ClaudeCode, Program::Agy]
            .into_iter()
            .find(|p| p.adapter() == adapter)
    }
}

/// The programs this runtime has.
#[derive(Debug, Clone, Default)]
pub struct Programs {
    pub on_this_runtime: Vec<Program>,
}

/// What Helmsmith does with one key of flow-spec's artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Run as flow-spec runs it.
    Runs,
    /// Run, with this meaning.
    RunsAs(&'static str),
    /// Refused before a run, with this reason.
    Refused(NotRunId),
    /// Of no effect, for this reason.
    Moot(&'static str),
    /// Not part of a flow file, as this says.
    NotInAFlow(&'static str),
    /// A run's own record, filled by the engine.
    RunState,
}

const PRODUCTS: Verdict =
    Verdict::NotInAFlow("Not part of a flow file. Dropped on import, with a line saying so.");
const MAKES_WORK: Verdict = Verdict::Refused(NotRunId::FlowMakesWork);
const COMMAND: Verdict = Verdict::Refused(NotRunId::StepCommand);
const SUBFLOW: Verdict = Verdict::Refused(NotRunId::StepSubflow);
const LOOP: Verdict = Verdict::Refused(NotRunId::TagLoop);
const SUSPEND: Verdict = Verdict::Refused(NotRunId::TagSuspend);
const BOOTSTRAP: Verdict = Verdict::Refused(NotRunId::AgentBootstrap);
const SCHEDULE: Verdict = Verdict::Refused(NotRunId::TriggerSchedule);
const INGRESS: Verdict = Verdict::Refused(NotRunId::TriggerIngress);
const JS: Verdict = Verdict::Refused(NotRunId::ExpressionJs);

/// Every key of flow-spec's artifact, decided. A row decides its own key
/// and every key under it (`Row.x`, `Row=v`) that no longer row decides.
pub const RUN_TABLE: &[(&str, Verdict)] = &[
    ("FlowDef", Verdict::Runs),
    ("FlowDef.kind=job-definition", MAKES_WORK),
    ("FlowDef.kind=post-job", MAKES_WORK),
    ("FlowOutputContract", Verdict::Runs),
    ("FlowOutputContract.kind=job-intent", MAKES_WORK),
    ("FlowOutputContract.kind=job-intents", MAKES_WORK),
    ("FlowOutputContract.kind=flow-spec", MAKES_WORK),
    ("FlowOutputContract.min", MAKES_WORK),
    ("FlowOutputContract.max", MAKES_WORK),
    ("JobIntent", MAKES_WORK),
    ("TaskStep", Verdict::Runs),
    ("TaskStep.kind=tool", COMMAND),
    ("TaskStep.kind=script", COMMAND),
    ("TaskStep.kind=subflow", SUBFLOW),
    ("TaskStepTags", Verdict::Runs),
    (
        "TaskStepTags.approval",
        Verdict::RunsAs("A Waiting on you item."),
    ),
    ("TaskStepTags.loop", LOOP),
    ("LoopTag", LOOP),
    ("TaskStepTags.suspend", SUSPEND),
    ("SuspendTag", SUSPEND),
    ("SuspendRequest", SUSPEND),
    ("TaskStepPolicy", Verdict::Runs),
    ("RetryPolicy", Verdict::Runs),
    ("BackoffPolicy", Verdict::Runs),
    ("NodeOutputContract", Verdict::Runs),
    ("AgentConfig", Verdict::Runs),
    ("AgentDef", Verdict::Runs),
    (
        "AgentDef.adapter",
        Verdict::RunsAs("A program: claude-code-cli is Claude Code, agy-cli is agy."),
    ),
    (
        "AgentDef.accepts",
        Verdict::RunsAs(
            "The model: the first binding whose model the program lists. Named sets use default.",
        ),
    ),
    (
        "AgentDef.config",
        Verdict::RunsAs("Model and effort only; any other key is refused before a run."),
    ),
    (
        "AgentDef.fallbackOn",
        Verdict::Refused(NotRunId::AgentFallback),
    ),
    ("AgentDef.skillz", Verdict::Refused(NotRunId::AgentSkillz)),
    ("AgentDef.bootstrap", BOOTSTRAP),
    ("BootstrapStep", BOOTSTRAP),
    ("GateConfig", Verdict::Runs),
    ("Assertion", Verdict::Runs),
    ("TransformConfig", Verdict::Runs),
    ("PushAndOpenPrConfig", Verdict::Runs),
    ("MergePrConfig", Verdict::Refused(NotRunId::MergePr)),
    ("ToolConfig", COMMAND),
    ("ScriptConfig", COMMAND),
    ("SubflowConfig", SUBFLOW),
    (
        "SubflowConfig.version",
        Verdict::Moot("flow-spec reports subflow-version-pin. Moot while subflows are refused."),
    ),
    ("TriggerConfig", INGRESS),
    ("TriggerConfig.kind", Verdict::Runs),
    ("TriggerConfig.kind=manual", Verdict::Runs),
    ("TriggerConfig.kind=schedule", SCHEDULE),
    ("TriggerConfig.cron", SCHEDULE),
    ("TriggerConfig.tz", SCHEDULE),
    ("TriggerConfig.kind=webhook", INGRESS),
    ("TriggerConfig.kind=event", INGRESS),
    ("TriggerConfig.kind=message", INGRESS),
    ("ApprovalTag", Verdict::Runs),
    ("SteeringInputSchema", Verdict::Runs),
    (
        "ApprovalTag.assigneeRole",
        Verdict::RunsAs("A label on the item. Checked once team mode exists."),
    ),
    (
        "ApprovalTag.concurrency",
        Verdict::RunsAs("Nothing to lock: one person decides."),
    ),
    ("SequenceEdge", Verdict::Runs),
    ("ConditionalEdge", Verdict::Runs),
    ("ErrorEdge", Verdict::Runs),
    ("FallbackEdge", Verdict::Runs),
    ("RejectEdge", Verdict::Runs),
    ("Expression", Verdict::Runs),
    ("Expression.kind=js", JS),
    ("Expression.expression", JS),
    (
        "Catalog.flows",
        Verdict::NotInAFlow("Import reads each of a catalog's flows as a draft."),
    ),
    ("Catalog.products", PRODUCTS),
    ("ProductDef", PRODUCTS),
    ("ProductRepo", PRODUCTS),
    ("ContextSourceDef", PRODUCTS),
    ("FlowRunState", Verdict::RunState),
    ("NodeExit", Verdict::RunState),
    ("ChangedFile", Verdict::RunState),
    ("RejectionPayload", Verdict::RunState),
    ("ApprovalRequest", Verdict::RunState),
    ("ApprovalResume", Verdict::RunState),
    (
        "ApprovalClaim",
        Verdict::RunsAs("Nothing to claim: one person decides."),
    ),
];

/// The verdict on an artifact key: the longest row that is the key, or a
/// prefix of it followed by `.` or `=`.
pub fn verdict(key: &str) -> Option<Verdict> {
    RUN_TABLE
        .iter()
        .filter(|(row, _)| {
            key.strip_prefix(row)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '=']))
        })
        .max_by_key(|(row, _)| row.len())
        .map(|(_, v)| *v)
}

/// Every reason `checked` will not run on a runtime with `programs`: the
/// flow's own first, then each step's in step order, then each
/// JavaScript expression flow-spec reported, at the step that holds it.
pub fn not_run_here(checked: &CheckedFlow, programs: &Programs) -> Vec<NotRun> {
    let flow = checked.flow();
    let mut found = Vec::new();
    let kind_makes_work = matches!(flow.kind, Some(FlowKind::JobDefinition | FlowKind::PostJob));
    let output_makes_work = matches!(
        flow.output,
        Some(
            FlowOutputContract::JobIntent {}
                | FlowOutputContract::JobIntents { .. }
                | FlowOutputContract::FlowSpec {}
        )
    );
    if kind_makes_work || output_makes_work {
        found.push(NotRun::new(NotRunId::FlowMakesWork, None));
    }
    for step in &flow.nodes {
        step_reasons(step, programs, &mut found);
    }
    for report in checked
        .unsupported()
        .iter()
        .filter(|r| r.feature == "expression-js")
    {
        let at = step_of_report(&report.path, flow);
        found.push(NotRun::new(NotRunId::ExpressionJs, at));
    }
    found
}

fn step_reasons(step: &TaskStep, programs: &Programs, found: &mut Vec<NotRun>) {
    let id = Some(step.id.as_str());
    match &step.config {
        StepConfig::Trigger(TriggerConfig::Schedule { .. }) => {
            found.push(NotRun::new(NotRunId::TriggerSchedule, id));
        }
        StepConfig::Trigger(
            TriggerConfig::Webhook { .. }
            | TriggerConfig::Event { .. }
            | TriggerConfig::Message { .. },
        ) => found.push(NotRun::new(NotRunId::TriggerIngress, id)),
        StepConfig::Agent(config) => agent_reasons(&config.agent, id, programs, found),
        StepConfig::Publish(PublishConfig::MergePr { .. }) => {
            found.push(NotRun::new(NotRunId::MergePr, id));
        }
        StepConfig::Tool(_) | StepConfig::Script(_) => {
            found.push(NotRun::new(NotRunId::StepCommand, id));
        }
        StepConfig::Subflow(_) => found.push(NotRun::new(NotRunId::StepSubflow, id)),
        // What runs, each named, so a config added later is decided here.
        StepConfig::Trigger(TriggerConfig::Manual {})
        | StepConfig::Publish(PublishConfig::PushAndOpenPr { .. })
        | StepConfig::Transform(_)
        | StepConfig::Gate(_) => {}
    }
    if let Some(tags) = &step.tags {
        if tags.loop_tag.is_some() {
            found.push(NotRun::new(NotRunId::TagLoop, id));
        }
        if tags.suspend.is_some() {
            found.push(NotRun::new(NotRunId::TagSuspend, id));
        }
    }
}

fn agent_reasons(agent: &AgentDef, id: Option<&str>, programs: &Programs, found: &mut Vec<NotRun>) {
    let adapter = agent.adapter.as_str();
    match (Program::for_adapter(adapter), adapter) {
        (Some(program), _) if !programs.on_this_runtime.contains(&program) => found.push(
            NotRun::filled(NotRunId::AgentProgramMissing, id, "program", program.name()),
        ),
        (Some(_), _) => {}
        (None, "copilot-cli") => found.push(NotRun::filled(
            NotRunId::AgentProgramLater,
            id,
            "program",
            "Copilot",
        )),
        (None, "codex-cli") => found.push(NotRun::filled(
            NotRunId::AgentProgramLater,
            id,
            "program",
            "Codex",
        )),
        (None, _) => found.push(NotRun::filled(
            NotRunId::AgentAdapter,
            id,
            "adapter",
            adapter,
        )),
    }
    // An empty list asks for no fall-through, which is what Helmsmith does.
    if agent.fallback_on.as_ref().is_some_and(|f| !f.is_empty()) {
        found.push(NotRun::new(NotRunId::AgentFallback, id));
    }
    let keys = agent.config.iter().flat_map(|c| c.keys());
    for key in keys.filter(|k| *k != "model" && *k != "effort") {
        found.push(NotRun::filled(NotRunId::AgentConfig, id, "key", key));
    }
    if agent.skillz.is_some() {
        found.push(NotRun::new(NotRunId::AgentSkillz, id));
    }
    if agent.bootstrap.is_some() {
        found.push(NotRun::new(NotRunId::AgentBootstrap, id));
    }
}

/// The step a report's place is in: `flows[0].nodes[i]…` is step `i`,
/// and `flows[0].edges[i]…` is the step edge `i` leaves, whose outgoing
/// condition holds the expression.
fn step_of_report<'a>(path: &str, flow: &'a FlowDef) -> Option<&'a str> {
    let rest = path.strip_prefix("flows[0].")?;
    if let Some(n) = index_after(rest, "nodes[") {
        return flow.nodes.get(n).map(|s| s.id.as_str());
    }
    let n = index_after(rest, "edges[")?;
    flow.edges.get(n).map(edge_from)
}

fn index_after(rest: &str, prefix: &str) -> Option<usize> {
    let digits = rest.strip_prefix(prefix)?;
    let end = digits.find(']')?;
    digits[..end].parse().ok()
}

fn edge_from(edge: &crate::types::Edge) -> &str {
    use crate::types::Edge;
    match edge {
        Edge::Sequence { from, .. }
        | Edge::Conditional { from, .. }
        | Edge::Fallback { from, .. }
        | Edge::Error { from, .. }
        | Edge::Reject { from, .. } => from,
    }
}
