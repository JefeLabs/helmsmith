//! The validator's checks of each step: its kind and config, the agent
//! definition, the input mapping, the output contracts, the tags, the
//! policy and the join strategy.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::expression::{cron_expression, validate_expression};
use super::{get, non_empty_str, object_like, positive, str_of, stringify, ValidateOptions};
use crate::error::CatalogError;
use crate::place::Where;
use crate::schema::validate_schema_shape;

const NODE_KINDS: [&str; 8] = [
    "agent",
    "tool",
    "script",
    "transform",
    "gate",
    "subflow",
    "trigger",
    "publish",
];

const PUBLISH_ACTIONS: [&str; 2] = ["push-and-open-pr", "merge-pr"];

/// What the edge pass needs to know of the steps.
pub(super) struct NodeFacts<'a> {
    pub ids: HashSet<&'a str>,
    pub kinds: HashMap<&'a str, &'a str>,
    /// Steps whose `tags.approval` is set.
    pub approvals: HashSet<&'a str>,
    /// Steps that declare a `joinStrategy`.
    pub joins: HashSet<&'a str>,
}

/// Every step in order, each checked before the next; then the one
/// trigger.
pub(super) fn node_pass<'a>(
    nodes: &'a [Value],
    at: &Where,
    opts: &ValidateOptions,
) -> Result<NodeFacts<'a>, CatalogError> {
    let mut facts = NodeFacts {
        ids: HashSet::new(),
        kinds: HashMap::new(),
        approvals: HashSet::new(),
        joins: HashSet::new(),
    };
    let mut triggers = 0;
    for (j, node) in nodes.iter().enumerate() {
        validate_node(node, &at.key("nodes").index(j), opts)?;
        let id = str_of(get(node, "id"));
        if !facts.ids.insert(id) {
            return Err(at.error(&format!("has duplicate node id \"{id}\"")));
        }
        let kind = str_of(get(node, "kind"));
        facts.kinds.insert(id, kind);
        if get(node, "tags")
            .and_then(|t| get(t, "approval"))
            .is_some_and(truthy)
        {
            facts.approvals.insert(id);
        }
        if get(node, "joinStrategy").is_some() {
            facts.joins.insert(id);
        }
        if kind == "trigger" {
            triggers += 1;
        }
    }
    if triggers != 1 {
        return Err(at.error_colon(&format!(
            "exactly one node must have kind 'trigger' (got {triggers})"
        )));
    }
    Ok(facts)
}

fn truthy(value: &Value) -> bool {
    crate::js::truthy(&crate::expression::Raw::Ref(value))
}

/// flow-spec's `validateNode`.
fn validate_node(value: &Value, at: &Where, opts: &ValidateOptions) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    if non_empty_str(get(value, "id")).is_none() {
        return Err(at.key("id").error("must be a non-empty string"));
    }
    let kind = get(value, "kind");
    let Some(kind) = kind
        .and_then(Value::as_str)
        .filter(|k| NODE_KINDS.contains(k))
    else {
        return Err(at.key("kind").error(&format!(
            "must be one of: {} (got {})",
            NODE_KINDS.join(", "),
            stringify(kind)
        )));
    };
    let config = get(value, "config");
    let Some(config) = config.filter(|c| object_like(Some(c))) else {
        return Err(at.key("config").error("must be an object"));
    };
    node_config(kind, config, &at.key("config"), opts)?;
    node_extras(value, kind, config, at)
}

/// The rest of `validateNode`, from `input` on.
fn node_extras(node: &Value, kind: &str, config: &Value, at: &Where) -> Result<(), CatalogError> {
    if let Some(input) = get(node, "input") {
        input_mapping(input, &at.key("input"))?;
        if kind == "tool" {
            tool_input_consumed(config, at)?;
        }
    }
    if let Some(output) = get(node, "output") {
        node_output_contract(output, &at.key("output"))?;
    }
    if let Some(effect) = get(node, "effect") {
        if !matches!(
            effect.as_str(),
            Some("pure" | "idempotent" | "side-effecting")
        ) {
            return Err(at
                .key("effect")
                .error("must be 'pure', 'idempotent', or 'side-effecting' when present"));
        }
    }
    if let Some(tags) = get(node, "tags") {
        task_step_tags(tags, &at.key("tags"))?;
    }
    if let Some(policy) = get(node, "policy") {
        task_step_policy(policy, &at.key("policy"))?;
    }
    if let Some(join) = get(node, "joinStrategy") {
        join_strategy(join, &at.key("joinStrategy"))?;
    }
    if let Some(terminal) = get(node, "terminal") {
        if !matches!(terminal.as_str(), Some("success" | "fail")) {
            return Err(at
                .key("terminal")
                .error("must be 'success' or 'fail' when present"));
        }
    }
    Ok(())
}

