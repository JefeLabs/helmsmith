//! Harness that drives the `agy` CLI as a child process.
//!
//! It holds what is agy's own: its folders in the daemon's home, its command
//! line, the one line of its input, a structured run's schema file and how
//! that run ends, and where a run that never begins ends.
//! The process itself (starting it, reading it, ending it) is
//! [`helmsmith_agent_run::run`]'s, and the lines it prints are [`super::agy_parser`]'s.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use futures::StreamExt;
use helmsmith_agent_run::run::{self, FirstStep, RunShape};
use helmsmith_contracts::agent::{
    names_of, program_unsupported, sandbox_program_unsupported, AgyKeyUse, Harness, HarnessError,
    HarnessEvent, ProgramRun, StructuredRequest, StructuredResult, TurnPlace, TurnRequest,
};
use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_kernel::child_env::{agent_process_env, set_sandbox_env, STOP_GRACE};
use helmsmith_kernel::paths::{ensure_private_real_dir, write_private_file, Paths};
use helmsmith_kernel::process;
use helmsmith_plugin_host::Secret;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_protocol::secrets::SignInRules;
use serde_json::json;

use super::agy_parser::{
    with_model_refusal, AgyLines, ModelRefusalReader, RefusedModel, StructuredSlot,
};

/// What the runner's messages and log lines call agy.
const WORD: &str = "agy";

/// How long a run may take to begin its first step before it is stopped.
pub const FIRST_STEP_WITHIN: Duration = Duration::from_secs(120);

/// How many agy logs are kept.
pub const LOGS_KEPT: usize = 50;

/// How many logs of plan runs are kept, in a folder of their own, so plan
/// runs never push out the logs of turns a chat names.
pub const PLAN_LOGS_KEPT: usize = 10;

/// A run whose folder or log cannot be made fails with these words (no path).
pub const FOLDER_UNMADE: &str = "agy's own folder could not be made";

/// What a run says when agy's own folder, one kept in an old home after a
/// move, is gone: it is never made again.
pub const FOLDER_GONE: &str =
    "agy's sign-in folder is gone, so agy cannot start. Sign in to agy again from Settings.";

/// A structured run's first-step failure, matched by the harness alone (no person reads it).
pub(crate) const NO_FIRST_STEP: &str = "agy started no step in time";

/// A structured run whose schema file cannot be written fails with these words (no path).
pub const SCHEMA_UNWRITTEN: &str = "agy's schema file could not be written";

/// What a structured run says when its stream ended with no result.
const NO_RESULT: &str = "agy ended without a result";

/// What a structured run says when its result held no answer.
const NO_ANSWER: &str = "agy's result had no structured_output";

/// The variable that makes agy run on a Gemini API key.
const KEY_VARIABLE: &str = "GEMINI_API_KEY";

/// The variable that makes agy use the machine's Google Cloud credentials.
const ADC_VARIABLE: &str = "AGY_ADC_AUTH";

/// agy's folders in the daemon's home: its `--gemini_dir`, its plan run's
/// working folder, its logs and the schema files. `Debug` prints no path.
#[derive(Clone)]
pub struct AgyFolders {
    pub home: PathBuf,
    /// `home` is a folder kept from before a move (stored as agy's own): it
    /// is only checked, never made, since made it would bring back the old
    /// home it was in.
    pub kept: bool,
    pub plan: PathBuf,
    pub logs: PathBuf,
    pub schemas: PathBuf,
}

impl std::fmt::Debug for AgyFolders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgyFolders").finish_non_exhaustive()
    }
}

impl AgyFolders {
    /// agy's folders as `paths` lays them out.
    pub fn of(paths: &Paths) -> AgyFolders {
        AgyFolders {
            home: paths.agy_home(),
            kept: false,
            plan: paths.agy_plan_dir(),
            logs: paths.agy_logs_dir(),
            schemas: paths.schemas_dir(),
        }
    }

    /// The plan runs' logs: a folder of their own in `logs`.
    pub fn plan_logs(&self) -> PathBuf {
        self.logs.join("plan")
    }
}

/// A run's schema file, `<schemas>/<uuid>.json` (0600), removed when dropped.
/// It holds no path in a log: a removal that fails is logged by its kind.
pub(crate) struct SchemaFile {
    path: PathBuf,
}

