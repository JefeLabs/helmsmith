//! What the sign-in service reads of this daemon: its store, its secrets, its
//! plugins and its programs. It derives the rows and runs a row's check; it
//! never signs in or out.
//!
//! The daemon's log says of a check its row id and one word, never a
//! sentence of the row (which can name a variable), an account, or text a
//! program printed.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use helmsmith_plugin_host::{CommandRunError, Secret};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::program::HoldReason;
use helmsmith_protocol::secrets::{SecretOrigin, SecretsOverview, SignInRules};
use helmsmith_protocol::sign_ins::{SignIn, SignInChoice, SignInState};

use super::agy;
use super::assignment::{digest, under, Origin};
use super::claude::{
    env_outcome, folder_not_made_outcome, gone_outcome, in_effect, outcome, run_auth_command,
    run_auth_status, unusable_outcome, StatusRun, FOLDER_NOT_MADE, LOGOUT_ARGS, LOGOUT_TIMEOUT,
};
use super::declared::{check_secrets, declared_outcome, run_declared};
use super::folders::{kept_folder, make_own_folder, own_folder, stored_folder_is_there};
use super::found::{expected_source, ExpectedSource};
use super::record::{self, upgrade, SignInsRecord};
use super::rows::{agents_row, ordered, plugin_row, provider_row, AgentsFacts, HoldView};
use super::{Checked, DeclaredCheck, RowCheck, RowPlan, SignInError, SignInOptions, SignInSources};
use helmsmith_contracts::agent::PlanRunAnswer;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_limits_service::program_hold::{hold_sentence, HoldRecord};
use helmsmith_plugins_service::{ManagerError, PluginManager};
use helmsmith_programs_service::{ProgramService, Unusable};
use helmsmith_secrets_service::{
    AgentEnv, AgentEnvSource, EnvRefusal, GitCredential, HeldGit, SecretsService, SkipFn,
};

/// The agents' rows the sign-ins read and write: the programs in use, and
/// the record saved together with the sessions it forgets. The runtime gives
/// them from the store.
#[async_trait]
pub trait SignInAgents: Send + Sync {
    /// The agent defaults' program and the programs of the open agents and
    /// of the intents that are not resolved.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn programs_in_use(&self) -> Result<BTreeSet<AgentProgram>, StoreError>;

    /// Saves `record` as the setting `key` and forgets the sessions of the
    /// agents `ids`, in one transaction: both or neither.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] if the record cannot be written, or
    /// [`StoreError::Sqlx`] on a database failure.
    async fn save_record_forgetting_sessions(
        &self,
        key: &str,
        record: &SignInsRecord,
        ids: &[AgentId],
    ) -> Result<(), StoreError>;
}

/// The words the log says of a check's end.
const CHECKED: &str = "checked";
const UNREADABLE: &str = "unreadable";
const DID_NOT_ANSWER: &str = "did not answer";
const NOT_FOUND: &str = "not found";
const NOT_RUN: &str = "not run";

/// `env` with the program's folder variable set to the daemon's own folder
/// of that program (`stored` when the record holds one, else the home's):
/// the home's is made (private) first, a stored one only checked, never
/// made. The one place an environment gets its own folder. A folder variable `env` already holds
/// (one in `[agent_env]`) is replaced. Answers the environment and the
/// folder, canonical, to read an answer against; nothing inside the folder
/// is read, written or removed.
///
/// # Errors
/// An error that names no path, when the program has no folder or no folder
/// variable, or when the folder cannot be made or resolved.
pub fn with_own_folder(
    env: AgentEnv,
    stored: Option<&Path>,
    home: &Path,
    program: AgentProgram,
    rules: &SignInRules,
) -> io::Result<(AgentEnv, PathBuf)> {
    let unsupported = || io::Error::new(io::ErrorKind::Unsupported, "no own folder");
    let variable = rules
        .rule(program)
        .and_then(|rule| rule.folder.as_deref())
        .ok_or_else(unsupported)?;
    let folder = own_folder(stored, home, program).ok_or_else(unsupported)?;
    if stored.is_some() {
        stored_folder_is_there(&folder)?;
    } else {
        make_own_folder(&folder)?;
    }
    let text = folder.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the sign-in folder is not text",
        )
    })?;
    let env = env.with(variable, Secret::new(text));
    Ok((env, std::fs::canonicalize(&folder)?))
}

