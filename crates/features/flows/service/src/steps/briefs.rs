//! The intents' seam, as flows fill it: a step intent's brief, read from the
//! store with no lock taken (it is asked with the intents' start lock held),
//! and the news of its start handed to the run's queue.

use std::sync::Weak;

use async_trait::async_trait;
use helmsmith_flow_spec::run_table::Program;
use helmsmith_flow_spec::{Accepts, AgentDef, StepConfig, TaskStep};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_intents_service::{FlowSteps, StepBrief, StepRefusal};
use helmsmith_protocol::agent::{is_model_name, Effort};
use helmsmith_protocol::flow_run::StepState;
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::intent::Intent;
use serde_json::Value;

use super::queue::QueueItem;
use super::texts::{step_append, turn_text, with_guidance};
use super::{turn_message_id, FlowStepRunner};
use crate::engine::{Run, StartReason};
use crate::rows::runs::FlowRunRows;

/// The seam: the runner, while it is there.
pub(crate) struct Seam(pub(crate) Weak<FlowStepRunner>);

#[async_trait]
impl FlowSteps for Seam {
    async fn brief(&self, intent: &Intent) -> Result<StepBrief, StepRefusal> {
        match self.0.upgrade() {
            Some(runner) => runner.brief_of(intent).await,
            None => Err(StepRefusal::Withdrawn),
        }
    }

    async fn started(&self, intent: &Intent, agent: AgentId, message: MessageId) {
        let (Some(runner), Some(origin)) = (self.0.upgrade(), intent.flow_step_origin()) else {
            return;
        };
        runner.push(
            origin.run_id,
            QueueItem::Started {
                step: origin.node_id.clone(),
                intent: intent.id,
                agent,
                message,
            },
        );
    }

    async fn start_failed(&self, intent: &Intent, message: MessageId, sentence: &str) {
        let (Some(runner), Some(origin)) = (self.0.upgrade(), intent.flow_step_origin()) else {
            return;
        };
        runner.push(
            origin.run_id,
            QueueItem::StartFailed {
                step: origin.node_id.clone(),
                message,
                sentence: sentence.to_owned(),
            },
        );
    }
}

/// The provider whose bindings a program takes.
fn provider_of(program: Program) -> &'static str {
    match program {
        Program::ClaudeCode => "anthropic",
        Program::Agy => "google",
    }
}

impl FlowStepRunner {
    /// The brief of a step intent's start: withdrawn when its run has ended
    /// or its step's last attempt is not running; else its words, its first
    /// message under the attempt's id, and its model and effort.
    async fn brief_of(&self, intent: &Intent) -> Result<StepBrief, StepRefusal> {
        let Some(origin) = intent.flow_step_origin() else {
            return Err(StepRefusal::Withdrawn);
        };
        let store = &self.parts.store;
        let stored = store
            .stored_run(origin.run_id)
            .await
            .map_err(StepRefusal::Store)?
            .ok_or(StepRefusal::Withdrawn)?;
        let run = Run::rebuild(stored, self).map_err(|_| StepRefusal::Withdrawn)?;
        let step = origin.node_id.as_str();
        let live = run
            .last_attempt(step)
            .filter(|row| row.state == StepState::Running && !run.ended())
            .cloned();
        let (Some(last), Some(node)) = (live, run.node(step).cloned()) else {
            return Err(StepRefusal::Withdrawn);
        };
        let StepConfig::Agent(def) = &node.config else {
            return Err(StepRefusal::Withdrawn);
        };
        let message = turn_message_id(run.row.id, step, last.attempt);
        let model = self
            .model_for(&node, &def.agent)
            .await
            .map_err(|sentence| StepRefusal::Refused { message, sentence })?;
        let title = store
            .get_intent(run.row.intent_id)
            .await
            .map_err(StepRefusal::Store)?
            .map(|parent| parent.content.title)
            .unwrap_or_default();
        let reason = self.kept_start(run.row.id, step, last.attempt).map_or_else(
            || derived_reason(&run, step, last.attempt),
            |kept| kept.reason,
        );
        let input = last.input_text.clone().unwrap_or_default();
        Ok(StepBrief {
            system_append: step_append(&run.row.flow_id, &title, &node, &def.agent),
            first_message: with_guidance(
                turn_text(&reason, &def.agent.role, &input, true),
                &run.state.steering,
            ),
            message_id: message,
            model,
            effort: effort_of(&def.agent),
        })
    }

    /// The model of `def`'s turns: its `config.model`, else the first binding
    /// of `accepts` (a named set's `default`) whose provider is the program's
    /// and whose model the program offers here (any model name, when what it
    /// offers is not known); none with no `accepts`.
    async fn model_for(&self, node: &TaskStep, def: &AgentDef) -> Result<Option<String>, String> {
        let config_model = def
            .config
            .as_ref()
            .and_then(|config| config.get("model"))
            .and_then(Value::as_str);
        if let Some(model) = config_model {
            return Ok(Some(model.to_owned()));
        }
        let (Some(accepts), Some(program)) = (&def.accepts, Program::for_adapter(&def.adapter))
        else {
            return Ok(None);
        };
        let bindings: &[String] = match accepts {
            Accepts::List(list) => list,
            Accepts::Sets(sets) => sets.get("default").map_or(&[], Vec::as_slice),
        };
        let offered = self.parts.programs.models(program).await;
        let provider = provider_of(program);
        let fits = bindings
            .iter()
            .filter_map(|binding| binding.split_once(':'))
            .filter(|(of, _)| *of == provider)
            .map(|(_, model)| model)
            .find(|model| match &offered {
                Some(list) => list.iter().any(|m| m == model),
                None => is_model_name(model),
            });
        match fits {
            Some(model) => Ok(Some(model.to_owned())),
            None => Err(format!(
                "{} accepts no model {} offers here.",
                node.id,
                program.name()
            )),
        }
    }
}

/// `def`'s `config.effort`, when it names one.
fn effort_of(def: &AgentDef) -> Option<Effort> {
    let word = def.config.as_ref()?.get("effort")?.as_str()?;
    Effort::ALL.into_iter().find(|effort| effort.word() == word)
}

/// Why an attempt this daemon was not asked to start starts: the first; a
/// retry after the error the attempt before it ended with; else again (a
/// send-back's payload is not kept on the rows).
fn derived_reason(run: &Run, step: &str, attempt: u32) -> StartReason {
    if attempt <= 1 {
        return StartReason::First;
    }
    match run
        .row_of(step, attempt - 1)
        .and_then(|row| row.error_name.clone())
    {
        Some(after) => StartReason::Retry { after },
        None => StartReason::Again,
    }
}
