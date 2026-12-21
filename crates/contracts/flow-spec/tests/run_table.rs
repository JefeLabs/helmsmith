mod common;

use std::collections::BTreeSet;

use common::{demo, with};
use helmsmith_flow_spec::check::check_flow;
use helmsmith_flow_spec::run_table::{
    not_run_here, verdict, NotRunId, Program, Programs, Verdict, ALL_NOT_RUN_IDS, RUN_TABLE,
};
use helmsmith_flow_spec::shape::SCHEMA_ARTIFACT;
use serde_json::{json, Map, Value};

/// Every key of flow-spec's schema artifact: `Def.p` for each property
/// (an inline object's as `Def.p.q`), and `Def.p=v` for each string
/// `const` or `enum` value of a property and of its `anyOf` branches,
/// and of an enum-only definition one of them names by `$ref`
/// (`Expression.op===`, from `CompareOp`). The walk goes into `anyOf`
/// branches, `items` and object-valued `additionalProperties` under the
/// same prefix, never into a `$ref`.
fn artifact_keys() -> BTreeSet<String> {
    let artifact: Value =
        serde_json::from_str(SCHEMA_ARTIFACT).unwrap_or_else(|e| panic!("the artifact: {e}"));
    let empty = Map::new();
    let definitions = artifact["definitions"].as_object().unwrap_or(&empty);
    let mut keys = BTreeSet::new();
    for (name, schema) in definitions {
        if name != "FlowSpecSchemaRoots" {
            walk(schema, name, definitions, &mut keys);
        }
    }
    keys
}

/// The definition a `$ref` names, when it holds only an `enum`.
fn enum_only<'a>(schema: &Value, definitions: &'a Map<String, Value>) -> Option<&'a Value> {
    let name = schema["$ref"].as_str()?.strip_prefix("#/definitions/")?;
    let target = definitions.get(name)?;
    (target.get("enum").is_some() && target.get("properties").is_none()).then_some(target)
}

fn walk(
    schema: &Value,
    prefix: &str,
    definitions: &Map<String, Value>,
    keys: &mut BTreeSet<String>,
) {
    if schema.get("$ref").is_some() {
        return;
    }
    for branch in schema["anyOf"].as_array().into_iter().flatten() {
        walk(branch, prefix, definitions, keys);
    }
    for inner in [&schema["items"], &schema["additionalProperties"]] {
        if inner.is_object() {
            walk(inner, prefix, definitions, keys);
        }
    }
    for (p, sub) in schema["properties"].as_object().into_iter().flatten() {
        let key = format!("{prefix}.{p}");
        keys.insert(key.clone());
        let branches = sub["anyOf"].as_array().into_iter().flatten();
        for s in std::iter::once(sub).chain(branches) {
            let s = enum_only(s, definitions).unwrap_or(s);
            if let Some(v) = s["const"].as_str() {
                keys.insert(format!("{key}={v}"));
            }
            for v in s["enum"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                keys.insert(format!("{key}={v}"));
            }
        }
        walk(sub, &key, definitions, keys);
    }
}