/// Whether the process of `program`, given `env` and the binding's `fixed`
/// variables, gets its folder variable set to exactly `own`, the daemon's
/// own folder. The value is the one the process will have: `fixed` wins over
/// `env`, as [`helmsmith_kernel::child_env::set_agent_env`] applies them. No folder
/// variable, no own folder, or another path is `false`.
fn env_names_folder(
    env: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
    own: Option<&Path>,
) -> bool {
    let Some(variable) = rules.rule(program).and_then(|rule| rule.folder.as_deref()) else {
        return false;
    };
    let fixed_value = fixed
        .iter()
        .rev()
        .find(|(name, _)| name == variable)
        .map(|(_, value)| value.as_str());
    let given_value = env.get(variable).map(Secret::expose);
    let named = fixed_value.or(given_value);
    named.is_some() && named == own.and_then(Path::to_str)
}

/// The daemon's own sources of the sign-in service.
pub struct DaemonSources {
    store: Store,
    agents: Arc<dyn SignInAgents>,
    secrets: SecretsService,
    plugins: PluginManager,
    programs: ProgramService,
    home: PathBuf,
    /// The word each row's check last ended with, to tell a change from a
    /// repeat.
    ends: Mutex<HashMap<String, String>>,
    /// Set when an older record's hold could not be kept: the stored record
    /// stays as it is for this run, so the next start can try again. Cleared
    /// when a later upgrade of the record saves it.
    saves_refused: AtomicBool,
    /// The longest a sign-out takes ([`LOGOUT_TIMEOUT`]; a test gives a
    /// shorter one).
    logout_timeout: Duration,
}

impl DaemonSources {
    /// Sources over the daemon's parts; `home` is where a check runs.
    pub fn new(
        store: Store,
        agents: Arc<dyn SignInAgents>,
        secrets: SecretsService,
        plugins: PluginManager,
        programs: ProgramService,
        home: PathBuf,
    ) -> DaemonSources {
        DaemonSources {
            store,
            agents,
            secrets,
            plugins,
            programs,
            home,
            ends: Mutex::new(HashMap::new()),
            saves_refused: AtomicBool::new(false),
            logout_timeout: LOGOUT_TIMEOUT,
        }
    }

    /// These sources with `timeout` as the longest a sign-out takes: for a
    /// test of a sign-out that never ends.
    #[must_use]
    pub fn with_logout_timeout(mut self, timeout: Duration) -> DaemonSources {
        self.logout_timeout = timeout;
        self
    }

    /// The programs in use: an error is logged and Claude Code alone is
    /// taken.
    async fn programs_in_use(&self) -> BTreeSet<AgentProgram> {
        match self.agents.programs_in_use().await {
            Ok(programs) => programs,
            Err(_) => {
                tracing::warn!("the programs in use could not be read; Claude Code alone is used");
                BTreeSet::from([AgentProgram::ClaudeCode])
            }
        }
    }

    /// The agents row of each program in use, with what `record` assigns
    /// it and the hold the program service keeps of it. Reads, never
    /// makes, the own folder: its path is the only thing used.
    fn agents_rows(
        &self,
        programs: &BTreeSet<AgentProgram>,
        overview: &SecretsOverview,
        record: &SignInsRecord,
    ) -> Vec<RowPlan> {
        let rules = self.programs.rules();
        let providers = self.plugins.agent_providers();
        programs
            .iter()
            .map(|program| {
                let command = providers
                    .iter()
                    .find(|provider| provider.program() == Some(*program))
                    .map(|provider| provider.command());
                let variables: Vec<String> = overview
                    .agent_env
                    .iter()
                    .filter(|variable| rules.program_of(&variable.name) == Some(*program))
                    .map(|variable| variable.name.clone())
                    .collect();
                let assignment = record.assignment(*program);
                let gone = assignment.choice == SignInChoice::Secrets && variables.is_empty();
                let folder = (assignment.choice == SignInChoice::OwnFolder)
                    .then(|| own_folder(record.own_folder_of(*program), &self.home, *program))
                    .flatten();
                let mut plan = agents_row(&AgentsFacts {
                    program: *program,
                    label: command.map_or(program.name(), |command| command.label.as_str()),
                    command: command.map_or(program.adapter(), |command| command.name.as_str()),
                    variables,
                    assignment,
                    folder,
                    hold: self
                        .programs
                        .hold_record(*program)
                        .as_ref()
                        .map(HoldView::of),
                    gone,
                });
                if let Some(agents) = plan.row.agents.as_mut() {
                    agents.kept = kept_folder(record, *program);
                }
                plan
            })
            .collect()
    }

