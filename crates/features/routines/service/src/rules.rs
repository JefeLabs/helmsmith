//! A routine's save rules, in field order; the first refusal wins. Each
//! sentence may quote what the person typed, so none is ever logged.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use helmsmith_kernel::store::Store;
use helmsmith_protocol::agent::{is_model_name, INVALID_MODEL};
use helmsmith_protocol::intent::{FlowType, MAX_MORE_REPOS};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{
    NewRoutine, RoutineField, LABEL_MAX, MAX_KEEP_RUNS, MAX_RUNS_A_DAY, PROMPT_MAX_BYTES,
};
use helmsmith_protocol::text::hidden;
use helmsmith_repositories_service::rows::repos::RepoRows;

use crate::error::RoutineError;
use crate::schedule::check::{check_schedule, CheckInput};
use crate::schedule::zones;

const BAD_LABEL: &str = "A label is 1 to 80 characters on one line, with no hidden characters.";
const BAD_PROMPT: &str =
    "A prompt is 1 byte to 32 KiB of text, not only spaces, with no hidden characters.";
const UNKNOWN_FLOW_TYPE: &str = "This runtime does not know that flow type.";
pub(crate) const SOLO_ONLY: &str = "This runtime runs routines Solo for now.";
const FLEET_NEEDS_FLOWS: &str = "Fleet routines need flows to run in the app first.";
const NEEDS_REPOSITORY: &str = "A scheduled routine needs a repository.";
const NO_REPOSITORY: &str = "This repository is not added to this runtime.";
const BAD_MORE_REPOSITORIES: &str = "Each other repository must be added to this runtime and not \
     a plain folder, at most 30, none twice and none the routine's own.";
const NEEDS_PROGRAM: &str = "A model or a thinking level needs a program.";
const ROLES_NOT_ENFORCED: &str = "Roles are not enforced yet.";
const BAD_CAP: &str = "A routine's cap is 1 to 50 runs a day.";
const BAD_KEEP_RUNS: &str = "A routine keeps 0 to 50 runs open.";
/// A routine's intent is never a document intent.
const DOCUMENT_KIND: &str = "A routine's intent cannot be a design or a plan.";
/// A `{data.<name>}` placeholder's longest name.
const DATA_NAME_MAX: usize = 40;

/// The rules of `spec` that read nothing: its label, its prompt and its
/// flow type. Answers the label as it is kept, trimmed.
fn check_text(spec: &NewRoutine) -> Result<String, RoutineError> {
    let label = spec.label.trim();
    let label_chars = label.chars().count();
    if label_chars == 0 || label_chars > LABEL_MAX || label.chars().any(hidden) {
        return Err(RoutineError::bad(RoutineField::Label, BAD_LABEL));
    }
    let prompt = &spec.prompt;
    let prompt_hidden = prompt
        .chars()
        .any(|c| hidden(c) && !matches!(c, '\n' | '\r' | '\t'));
    if prompt.is_empty()
        || prompt.len() > PROMPT_MAX_BYTES
        || prompt.trim().is_empty()
        || prompt_hidden
    {
        return Err(RoutineError::bad(RoutineField::Prompt, BAD_PROMPT));
    }
    if let Some(name) = data_placeholder(prompt) {
        return Err(RoutineError::bad(
            RoutineField::Prompt,
            format!(
                "The prompt names {{data.{name}}}, but this routine has no data reference called \
                 {name}."
            ),
        ));
    }
    match &spec.flow_type {
        flow_type if flow_type.is_newer() => {
            Err(RoutineError::bad(RoutineField::FlowType, UNKNOWN_FLOW_TYPE))
        }
        FlowType::Solo => Ok(label.to_owned()),
        FlowType::Crew { .. } => Err(RoutineError::bad(RoutineField::FlowType, SOLO_ONLY)),
        FlowType::Fleet { .. } | FlowType::Unknown => {
            Err(RoutineError::bad(RoutineField::FlowType, FLEET_NEEDS_FLOWS))
        }
    }
}