/// The artifact's keys when this test was written, sorted.
const KNOWN_KEYS: &[&str] = &[
    "AgentConfig.agent",
    "AgentDef.accepts",
    "AgentDef.adapter",
    "AgentDef.bootstrap",
    "AgentDef.config",
    "AgentDef.fallbackOn",
    "AgentDef.id",
    "AgentDef.role",
    "AgentDef.skillz",
    "AgentDef.skillz.integrations",
    "AgentDef.skillz.routers",
    "AgentDef.skillz.tasks",
    "AgentDef.skillz.tools",
    "AgentDef.skillz.workflows",
    "AgentDef.systemPrompt",
    "ApprovalClaim.actor",
    "ApprovalClaim.claimedAt",
    "ApprovalClaim.role",
    "ApprovalRequest.assigneeRole",
    "ApprovalRequest.attempt",
    "ApprovalRequest.changes",
    "ApprovalRequest.content",
    "ApprovalRequest.diffSummary",
    "ApprovalRequest.kind",
    "ApprovalRequest.kind=approval",
    "ApprovalRequest.nodeId",
    "ApprovalRequest.prUrl",
    "ApprovalRequest.slaMs",
    "ApprovalRequest.steeringInputs",
    "ApprovalResume.decision",
    "ApprovalResume.decision=approve",
    "ApprovalResume.decision=reject",
    "ApprovalResume.steering",
    "ApprovalTag.assigneeRole",
    "ApprovalTag.concurrency",
    "ApprovalTag.concurrency=pessimistic",
    "ApprovalTag.slaMs",
    "ApprovalTag.steeringInputs",
    "Assertion.expression",
    "Assertion.message",
    "BackoffPolicy.baseMs",
    "BackoffPolicy.kind",
    "BackoffPolicy.kind=exponential",
    "BackoffPolicy.kind=fixed",
    "BackoffPolicy.maxMs",
    "BackoffPolicy.ms",
    "BackoffPolicy.multiplier",
    "BootstrapStep.description",
    "BootstrapStep.run",
    "Catalog.flows",
    "Catalog.products",
    "ChangedFile.changeKind",
    "ChangedFile.changeKind=added",
    "ChangedFile.changeKind=copied",
    "ChangedFile.changeKind=deleted",
    "ChangedFile.changeKind=modified",
    "ChangedFile.changeKind=renamed",
    "ChangedFile.changeKind=type-changed",
    "ChangedFile.filename",
    "ChangedFile.id",
    "ChangedFile.mimeType",
    "ChangedFile.path",
    "ChangedFile.previousPath",
    "ChangedFile.repo",
    "ChangedFile.statusCode",
    "ConditionalEdge.condition",
    "ConditionalEdge.from",
    "ConditionalEdge.to",
    "ConditionalEdge.type",
    "ConditionalEdge.type=conditional",
    "ContextSourceDef.backend",
    "ContextSourceDef.embedderDim",
    "ContextSourceDef.embedderModel",
    "ContextSourceDef.embedderUrl",
    "ContextSourceDef.target",
    "ContextSourceDef.type",
    "ErrorEdge.from",
    "ErrorEdge.on",
    "ErrorEdge.to",
    "ErrorEdge.type",
    "ErrorEdge.type=error",
    "Expression.expr",
    "Expression.expression",
    "Expression.exprs",
    "Expression.fields",
    "Expression.items",
    "Expression.kind",
    "Expression.kind=all",
    "Expression.kind=any",
    "Expression.kind=array",
    "Expression.kind=compare",
    "Expression.kind=exists",
    "Expression.kind=js",
    "Expression.kind=jsonpath",
    "Expression.kind=literal",
    "Expression.kind=not",
    "Expression.kind=object",
    "Expression.lhs",
    "Expression.op",
    "Expression.op=!=",
    "Expression.op=<",
    "Expression.op=<=",
    "Expression.op===",
    "Expression.op=>",
    "Expression.op=>=",
    "Expression.op=contains",
    "Expression.op=endsWith",
    "Expression.op=in",
    "Expression.op=matches",
    "Expression.op=startsWith",
    "Expression.path",
    "Expression.rhs",
    "Expression.value",
    "FallbackEdge.from",
    "FallbackEdge.to",
    "FallbackEdge.type",
    "FallbackEdge.type=fallback",
    "FlowDef.description",
    "FlowDef.edges",
    "FlowDef.id",
    "FlowDef.kind",
    "FlowDef.kind=job-definition",
    "FlowDef.kind=post-job",
    "FlowDef.kind=work",
    "FlowDef.nodes",
    "FlowDef.output",
    "FlowDef.version",
    "FlowOutputContract.kind",
    "FlowOutputContract.kind=agent-text",
    "FlowOutputContract.kind=flow-spec",
    "FlowOutputContract.kind=job-intent",
    "FlowOutputContract.kind=job-intents",
    "FlowOutputContract.kind=structured",
    "FlowOutputContract.max",
    "FlowOutputContract.min",
    "FlowOutputContract.schema",
    "FlowRunState.attempts",
    "FlowRunState.cancelReason",
    "FlowRunState.cancelRequested",
    "FlowRunState.changedFiles",
    "FlowRunState.input",
    "FlowRunState.jobId",
    "FlowRunState.lastExit",
    "FlowRunState.messages",
    "FlowRunState.nodes",
    "FlowRunState.output",
    "FlowRunState.rejectionPayload",
    "FlowRunState.steering",
    "GateConfig.assertions",
    "JobIntent.config",
    "JobIntent.flowId",
    "JobIntent.input",
    "JobIntent.productId",
    "JobIntent.set",
    "LoopTag.concurrency",
    "LoopTag.mode",
    "LoopTag.mode=parallel",
    "LoopTag.mode=sequential",
    "LoopTag.path",
    "LoopTag.recursive",
    "LoopTag.source",
    "LoopTag.source=collection",
    "LoopTag.source=directory",
    "MergePrConfig.action",
    "MergePrConfig.action=merge-pr",
    "MergePrConfig.deleteBranch",
    "MergePrConfig.method",
    "MergePrConfig.method=merge",
    "MergePrConfig.method=rebase",
    "MergePrConfig.method=squash",
    "NodeExit.errorMessage",
    "NodeExit.errorName",
    "NodeExit.kind",
    "NodeExit.kind=error",
    "NodeExit.kind=reject",
    "NodeExit.kind=success",
    "NodeExit.nodeId",
    "NodeOutputContract.kind",
    "NodeOutputContract.kind=json",
    "NodeOutputContract.kind=text",
    "NodeOutputContract.schema",
    "ProductDef.contextSources",
    "ProductDef.description",
    "ProductDef.id",
    "ProductDef.repos",
    "ProductRepo.baseRef",
    "ProductRepo.cloneUrl",
    "ProductRepo.name",
    "ProductRepo.path",
    "PushAndOpenPrConfig.action",
    "PushAndOpenPrConfig.action=push-and-open-pr",
    "PushAndOpenPrConfig.base",
    "PushAndOpenPrConfig.body",
    "PushAndOpenPrConfig.draft",
    "PushAndOpenPrConfig.repo",
    "PushAndOpenPrConfig.title",
    "RejectEdge.from",
    "RejectEdge.maxAttempts",
    "RejectEdge.onMaxAttempts",
    "RejectEdge.onMaxAttempts.kind",
    "RejectEdge.onMaxAttempts.kind=escalate",
    "RejectEdge.onMaxAttempts.kind=fail",
    "RejectEdge.onMaxAttempts.to",
    "RejectEdge.to",
    "RejectEdge.type",
    "RejectEdge.type=reject",
    "RejectionPayload.attempt",
    "RejectionPayload.findings",
    "RejectionPayload.reason",
    "RejectionPayload.steering",
    "RetryPolicy.backoff",
    "RetryPolicy.maxAttempts",
    "ScriptConfig.env",
    "ScriptConfig.language",
    "ScriptConfig.language=bash",
    "ScriptConfig.language=node",
    "ScriptConfig.language=python",
    "ScriptConfig.secrets",
    "ScriptConfig.secrets.credentialId",
    "ScriptConfig.source",
    "ScriptConfig.timeoutMs",
    "SequenceEdge.from",
    "SequenceEdge.to",
    "SequenceEdge.type",
    "SequenceEdge.type=sequence",
    "SteeringInputSchema.fields",
    "SteeringInputSchema.fields.name",
    "SteeringInputSchema.fields.required",
    "SteeringInputSchema.fields.type",
    "SteeringInputSchema.fields.type=boolean",
    "SteeringInputSchema.fields.type=number",
    "SteeringInputSchema.fields.type=string",
    "SubflowConfig.flowId",
    "SubflowConfig.input",
    "SubflowConfig.version",
    "SuspendRequest.changes",
    "SuspendRequest.kind",
    "SuspendRequest.kind=suspend",
    "SuspendRequest.nodeId",
    "SuspendRequest.trigger",
    "SuspendRequest.trigger.durationMs",
    "SuspendRequest.trigger.eventType",
    "SuspendRequest.trigger.kind",
    "SuspendRequest.trigger.kind=event",
    "SuspendRequest.trigger.kind=timer",
    "SuspendRequest.trigger.matcher",
    "SuspendTag.trigger",
    "SuspendTag.trigger.durationMs",
    "SuspendTag.trigger.eventType",
    "SuspendTag.trigger.kind",
    "SuspendTag.trigger.kind=event",
    "SuspendTag.trigger.kind=timer",
    "SuspendTag.trigger.matcher",
    "TaskStep.config",
    "TaskStep.effect",
    "TaskStep.effect=idempotent",
    "TaskStep.effect=pure",
    "TaskStep.effect=side-effecting",
    "TaskStep.id",
    "TaskStep.input",
    "TaskStep.joinStrategy",
    "TaskStep.joinStrategy.nOfM",
    "TaskStep.joinStrategy=all",
    "TaskStep.joinStrategy=any",
    "TaskStep.kind",
    "TaskStep.kind=agent",
    "TaskStep.kind=gate",
    "TaskStep.kind=publish",
    "TaskStep.kind=script",
    "TaskStep.kind=subflow",
    "TaskStep.kind=tool",
    "TaskStep.kind=transform",
    "TaskStep.kind=trigger",
    "TaskStep.output",
    "TaskStep.policy",
    "TaskStep.tags",
    "TaskStep.terminal",
    "TaskStep.terminal=fail",
    "TaskStep.terminal=success",
    "TaskStepPolicy.onError",
    "TaskStepPolicy.onError=continue",
    "TaskStepPolicy.onError=fallback",
    "TaskStepPolicy.onError=propagate",
    "TaskStepPolicy.retry",
    "TaskStepPolicy.timeout",
    "TaskStepTags.approval",
    "TaskStepTags.loop",
    "TaskStepTags.suspend",
    "ToolConfig.args",
    "ToolConfig.toolId",
    "TransformConfig.expression",
    "TriggerConfig.channel",
    "TriggerConfig.cron",
    "TriggerConfig.eventType",
    "TriggerConfig.kind",
    "TriggerConfig.kind=event",
    "TriggerConfig.kind=manual",
    "TriggerConfig.kind=message",
    "TriggerConfig.kind=schedule",
    "TriggerConfig.kind=webhook",
    "TriggerConfig.matcher",
    "TriggerConfig.method",
    "TriggerConfig.method=GET",
    "TriggerConfig.method=POST",
    "TriggerConfig.path",
    "TriggerConfig.tz",
];