    /// `loaded` brought to this build's version. A hold the old record held
    /// is given to the program service first (only when the program has no
    /// hold now: a hold that stands is newer), then the record is saved as
    /// version 2; each failure is logged by kind and the next start tries
    /// again. When the hold cannot be kept, the upgraded record is the one
    /// in memory but every save of this run is refused, so none drops the
    /// hold from the stored version 1 record.
    async fn upgraded(&self, loaded: SignInsRecord) -> SignInsRecord {
        let up = upgrade(loaded.clone());
        if up.record == loaded {
            return loaded;
        }
        if let Some((reason, _since)) = up.legacy_hold {
            let set = self
                .programs
                .set_hold_if(
                    AgentProgram::ClaudeCode,
                    |hold| hold.is_none(),
                    reason,
                    None,
                    None,
                )
                .await;
            if set.is_err() {
                tracing::warn!("the hold of an older sign-in record could not be kept; the next start tries again");
                self.saves_refused.store(true, Ordering::Release);
                return up.record;
            }
        }
        if record::save(&self.store, &up.record).await.is_err() {
            tracing::warn!("the sign-in record could not be upgraded; the next start tries again");
        } else {
            // The stored record is version 2 and its hold is kept: a run
            // that raced this one and could not keep the hold has nothing
            // left to protect.
            self.saves_refused.store(false, Ordering::Release);
        }
        up.record
    }