impl SchemaFile {
    /// Makes the folder (0700) and writes `schema` there.
    ///
    /// # Errors
    /// The folder or the file cannot be written.
    pub(crate) fn write(
        folders: &AgyFolders,
        schema: &serde_json::Value,
    ) -> io::Result<SchemaFile> {
        ensure_private_real_dir(&folders.schemas)?;
        let path = folders
            .schemas
            .join(format!("{}.json", uuid::Uuid::new_v4()));
        write_private_file(&path, schema.to_string().as_bytes())?;
        Ok(SchemaFile { path })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SchemaFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            tracing::debug!("a schema file of agy's was not removed: {:?}", e.kind());
        }
    }
}

/// Whether an agy run given `env` (the environment [`agent_process_env`]
/// builds for it) runs on a Gemini API key: a `GEMINI_API_KEY` with a value.
/// The one reading the adapter sets `modelProvider` by and records in
/// [`AgyKeyUse`].
pub fn runs_on_key(env: &[(OsString, OsString)]) -> bool {
    env.iter()
        .any(|(name, value)| name == KEY_VARIABLE && !value.is_empty())
}

/// What agy's agents sign in with, read from an agy run's environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyCredential {
    /// Its stored login (the keyring's): neither of the others.
    Login,
    /// A Gemini API key: `GEMINI_API_KEY` with a value (`runs_on_key`).
    Key,
    /// The machine's Google Cloud credentials: `AGY_ADC_AUTH` with any
    /// value but an empty one, and no key.
    Adc,
}

/// What an agy run given `env` (the environment [`agent_process_env`] builds
/// for it) signs in with: a key when [`runs_on_key`], else the Google Cloud
/// credentials when `AGY_ADC_AUTH` has a value that is not empty (whatever it
/// says), else its login.
pub fn credential_of(env: &[(OsString, OsString)]) -> AgyCredential {
    if runs_on_key(env) {
        AgyCredential::Key
    } else if env
        .iter()
        .any(|(name, value)| name == ADC_VARIABLE && !value.is_empty())
    {
        AgyCredential::Adc
    } else {
        AgyCredential::Login
    }
}

/// The same answer from names alone: [`credential_of`] of
/// [`agent_process_env`] over `inherited`, `names` (each with the placeholder
/// value `set`: a resolved value is never empty, so a name stands for a
/// value), agy, `rules` and `fixed`. Nothing is resolved or read here:
/// `inherited` is the caller's snapshot of the daemon's variables.
pub fn credential_by_names(
    inherited: &[(OsString, OsString)],
    names: &[String],
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> AgyCredential {
    let given = AgentEnv::new(
        names
            .iter()
            .map(|name| (name.clone(), Secret::new("set")))
            .collect(),
    );
    credential_of(&agent_process_env(
        inherited.iter().cloned(),
        &given,
        AgentProgram::Agy,
        rules,
        fixed,
    ))
}

/// Runs turns by spawning the agy CLI at `bin`, always with agy's own folder
/// and a log of its own. `Debug` prints the version and the names of the fixed
/// variables, never a value or a path.
pub struct AgyHarness {
    /// The file to run.
    pub bin: PathBuf,
    /// The version its check read; none when it was not read.
    pub version: Option<semver::Version>,
    /// The sign-in rules of every agent program, for the agent's environment.
    pub rules: Arc<SignInRules>,
    /// The variables its binding fixes, set over the agent's own.
    pub fixed_env: Vec<(String, String)>,
    /// The model a run gets when its request names none.
    pub default_model: Option<String>,
    /// agy's folders in the daemon's home.
    pub folders: AgyFolders,
    /// How long a run may take to begin its first step.
    pub first_step: Duration,
    /// Where each run records whether it runs on a key.
    pub key_use: AgyKeyUse,
}

impl std::fmt::Debug for AgyHarness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgyHarness")
            .field("version", &self.version)
            .field("fixed_env", &names_of(&self.fixed_env))
            .finish_non_exhaustive()
    }
}

impl AgyHarness {
    /// For tests: no rules, no fixed variables, no default model, the
    /// 2-minute limit, a key note of its own.
    pub fn new(bin: PathBuf, folders: AgyFolders) -> AgyHarness {
        AgyHarness {
            bin,
            version: None,
            rules: Arc::new(SignInRules::default()),
            fixed_env: Vec::new(),
            default_model: None,
            folders,
            first_step: FIRST_STEP_WITHIN,
            key_use: AgyKeyUse::default(),
        }
    }