#[test]
fn every_feature_of_the_artifact_is_decided_and_no_row_is_stale() {
    let keys = artifact_keys();
    let undecided: Vec<_> = keys.iter().filter(|k| verdict(k).is_none()).collect();
    assert!(
        undecided.is_empty(),
        "decide each in RUN_TABLE (run it, give it a meaning, or refuse it): {undecided:#?}"
    );
    let stale: Vec<_> = RUN_TABLE
        .iter()
        .map(|(row, _)| *row)
        .filter(|row| {
            !keys.iter().any(|k| {
                k == row || k.starts_with(&format!("{row}.")) || k.starts_with(&format!("{row}="))
            })
        })
        .collect();
    assert!(
        stale.is_empty(),
        "rows no key of the artifact has: {stale:?}"
    );
}

#[test]
fn the_artifact_s_keys_are_the_known_keys() {
    // The prefix rule lets a new key inherit its definition's verdict; this names it instead.
    let keys = artifact_keys();
    let known: BTreeSet<String> = KNOWN_KEYS.iter().map(|k| (*k).to_owned()).collect();
    assert_eq!(
        known.len(),
        KNOWN_KEYS.len(),
        "KNOWN_KEYS lists a key twice"
    );
    let added: Vec<_> = keys.difference(&known).collect();
    let removed: Vec<_> = known.difference(&keys).collect();
    assert!(
        added.is_empty() && removed.is_empty(),
        "decide each in RUN_TABLE, then add it here: {added:#?}; gone from the artifact, remove here: {removed:#?}"
    );
    assert_eq!(KNOWN_KEYS.len(), 306);
    for k in [
        "AgentDef.bootstrap",
        "TaskStepTags.loop",
        "TaskStep.joinStrategy.nOfM",
        "TriggerConfig.kind=schedule",
        "SuspendTag.trigger.durationMs",
    ] {
        assert!(known.contains(k), "{k}");
    }
}