    /// `env` with the program's own sign-in folder, which is made first. A
    /// program that has no folder (agy keeps its login for the whole user)
    /// is given `env` as it is; for any other every failure refuses, so an
    /// agent never runs on the machine's login for a folder that was not
    /// given. The error is logged by its kind alone: its text can name a
    /// path.
    fn with_folder(
        &self,
        env: AgentEnv,
        stored: Option<&Path>,
        program: AgentProgram,
        rules: &SignInRules,
    ) -> Result<AgentEnv, EnvRefusal> {
        if own_folder(stored, &self.home, program).is_none() {
            return Ok(env);
        }
        match with_own_folder(env, stored, &self.home, program, rules) {
            Ok((env, _folder)) => Ok(env),
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "the daemon's own sign-in folder could not be made");
                Err(EnvRefusal::Unresolved(FOLDER_NOT_MADE.to_owned()))
            }
        }
    }

    /// `env`, unless the choice is `secrets` and none of the program's
    /// sign-in variables is in it: what was assigned is gone, and an agent
    /// started now would run under the machine's sign-in. The program is
    /// held (`gone`, which keeps E1's `limit` and `failing`: the hold is
    /// still there to be read) and what asked waits; a store that cannot keep
    /// the hold is logged by a fixed sentence and refuses all the same.
    async fn unless_gone(
        &self,
        env: AgentEnv,
        program: AgentProgram,
        rules: &SignInRules,
    ) -> Result<AgentEnv, EnvRefusal> {
        if env
            .names()
            .any(|name| rules.program_of(name) == Some(program))
        {
            return Ok(env);
        }
        let digest = digest(SignInChoice::Secrets, &[]);
        let kept = self
            .programs
            .set_hold_if(
                program,
                |held| {
                    held.is_none_or(|r| {
                        !matches!(r.reason, HoldReason::Limit | HoldReason::Failing)
                    })
                },
                HoldReason::Gone,
                None,
                Some(under(Origin::Check, &digest)),
            )
            .await;
        if kept.is_err() {
            tracing::warn!("the hold of a sign-in that is gone could not be kept");
        }
        Err(EnvRefusal::Held(hold_sentence(
            program,
            HoldReason::Gone,
            true,
        )))
    }

    /// Says how a check ended: its row id and one word.
    fn log_end(&self, id: &str, word: &str) {
        let changed = {
            let mut ends = self.ends.lock().unwrap_or_else(PoisonError::into_inner);
            ends.insert(id.to_owned(), word.to_owned()).as_deref() != Some(word)
        };
        match (changed, word == CHECKED) {
            (false, _) => tracing::debug!(row = %id, end = %word, "a sign-in was checked"),
            (true, true) => tracing::info!(row = %id, end = %word, "a sign-in was checked"),
            (true, false) => tracing::warn!(row = %id, end = %word, "a sign-in was checked"),
        }
    }

    /// `claude auth status --json` as the agents run it under what `record`
    /// assigns, and the word its end is logged as. With the choice
    /// `own_folder` the daemon's own folder is made and given, and the answer
    /// is read against it.
    async fn check_claude(
        &self,
        record: &SignInsRecord,
        options: &SignInOptions,
    ) -> (Checked, String) {
        let run = match self.programs.runnable(AgentProgram::ClaudeCode).await {
            Ok(run) => run,
            Err(unusable) => return (unusable_outcome(&unusable, Utc::now()), NOT_RUN.into()),
        };
        let rules = run.rules.clone();
        let skip = move |name: &str| {
            rules
                .program_of(name)
                .is_some_and(|owner| owner != AgentProgram::ClaudeCode)
        };
        let env = match self.secrets.agent_env_parts(&skip).await {
            Ok(env) => env,
            Err(failure) => {
                let checked = env_outcome(&run.rules, &failure, Utc::now());
                return (checked, NOT_RUN.into());
            }
        };
        let assignment = record.assignment(AgentProgram::ClaudeCode);
        // What was assigned is gone from Secrets: Claude Code is not asked,
        // for its answer would be the machine's sign-in's.
        if assignment.choice == SignInChoice::Secrets && in_effect(&env, &run.rules).is_empty() {
            return (gone_outcome(Utc::now()), NOT_RUN.into());
        }
        let (env, folder) = if assignment.choice == SignInChoice::OwnFolder {
            let stored = record.own_folder_of(AgentProgram::ClaudeCode);
            match with_own_folder(
                env,
                stored,
                &self.home,
                AgentProgram::ClaudeCode,
                &run.rules,
            ) {
                Ok((env, folder)) => (env, Some(folder)),
                Err(e) => {
                    // The kind alone: an error's text can name a path.
                    tracing::warn!(kind = ?e.kind(), "the daemon's own sign-in folder could not be made");
                    return (folder_not_made_outcome(Utc::now()), NOT_RUN.into());
                }
            }
        } else {
            (env, None)
        };
        let status = run_auth_status(&run.file, &env, &run.rules, &run.fixed_env, &self.home).await;
        let ended = Ended::of(&status);
        let checked = outcome(
            &in_effect(&env, &run.rules),
            folder.as_deref(),
            status,
            Utc::now(),
            assignment.assigned_on,
            options.hold_on_other_folder,
        );
        let word = ended.word(checked.state);
        (checked, word)
    }

    /// agy's check of `row`, and the word its end is logged as: what agy's
    /// commands' answer refuses; then what is assigned that `/usage` does
    /// not check (a key, Google Cloud credentials, or a sign-in gone from
    /// Secrets, read from names alone as Claude Code's is); then agy's plan
    /// run. A person's check (`by_person`) reads agy's commands as a turn
    /// does and runs `/usage` anew unless its answer is pinned; any other
    /// takes the held answer and the kept plan run, whatever their age, and
    /// runs only when none is kept.
    async fn check_agy(
        &self,
        row: &RowPlan,
        record: &SignInsRecord,
        by_person: bool,
    ) -> (Checked, String) {
        let usable = if by_person {
            self.programs.runnable(AgentProgram::Agy).await
        } else {
            self.programs.runnable_held(AgentProgram::Agy).await
        };
        if let Err(unusable) = usable {
            return (unusable_outcome(&unusable, Utc::now()), NOT_RUN.into());
        }
        let named = row
            .row
            .agents
            .as_ref()
            .is_some_and(|agents| !agents.variables.is_empty());
        let gone = record.assignment(AgentProgram::Agy).choice == SignInChoice::Secrets && !named;
        let credential = self.programs.agy_credential().await;
        if let Some(checked) = agy::before_run(gone, credential, Utc::now()) {
            return (checked, NOT_RUN.into());
        }
        let run = if by_person {
            self.programs.plan_run_now(AgentProgram::Agy).await
        } else {
            self.programs.plan_run_kept(AgentProgram::Agy).await
        };
        let word = match run.as_ref().map(|run| &run.answer) {
            Some(PlanRunAnswer::Read(_) | PlanRunAnswer::Refused(_)) => CHECKED,
            Some(PlanRunAnswer::Unknown { .. } | PlanRunAnswer::RefusesOwnFolder) => UNREADABLE,
            None => NOT_RUN,
        };
        let checked = agy::run_outcome(run.as_ref(), named, Utc::now());
        (checked, word.into())
    }

    /// `row`'s check, a person's when `by_person` ([`SignInSources::check`]
    /// and [`SignInSources::check_asked`]); only agy's reads the difference.
    async fn check_row(
        &self,
        row: &RowPlan,
        record: &SignInsRecord,
        options: &SignInOptions,
        by_person: bool,
    ) -> Option<Checked> {
        let id = row.row.id.as_str();
        match &row.check {
            RowCheck::None => None,
            RowCheck::ClaudeCode => {
                let (checked, word) = self.check_claude(record, options).await;
                self.log_end(id, &word);
                Some(checked)
            }
            RowCheck::Agy => {
                let (checked, word) = self.check_agy(row, record, by_person).await;
                self.log_end(id, &word);
                Some(checked)
            }
            RowCheck::Plugin {
                secrets_of,
                declared,
            } => self.check_plugin(id, secrets_of, declared.as_ref()).await,
        }
    }

    /// What the row `id` of a plugin or provider reads now, from the secrets
    /// as they are: its state and sentence, at this moment. `None` when the
    /// row is no longer derived (the plugin went).
    async fn reread(&self, id: &str) -> Option<Checked> {
        let overview = self.secrets.overview().await;
        for plugin in self.plugins.sign_in_plugins().await {
            let mut rows = provider_row(&plugin, &overview)
                .into_iter()
                .chain(plugin_row(&plugin, &overview));
            if let Some(plan) = rows.find(|plan| plan.row.id == id) {
                return Some(Checked {
                    state: plan.row.state,
                    message: plan.row.message,
                    at: Utc::now(),
                    readings: None,
                });
            }
        }
        None
    }

    /// A1's check of the plugins' secrets, then the declared check, if any.
    async fn check_plugin(
        &self,
        id: &str,
        secrets_of: &[String],
        declared: Option<&DeclaredCheck>,
    ) -> Option<Checked> {
        check_secrets(&self.secrets, secrets_of).await;
        let Some(declared) = declared else {
            // A1's check alone: the row is read again from the secrets it
            // has just looked at, so the schedule and the log see an end.
            let checked = self.reread(id).await;
            let word = checked.as_ref().map_or(NOT_RUN, |checked| {
                if checked.state == SignInState::Unknown {
                    UNREADABLE
                } else {
                    CHECKED
                }
            });
            self.log_end(id, word);
            return checked;
        };
        let ended = run_declared(&self.plugins, declared, &self.home).await;
        self.log_end(id, &declared_word(declared, &ended));
        Some(declared_outcome(declared, ended, Utc::now()))
    }
}