/// The first `{data.<name>}` placeholder of `prompt`, with `<name>` of
/// `[a-z][a-z0-9_]{0,39}`; every other brace is text.
fn data_placeholder(prompt: &str) -> Option<&str> {
    const OPEN: &str = "{data.";
    let mut rest = prompt;
    while let Some(at) = rest.find(OPEN) {
        let after = &rest[at + OPEN.len()..];
        let name_len = after
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
            .count();
        let name = &after[..name_len];
        let named = name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && name_len <= DATA_NAME_MAX
            && after[name_len..].starts_with('}');
        if named {
            return Some(name);
        }
        rest = after;
    }
    None
}

/// Every rule of `spec`, reading the repositories through the store's
/// pools (never inside a transaction), with `others_a_day` the other
/// enabled routines' counted runs a day. Answers the routine as it is kept:
/// its label trimmed, its zone spelled as the zone data spells it.
///
/// # Errors
///
/// [`RoutineError::Bad`] or [`RoutineError::BadSchedule`] with the first
/// rule broken; [`RoutineError::Store`] when a repository cannot be read.
pub(crate) async fn check(
    store: &Store,
    spec: &NewRoutine,
    others_a_day: u32,
    now: DateTime<Utc>,
) -> Result<NewRoutine, RoutineError> {
    let mut kept = spec.clone();
    kept.label = check_text(spec)?;
    if let Some(schedule) = kept.schedule.as_mut() {
        let checked = check_schedule(CheckInput {
            schedule,
            runs_a_day: &spec.runs_a_day,
            app_zone: None,
            others_a_day,
            now,
        });
        if let Some(problem) = checked.problem {
            return Err(RoutineError::BadSchedule(problem));
        }
        if let Some((_, spelled)) = zones::zone(&schedule.zone) {
            schedule.zone = spelled;
        }
        if spec.repository.is_none() {
            return Err(RoutineError::bad(
                RoutineField::Repository,
                NEEDS_REPOSITORY,
            ));
        }
    }
    if let Some(id) = spec.repository {
        if store.get_repo(id).await?.is_none() {
            return Err(RoutineError::bad(RoutineField::Repository, NO_REPOSITORY));
        }
    }
    check_more_repositories(store, spec).await?;
    check_settings(spec)?;
    Ok(kept)
}

/// The other repositories: at most 30, none the primary, none twice, each
/// added and not a plain folder.
async fn check_more_repositories(store: &Store, spec: &NewRoutine) -> Result<(), RoutineError> {
    let refused = || RoutineError::bad(RoutineField::MoreRepositories, BAD_MORE_REPOSITORIES);
    let ids = &spec.more_repositories;
    let mut named = HashSet::with_capacity(ids.len());
    if ids.len() > MAX_MORE_REPOS
        || ids
            .iter()
            .any(|id| Some(*id) == spec.repository || !named.insert(*id))
    {
        return Err(refused());
    }
    for id in ids {
        let usable = store.get_repo(*id).await?.is_some_and(|r| !r.is_plain());
        if !usable {
            return Err(refused());
        }
    }
    Ok(())
}

/// The program's settings, the kind, the role and the caps.
fn check_settings(spec: &NewRoutine) -> Result<(), RoutineError> {
    if spec.kind.is_document() {
        return Err(RoutineError::bad(RoutineField::Kind, DOCUMENT_KIND));
    }
    if spec.program.is_none() {
        if spec.model.is_some() {
            return Err(RoutineError::bad(RoutineField::Model, NEEDS_PROGRAM));
        }
        if spec.effort.is_some() {
            return Err(RoutineError::bad(RoutineField::Effort, NEEDS_PROGRAM));
        }
    }
    if spec.model.as_deref().is_some_and(|m| !is_model_name(m)) {
        return Err(RoutineError::bad(RoutineField::Model, INVALID_MODEL));
    }
    if spec.role.is_some() {
        return Err(RoutineError::bad(RoutineField::Role, ROLES_NOT_ENFORCED));
    }
    if let CapSetting::Limit(n) = spec.runs_a_day {
        if !(1..=MAX_RUNS_A_DAY).contains(&n) {
            return Err(RoutineError::bad(RoutineField::RunsADay, BAD_CAP));
        }
    }
    if spec.keep_runs > MAX_KEEP_RUNS {
        return Err(RoutineError::bad(RoutineField::KeepRuns, BAD_KEEP_RUNS));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
