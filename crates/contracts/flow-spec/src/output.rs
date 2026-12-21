//! A flow's terminal output, read by its output contract: the
//! `agent-text` and `structured` half of flow-spec's `parseFlowOutput`.
//!
//! Three differences from flow-spec:
//! - **The other output kinds** (`job-intent`, `job-intents`,
//!   `flow-spec`) make new work, which Helmsmith does not run: they are
//!   answered with that sentence, where flow-spec parses them. Such a flow
//!   is refused before it starts, so this is only a guard.
//! - **A parse error** quotes serde_json's text where flow-spec quotes
//!   `JSON.parse`'s.
//! - **Some JSON `JSON.parse` takes is refused**, each a parse error,
//!   so stricter: a number beyond an `f64`'s range (`1e400`, which
//!   JavaScript reads as Infinity), nesting deeper than 128 arrays or
//!   objects, and a lone surrogate escape in a string (`"\ud800"`).

use serde_json::Value;

use crate::run_table::NotRunId;
use crate::schema::schema_violations;
use crate::types::FlowOutputContract;

/// The flow's output value: the text itself for `agent-text` (or no
/// contract), the parsed JSON for `structured` once it meets its schema.
///
/// # Errors
///
/// flow-spec's sentence when `structured` output is not JSON or breaks
/// the schema (every violation, joined with `; `); the new-work sentence
/// for the other kinds.
pub fn parse_flow_output(
    contract: Option<&FlowOutputContract>,
    text: &str,
) -> Result<Value, String> {
    match contract {
        None | Some(FlowOutputContract::AgentText {}) => Ok(Value::String(text.to_owned())),
        Some(FlowOutputContract::Structured { schema }) => {
            let value: Value = serde_json::from_str(text).map_err(|e| {
                format!(
                    "flow declares output.kind 'structured' but the terminal output is not valid JSON: {e}"
                )
            })?;
            let issues = schema_violations(&value, schema);
            if issues.is_empty() {
                Ok(value)
            } else {
                Err(format!(
                    "structured output violates the declared schema: {}",
                    issues.join("; ")
                ))
            }
        }
        Some(_) => Err(NotRunId::FlowMakesWork.sentence().to_owned()),
    }
}