/// How a run of `claude auth status` ended, with nothing of what it
/// printed: what its log word is made of beside the outcome's state.
enum Ended {
    Exit(i32),
    Unreadable,
    NotFound,
    TimedOut,
}

impl Ended {
    fn of(run: &StatusRun) -> Ended {
        match run {
            StatusRun::Exited { code, .. } => Ended::Exit(*code),
            StatusRun::NoStatus | StatusRun::TooMuch | StatusRun::NotStarted => Ended::Unreadable,
            StatusRun::NotFound => Ended::NotFound,
            StatusRun::TimedOut => Ended::TimedOut,
        }
    }

    /// The word the end is logged as, given the state the outcome read from
    /// it (which has already read the answer: no answer is read again here).
    /// An answer that says no sign-in is a normal end at any exit status; an
    /// exit 0 that left `unknown` was unreadable.
    fn word(&self, state: SignInState) -> String {
        match self {
            Ended::Exit(_) if state == SignInState::SignedOut => CHECKED.to_owned(),
            Ended::Exit(0) if state == SignInState::Unknown => UNREADABLE.to_owned(),
            Ended::Exit(0 | 1) => CHECKED.to_owned(),
            Ended::Exit(code) => format!("exit status {code}"),
            Ended::Unreadable => UNREADABLE.to_owned(),
            Ended::NotFound => NOT_FOUND.to_owned(),
            Ended::TimedOut => DID_NOT_ANSWER.to_owned(),
        }
    }
}