/// flow-spec's `validateInputMapping`: one expression (an object with a
/// string `kind`), or a non-empty object of name → expression.
fn input_mapping(value: &Value, at: &Where) -> Result<(), CatalogError> {
    let Value::Object(obj) = value else {
        return Err(at.error("must be an Expression or an object mapping name → Expression"));
    };
    if obj.get("kind").is_some_and(Value::is_string) {
        return validate_expression(Some(value), at);
    }
    if obj.is_empty() {
        return Err(at.error("must declare at least one entry"));
    }
    for (key, sub) in obj {
        validate_expression(Some(sub), &at.key(key))?;
    }
    Ok(())
}

/// The tool input rule: an `input` mapping on a tool step must be read by
/// an `args` expression reading `$.output` (or be a `js` one).
fn tool_input_consumed(config: &Value, at: &Where) -> Result<(), CatalogError> {
    let consumes = get(config, "args")
        .and_then(Value::as_object)
        .is_some_and(|args| args.values().any(reads_output));
    if consumes {
        return Ok(());
    }
    Err(at.key("input").error_colon(
        "input mapping is dead config on a tool node — tool templates resolve against args only, \
         so the composed payload must be bound by an args expression reading $.output, e.g. \
         args: { payload: { kind: \"jsonpath\", path: \"$.output\" } }",
    ))
}

fn reads_output(arg: &Value) -> bool {
    match get(arg, "kind").and_then(Value::as_str) {
        Some("js") => true,
        Some("jsonpath") => get(arg, "path").and_then(Value::as_str).is_some_and(|p| {
            p == "$" || p == "$.output" || p.starts_with("$.output.") || p.starts_with("$.output[")
        }),
        _ => false,
    }
}

/// flow-spec's `validateNodeOutputContract`.
fn node_output_contract(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    let kind = get(value, "kind");
    let schema = get(value, "schema");
    match kind.and_then(Value::as_str) {
        Some("text") if schema.is_some() => Err(at
            .key("schema")
            .error("is only allowed when kind is 'json'")),
        Some("text") => Ok(()),
        Some("json") => schema.map_or(Ok(()), |s| validate_schema_shape(s, &at.key("schema"))),
        _ => Err(at.key("kind").error(&format!(
            "must be 'text' or 'json' (got {})",
            stringify(kind)
        ))),
    }
}

/// flow-spec's `validateFlowOutputContract`.
pub(super) fn flow_output_contract(value: &Value, at: &Where) -> Result<(), CatalogError> {
    const KINDS: [&str; 5] = [
        "agent-text",
        "job-intent",
        "job-intents",
        "flow-spec",
        "structured",
    ];
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    let kind = get(value, "kind");
    match kind.and_then(Value::as_str).filter(|k| KINDS.contains(k)) {
        Some("job-intents") => job_intents_bounds(value, at),
        Some("structured") => match get(value, "schema") {
            None => Err(at.key("schema").error("is required")),
            Some(schema) => validate_schema_shape(schema, &at.key("schema")),
        },
        Some(_) => Ok(()),
        None => Err(at.key("kind").error(&format!(
            "must be one of: {} (got {})",
            KINDS.join(", "),
            stringify(kind)
        ))),
    }
}

fn job_intents_bounds(value: &Value, at: &Where) -> Result<(), CatalogError> {
    for bound in ["min", "max"] {
        if let Some(b) = get(value, bound) {
            if !b.as_f64().is_some_and(|n| n >= 0.0) {
                return Err(at.key(bound).error("must be a non-negative number"));
            }
        }
    }
    let min = get(value, "min").and_then(Value::as_f64);
    let max = get(value, "max").and_then(Value::as_f64);
    if let (Some(min), Some(max)) = (min, max) {
        if min > max {
            return Err(at.key("min").error(&format!(
                "({}) must not exceed .max ({}) — no terminal output could ever satisfy the contract",
                crate::js::number_to_string(min),
                crate::js::number_to_string(max)
            )));
        }
    }
    Ok(())
}