#[test]
fn the_table_says_what_the_design_says() {
    assert_eq!(
        verdict("AgentDef.bootstrap"),
        Some(Verdict::Refused(NotRunId::AgentBootstrap))
    );
    assert_eq!(
        verdict("TaskStepTags.loop"),
        Some(Verdict::Refused(NotRunId::TagLoop))
    );
    assert_eq!(verdict("TriggerConfig.kind=manual"), Some(Verdict::Runs));
    assert_eq!(
        verdict("TriggerConfig.kind=webhook"),
        Some(Verdict::Refused(NotRunId::TriggerIngress))
    );
    assert_eq!(
        verdict("FlowOutputContract.kind=job-intents"),
        Some(Verdict::Refused(NotRunId::FlowMakesWork))
    );
    assert_eq!(
        verdict("FlowOutputContract.kind=structured"),
        Some(Verdict::Runs)
    );
    assert_eq!(
        verdict("Expression.kind=js"),
        Some(Verdict::Refused(NotRunId::ExpressionJs))
    );
    assert!(matches!(
        verdict("SubflowConfig.version"),
        Some(Verdict::Moot(_))
    ));
}

#[test]
fn every_id_has_the_design_s_sentence() {
    // Each id against its wire name and its sentence: all sixteen.
    let table = [
        (NotRunId::TriggerSchedule, "trigger-schedule", "A scheduled flow is not run by Helmsmith yet."),
        (
            NotRunId::TriggerIngress,
            "trigger-ingress",
            "Helmsmith starts a flow from an intent. It never listens for webhooks, events or messages.",
        ),
        (NotRunId::AgentAdapter, "agent-adapter", "Helmsmith has no program for {adapter}."),
        (NotRunId::AgentProgramLater, "agent-program-later", "Helmsmith does not run {program} yet."),
        (
            NotRunId::AgentFallback,
            "agent-fallback",
            "Moving to another model when a turn fails is not run by Helmsmith yet.",
        ),
        (
            NotRunId::AgentConfig,
            "agent-config",
            "Helmsmith reads only model and effort from an agent's config, not {key}.",
        ),
        (
            NotRunId::AgentSkillz,
            "agent-skillz",
            "Skills named in a flow are not run by Helmsmith yet. Choose skill packs in Settings.",
        ),
        (
            NotRunId::AgentBootstrap,
            "agent-bootstrap",
            "Commands before an agent's first turn are not run by Helmsmith yet.",
        ),
        (NotRunId::MergePr, "merge-pr", "Helmsmith never merges a pull request. Merging stays your step."),
        (NotRunId::StepCommand, "step-command", "Tool and script steps are not run by Helmsmith yet."),
        (NotRunId::StepSubflow, "step-subflow", "Subflows are not run by Helmsmith yet."),
        (NotRunId::TagLoop, "tag-loop", "Loops are not run by Helmsmith yet."),
        (
            NotRunId::TagSuspend,
            "tag-suspend",
            "Pauses that wait for a time or an event are not run by Helmsmith yet.",
        ),
        (NotRunId::FlowMakesWork, "flow-makes-work", "A flow that makes new work is not run by Helmsmith yet."),
        (
            NotRunId::ExpressionJs,
            "expression-js",
            "JavaScript expressions are not run. Compose compare, all, any, not and exists.",
        ),
        (NotRunId::AgentProgramMissing, "agent-program-missing", "This runtime has no {program}."),
    ];
    assert_eq!(table.len(), ALL_NOT_RUN_IDS.len());
    for (id, name, sentence) in table {
        assert_eq!(id.as_str(), name);
        assert_eq!(serde_json::to_value(id).unwrap(), json!(name));
        assert_eq!(id.sentence(), sentence, "{name}");
    }
}