    /// The harness of what a check found (`run`), in `folders`, writing
    /// `key_use` as each run builds its environment.
    pub fn from_run(run: &ProgramRun, folders: AgyFolders, key_use: AgyKeyUse) -> AgyHarness {
        AgyHarness {
            bin: run.file.clone(),
            version: run.version.clone(),
            rules: Arc::clone(&run.rules),
            fixed_env: run.fixed_env.clone(),
            default_model: run.default_model.clone(),
            folders,
            first_step: FIRST_STEP_WITHIN,
            key_use,
        }
    }

    /// `run_turn` with `snapshot` as the daemon's environment (`run_turn`
    /// reads the process's once and calls this). The run has agy's own folder
    /// (`--gemini_dir`) and a log of its own (`--log-file`), its prompt as one
    /// line on stdin, and the limit on its first step.
    ///
    /// # Errors
    /// [`HarnessError::ProgramUnavailable`] for a turn in a place agy does not
    /// run in; [`HarnessError::Failed`] with [`FOLDER_GONE`] when agy's kept
    /// folder is gone, or [`FOLDER_UNMADE`] when its folder or log cannot be
    /// made; and, as the runner says,
    /// [`HarnessError::MissingCwd`] and [`HarnessError::Spawn`].
    pub async fn run_turn_from(
        &self,
        req: TurnRequest,
        snapshot: Vec<(OsString, OsString)>,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        if let Some(refused) = place_refusal(AgentProgram::Agy, &req.place) {
            return Err(refused);
        }
        let log = new_log(&self.folders).map_err(|e| unmade(&self.folders, &e))?;
        let (env, on_key) = self.environment(&req.env, snapshot);
        let args = self.turn_args(&req, &log, on_key);
        let mut cmd = process::command(&self.bin, args, &req.cwd);
        // The process gets the very environment the key answer was read from.
        set_sandbox_env(&mut cmd, &env);
        let line = input_line(&req);
        let child = run::spawn(cmd, &req.cwd, WORD).await?;
        let parser = AgyLines::turn().with_first_step(FirstStep {
            within: self.first_step,
            failure: first_step_sentence(&log),
        });
        Ok(events_of(
            child,
            line,
            parser,
            self.sent_model(req.model.as_ref()),
        ))
    }

    /// `run_structured` with `snapshot` as the daemon's environment.
    ///
    /// The run has agy's own folder and a log of its own, as a turn has, and
    /// its schema in a file of its own for the length of this call, which is
    /// removed however the call ends (an answer, a failure, its limit, or the
    /// call dropped). It is read to its end within `req.timeout`, and the
    /// first of its ending events decides how it ended.
    ///
    /// Not shown contained: nothing shows that this run keeps agy's reads
    /// inside `req.cwd`, nor that agy's network, browser and sub-agent tools
    /// are refused in it (see `structured_settings`). So it does not meet
    /// [`StructuredRequest`]'s rule, and no pass may be routed to it while
    /// `programs::polishes(AgentProgram::Agy)` is false.
    ///
    /// # Errors
    /// As `Harness::run_structured`: [`HarnessError::Failed`] with
    /// [`FOLDER_GONE`], [`FOLDER_UNMADE`] or [`SCHEMA_UNWRITTEN`] when agy's
    /// kept folder is gone, or its folder, its log or the schema file cannot
    /// be made; [`HarnessError::Timeout`] past
    /// `req.timeout`; [`HarnessError::NoFirstStep`] when no step began in
    /// time; [`HarnessError::Refused`] or [`HarnessError::Failed`] for an
    /// error result; [`HarnessError::InvalidOutput`] for a result with no
    /// answer; and, as the runner says, [`HarnessError::MissingCwd`] and
    /// [`HarnessError::Spawn`].
    pub async fn run_structured_from(
        &self,
        req: StructuredRequest,
        snapshot: Vec<(OsString, OsString)>,
    ) -> Result<StructuredResult, HarnessError> {
        let log = new_log(&self.folders).map_err(|e| unmade(&self.folders, &e))?;
        // Held to the end of this call, so the file goes however it ends.
        let schema = SchemaFile::write(&self.folders, &req.schema).map_err(|e| {
            tracing::debug!("agy's schema file was not written: {:?}", e.kind());
            HarnessError::Failed(SCHEMA_UNWRITTEN.to_owned())
        })?;
        let (env, on_key) = self.environment(&req.env, snapshot);
        let args = self.structured_args(&req, &log, schema.path(), on_key);
        let mut cmd = process::command(&self.bin, args, &req.cwd);
        set_sandbox_env(&mut cmd, &env);
        let line = message_line(&req.prompt, req.system_prompt_append.as_deref());
        let child = run::spawn(cmd, &req.cwd, WORD).await?;
        let slot = StructuredSlot::default();
        let parser = AgyLines::structured(slot.clone()).with_first_step(FirstStep {
            within: self.first_step,
            failure: NO_FIRST_STEP.to_owned(),
        });
        let events = events_of(child, line, parser, self.sent_model(req.model.as_ref()));
        // Past the limit the stream is dropped, which stops agy's group.
        tokio::time::timeout(req.timeout, structured_end(events, &slot))
            .await
            .map_err(|_| HarnessError::Timeout)?
    }