/// flow-spec's `validateNodeConfig`.
fn node_config(
    kind: &str,
    config: &Value,
    at: &Where,
    opts: &ValidateOptions,
) -> Result<(), CatalogError> {
    match kind {
        "agent" => agent_def(get(config, "agent"), &at.key("agent"), opts),
        "tool" => required_str(config, "toolId", at),
        "script" => script_config(config, at),
        "transform" => validate_expression(get(config, "expression"), &at.key("expression")),
        "gate" => gate_config(config, at),
        "subflow" => {
            required_str(config, "flowId", at)?;
            optional_non_empty(config, "version", at)
        }
        "trigger" => trigger_config(config, at),
        _ => publish_config(config, at),
    }
}

/// `{where}.{key} must be a non-empty string`.
fn required_str(value: &Value, key: &str, at: &Where) -> Result<(), CatalogError> {
    match non_empty_str(get(value, key)) {
        Some(_) => Ok(()),
        None => Err(at.key(key).error("must be a non-empty string")),
    }
}

/// `{where}.{key} must be a non-empty string when present`.
fn optional_non_empty(value: &Value, key: &str, at: &Where) -> Result<(), CatalogError> {
    match get(value, key) {
        Some(v) if non_empty_str(Some(v)).is_none() => {
            Err(at.key(key).error("must be a non-empty string when present"))
        }
        _ => Ok(()),
    }
}

/// `{where}.{key} must be a {what} when present`, for a field of one type.
fn optional_typed(
    value: &Value,
    key: &str,
    at: &Where,
    is: fn(&Value) -> bool,
    what: &str,
) -> Result<(), CatalogError> {
    match get(value, key) {
        Some(v) if !is(v) => Err(at.key(key).error(&format!("must be a {what} when present"))),
        _ => Ok(()),
    }
}

fn script_config(c: &Value, at: &Where) -> Result<(), CatalogError> {
    let language = get(c, "language");
    if !matches!(
        language.and_then(Value::as_str),
        Some("bash" | "node" | "python")
    ) {
        return Err(at.key("language").error(&format!(
            "must be one of: bash, node, python (got {})",
            stringify(language)
        )));
    }
    if !get(c, "source").is_some_and(Value::is_string) {
        return Err(at.key("source").error("must be a string"));
    }
    if get(c, "timeoutMs").is_some_and(|t| !positive(t)) {
        return Err(at
            .key("timeoutMs")
            .error("must be a positive number when present"));
    }
    match get(c, "secrets") {
        None => Ok(()),
        Some(Value::Object(secrets)) => script_secrets(secrets, &at.key("secrets")),
        Some(_) => Err(at
            .key("secrets")
            .error("must be an object mapping ENV_NAME → { credentialId }")),
    }
}

fn script_secrets(secrets: &Map<String, Value>, at: &Where) -> Result<(), CatalogError> {
    for (env_name, secret) in secrets {
        if env_name.is_empty() {
            return Err(at.error("has an empty env var name"));
        }
        if non_empty_str(get(secret, "credentialId")).is_none() {
            return Err(at
                .key(env_name)
                .key("credentialId")
                .error("must be a non-empty string"));
        }
    }
    Ok(())
}

fn gate_config(c: &Value, at: &Where) -> Result<(), CatalogError> {
    let assertions = match get(c, "assertions") {
        Some(Value::Array(a)) if !a.is_empty() => a,
        _ => return Err(at.key("assertions").error("must be a non-empty array")),
    };
    for (k, assertion) in assertions.iter().enumerate() {
        let here = at.key("assertions").index(k);
        if !object_like(Some(assertion)) {
            return Err(here.error("must be an object"));
        }
        validate_expression(get(assertion, "expression"), &here.key("expression"))?;
        required_str(assertion, "message", &here)?;
    }
    Ok(())
}