/// `demo()` with trigger "t"'s config replaced.
fn trigger(config: Value) -> Value {
    with(demo(), "/nodes/0/config", config)
}

/// `demo()` with step "a" replaced by `node` (its id added).
fn step(node: Value) -> Value {
    let mut node = node;
    node["id"] = json!("a");
    with(demo(), "/nodes/1", node)
}

/// `demo()` with step "a" an agent with id "a", role "Builder" and `fields`.
fn agent(fields: Value) -> Value {
    let mut agent = json!({"id": "a", "role": "Builder"});
    for (k, v) in fields.as_object().into_iter().flatten() {
        agent[k] = v.clone();
    }
    step(json!({"kind": "agent", "config": {"agent": agent}}))
}

/// `demo()` with `tags` on step "a".
fn tagged(tags: Value) -> Value {
    with(demo(), "/nodes/1/tags", tags)
}

/// `demo()` with `fields` merged into the flow.
fn makes_work(fields: Value) -> Value {
    let mut flow = demo();
    for (k, v) in fields.as_object().into_iter().flatten() {
        flow[k] = v.clone();
    }
    flow
}

/// What `not_run_here` should give for a flow: id, step and sentence.
type Want = Vec<(&'static str, Option<&'static str>, &'static str)>;

const INGRESS: &str =
    "Helmsmith starts a flow from an intent. It never listens for webhooks, events or messages.";
const MAKES: &str = "A flow that makes new work is not run by Helmsmith yet.";
const COMMAND: &str = "Tool and script steps are not run by Helmsmith yet.";

/// The flow's own reasons, the triggers' and a JavaScript expression's.
fn flow_cases() -> Vec<(Value, Want)> {
    vec![
        (demo(), vec![]),
        (
            trigger(json!({"kind": "schedule", "cron": "*/15 9-17 * * 1-5"})),
            vec![(
                "trigger-schedule",
                Some("t"),
                "A scheduled flow is not run by Helmsmith yet.",
            )],
        ),
        (
            trigger(json!({"kind": "webhook", "path": "/hook"})),
            vec![("trigger-ingress", Some("t"), INGRESS)],
        ),
        (
            trigger(json!({"kind": "event", "eventType": "push"})),
            vec![("trigger-ingress", Some("t"), INGRESS)],
        ),
        (
            trigger(json!({"kind": "message", "channel": "ops"})),
            vec![("trigger-ingress", Some("t"), INGRESS)],
        ),
        (
            makes_work(json!({"kind": "job-definition", "output": {"kind": "job-intent"}})),
            vec![("flow-makes-work", None, MAKES)],
        ),
        (
            makes_work(json!({"output": {"kind": "job-intents"}})),
            vec![("flow-makes-work", None, MAKES)],
        ),
        (
            makes_work(json!({"kind": "post-job"})),
            vec![("flow-makes-work", None, MAKES)],
        ),
        (
            makes_work(json!({"output": {"kind": "flow-spec"}})),
            vec![("flow-makes-work", None, MAKES)],
        ),
        (
            step(
                json!({"kind": "gate", "config": {"assertions": [{"expression": {"kind": "js", "expression": "true"}, "message": "x"}]}}),
            ),
            vec![(
                "expression-js",
                Some("a"),
                "JavaScript expressions are not run. Compose compare, all, any, not and exists.",
            )],
        ),
    ]
}

/// An agent's reasons.
fn agent_cases() -> Vec<(Value, Want)> {
    vec![
        (agent(json!({"adapter": "claude-code-cli"})), vec![]),
        (
            agent(json!({"adapter": "agy-cli"})),
            vec![("agent-program-missing", Some("a"), "This runtime has no agy.")],
        ),
        (
            agent(json!({"adapter": "copilot-cli"})),
            vec![("agent-program-later", Some("a"), "Helmsmith does not run Copilot yet.")],
        ),
        (
            agent(json!({"adapter": "codex-cli"})),
            vec![("agent-program-later", Some("a"), "Helmsmith does not run Codex yet.")],
        ),
        (
            agent(json!({"adapter": "my-org:llama-local"})),
            vec![("agent-adapter", Some("a"), "Helmsmith has no program for my-org:llama-local.")],
        ),
        (
            agent(json!({"adapter": "claude-code-cli", "config": {"model": "x", "effort": "high", "temperature": 0.2}})),
            vec![(
                "agent-config",
                Some("a"),
                "Helmsmith reads only model and effort from an agent's config, not temperature.",
            )],
        ),
        (
            agent(json!({"adapter": "claude-code-cli", "fallbackOn": ["RateLimitError"]})),
            vec![(
                "agent-fallback",
                Some("a"),
                "Moving to another model when a turn fails is not run by Helmsmith yet.",
            )],
        ),
        (agent(json!({"adapter": "claude-code-cli", "fallbackOn": []})), vec![]),
        (
            agent(json!({"adapter": "claude-code-cli", "skillz": {"tools": ["jq"]}})),
            vec![(
                "agent-skillz",
                Some("a"),
                "Skills named in a flow are not run by Helmsmith yet. Choose skill packs in Settings.",
            )],
        ),
        (
            agent(json!({"adapter": "claude-code-cli", "bootstrap": [{"run": ["true"]}]})),
            vec![(
                "agent-bootstrap",
                Some("a"),
                "Commands before an agent's first turn are not run by Helmsmith yet.",
            )],
        ),
    ]
}

/// The other steps' reasons and the tags'.
fn step_cases() -> Vec<(Value, Want)> {
    vec![
        (
            step(json!({"kind": "publish", "config": {"action": "merge-pr"}})),
            vec![(
                "merge-pr",
                Some("a"),
                "Helmsmith never merges a pull request. Merging stays your step.",
            )],
        ),
        (
            step(json!({"kind": "publish", "config": {"action": "push-and-open-pr"}})),
            vec![],
        ),
        (
            step(json!({"kind": "tool", "config": {"toolId": "core:tools:jq"}})),
            vec![("step-command", Some("a"), COMMAND)],
        ),
        (
            step(json!({"kind": "script", "config": {"language": "bash", "source": "true"}})),
            vec![("step-command", Some("a"), COMMAND)],
        ),
        (
            step(json!({"kind": "subflow", "config": {"flowId": "inner", "version": "1.0.0"}})),
            vec![(
                "step-subflow",
                Some("a"),
                "Subflows are not run by Helmsmith yet.",
            )],
        ),
        (
            tagged(
                json!({"loop": {"source": "collection", "path": {"kind": "jsonpath", "path": "$.input"}, "mode": "sequential"}}),
            ),
            vec![("tag-loop", Some("a"), "Loops are not run by Helmsmith yet.")],
        ),
        (
            tagged(json!({"suspend": {"trigger": {"kind": "timer", "durationMs": 1000}}})),
            vec![(
                "tag-suspend",
                Some("a"),
                "Pauses that wait for a time or an event are not run by Helmsmith yet.",
            )],
        ),
    ]
}

#[test]
fn not_run_here_reads_each_feature_with_its_sentence() {
    let claude = Programs {
        on_this_runtime: vec![Program::ClaudeCode],
    };
    for (flow, want) in flow_cases()
        .into_iter()
        .chain(agent_cases())
        .chain(step_cases())
    {
        let checked = check_flow(&flow, "fixture").unwrap_or_else(|e| panic!("{flow}: {e}"));
        let got: Vec<_> = not_run_here(&checked, &claude)
            .into_iter()
            .map(|n| (n.id.as_str(), n.step, n.message))
            .collect();
        let want: Vec<_> = want
            .into_iter()
            .map(|(i, s, m)| (i, s.map(str::to_owned), m.to_owned()))
            .collect();
        assert_eq!(got, want);
    }
}

#[test]
fn several_reasons_come_flow_first_then_step_by_step() {
    let flow = json!({
        "id": "demo", "kind": "job-definition", "output": {"kind": "job-intent"},
        "nodes": [
            {"id": "t", "kind": "trigger", "config": {"kind": "manual"}},
            {"id": "a", "kind": "agent", "config": {"agent": {"id": "a", "role": "Builder", "adapter": "codex-cli",
                                                             "skillz": {"tools": ["jq"]}}}},
            {"id": "b", "kind": "tool", "config": {"toolId": "core:tools:jq"}}
        ],
        "edges": [{"from": "t", "to": "a", "type": "sequence"}, {"from": "a", "to": "b", "type": "sequence"}]
    });
    let checked = check_flow(&flow, "fixture").unwrap();
    let claude = Programs {
        on_this_runtime: vec![Program::ClaudeCode],
    };
    let got: Vec<_> = not_run_here(&checked, &claude)
        .into_iter()
        .map(|n| (n.id.as_str(), n.step))
        .collect();
    assert_eq!(
        got,
        [
            ("flow-makes-work", None),
            ("agent-program-later", Some("a".to_owned())),
            ("agent-skillz", Some("a".to_owned())),
            ("step-command", Some("b".to_owned())),
        ]
    );
}

#[test]
fn every_id_is_in_the_table_or_read_from_a_value() {
    let value_level = [
        NotRunId::AgentAdapter,
        NotRunId::AgentProgramLater,
        NotRunId::AgentProgramMissing,
        NotRunId::AgentConfig,
    ];
    for id in ALL_NOT_RUN_IDS {
        assert!(
            value_level.contains(&id) || RUN_TABLE.iter().any(|(_, v)| *v == Verdict::Refused(id)),
            "{id:?}"
        );
    }
}

#[test]
fn a_js_condition_on_an_edge_names_the_step_it_leaves() {
    let flow = json!({
        "id": "demo",
        "nodes": [
            {"id": "t", "kind": "trigger", "config": {"kind": "manual"}},
            {"id": "a", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 1}}}
        ],
        "edges": [{"from": "t", "to": "a", "type": "conditional",
                   "condition": {"kind": "not", "expr": {"kind": "js", "expression": "x"}}}]
    });
    let checked = check_flow(&flow, "fixture").unwrap();
    let got: Vec<_> = not_run_here(&checked, &Programs::default())
        .into_iter()
        .map(|n| (n.id, n.step))
        .collect();
    assert_eq!(got, [(NotRunId::ExpressionJs, Some("t".to_owned()))]);
}

