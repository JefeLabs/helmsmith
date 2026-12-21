//! A step's output, checked by its output contract as harness-core's
//! `withNodeIO` checks it: with `output: { kind: "json" }` the text is
//! parsed and held to its schema, and either failure turns the exit into
//! that error.

use helmsmith_flow_spec::schema::schema_violations;
use helmsmith_flow_spec::{NodeOutputContract, TaskStep};
use serde_json::Value;

/// A success exit's output once checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Checked {
    /// What `$.nodes.<id>` records: the parsed value for a JSON step, the
    /// text otherwise.
    Ok { value: Value, json: bool },
    /// The error the output is: its name and sentence.
    Err { name: &'static str, message: String },
}

/// `text`, the output of `step`, checked by the step's output contract.
pub(crate) fn check(step: &TaskStep, text: &str) -> Checked {
    let Some(NodeOutputContract::Json { schema }) = &step.output else {
        return Checked::Ok {
            value: Value::String(text.to_owned()),
            json: false,
        };
    };
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(e) => {
            return Checked::Err {
                name: "OutputParseError",
                message: format!("{}'s output is not JSON: {e}", step.id),
            }
        }
    };
    if let Some(schema) = schema {
        let issues = schema_violations(&value, schema);
        if !issues.is_empty() {
            return Checked::Err {
                name: "OutputSchemaViolation",
                message: format!(
                    "{}'s output does not match its schema: {}",
                    step.id,
                    issues.join("; ")
                ),
            };
        }
    }
    Checked::Ok { value, json: true }
}