fn publish_config(c: &Value, at: &Where) -> Result<(), CatalogError> {
    let action = get(c, "action");
    match action
        .and_then(Value::as_str)
        .filter(|a| PUBLISH_ACTIONS.contains(a))
    {
        Some("push-and-open-pr") => {
            optional_non_empty(c, "repo", at)?;
            optional_typed(c, "title", at, Value::is_string, "string")?;
            optional_typed(c, "body", at, Value::is_string, "string")?;
            optional_non_empty(c, "base", at)?;
            optional_typed(c, "draft", at, Value::is_boolean, "boolean")
        }
        Some(_) => {
            let method = get(c, "method");
            if method.is_some()
                && !matches!(
                    method.and_then(Value::as_str),
                    Some("merge" | "squash" | "rebase")
                )
            {
                return Err(at.key("method").error(&format!(
                    "must be one of: merge, squash, rebase (got {})",
                    stringify(method)
                )));
            }
            optional_typed(c, "deleteBranch", at, Value::is_boolean, "boolean")
        }
        None => Err(at.key("action").error(&format!(
            "must be one of: {} (got {})",
            PUBLISH_ACTIONS.join(", "),
            stringify(action)
        ))),
    }
}

fn trigger_config(c: &Value, at: &Where) -> Result<(), CatalogError> {
    let kind = get(c, "kind");
    match kind.and_then(Value::as_str) {
        Some("webhook") => {
            required_str(c, "path", at)?;
            let method = get(c, "method");
            if method.is_some() && !matches!(method.and_then(Value::as_str), Some("GET" | "POST")) {
                return Err(at
                    .key("method")
                    .error("must be 'GET' or 'POST' when present"));
            }
            Ok(())
        }
        Some("schedule") => {
            required_str(c, "cron", at)?;
            cron_expression(str_of(get(c, "cron")), &at.key("cron"))?;
            if get(c, "tz").is_some() {
                return Err(at
                    .key("tz")
                    .error("is not supported yet — schedules run in server-local time; omit tz"));
            }
            Ok(())
        }
        Some("manual") => Ok(()),
        Some("event") => {
            required_str(c, "eventType", at)?;
            match get(c, "matcher") {
                Some(matcher) => validate_expression(Some(matcher), &at.key("matcher")),
                None => Ok(()),
            }
        }
        Some("message") => required_str(c, "channel", at),
        _ => Err(at.key("kind").error(&format!(
            "must be one of: webhook, schedule, manual, event, message (got {})",
            stringify(kind)
        ))),
    }
}

/// flow-spec's `validateAgentDef`. A step holds one agent, so its check
/// for a repeated agent id never fires and is left out.
fn agent_def(
    value: Option<&Value>,
    at: &Where,
    opts: &ValidateOptions,
) -> Result<(), CatalogError> {
    let Some(agent) = value.filter(|v| object_like(Some(v))) else {
        return Err(at.error("must be an object"));
    };
    required_str(agent, "id", at)?;
    required_str(agent, "role", at)?;
    let Some(adapter) = non_empty_str(get(agent, "adapter")) else {
        return Err(at
            .key("adapter")
            .error("must be a non-empty string (an adapter registry id)"));
    };
    if get(agent, "systemPrompt").is_some_and(|p| !p.is_string()) {
        return Err(at.key("systemPrompt").error("must be a string"));
    }
    if let Some(accepts) = get(agent, "accepts") {
        accepts_field(accepts, &at.key("accepts"))?;
    }
    if let Some(fallback_on) = get(agent, "fallbackOn") {
        fallback_on_field(fallback_on, &at.key("fallbackOn"))?;
    }
    if let Some(skillz) = get(agent, "skillz") {
        skillz_field(skillz, &at.key("skillz"))?;
    }
    if let Some(bootstrap) = get(agent, "bootstrap") {
        bootstrap_field(bootstrap, &at.key("bootstrap"), adapter, opts)?;
    }
    Ok(())
}

fn is_cli_adapter(adapter: &str, opts: &ValidateOptions) -> bool {
    match &opts.cli_adapters {
        Some(list) => list.iter().any(|a| a == adapter),
        None => adapter.ends_with("-cli"),
    }
}

/// flow-spec's `validateBootstrapField`.
fn bootstrap_field(
    value: &Value,
    at: &Where,
    adapter: &str,
    opts: &ValidateOptions,
) -> Result<(), CatalogError> {
    let Value::Array(steps) = value else {
        return Err(at.error("must be an array when present"));
    };
    if steps.is_empty() {
        return Err(at.error("must not be empty when present"));
    }
    if !is_cli_adapter(adapter, opts) {
        return Err(at.error(&format!(
            "is only supported on CLI-backed adapters (got {})",
            stringify(Some(&Value::String(adapter.to_owned())))
        )));
    }
    for (i, step) in steps.iter().enumerate() {
        let here = at.index(i);
        let run = match get(step, "run") {
            Some(Value::Array(run)) if !run.is_empty() => run,
            _ => {
                return Err(here
                    .key("run")
                    .error("must be a non-empty array of strings"))
            }
        };
        for (j, arg) in run.iter().enumerate() {
            if non_empty_str(Some(arg)).is_none() {
                return Err(here.key("run").index(j).error("must be a non-empty string"));
            }
        }
        optional_typed(step, "description", &here, Value::is_string, "string")?;
    }
    Ok(())
}