/// The word an end of a declared check is logged as.
fn declared_word(check: &DeclaredCheck, ended: &Result<(), ManagerError>) -> String {
    match ended {
        Ok(()) => CHECKED.to_owned(),
        Err(ManagerError::Command(CommandRunError::Failed { status: Some(n) })) => {
            if check.signed_out_exit.contains(n) {
                CHECKED.to_owned()
            } else {
                format!("exit status {n}")
            }
        }
        Err(ManagerError::Command(CommandRunError::Failed { status: None })) => {
            UNREADABLE.to_owned()
        }
        Err(ManagerError::Command(CommandRunError::Timeout)) => DID_NOT_ANSWER.to_owned(),
        Err(ManagerError::Command(CommandRunError::NotFound)) => NOT_FOUND.to_owned(),
        Err(_) => NOT_RUN.to_owned(),
    }
}

#[async_trait]
impl SignInSources for DaemonSources {
    async fn rows(&self, record: &SignInsRecord) -> Vec<RowPlan> {
        let overview = self.secrets.overview().await;
        let programs = self.programs_in_use().await;
        let mut rows = self.agents_rows(&programs, &overview, record);
        for plugin in self.plugins.sign_in_plugins().await {
            rows.extend(provider_row(&plugin, &overview));
            rows.extend(plugin_row(&plugin, &overview));
        }
        ordered(rows)
    }

    async fn check(
        &self,
        row: &RowPlan,
        record: &SignInsRecord,
        options: &SignInOptions,
    ) -> Option<Checked> {
        self.check_row(row, record, options, false).await
    }

    async fn check_asked(
        &self,
        row: &RowPlan,
        record: &SignInsRecord,
        options: &SignInOptions,
    ) -> Option<Checked> {
        self.check_row(row, record, options, true).await
    }

    async fn agent_env(
        &self,
        record: &SignInsRecord,
        program: AgentProgram,
        skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal> {
        // The secrets service first: what does not resolve is refused as it
        // always was, never read as a pointer that is gone.
        let env = self
            .secrets
            .agent_env_except(skip)
            .await
            .map_err(EnvRefusal::Unresolved)?;
        let rules = self.programs.rules();
        match record.assignment(program).choice {
            SignInChoice::Machine => Ok(env),
            SignInChoice::OwnFolder => {
                self.with_folder(env, record.own_folder_of(program), program, &rules)
            }
            SignInChoice::Secrets => self.unless_gone(env, program, &rules).await,
        }
    }

    async fn agent_env_plain(&self, skip: &SkipFn<'_>) -> Result<AgentEnv, String> {
        self.secrets.agent_env_except(skip).await
    }

    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        AgentEnvSource::container_git(&self.secrets).await
    }

    async fn container_git_host(&self) -> Option<String> {
        AgentEnvSource::container_git_host(&self.secrets).await
    }

    async fn held_git(&self, host: &str, sign_ins: &[SignIn]) -> HeldGit {
        helmsmith_repositories_service::held_git(&self.plugins, &self.secrets, host, sign_ins).await
    }

    async fn held_compare(&self, host: &str) -> Option<String> {
        self.plugins
            .host_holder(host)
            .and_then(|holder| holder.compare)
    }

    async fn expected_source(
        &self,
        record: &SignInsRecord,
        program: AgentProgram,
    ) -> ExpectedSource {
        // Only Claude Code names the source of its key.
        if program != AgentProgram::ClaudeCode {
            return ExpectedSource::Any;
        }
        let rules = self.programs.rules();
        let overview = self.secrets.overview().await;
        let in_effect = overview
            .agent_env
            .iter()
            .map(|variable| variable.name.as_str())
            .filter(|name| rules.rule(program).is_some_and(|rule| rule.assigns(name)));
        let own_folder = record.assignment(program).choice == SignInChoice::OwnFolder;
        expected_source(in_effect, own_folder)
    }