    /// The environment agy's process is given ([`agent_process_env`] over
    /// `snapshot` and `given`), and whether it runs on a key. The answer is
    /// recorded here, where the environment is built and before the spawn,
    /// never at the run's end: a long run begun before a key was added must
    /// not overwrite a newer answer.
    fn environment(
        &self,
        given: &AgentEnv,
        snapshot: Vec<(OsString, OsString)>,
    ) -> (Vec<(OsString, OsString)>, bool) {
        let env = agent_process_env(
            snapshot,
            given,
            AgentProgram::Agy,
            &self.rules,
            &self.fixed_env,
        );
        let on_key = runs_on_key(&env);
        self.key_use.record(on_key);
        (env, on_key)
    }

    /// The command line of a turn: agy's folder, this run's log, the stream
    /// format both ways, the permission bypass, the settings, the model, and
    /// the conversation to resume. Never `-p` (the prompt is on stdin) and
    /// never an effort level (agy has none).
    fn turn_args(&self, req: &TurnRequest, log: &Path, on_key: bool) -> Vec<String> {
        let settings = if on_key {
            json!({"artifactReviewPolicy": "always-proceed", "modelProvider": "gemini"})
        } else {
            json!({"artifactReviewPolicy": "always-proceed"})
        };
        let mut args = self.run_head(log);
        args.extend([
            "--dangerously-skip-permissions".to_owned(),
            "--settings".to_owned(),
            settings.to_string(),
        ]);
        args.extend(self.model_args(req.model.as_ref()));
        if let Some(id) = &req.resume_session_id {
            args.extend(["--conversation".to_owned(), id.clone()]);
        }
        args
    }

    /// The command line of a structured run: a turn's without the permission
    /// bypass, the schema file's path before the settings, the polish
    /// settings, and the model. Never `-p`, never a conversation (each run is
    /// a new one) and never an effort level.
    fn structured_args(
        &self,
        req: &StructuredRequest,
        log: &Path,
        schema: &Path,
        on_key: bool,
    ) -> Vec<String> {
        let mut args = self.run_head(log);
        args.extend([
            "--json-schema".to_owned(),
            schema.to_string_lossy().into_owned(),
            "--settings".to_owned(),
            structured_settings(on_key).to_string(),
        ]);
        args.extend(self.model_args(req.model.as_ref()));
        args
    }

    /// What every run's command line begins with: agy's own folder, this
    /// run's log, and the stream format both ways.
    fn run_head(&self, log: &Path) -> Vec<String> {
        vec![
            "--gemini_dir".to_owned(),
            self.folders.home.to_string_lossy().into_owned(),
            "--log-file".to_owned(),
            log.to_string_lossy().into_owned(),
            "--input-format".to_owned(),
            "stream-json".to_owned(),
            "--output-format".to_owned(),
            "stream-json".to_owned(),
        ]
    }

    /// `--model` and the request's model, else the default one; nothing when
    /// neither is set.
    fn model_args(&self, model: Option<&String>) -> Vec<String> {
        self.sent_model(model)
            .map(|model| vec!["--model".to_owned(), model])
            .unwrap_or_default()
    }

    /// The model a run asking for `model` is given (`--model`): that one,
    /// else agy's default, else none.
    fn sent_model(&self, model: Option<&String>) -> Option<String> {
        model.or(self.default_model.as_ref()).cloned()
    }
}