#[test]
fn a_label_that_reads_like_a_place_never_names_the_step() {
    // The step comes from the report's place, never from its sentence.
    let flow = json!({
        "id": "demo",
        "nodes": [
            {"id": "t", "kind": "trigger", "config": {"kind": "manual"}},
            {"id": "a", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 1}}}
        ],
        "edges": [{"from": "t", "to": "a", "type": "conditional",
                   "condition": {"kind": "js", "expression": "x"}}]
    });
    let checked = check_flow(&flow, "odd: flows[0].nodes[1]").unwrap();
    assert_eq!(checked.unsupported()[0].path, "flows[0].edges[0].condition");
    let got: Vec<_> = not_run_here(&checked, &Programs::default())
        .into_iter()
        .map(|n| (n.id, n.step))
        .collect();
    assert_eq!(got, [(NotRunId::ExpressionJs, Some("t".to_owned()))]);
}

#[test]
fn every_compare_operator_is_a_key() {
    // CompareOp is an enum-only definition reached by `$ref`: a new operator must fail the coverage test.
    let keys = artifact_keys();
    for op in [
        "==",
        "!=",
        "<",
        "<=",
        ">",
        ">=",
        "in",
        "contains",
        "startsWith",
        "endsWith",
        "matches",
    ] {
        assert!(keys.contains(&format!("Expression.op={op}")), "{op}");
    }
}