    async fn assigned_digest(&self, record: &SignInsRecord, program: AgentProgram) -> String {
        let rules = self.programs.rules();
        let overview = self.secrets.overview().await;
        let variables: Vec<(String, SecretOrigin)> = overview
            .agent_env
            .iter()
            .filter(|variable| rules.program_of(&variable.name) == Some(program))
            .map(|variable| (variable.name.clone(), variable.origin.clone()))
            .collect();
        digest(record.assignment(program).choice, &variables)
    }

    fn hold(&self, program: AgentProgram) -> Option<HoldRecord> {
        self.programs.hold_record(program)
    }

    fn is_agent_provider(&self, plugin_id: &str) -> bool {
        self.plugins
            .agent_providers()
            .iter()
            .any(|provider| provider.plugin_id == plugin_id)
    }

    async fn set_hold_if(
        &self,
        program: AgentProgram,
        read: Option<HoldRecord>,
        reason: HoldReason,
        under: String,
    ) -> Result<bool, StoreError> {
        self.programs
            .set_hold_if(
                program,
                |held| held == read.as_ref(),
                reason,
                None,
                Some(under),
            )
            .await
    }

    async fn lift_hold_if(
        &self,
        program: AgentProgram,
        read: HoldRecord,
    ) -> Result<bool, StoreError> {
        self.programs
            .lift_hold_if(program, |held| *held == read)
            .await
    }

    async fn load(&self) -> SignInsRecord {
        self.upgraded(record::load(&self.store).await).await
    }

    async fn save(&self, record: &SignInsRecord) -> Result<(), StoreError> {
        if self.saves_refused.load(Ordering::Acquire) {
            return Err(StoreError::Conflict(
                "the sign-in record waits for its older hold to be kept".into(),
            ));
        }
        record::save(&self.store, record).await
    }

    async fn save_forgetting(
        &self,
        record: &SignInsRecord,
        sessions: &[AgentId],
    ) -> Result<(), StoreError> {
        if self.saves_refused.load(Ordering::Acquire) {
            return Err(StoreError::Conflict(
                "the sign-in record waits for its older hold to be kept".into(),
            ));
        }
        self.agents
            .save_record_forgetting_sessions(record::SIGN_INS_KEY, record, sessions)
            .await
    }

    fn offers_own_folder(&self, program: AgentProgram) -> bool {
        own_folder(None, &self.home, program).is_some()
    }

    fn make_own_folder(&self, program: AgentProgram) -> io::Result<()> {
        let folder = own_folder(None, &self.home, program)
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no own folder"))?;
        make_own_folder(&folder)
    }

    fn home_folder_again(&self, program: AgentProgram) {
        if program == AgentProgram::Agy {
            let paths = helmsmith_kernel::paths::Paths {
                home: self.home.clone(),
            };
            self.programs
                .set_agy_folders(helmsmith_agent_agy::agy::AgyFolders::of(&paths));
        }
    }