/// What a structured run (a polish pass) is given for that run alone
/// (`--settings`): no agent mode, an action that would ask refused at once,
/// and a deny list, which wins over every allow, of four entries: writing a
/// file, running a command, MCP and `execute_url`; and, as a turn's,
/// `modelProvider` when agy runs on a key.
///
/// The entries name kinds of tool, not tools, and real runs showed only a
/// file write and a command refused by them. Nothing here keeps a read
/// inside the working folder, and agy's network, browser and sub-agent tools
/// are not shown refused, so this run must stay unused while
/// `programs::polishes(AgentProgram::Agy)` is false.
fn structured_settings(on_key: bool) -> serde_json::Value {
    let mut settings = json!({
        "agentMode": "",
        "toolPermission": "request-review",
        "permissions": {
            "deny": ["write_file(*)", "command(*)", "mcp(*)", "execute_url(*)"]
        }
    });
    if on_key {
        settings["modelProvider"] = json!("gemini");
    }
    settings
}

/// How a structured run's events end it, read to the stream's end; the first
/// ending event decides. A result without an error is the answer its parser
/// left in `slot`, with the run's usage, or [`HarnessError::InvalidOutput`]
/// when there is none; an error result is [`HarnessError::Refused`] after a
/// refusal, else [`HarnessError::Failed`], with its text; the first step's
/// limit is [`HarnessError::NoFirstStep`]; another failure is
/// [`HarnessError::Failed`]; and a stream with none of these failed too.
async fn structured_end(
    mut events: BoxStream<'static, HarnessEvent>,
    slot: &StructuredSlot,
) -> Result<StructuredResult, HarnessError> {
    let mut usage = None;
    let mut refused = false;
    let mut end = None;
    while let Some(event) = events.next().await {
        if end.is_some() {
            continue;
        }
        match event {
            HarnessEvent::Usage(read) => usage = Some(read),
            HarnessEvent::Refusal(_) => refused = true,
            HarnessEvent::TurnCompleted {
                is_error: false, ..
            } => {
                let answer = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                end = Some(
                    answer
                        .map(|value| StructuredResult { value, usage })
                        .ok_or_else(|| HarnessError::InvalidOutput(NO_ANSWER.to_owned())),
                );
            }
            HarnessEvent::TurnCompleted {
                is_error: true,
                result_text,
                ..
            } => {
                let text = result_text.unwrap_or_default();
                end = Some(Err(if refused {
                    HarnessError::Refused(text)
                } else {
                    HarnessError::Failed(text)
                }));
            }
            HarnessEvent::Failed { message } => {
                end = Some(Err(if message == NO_FIRST_STEP {
                    HarnessError::NoFirstStep
                } else {
                    HarnessError::Failed(message)
                }));
            }
            _ => {}
        }
    }
    end.unwrap_or_else(|| Err(HarnessError::Failed(NO_RESULT.to_owned())))
}

/// A run's events, from `child` given `line` on stdin and read by `parser`,
/// given `sent` (`--model`), if any: its stdout and its stderr are read for
/// agy's refusal of that very model, which a failure before the run began
/// and before any result then says ([`with_model_refusal`]).
fn events_of(
    child: tokio::process::Child,
    line: String,
    parser: AgyLines,
    sent: Option<String>,
) -> BoxStream<'static, HarnessEvent> {
    let refused = RefusedModel::default();
    let pass = parser.is_pass();
    let parser = parser.with_model(sent.clone());
    let shape = RunShape {
        explain: |_| None,
        stop_grace: STOP_GRACE,
        stderr: Some(Box::new(ModelRefusalReader::new(sent, refused.clone()))),
        keep: None,
    };
    with_model_refusal(
        run::turn_events_shaped(child, line, parser, WORD, shape),
        refused,
        pass,
    )
}

/// The one line of stdin: the user's message as agy's stream-json input reads
/// it. The system prompt's append opens only a conversation's first message.
fn input_line(req: &TurnRequest) -> String {
    let append = req
        .system_prompt_append
        .as_deref()
        .filter(|_| req.resume_session_id.is_none());
    message_line(&req.prompt, append)
}