/// flow-spec's `validateSkillzField`.
fn skillz_field(value: &Value, at: &Where) -> Result<(), CatalogError> {
    const KEYS: [&str; 5] = ["routers", "tools", "integrations", "tasks", "workflows"];
    let Value::Object(skillz) = value else {
        return Err(at.error("must be an object"));
    };
    for (key, list) in skillz {
        if !KEYS.contains(&key.as_str()) {
            return Err(at.error(&format!(
                "has unknown key \"{key}\"; allowed: {}",
                KEYS.join(", ")
            )));
        }
        let Value::Array(list) = list else {
            return Err(at.key(key).error("must be an array of strings"));
        };
        for (k, slug) in list.iter().enumerate() {
            if non_empty_str(Some(slug)).is_none() {
                return Err(at.key(key).index(k).error("must be a non-empty string"));
            }
        }
    }
    Ok(())
}

/// The error names `fallbackOn` takes, sorted as flow-spec's message
/// lists them.
const FALLBACK_ERROR_NAMES: [&str; 7] = [
    "AdapterError",
    "AuthError",
    "BillingError",
    "ConfigError",
    "NetworkError",
    "ProviderError",
    "RateLimitError",
];

/// flow-spec's `validateFallbackOnField`.
fn fallback_on_field(value: &Value, at: &Where) -> Result<(), CatalogError> {
    let Value::Array(entries) = value else {
        return Err(at.error(&format!(
            "must be an array of AdapterError subclass names \
             (e.g., [\"BillingError\", \"RateLimitError\"]) — got {}",
            js_typeof(value)
        )));
    };
    for (k, entry) in entries.iter().enumerate() {
        let Some(name) = non_empty_str(Some(entry)) else {
            return Err(at.index(k).error("must be a non-empty string"));
        };
        if !FALLBACK_ERROR_NAMES.contains(&name) {
            return Err(at.index(k).error(&format!(
                "= \"{name}\" is not a known AdapterError subclass. Valid: {}",
                FALLBACK_ERROR_NAMES.join(", ")
            )));
        }
    }
    Ok(())
}

/// JavaScript's `typeof` of a JSON value.
fn js_typeof(value: &Value) -> &'static str {
    match value {
        Value::Null | Value::Array(_) | Value::Object(_) => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
    }
}

/// flow-spec's `validateAcceptsField`: one list, or named sets of lists.
fn accepts_field(value: &Value, at: &Where) -> Result<(), CatalogError> {
    match value {
        Value::Array(list) => accepts_list(list, at),
        Value::Object(sets) => {
            if sets.is_empty() {
                return Err(at.error("must declare at least one set (got an empty object)"));
            }
            for (name, list) in sets {
                if name.is_empty() {
                    return Err(at.error("has an empty set name"));
                }
                let here = at.at(&format!("[\"{name}\"]"));
                let Value::Array(list) = list else {
                    return Err(here.error("must be an array of \"<provider>:<model>\" strings"));
                };
                accepts_list(list, &here)?;
            }
            Ok(())
        }
        _ => Err(at.error(
            "must be an array of \"<provider>:<model>\" strings \
             OR an object mapping set name → array of those strings",
        )),
    }
}

fn accepts_list(list: &[Value], at: &Where) -> Result<(), CatalogError> {
    for (k, entry) in list.iter().enumerate() {
        let Some(entry) = non_empty_str(Some(entry)) else {
            return Err(at.index(k).error("must be a non-empty string"));
        };
        let well_formed = entry
            .find(':')
            .is_some_and(|c| c > 0 && c + 1 < entry.len());
        if !well_formed {
            return Err(at.index(k).error(&format!(
                "must be of the form \"<provider>:<model>\" or \
                 \"<tool>:<provider>:<model>\" (got \"{entry}\")"
            )));
        }
    }
    Ok(())
}