    async fn sign_out(&self, program: AgentProgram) -> Result<(), SignInError> {
        // Claude Code's `auth logout` is the one sign-out the daemon runs:
        // agy has no command that signs out and no folder of the daemon's
        // own, and Codex's waits for its adapter.
        if program != AgentProgram::ClaudeCode {
            let unusable = Unusable::Unsupported { program };
            return Err(SignInError::ProgramUnavailable(unusable.for_message()));
        }
        let run = self
            .programs
            .runnable(program)
            .await
            .map_err(|unusable| SignInError::ProgramUnavailable(unusable.for_message()))?;
        let rules = run.rules.clone();
        let skip = move |name: &str| {
            rules
                .program_of(name)
                .is_some_and(|owner| owner != AgentProgram::ClaudeCode)
        };
        let env = self
            .secrets
            .agent_env_except(&skip)
            .await
            .map_err(SignInError::EnvUnresolved)?;
        // The error is logged once, by its kind alone, where it becomes an
        // answer: its text can name a path.
        // A moved home's program signs out of the folder it signed in from.
        let record = record::load(&self.store).await;
        let stored = record.own_folder_of(program);
        let (env, _folder) = with_own_folder(env, stored, &self.home, program, &run.rules)
            .map_err(SignInError::FolderNotMade)?;
        // Belt and braces: the process will have the folder variable set to
        // exactly the own folder's path (its binding's fixed variables
        // included), or nothing runs, so the machine's own login can never
        // be the one that is signed out.
        let own = own_folder(stored, &self.home, program);
        if !env_names_folder(&env, program, &run.rules, &run.fixed_env, own.as_deref()) {
            return Err(SignInError::FolderNotMade(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the environment does not name the sign-in folder",
            )));
        }
        let ended = run_auth_command(
            &run.file,
            &LOGOUT_ARGS,
            &env,
            &run.rules,
            &run.fixed_env,
            &self.home,
            self.logout_timeout,
        )
        .await;
        // What the program printed is dropped unread.
        match ended {
            StatusRun::Exited { code: 0, .. } => Ok(()),
            StatusRun::Exited { code, .. } => Err(SignInError::CommandFailed {
                program,
                status: Some(code),
            }),
            StatusRun::NoStatus | StatusRun::TooMuch | StatusRun::NotStarted => {
                Err(SignInError::CommandFailed {
                    program,
                    status: None,
                })
            }
            StatusRun::NotFound => Err(SignInError::ProgramNotFound { program }),
            StatusRun::TimedOut => Err(SignInError::TimedOut { program }),
        }
    }
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::secrets::ProgramSignIn;

    use super::*;

    const OWN: &str = "/path/to/home/claude-config";

    fn rules() -> SignInRules {
        SignInRules::new(vec![ProgramSignIn {
            program: AgentProgram::ClaudeCode,
            variables: vec!["ANTHROPIC_API_KEY".to_owned()],
            folder: Some("CLAUDE_CONFIG_DIR".to_owned()),
        }])
        .unwrap()
    }

    fn env(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|&(name, value)| (name.to_owned(), Secret::new(value)))
                .collect(),
        )
    }

    fn named(env: &AgentEnv, fixed: &[(&str, &str)]) -> bool {
        let fixed: Vec<(String, String)> = fixed
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        env_names_folder(
            env,
            AgentProgram::ClaudeCode,
            &rules(),
            &fixed,
            Some(Path::new(OWN)),
        )
    }

    #[test]
    fn a_logout_environment_names_the_own_folder_only_when_the_process_will_get_it() {
        // The own folder, given: the process gets it.
        assert!(named(&env(&[("CLAUDE_CONFIG_DIR", OWN)]), &[]));
        // No folder variable at all: the machine's own login would be used.
        assert!(!named(&env(&[("ANTHROPIC_API_KEY", "k-1")]), &[]));
        // Another folder.
        assert!(!named(
            &env(&[("CLAUDE_CONFIG_DIR", "/path/to/other")]),
            &[]
        ));
        // A fixed variable of the binding wins over the given one, as the
        // process is built: the same path is no change, another is refused,
        // and a fixed one alone is what the process gets.
        assert!(named(
            &env(&[("CLAUDE_CONFIG_DIR", OWN)]),
            &[("CLAUDE_CONFIG_DIR", OWN)]
        ));
        assert!(!named(
            &env(&[("CLAUDE_CONFIG_DIR", OWN)]),
            &[("CLAUDE_CONFIG_DIR", "/path/to/other")]
        ));
        assert!(named(&env(&[]), &[("CLAUDE_CONFIG_DIR", OWN)]));
        // Another variable fixed changes nothing.
        assert!(named(
            &env(&[("CLAUDE_CONFIG_DIR", OWN)]),
            &[("OTHER", "x")]
        ));
    }

    #[test]
    fn a_program_with_no_folder_variable_or_no_own_folder_names_none() {
        let given = env(&[("CLAUDE_CONFIG_DIR", OWN)]);
        let no_folder = SignInRules::new(vec![ProgramSignIn {
            program: AgentProgram::ClaudeCode,
            variables: vec!["ANTHROPIC_API_KEY".to_owned()],
            folder: None,
        }])
        .unwrap();
        assert!(!env_names_folder(
            &given,
            AgentProgram::ClaudeCode,
            &no_folder,
            &[],
            Some(Path::new(OWN))
        ));
        assert!(!env_names_folder(
            &given,
            AgentProgram::ClaudeCode,
            &rules(),
            &[],
            None
        ));
    }
}