/// One message as agy's stream-json input reads it: `append` (when it is not
/// empty), a blank line and `prompt`, else `prompt` alone.
fn message_line(prompt: &str, append: Option<&str>) -> String {
    let content = match append {
        Some(append) if !append.is_empty() => format!("{append}\n\n{prompt}"),
        _ => prompt.to_owned(),
    };
    format!(
        "{}\n",
        json!({"event": "user", "message": {"content": content}})
    )
}

/// What the chat says when a run began no step in time. It names the run's own
/// log, on the runtime where agy ran; the daemon's log never has the path.
fn first_step_sentence(log: &Path) -> String {
    format!(
        "agy did not start the turn within 2 minutes. Its log is {} on this runtime.",
        log.display()
    )
}

#[async_trait]
impl Harness for AgyHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        self.run_turn_from(req, std::env::vars_os().collect()).await
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        self.run_structured_from(req, std::env::vars_os().collect())
            .await
    }
}

/// Where a turn would run that agy does not run in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Away {
    /// A container of the container engine.
    Container,
    /// Around a sandbox tool's process.
    Sandbox(SandboxKind),
}

/// `program`'s sentence for `away`: the container's, or the sandbox kind's.
pub(crate) fn away_sentence(program: AgentProgram, away: Away) -> String {
    match away {
        Away::Container => program_unsupported(program),
        Away::Sandbox(kind) => sandbox_program_unsupported(kind, program),
    }
}

/// `None` on the host; else the refusal of a place `program` does not run in,
/// with `away_sentence`.
pub fn place_refusal(program: AgentProgram, place: &TurnPlace) -> Option<HarnessError> {
    let away = match place {
        TurnPlace::Host => return None,
        TurnPlace::Container(_) => Away::Container,
        TurnPlace::Sandboxed(run) => Away::Sandbox(run.agent.kind),
    };
    Some(HarnessError::ProgramUnavailable {
        program,
        sentence: away_sentence(program, away),
    })
}

/// The failure of a run whose folder or log was not ready: [`FOLDER_GONE`]
/// when agy's kept folder is gone, else [`FOLDER_UNMADE`].
fn unmade(folders: &AgyFolders, e: &io::Error) -> HarnessError {
    tracing::debug!("agy's own folder was not made: {:?}", e.kind());
    if folders.kept && !is_real_dir(&folders.home) {
        HarnessError::Failed(FOLDER_GONE.to_owned())
    } else {
        HarnessError::Failed(FOLDER_UNMADE.to_owned())
    }
}

/// Whether `path` is a folder, never a link.
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.is_dir())
}

/// agy's own folder, ready for a run: the home's own is made (0700); a kept
/// one ([`AgyFolders::kept`]) is only checked, never made.
fn ready_home(folders: &AgyFolders) -> io::Result<()> {
    if !folders.kept {
        return ensure_private_real_dir(&folders.home);
    }
    if is_real_dir(&folders.home) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "agy's kept folder is not there",
        ))
    }
}

/// Makes agy's `home` (unless it is a kept one, only checked) and `logs`
/// folders (0700), removes the oldest logs so that one fewer than
/// [`LOGS_KEPT`] remain, and names this run's:
/// `<logs>/<UTC start as 20261129T120000Z>-<8 hex>.log`.
pub(crate) fn new_log(folders: &AgyFolders) -> io::Result<PathBuf> {
    ready_home(folders)?;
    ensure_private_real_dir(&folders.logs)?;
    log_in(&folders.logs, LOGS_KEPT)
}

/// [`new_log`] for a plan run: in [`AgyFolders::plan_logs`] (0700 too), with
/// one fewer than [`PLAN_LOGS_KEPT`] left, so the turns' logs stay as they are.
pub(crate) fn new_plan_log(folders: &AgyFolders) -> io::Result<PathBuf> {
    ready_home(folders)?;
    ensure_private_real_dir(&folders.logs)?;
    let plan_logs = folders.plan_logs();
    ensure_private_real_dir(&plan_logs)?;
    log_in(&plan_logs, PLAN_LOGS_KEPT)
}

/// Removes the oldest logs of `logs` so that one fewer than `kept` remain,
/// and names a new one there.
fn log_in(logs: &Path, kept: usize) -> io::Result<PathBuf> {
    remove_old_logs(logs, kept)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let name = format!(
        "{}-{}.log",
        chrono::Utc::now().format("%Y%m%dT%H%M%SZ"),
        id.chars().take(8).collect::<String>()
    );
    Ok(logs.join(name))
}