/// flow-spec's `validateTaskStepTags`.
fn task_step_tags(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    let approval = get(value, "approval");
    let suspend = get(value, "suspend");
    if approval.is_some() && suspend.is_some() {
        return Err(
            at.error_colon("approval and suspend tags are mutually exclusive on the same node")
        );
    }
    if let Some(approval) = approval {
        approval_tag(approval, &at.key("approval"))?;
    }
    if let Some(suspend) = suspend {
        suspend_tag(suspend, &at.key("suspend"))?;
    }
    if let Some(tag) = get(value, "loop") {
        loop_tag(tag, &at.key("loop"))?;
    }
    Ok(())
}

fn approval_tag(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    required_str(value, "assigneeRole", at)?;
    if !get(value, "slaMs").is_some_and(positive) {
        return Err(at.key("slaMs").error("must be a positive number"));
    }
    if get(value, "concurrency").and_then(Value::as_str) != Some("pessimistic") {
        return Err(at
            .key("concurrency")
            .error("must be 'pessimistic' (only mode supported in v1)"));
    }
    Ok(())
}

fn suspend_tag(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    let Some(trigger) = get(value, "trigger").filter(|t| object_like(Some(t))) else {
        return Err(at.key("trigger").error("must be an object"));
    };
    let here = at.key("trigger");
    let kind = get(trigger, "kind");
    match kind.and_then(Value::as_str) {
        Some("timer") => {
            if !get(trigger, "durationMs").is_some_and(positive) {
                return Err(here.key("durationMs").error("must be a positive number"));
            }
            Ok(())
        }
        Some("event") => {
            required_str(trigger, "eventType", &here)?;
            match get(trigger, "matcher") {
                Some(matcher) => validate_expression(Some(matcher), &here.key("matcher")),
                None => Ok(()),
            }
        }
        _ => Err(here.key("kind").error(&format!(
            "must be 'timer' or 'event' (got {})",
            stringify(kind)
        ))),
    }
}

fn loop_tag(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    let source = get(value, "source");
    if !matches!(
        source.and_then(Value::as_str),
        Some("collection" | "directory")
    ) {
        return Err(at.key("source").error(&format!(
            "must be 'collection' or 'directory' (got {})",
            stringify(source)
        )));
    }
    validate_expression(get(value, "path"), &at.key("path"))?;
    let mode = get(value, "mode");
    if !matches!(
        mode.and_then(Value::as_str),
        Some("sequential" | "parallel")
    ) {
        return Err(at.key("mode").error(&format!(
            "must be 'sequential' or 'parallel' (got {})",
            stringify(mode)
        )));
    }
    if get(value, "concurrency").is_some_and(|c| !positive(c)) {
        return Err(at
            .key("concurrency")
            .error("must be a positive number when present"));
    }
    optional_typed(value, "recursive", at, Value::is_boolean, "boolean")
}

/// flow-spec's `validateTaskStepPolicy`.
fn task_step_policy(value: &Value, at: &Where) -> Result<(), CatalogError> {
    const ON_ERROR: [&str; 3] = ["propagate", "continue", "fallback"];
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    if let Some(retry) = get(value, "retry") {
        if !object_like(Some(retry)) {
            return Err(at.key("retry").error("must be an object"));
        }
        if !get(retry, "maxAttempts").is_some_and(positive) {
            return Err(at
                .key("retry")
                .key("maxAttempts")
                .error("must be a positive number"));
        }
    }
    if get(value, "timeout").is_some_and(|t| !t.as_f64().is_some_and(|t| t >= 0.0)) {
        return Err(at
            .key("timeout")
            .error("must be a non-negative number when present"));
    }
    let on_error = get(value, "onError");
    if on_error.is_some()
        && !on_error
            .and_then(Value::as_str)
            .is_some_and(|o| ON_ERROR.contains(&o))
    {
        return Err(at.key("onError").error(&format!(
            "must be one of: {} (got {})",
            ON_ERROR.join(", "),
            stringify(on_error)
        )));
    }
    Ok(())
}

/// flow-spec's `validateJoinStrategy`.
fn join_strategy(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if matches!(value.as_str(), Some("all" | "any")) || get(value, "nOfM").is_some_and(positive) {
        return Ok(());
    }
    Err(at.error(&format!(
        "must be 'all', 'any', or {{ nOfM: <positive number> }} (got {})",
        stringify(Some(value))
    )))
}