/// Removes the oldest of the files of `logs` that have a log's name until
/// `kept - 1` remain. Nothing else in the folder is touched. A removal
/// that fails is logged by its error's kind alone.
fn remove_old_logs(logs: &Path, kept: usize) -> io::Result<()> {
    let mut names: Vec<String> = std::fs::read_dir(logs)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_log_name(name))
        .collect();
    names.sort_unstable();
    let excess = names.len().saturating_sub(kept.saturating_sub(1));
    for name in names.into_iter().take(excess) {
        if let Err(e) = std::fs::remove_file(logs.join(&name)) {
            tracing::debug!("an old agy log was not removed: {:?}", e.kind());
        }
    }
    Ok(())
}

/// Whether `name` is a log's name: eight digits, `T`, six digits, `Z`, `-`,
/// eight lowercase hex digits and `.log`.
fn is_log_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".log") else {
        return false;
    };
    let Some((time, id)) = stem.split_once('-') else {
        return false;
    };
    let digits = |text: &str, len: usize| {
        text.len() == len && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let time_ok = time.split_once('T').is_some_and(|(date, clock)| {
        digits(date, 8)
            && clock
                .strip_suffix('Z')
                .is_some_and(|clock| digits(clock, 6))
    });
    time_ok
        && id.len() == 8
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_protocol::secrets::ProgramSignIn;

    fn os(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    /// agy's rule, as its embedded manifest has it.
    fn agy_rules() -> SignInRules {
        SignInRules::new(vec![ProgramSignIn {
            program: AgentProgram::Agy,
            variables: vec![
                "AGY_ADC_AUTH".to_owned(),
                "GEMINI_API_KEY".to_owned(),
                "GOOGLE_GEMINI_BASE_URL".to_owned(),
            ],
            folder: None,
        }])
        .unwrap()
    }

    fn fixed() -> Vec<(String, String)> {
        vec![("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())]
    }

    #[test]
    fn runs_on_key_reads_a_key_with_a_value() {
        assert!(runs_on_key(&os(&[("GEMINI_API_KEY", "x")])));
        assert!(!runs_on_key(&os(&[("GEMINI_API_KEY", "")])));
        assert!(!runs_on_key(&[]));
        // Another variable of agy's rule is no key.
        assert!(!runs_on_key(&os(&[("GOOGLE_GEMINI_BASE_URL", "x")])));

        let cell = AgyKeyUse::default();
        assert_eq!(cell.on_key(), None);
        let other = cell.clone();
        assert!(other.record(true), "a first value is a change");
        assert_eq!(cell.on_key(), Some(true), "a clone is the same cell");
        assert!(!cell.record(true), "the same value is no change");
        assert!(cell.record(false), "another value is a change");
        assert_eq!(other.on_key(), Some(false));
    }

    #[test]
    fn a_hold_changes_only_when_on_a_key_does() {
        let cell = AgyKeyUse::default();
        assert!(
            !cell.record_for_holds(false),
            "not known is the login to a hold"
        );
        assert_eq!(cell.on_key(), Some(false), "the login is written");
        assert!(!cell.record_for_holds(false));
        assert!(cell.record_for_holds(true), "the login to a key");
        assert!(!cell.record_for_holds(true));
        assert!(cell.record_for_holds(false), "a key to the login");

        let fresh = AgyKeyUse::default();
        assert!(fresh.record_for_holds(true), "not known to a key");
    }

    #[test]
    fn credential_of_reads_a_key_then_cloud_credentials_then_the_login() {
        assert_eq!(
            credential_of(&os(&[("PATH", "/usr/bin")])),
            AgyCredential::Login
        );
        assert_eq!(
            credential_of(&os(&[("AGY_ADC_AUTH", "true")])),
            AgyCredential::Adc
        );
        assert_eq!(
            credential_of(&os(&[
                ("AGY_ADC_AUTH", "true"),
                ("GEMINI_API_KEY", "made-up-key")
            ])),
            AgyCredential::Key
        );
        assert_eq!(
            credential_of(&os(&[("AGY_ADC_AUTH", "false")])),
            AgyCredential::Adc,
            "any value but an empty one"
        );
        assert_eq!(
            credential_of(&os(&[("GEMINI_API_KEY", ""), ("AGY_ADC_AUTH", "")])),
            AgyCredential::Login
        );
    }

    #[test]
    fn credential_by_names_is_the_adapters_answer() {
        let rules = agy_rules();
        let names = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let inherited = os(&[("PATH", "/usr/bin"), ("AGY_ADC_AUTH", "true")]);
        assert_eq!(
            credential_by_names(&inherited, &[], &rules, &fixed()),
            AgyCredential::Adc
        );
        assert_eq!(
            credential_by_names(
                &os(&[("PATH", "/usr/bin")]),
                &names(&["AGY_ADC_AUTH"]),
                &rules,
                &fixed()
            ),
            AgyCredential::Adc
        );
        // A variable agy's rule assigns drops the inherited ones.
        assert_eq!(
            credential_by_names(
                &inherited,
                &names(&["GOOGLE_GEMINI_BASE_URL"]),
                &rules,
                &fixed()
            ),
            AgyCredential::Login
        );
        assert_eq!(
            credential_by_names(&inherited, &names(&["GEMINI_API_KEY"]), &rules, &fixed()),
            AgyCredential::Key
        );
        // A key the daemon inherits counts, and a variable agy's rule assigns
        // drops it too.
        let inherited_key = os(&[
            ("PATH", "/usr/bin"),
            ("GEMINI_API_KEY", "made-up-inherited-key"),
        ]);
        assert_eq!(
            credential_by_names(&inherited_key, &[], &rules, &fixed()),
            AgyCredential::Key
        );
        assert_eq!(
            credential_by_names(
                &inherited_key,
                &names(&["GOOGLE_GEMINI_BASE_URL"]),
                &rules,
                &fixed()
            ),
            AgyCredential::Login
        );
        // Another program's variable never reaches agy.
        let codex = SignInRules::new(vec![ProgramSignIn {
            program: AgentProgram::Codex,
            variables: vec!["GEMINI_API_KEY".to_owned()],
            folder: None,
        }])
        .unwrap_or_else(|e| panic!("Codex's rule: {e}"));
        assert_eq!(
            credential_by_names(
                &os(&[("PATH", "/usr/bin")]),
                &names(&["GEMINI_API_KEY"]),
                &codex,
                &fixed()
            ),
            AgyCredential::Login,
            "Codex's variable"
        );
    }

    #[test]
    fn each_place_away_has_its_sentence() {
        assert_eq!(
            away_sentence(AgentProgram::Agy, Away::Container),
            "agy does not run in a container yet. Choose Claude Code, or a worktree."
        );
        for kind in SandboxKind::ALL {
            assert_eq!(
                away_sentence(AgentProgram::Agy, Away::Sandbox(kind)),
                format!(
                    "{} does not run agy here yet. Choose Claude Code, or no sandbox.",
                    kind.label()
                )
            );
        }
        assert!(place_refusal(AgentProgram::Agy, &TurnPlace::Host).is_none());
    }

    #[test]
    fn agy_folders_debug_prints_no_path() {
        let folders = AgyFolders::of(&Paths {
            home: PathBuf::from("/path/to/home"),
        });
        let text = format!("{folders:?}");
        assert!(!text.contains("/path/to/home"), "{text}");
    }

    #[test]
    fn a_schema_file_is_private_and_goes_with_its_guard() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let folders = AgyFolders::of(&Paths {
            home: dir.path().to_path_buf(),
        });
        let schema = json!({"type": "object", "required": ["title"]});
        let file = SchemaFile::write(&folders, &schema).unwrap();
        let path = file.path().to_path_buf();
        assert!(path.is_file(), "no schema file was written");
        assert_eq!(path.parent(), Some(folders.schemas.as_path()));
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("json"));
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&folders.schemas), 0o700);
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written, schema);
        drop(file);
        assert!(!path.exists(), "the file outlived its guard");
    }

    #[test]
    fn agy_harness_debug_prints_no_path() {
        let folders = AgyFolders::of(&Paths {
            home: PathBuf::from("/path/to/home"),
        });
        let mut harness = AgyHarness::new(PathBuf::from("/path/to/agy"), folders);
        harness.fixed_env = vec![("AGY_FIXED".to_owned(), "fixed-value-3d9a".to_owned())];
        let text = format!("{harness:?}");
        assert!(!text.contains("/path/to"), "{text}");
        assert!(text.contains("AGY_FIXED"), "{text}");
        assert!(!text.contains("fixed-value-3d9a"), "{text}");
    }
}
