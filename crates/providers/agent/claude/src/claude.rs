//! Harness that drives the `claude` CLI as a child process.
//!
//! It holds what is Claude Code's own: its command lines (a turn's, one for
//! each mode, and a structured run's), the parser of its lines and what a
//! refused option means. The process itself (starting it, reading it, the
//! tail of its stderr, ending it) is [`helmsmith_agent_run::run`]'s.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use futures::stream::BoxStream;
use futures::StreamExt;
use helmsmith_agent_run::run::{self, RunParser, RunShape};
use helmsmith_agent_run::structured::parse_cli_result;
use helmsmith_contracts::agent::{
    names_of, CliLaunch, CliLog, CliLogRequest, CliRequest, CliSession, Harness, HarnessError,
    HarnessEvent, ProgramBinding, ProgramRun, StructuredRequest, StructuredResult, TurnCopies,
    TurnPacks, TurnPlace, TurnRequest, STDERR_TAIL,
};
use helmsmith_contracts::agent::{ContainerRun, PackMount};
use helmsmith_contracts::isolation::container::{self, turn_args, ContainerNames};
use helmsmith_contracts::isolation::guard::{guarded, ContainerGuard};
use helmsmith_contracts::isolation::SandboxRun;
use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_kernel::child_env::{
    agent_process_env, colliding_name, container_env, set_agent_env_from, set_engine_env_with,
    set_sandbox_env,
};
use helmsmith_kernel::process;
use helmsmith_protocol::agent::{is_model_name, AgentProgram, Effort, TurnMode};
use helmsmith_protocol::secrets::{ProgramSignIn, SignInRules, CLAUDE_CODE_SIGN_IN};
use serde_json::Value;
use tokio::process::{Child, Command};

use super::claude_cards::{Cards, TurnFacts};
use super::claude_parser::{parse_value, ParseError};
use super::plugin_data;

/// Claude Code's sign-in rule alone, from the built constant: what
/// [`ClaudeCodeHarness::new`] is given, for the tests that make a harness by
/// hand. The daemon never calls `new`: it builds every harness through
/// [`ClaudeCodeHarness::from_run`], with the manifests' rules.
fn claude_code_rules() -> Arc<SignInRules> {
    static RULES: OnceLock<Arc<SignInRules>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            Arc::new(
                SignInRules::new(vec![ProgramSignIn::from_rule(
                    AgentProgram::ClaudeCode,
                    &CLAUDE_CODE_SIGN_IN,
                )])
                .expect("one rule shares no name with itself"),
            )
        })
        .clone()
}

/// What the runner's messages and log lines call Claude Code
/// (`claude exited with …`).
const WORD: &str = "claude";

/// Claude Code's lines, each parsed once: its events through
/// [`parse_value`], then its part events through the turn's [`Cards`]. One
/// per spawn; its end adds nothing.
pub struct ClaudeLines {
    cards: Cards,
}

impl ClaudeLines {
    pub fn new(facts: TurnFacts) -> ClaudeLines {
        ClaudeLines {
            cards: Cards::new(facts),
        }
    }
}

impl RunParser for ClaudeLines {
    fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String> {
        let v: Value = serde_json::from_str(line).map_err(|e| ParseError::from(e).to_string())?;
        let mut events = parse_value(&v);
        events.extend(self.cards.line(&v));
        Ok(events)
    }

    fn end(&mut self) -> Vec<HarnessEvent> {
        Vec::new()
    }
}

/// Runs turns by spawning the Claude Code CLI at `bin`. `Debug` prints the
/// names of the fixed variables, never a value.
#[derive(Clone)]
pub struct ClaudeCodeHarness {
    /// The file to run.
    pub bin: PathBuf,
    /// The version its check read; none when it was not read.
    pub version: Option<semver::Version>,
    /// The sign-in rules of every agent program, for the agent's environment.
    pub rules: Arc<SignInRules>,
    /// The variables its binding fixes, set over the agent's own.
    pub fixed_env: Vec<(String, String)>,
}

impl std::fmt::Debug for ClaudeCodeHarness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeCodeHarness")
            .field("bin", &self.bin)
            .field("version", &self.version)
            .field("rules", &self.rules)
            .field("fixed_env", &names_of(&self.fixed_env))
            .finish()
    }
}

impl ClaudeCodeHarness {
    /// `bin`, no version read, Claude Code's built rule alone, no fixed
    /// variables: for tests that make a harness by hand. The daemon builds
    /// through [`from_run`](Self::from_run) and the manifests' rules.
    pub fn new(bin: PathBuf) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            bin,
            version: None,
            rules: claude_code_rules(),
            fixed_env: Vec::new(),
        }
    }

    /// `bin: run.file`, `version: run.version`, `rules: run.rules`,
    /// `fixed_env: run.fixed_env`.
    pub fn from_run(run: &ProgramRun) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            bin: run.file.clone(),
            version: run.version.clone(),
            rules: Arc::clone(&run.rules),
            fixed_env: run.fixed_env.clone(),
        }
    }
}

impl ClaudeCodeHarness {
    /// For a container: the binding's rules and fixed variables. The file is
    /// the word `claude`, which the engine runs inside the image: no file of
    /// this computer, and no version read.
    pub fn for_binding(binding: &ProgramBinding) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            bin: PathBuf::from(WORD),
            version: None,
            rules: Arc::clone(&binding.rules),
            fixed_env: binding.fixed_env.clone(),
        }
    }
}

/// The model of a request as the command line may carry it: only one that is
/// a model name ([`is_model_name`]). A stored model can be any text, so one
/// that is not is left out, as if the request had none, and logged by its
/// kind alone, never its value.
fn model_for_line(model: &Option<String>) -> Option<&str> {
    let model = model.as_deref()?;
    if is_model_name(model) {
        return Some(model);
    }
    tracing::warn!("a model that is not a model name was left out of claude's command line");
    None
}

/// `--model` and `--effort`, as the command line has them.
fn model_and_effort(model: &Option<String>, effort: Option<Effort>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(m) = model_for_line(model) {
        args.extend(["--model".to_owned(), m.to_owned()]);
    }
    if let Some(effort) = effort {
        args.extend(["--effort".to_owned(), effort.word().to_owned()]);
    }
    args
}

/// An Ask turn's permissions, in place of the bypass: the three read-only
/// tools alone, every other call denied at once without asking, no MCP
/// server, and none of the user's own settings.
const ASK_LINE: [&str; 9] = [
    "--tools",
    "Read,Grep,Glob",
    "--permission-mode",
    "dontAsk",
    "--permission-prompts",
    "none",
    "--strict-mcp-config",
    "--setting-sources",
    "project,local",
];

/// A Plan turn's permissions, in place of the bypass: the program's own plan
/// mode, nothing asked, no MCP server, and none of the user's own settings.
const PLAN_LINE: [&str; 7] = [
    "--permission-mode",
    "plan",
    "--permission-prompts",
    "none",
    "--strict-mcp-config",
    "--setting-sources",
    "project,local",
];

/// The command line of a turn. `-p` is a flag: the prompt itself is written
/// to claude's stdin, so a prompt starting with `-` is never read as an
/// option and its size is not bounded by the argv limit. Its permissions
/// follow the turn's mode: an Agent turn bypasses them and keeps the user's
/// settings and MCP servers; an Ask turn has [`ASK_LINE`] and a Plan turn
/// [`PLAN_LINE`]. After the model and the effort come the other folders of
/// the turn's set, each with `--add-dir`, then the file of their deny rules
/// with `--settings`: the rules themselves are never on the line.
fn build_args(req: &TurnRequest) -> Vec<String> {
    build_args_with(req, false)
}

/// [`build_args`], with one `--plugin-dir` for each of the turn's pack
/// folders, in order, right before `--append-system-prompt`, when
/// `plugin_dir` (the program is known to take it).
fn build_args_with(req: &TurnRequest, plugin_dir: bool) -> Vec<String> {
    let mut args = turn_head(req.mode);
    args.extend(line_tail(&LineTail {
        resume: req.resume_session_id.as_deref(),
        model: &req.model,
        effort: req.effort,
        copies: &req.copies,
        packs: &req.packs,
        plugin_dir,
        mode: req.mode,
        system_prompt_append: req.system_prompt_append.as_deref(),
    }));
    args
}

/// The head of a turn's line: `-p`, the stream's options, and the mode's permissions.
fn turn_head(mode: TurnMode) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let permissions: &[&str] = match mode {
        TurnMode::Agent => &["--dangerously-skip-permissions"],
        TurnMode::Plan => &PLAN_LINE,
        TurnMode::Ask => &ASK_LINE,
    };
    args.extend(permissions.iter().map(|s| (*s).to_owned()));
    args
}

/// What a turn's line and a CLI's share after their heads.
struct LineTail<'a> {
    resume: Option<&'a str>,
    model: &'a Option<String>,
    effort: Option<Effort>,
    copies: &'a TurnCopies,
    packs: &'a TurnPacks,
    plugin_dir: bool,
    mode: TurnMode,
    system_prompt_append: Option<&'a str>,
}

/// The session, the model and the effort, the other folders and their settings file, the
/// packs, and the appended prompt, in that order.
fn line_tail(tail: &LineTail<'_>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(id) = tail.resume {
        args.extend(["--resume".into(), id.to_owned()]);
    }
    args.extend(model_and_effort(tail.model, tail.effort));
    for folder in &tail.copies.add_dirs {
        args.extend([
            "--add-dir".to_owned(),
            folder.to_string_lossy().into_owned(),
        ]);
    }
    match &tail.copies.settings_file {
        Some(file) => {
            args.extend(["--settings".to_owned(), file.to_string_lossy().into_owned()]);
        }
        // An Ask or a Plan turn runs no hook: a pack's hooks are code, and
        // those turns promise to change nothing. With a file, the file says
        // so ([`write_turn_settings`]): the line holds one `--settings`.
        None if tail.mode != TurnMode::Agent => {
            args.extend(["--settings".to_owned(), HOOKS_OFF_SETTINGS.to_owned()]);
        }
        None => {}
    }
    if tail.plugin_dir {
        for folder in &tail.packs.plugin_dirs {
            args.extend([
                "--plugin-dir".to_owned(),
                folder.to_string_lossy().into_owned(),
            ]);
        }
    }
    if let Some(s) = tail.system_prompt_append {
        args.extend(["--append-system-prompt".into(), s.to_owned()]);
    }
    args
}

/// The interactive line of an agent's CLI: a turn's without its head (no `-p`, no stream,
/// and none of a mode's permissions: Claude Code asks, as it does for a person), so the
/// person's settings, hooks and MCP servers are kept. `--resume` for the agent's session, or
/// `--session-id` for a new one named up front, then what a turn has after its head.
fn cli_line(req: &CliRequest, plugin_dir: bool) -> Vec<String> {
    let (resume, mut args) = match &req.session {
        CliSession::Resume(id) => (Some(id.as_str()), Vec::new()),
        CliSession::New(id) => (None, vec!["--session-id".to_owned(), id.clone()]),
    };
    args.extend(line_tail(&LineTail {
        resume,
        model: &req.model,
        effort: req.effort,
        copies: &req.copies,
        packs: &req.packs,
        plugin_dir,
        mode: TurnMode::Agent,
        system_prompt_append: req.system_prompt_append.as_deref(),
    }));
    args
}

/// The oldest Claude Code a turn gives `--thinking-display summarized`: the
/// oldest version known to take it.
pub const MIN_THINKING_DISPLAY_VERSION: semver::Version = semver::Version::new(2, 1, 341);

/// The settings an Ask or a Plan turn with no settings file is given inline.
const HOOKS_OFF_SETTINGS: &str = r#"{"disableAllHooks":true}"#;

/// The oldest Claude Code a turn gives `--plugin-dir`: the oldest version
/// seen to load a pack that way.
pub const MIN_PLUGIN_DIR_VERSION: semver::Version = semver::Version::new(2, 1, 348);

/// The oldest Claude Code a turn gives `CLAUDE_CODE_ENABLE_TODO_TOOLS=1`: the
/// oldest version known to have its to-do tools.
pub const MIN_TODO_TOOLS_VERSION: semver::Version = semver::Version::new(2, 1, 341);

/// What a turn gives Claude Code beyond its command line
/// ([`ClaudeCodeHarness::turn_options`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TurnOptions {
    /// `--thinking-display summarized`: the thinking's text is written.
    pub thinking_display: bool,
    /// `CLAUDE_CODE_ENABLE_TODO_TOOLS=1`: the to-do tools are offered.
    pub todo_tools: bool,
    /// `--plugin-dir` for each of the turn's skill packs.
    pub plugin_dir: bool,
}

impl ClaudeCodeHarness {
    /// What a turn in `mode` at `place` gets: on the host, each option whose
    /// floor `self.version` is at or above, the to-do tools for an Agent or a
    /// Plan turn only (an Ask turn's tools are `ASK_LINE`'s three); in a
    /// container, `--plugin-dir` alone when its image's program is at or
    /// above that floor ([`container_takes_packs`]); nothing in any sandbox
    /// (a Strands Box turn does not know the version its program runs at),
    /// or when the version is unknown. An older program could refuse an
    /// option it does not know, and fail every turn.
    pub fn turn_options(&self, place: &TurnPlace, mode: TurnMode) -> TurnOptions {
        let TurnPlace::Host = place else {
            return TurnOptions {
                plugin_dir: matches!(place, TurnPlace::Container(run) if container_takes_packs(run)),
                ..TurnOptions::default()
            };
        };
        let at_least = |floor: &semver::Version| self.version.as_ref().is_some_and(|v| v >= floor);
        TurnOptions {
            thinking_display: at_least(&MIN_THINKING_DISPLAY_VERSION),
            todo_tools: mode != TurnMode::Ask && at_least(&MIN_TODO_TOOLS_VERSION),
            plugin_dir: at_least(&MIN_PLUGIN_DIR_VERSION),
        }
    }
}

/// Whether a container turn's program takes `--plugin-dir`: its image's
/// Claude Code is known and at or above [`MIN_PLUGIN_DIR_VERSION`].
fn container_takes_packs(run: &ContainerRun) -> bool {
    run.image_claude
        .as_ref()
        .is_some_and(|version| *version >= MIN_PLUGIN_DIR_VERSION)
}

/// [`build_args_with`]`(req, options.plugin_dir)`, then
/// `--thinking-display summarized` when `options.thinking_display`.
fn turn_line(req: &TurnRequest, options: TurnOptions) -> Vec<String> {
    let mut args = build_args_with(req, options.plugin_dir);
    if options.thinking_display {
        args.extend(["--thinking-display".to_owned(), "summarized".to_owned()]);
    }
    args
}

/// The configuration folder of a host turn's command: `CLAUDE_CONFIG_DIR`
/// when the command sets it and it is not empty, else `HOME` (when not
/// empty) joined with `.claude`, else `None`. Read from the command's own
/// variables: the command clears its environment and sets each one.
fn config_folder_of(cmd: &Command) -> Option<PathBuf> {
    let vars: Vec<_> = cmd.as_std().get_envs().collect();
    config_folder_in(&vars)
}

/// [`config_folder_of`] over a list of variables: a value `None` is one unset.
fn config_folder_in(vars: &[(&OsStr, Option<&OsStr>)]) -> Option<PathBuf> {
    let set = |name: &str| {
        vars.iter()
            .find(|(key, _)| *key == OsStr::new(name))
            .and_then(|(_, value)| *value)
            .filter(|value| !value.is_empty())
    };
    set("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| Path::new(home).join(".claude")))
}

impl ClaudeCodeHarness {
    /// What a terminal runs for an agent's CLI: this harness's program with [`cli_line`]
    /// (its packs when the program takes `--plugin-dir`), and a turn's environment made over
    /// the terminal's (`req.snapshot`): the agent's sign-in, the binding's fixed variables.
    /// No `-p`'s options: neither the thinking's display nor the to-do tools.
    ///
    /// # Errors
    ///
    /// None yet: the line and the environment are made, not checked.
    pub fn cli_launch(&self, req: CliRequest) -> Result<CliLaunch, HarnessError> {
        let plugin_dir = self
            .turn_options(&TurnPlace::Host, TurnMode::Agent)
            .plugin_dir;
        let args = cli_line(&req, plugin_dir)
            .into_iter()
            .map(OsString::from)
            .collect();
        let env = agent_process_env(
            req.snapshot,
            &req.env,
            AgentProgram::ClaudeCode,
            &self.rules,
            &self.fixed_env,
        );
        let vars: Vec<_> = env
            .iter()
            .map(|(name, value)| (name.as_os_str(), Some(value.as_os_str())))
            .collect();
        let config_dir = config_folder_in(&vars);
        let keep = req
            .copies
            .keep
            .map(|file| file as Arc<dyn std::any::Any + Send + Sync>);
        Ok(CliLaunch {
            file: self.bin.clone(),
            args,
            env,
            config_dir,
            keep,
        })
    }
}

/// What an interactive session's log holds since a CLI's open, read without a harness: a
/// held or missing program does not keep an import waiting. See
/// [`crate::claude_log::read_cli_log`].
///
/// # Errors
///
/// As [`crate::claude_log::read_cli_log`]: a resumed session's log not found, or a log that
/// cannot be read.
pub fn cli_log(req: &CliLogRequest) -> Result<CliLog, HarnessError> {
    crate::claude_log::read_cli_log(req)
}

/// The reader of `req`'s turn, whose command is `cmd`: it knows the turn's
/// mode wherever the turn runs. On the host it also knows the configuration
/// folder `cmd` gives the program ([`config_folder_of`]), and whether its
/// links are made from the set's folder
/// ([`helmsmith_contracts::agent::TurnCopies::links_from_set`]);
/// a container's or a sandbox's folder is its own, which the daemon does not
/// know.
fn reader_of(req: &TurnRequest, cmd: &Command) -> ClaudeLines {
    let (config_dir, links_from_set) = match req.place {
        TurnPlace::Host => (config_folder_of(cmd), req.copies.links_from_set),
        TurnPlace::Container(_) | TurnPlace::Sandboxed(_) => (None, false),
    };
    ClaudeLines::new(TurnFacts {
        config_dir,
        mode: req.mode,
        links_from_set,
    })
}

/// What a structured run is given for that run alone (`--settings`): the
/// program's file tools refuse a read outside the working folder, in every
/// permission mode.
const STRUCTURED_SETTINGS: &str = r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#;

/// The oldest Claude Code that has every option of the structured command
/// line (`--permission-prompts`, 2.1.259). Another roadmap part's
/// minimum-version check for Claude Code is at least this.
pub const MIN_STRUCTURED_VERSION: &str = "2.1.259";

/// The options a structured command line can hold ([`build_structured_args`]),
/// the only names a refusal is matched against ([`refused_option`]).
const STRUCTURED_OPTIONS: [&str; 12] = [
    "--output-format",
    "--json-schema",
    "--restricted",
    "--permission-mode",
    "--permission-prompts",
    "--settings",
    "--no-session-persistence",
    "--strict-mcp-config",
    "--tools",
    "--model",
    "--effort",
    "--append-system-prompt",
];

/// How a refusal of an option begins, as a real run of Claude Code 2.1.332
/// printed it for an option it does not know (exit 1, nothing on stdout):
/// `error: unknown option '--<name>'`.
const UNKNOWN_OPTION: &str = "error: unknown option '";

/// The tools a structured run is given: the adapter's read-only ones.
const STRUCTURED_TOOLS: &str = "Read,Grep,Glob";

/// The command line of a structured run (prompt on stdin, as for turns). It
/// holds the run to [`StructuredRequest`]'s limit: the run reads only inside
/// its working folder, `req.cwd`, the one folder it is given (no
/// `--add-dir`). Three things refuse a read outside it, each on its own, and
/// none of them asks:
///
/// - `--restricted` confines the built-in file tools to the working
///   directories and loads no user, project or local settings file, so
///   neither the owner's settings nor the repository's can add a directory,
///   an allow rule, a hook or a plugin to the run. It refuses the
///   permission bypass, which the run is not given.
/// - `--settings` gives the run [`STRUCTURED_SETTINGS`]: the file tools
///   refuse a read outside the working folder in every permission mode.
/// - `--permission-mode dontAsk` and `--permission-prompts none` deny at
///   once every call that would otherwise ask, and a read outside the
///   working folder is one that asks.
///
/// `--tools` limits only the built-in tools. MCP servers from the user's
/// config or plugins would still load, so `--strict-mcp-config` (with no
/// `--mcp-config`) loads none: a structured run can only use the tools it
/// lists. Agent turns keep them, and their command line ([`build_args`]).
///
/// This is the only command line a structured run is given. A program that
/// refuses one of its options fails the run: nothing is tried in its place,
/// with fewer options, the bypass or another folder. It needs Claude Code
/// [`MIN_STRUCTURED_VERSION`] or later; a program that refuses an option is
/// told older ([`HarnessError::ProgramTooOld`]) only when its version says
/// so, and otherwise lacks that option
/// ([`HarnessError::ProgramLacksOption`]).
fn build_structured_args(req: &StructuredRequest) -> Vec<String> {
    let mut args: Vec<String> = ["-p", "--output-format", "json", "--json-schema"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    args.push(req.schema.to_string());
    args.extend(
        [
            "--restricted",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--settings",
            STRUCTURED_SETTINGS,
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
        ]
        .map(str::to_owned),
    );
    args.push(STRUCTURED_TOOLS.to_owned());
    args.extend(model_and_effort(&req.model, req.effort));
    if let Some(s) = &req.system_prompt_append {
        args.extend(["--append-system-prompt".into(), s.clone()]);
    }
    args
}

/// The option of `args` the program refused as unknown: the first line of
/// `stderr_tail` that begins as the real refusal does ([`UNKNOWN_OPTION`]),
/// with a long option, `--<name>`, up to the closing quote, that is one of
/// `args`' own options ([`STRUCTURED_OPTIONS`]). The name given back is the
/// daemon's own text, never the program's. Asked only of a run that failed
/// with nothing usable on stdout.
fn refused_option(stderr_tail: &str, args: &[String]) -> Option<&'static str> {
    refused_among(stderr_tail, args, &STRUCTURED_OPTIONS)
}

/// The option of `options` and of `args` that the first refusal line of
/// `stderr_tail` names, as [`refused_option`] reads it.
fn refused_among(
    stderr_tail: &str,
    args: &[String],
    options: &[&'static str],
) -> Option<&'static str> {
    stderr_tail.lines().find_map(|line| {
        let rest = line.strip_prefix(UNKNOWN_OPTION)?;
        let (name, _) = rest.split_once('\'')?;
        if !name.starts_with("--") {
            return None;
        }
        options
            .iter()
            .copied()
            .find(|option| *option == name && args.iter().any(|arg| arg == option))
    })
}

/// What a program that refused `option` as unknown is told. An older program
/// and a newer one that dropped the option print the same line: its
/// `version` tells them apart, and one that was not read is not called
/// older. Neither error holds what the program printed.
fn option_refusal(version: Option<&semver::Version>, option: &'static str) -> HarnessError {
    let minimum = semver::Version::parse(MIN_STRUCTURED_VERSION).expect("a version");
    if version.is_some_and(|version| *version < minimum) {
        HarnessError::ProgramTooOld {
            program: "Claude Code",
            needs: MIN_STRUCTURED_VERSION,
            option,
        }
    } else {
        HarnessError::ProgramLacksOption {
            program: "Claude Code",
            option,
        }
    }
}

/// Every long option a turn's line may hold, a host turn's options with
/// them: the daemon's own names.
const TURN_OPTIONS: [&str; 17] = [
    "--output-format",
    "--verbose",
    "--include-partial-messages",
    "--dangerously-skip-permissions",
    "--permission-mode",
    "--permission-prompts",
    "--tools",
    "--strict-mcp-config",
    "--setting-sources",
    "--resume",
    "--model",
    "--effort",
    "--add-dir",
    "--settings",
    "--append-system-prompt",
    "--thinking-display",
    "--plugin-dir",
];

/// As [`refused_option`], against [`TURN_OPTIONS`], read from a failure's
/// message after [`STDERR_TAIL`]: a message with no stderr tail holds
/// nothing the program printed.
fn refused_turn_option(failure: &str, args: &[String]) -> Option<&'static str> {
    let (_, tail) = failure.split_once(STDERR_TAIL)?;
    refused_among(tail, args, &TURN_OPTIONS)
}

/// A turn's `events`, with a failure whose stderr tail holds the program's
/// refusal of one of the turn's own options (`args`, [`refused_turn_option`])
/// said in the daemon's words: an [`HarnessEvent::OptionRefused`], then the
/// failure whose message is [`option_refusal`]'s. Every other event passes as
/// it was. Nothing runs again, in this mode or another.
fn said_by_the_daemon(
    events: BoxStream<'static, HarnessEvent>,
    args: Vec<String>,
    version: Option<semver::Version>,
) -> BoxStream<'static, HarnessEvent> {
    events
        .flat_map(move |event| {
            let refused = match &event {
                HarnessEvent::Failed { message } => refused_turn_option(message, &args),
                _ => None,
            };
            let said = match refused {
                Some(option) => vec![
                    HarnessEvent::OptionRefused,
                    HarnessEvent::Failed {
                        message: option_refusal(version.as_ref(), option).to_string(),
                    },
                ],
                None => vec![event],
            };
            futures::stream::iter(said)
        })
        .boxed()
}

impl ClaudeCodeHarness {
    /// claude with `args` in `cwd`, as the runner starts every program
    /// ([`process::command`]: its stdio piped, killed when dropped, leading a
    /// process group of its own), and given the agent's
    /// environment `env` under the sign-in rules, with the binding's fixed
    /// variables set over it: no plugin secret, and only the sign-in `env`
    /// assigns when it assigns one. The daemon's environment is read once,
    /// here (see [`Self::command_from`]).
    fn command(&self, args: Vec<String>, cwd: &Path, env: &AgentEnv) -> Command {
        self.command_from(args, cwd, env, std::env::vars_os())
    }

    /// [`Self::command`] from `snapshot`, the daemon's environment as read
    /// by the caller (see [`set_agent_env_from`]).
    fn command_from(
        &self,
        args: Vec<String>,
        cwd: &Path,
        env: &AgentEnv,
        snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Command {
        let mut cmd = process::command(&self.bin, args, cwd);
        set_agent_env_from(
            &mut cmd,
            snapshot,
            env,
            AgentProgram::ClaudeCode,
            &self.rules,
            &self.fixed_env,
        );
        cmd
    }

    /// The engine's command for a `Container` turn: `docker` with
    /// [`turn_args`], in `req.cwd`. When its image's program takes packs
    /// ([`container_takes_packs`]), the turn's packs are mounted and named;
    /// otherwise neither. Its environment is the engine's from
    /// `snapshot` plus the program's variables ([`container_env`]); the
    /// arguments name those and never hold a value.
    ///
    /// The floor beneath the service's own refusal: a variable that is one
    /// the engine's command is given (`HOME`, `PATH`, `DOCKER_HOST`, ...) is
    /// refused here, since its value would replace the engine's own.
    fn container_command_from(
        &self,
        req: &TurnRequest,
        place: &ContainerRun,
        snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Result<Command, HarnessError> {
        let env = container_env(
            &req.env,
            AgentProgram::ClaudeCode,
            &self.rules,
            &self.fixed_env,
        );
        if let Some(name) = colliding_name(&env) {
            return Err(HarnessError::Failed(format!(
                "the container's environment may not set {name}: the container engine's command needs it"
            )));
        }
        debug_assert!(
            env.names().iter().all(|name| !name.contains('=')),
            "a variable's name holds `=`, which `-e NAME` cannot carry"
        );
        let plugin_dir = container_takes_packs(place);
        let mounts: &[PackMount] = if plugin_dir { &req.packs.mounts } else { &[] };
        let args = turn_args(
            &place.labels,
            place.limits,
            &place.image,
            env.names(),
            mounts,
            WORD,
            &build_args_with(req, plugin_dir),
        );
        let snapshot: Vec<_> = snapshot.into_iter().collect();
        let mut cmd = process::command(&place.file, args, &req.cwd);
        set_engine_env_with(&mut cmd, &snapshot, env.values());
        Ok(cmd)
    }

    /// The process of a `Sandboxed` turn: what the adapter builds around
    /// this program's arguments, with this harness's file given as the
    /// program's own, and its environment exactly the adapter's (the
    /// daemon's reaches it not at all). Also the folder it runs in.
    fn sandboxed_command(&self, req: &TurnRequest, place: &SandboxRun) -> (Command, PathBuf) {
        let spawn = place
            .adapter
            .turn_command(place, &self.bin, build_args(req));
        let mut cmd = process::command(&spawn.file, spawn.args, &spawn.cwd);
        set_sandbox_env(&mut cmd, &spawn.env);
        (cmd, spawn.cwd)
    }

    /// Starts [`Self::command`] ([`run::spawn`]: a folder that is not there
    /// is `MissingCwd`). The command, which holds the values of `env`, is
    /// dropped before this returns.
    async fn spawn(
        &self,
        args: Vec<String>,
        cwd: &Path,
        env: &AgentEnv,
    ) -> Result<Child, HarnessError> {
        run::spawn(self.command(args, cwd, env), cwd, WORD).await
    }
}

#[async_trait]
impl Harness for ClaudeCodeHarness {
    async fn run_turn(
        &self,
        mut req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        // The program's own arguments, wherever it runs: an option it refuses
        // is read against them, in each of the three places.
        let version = self.version.clone();
        if let TurnPlace::Container(place) = &req.place {
            let args = build_args_with(&req, container_takes_packs(place));
            let cmd = self.container_command_from(&req, place, std::env::vars_os())?;
            let lines = reader_of(&req, &cmd);
            let name = ContainerNames::of(place.labels.agent).turn;
            // After the daemon's start sweep (it would remove this container),
            // and after the removal of a container of this name given up a
            // moment ago (the engine refuses a name still in use).
            place.in_flight.before_start(&name).await;
            let child = run::spawn(cmd, &req.cwd, WORD).await?;
            // After the spawn: a start that failed made no container.
            let guard = ContainerGuard::arm(&place.in_flight, &place.file, &name, place.remove);
            let events =
                run::turn_events_with(child, req.prompt, lines, WORD, container::exit_sentence);
            return Ok(guarded(said_by_the_daemon(events, args, version), guard));
        }
        if let TurnPlace::Sandboxed(place) = &req.place {
            let args = build_args(&req);
            let (cmd, cwd) = self.sandboxed_command(&req, place);
            let lines = reader_of(&req, &cmd);
            let child = run::spawn(cmd, &cwd, WORD).await?;
            let shape = RunShape {
                explain: place.adapter.exit_sentence(),
                stop_grace: place.adapter.stop().grace,
                stderr: Some(place.adapter.stderr_sorter(place)),
                keep: None,
            };
            let events = run::turn_events_shaped(child, req.prompt, lines, WORD, shape);
            return Ok(said_by_the_daemon(events, args, version));
        }
        // On the host: the options its version allows, and the configuration
        // folder its command gives the program. An option refused is read
        // against the line the turn ran with, its options included.
        let options = self.turn_options(&req.place, req.mode);
        let line = turn_line(&req, options);
        let mut cmd = self.command(line.clone(), &req.cwd, &req.env);
        if options.todo_tools {
            cmd.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1");
        }
        let lines = reader_of(&req, &cmd);
        // The turn's settings file stays until the program has been reaped,
        // and a turn given packs watches its configuration folder until then
        // ([`plugin_data`]).
        let file = req.copies.keep.take();
        let watch = line
            .iter()
            .any(|arg| arg == "--plugin-dir")
            .then(|| config_folder_of(&cmd))
            .flatten()
            .map(|config| plugin_data::watch(&config, &req.packs.names));
        let keep = match (file, watch) {
            (None, None) => None,
            (file, watch) => Some(Box::new((file, watch)) as Box<dyn Send + Sync>),
        };
        let child = run::spawn(cmd, &req.cwd, WORD).await?;
        let events = run::turn_events(child, req.prompt, lines, WORD, keep);
        Ok(said_by_the_daemon(events, line, version))
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        let args = build_structured_args(&req);
        let child = self.spawn(args.clone(), &req.cwd, &req.env).await?;
        let ended = run::run_to_end(child, req.prompt.clone(), req.timeout, WORD).await?;
        let status = ended.status;

        let result = parse_cli_result(&ended.stdout);
        if status.success() || result.is_ok() {
            return result;
        }
        if let Err(HarnessError::Failed(_) | HarnessError::Refused(_)) = &result {
            return result;
        }
        // Non-zero exit and nothing usable on stdout.
        let tail = ended.tail().await;
        if let Some(option) = refused_option(&tail, &args) {
            // It refused the command line before the run started.
            return Err(option_refusal(self.version.as_ref(), option));
        }
        let mut message = format!("{WORD} exited with {status}");
        if !tail.is_empty() {
            message.push_str(&format!("{STDERR_TAIL}{tail}"));
        }
        Err(HarnessError::Failed(message))
    }

    async fn cli_launch(&self, req: CliRequest) -> Result<CliLaunch, HarnessError> {
        ClaudeCodeHarness::cli_launch(self, req)
    }

    async fn cli_log(&self, req: CliLogRequest) -> Result<CliLog, HarnessError> {
        tokio::task::spawn_blocking(move || cli_log(&req))
            .await
            .map_err(|_| HarnessError::Failed("the CLI's log was not read".into()))?
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use helmsmith_contracts::agent::TurnCopies;
    use helmsmith_protocol::sandbox::SandboxKind;
    use semver::Version;

    use super::*;

    fn structured(model: Option<&str>) -> StructuredRequest {
        StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            schema: serde_json::json!({"type": "object"}),
            model: model.map(str::to_owned),
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        }
    }

    fn turn(resume: Option<&str>, model: Option<&str>, append: Option<&str>) -> TurnRequest {
        TurnRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            resume_session_id: resume.map(str::to_owned),
            model: model.map(str::to_owned),
            effort: None,
            system_prompt_append: append.map(str::to_owned),
            env: AgentEnv::default(),
            place: TurnPlace::Host,
            mode: TurnMode::Agent,
            copies: TurnCopies::default(),
            packs: helmsmith_contracts::agent::TurnPacks::default(),
        }
    }

    /// A structured request as the polish passes make it.
    fn polish_like(model: Option<&str>, append: Option<&str>) -> StructuredRequest {
        let mut req = structured(model);
        req.system_prompt_append = append.map(str::to_owned);
        req
    }

    #[test]
    fn an_effort_follows_the_model_and_is_none_by_default() {
        let mut t = turn(None, Some("opus"), None);
        t.effort = Some(Effort::High);
        assert_eq!(build_args(&t)[6..], ["--model", "opus", "--effort", "high"]);
        let mut s = polish_like(Some("haiku"), None);
        s.effort = Some(Effort::Xhigh);
        let args = build_structured_args(&s);
        assert_eq!(
            args[args.len() - 4..],
            ["--model", "haiku", "--effort", "xhigh"]
        );
        assert!(STRUCTURED_OPTIONS.contains(&"--effort"));
    }

    #[test]
    fn a_model_that_is_not_a_model_name_reaches_no_command_line() {
        for stored in ["-p rm", "opus plan", "--dangerously", "", "a\nb"] {
            let mut t = turn(Some("s-1"), Some(stored), Some("be brief"));
            t.effort = Some(Effort::Low);
            assert_eq!(
                build_args(&t)[6..],
                [
                    "--resume",
                    "s-1",
                    "--effort",
                    "low",
                    "--append-system-prompt",
                    "be brief"
                ],
                "a turn"
            );
            let mut s = polish_like(Some(stored), Some("terse"));
            s.effort = Some(Effort::Low);
            let args = build_structured_args(&s);
            assert_eq!(
                args[args.len() - 4..],
                ["--effort", "low", "--append-system-prompt", "terse"],
                "a structured run"
            );
            assert!(!args.iter().any(|a| a == "--model"));
        }
        // A real model name still goes through.
        assert!(build_args(&turn(None, Some("claude-opus-4-1[1m]"), None))
            .contains(&"claude-opus-4-1[1m]".to_owned()));
    }

    #[test]
    fn a_harness_made_from_a_run_is_given_its_file_version_rules_and_fixed_variables() {
        let rules = Arc::new(
            SignInRules::new(vec![ProgramSignIn::from_rule(
                AgentProgram::ClaudeCode,
                &CLAUDE_CODE_SIGN_IN,
            )])
            .unwrap(),
        );
        let run = ProgramRun {
            program: AgentProgram::ClaudeCode,
            file: PathBuf::from("/path/to/claude"),
            version: Some(semver::Version::new(2, 1, 332)),
            fixed_env: vec![("A1_FIXED".into(), "on".into())],
            default_model: None,
            rules: Arc::clone(&rules),
        };
        let made = ClaudeCodeHarness::from_run(&run);
        assert_eq!(
            (made.bin, made.version, made.fixed_env),
            (run.file, run.version, run.fixed_env)
        );
        assert!(Arc::ptr_eq(&made.rules, &rules));
        let plain = ClaudeCodeHarness::new(PathBuf::from("/path/to/claude"));
        assert_eq!((plain.version, plain.fixed_env), (None, vec![]));
        assert!(
            plain.rules.rule(AgentProgram::ClaudeCode).is_some()
                && plain.rules.rule(AgentProgram::Codex).is_none()
        );
    }

    #[test]
    fn a_turn_s_command_line_is_what_it_was() {
        let plain = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions",
        ];
        assert_eq!(build_args(&turn(None, None, None)), plain);
        let mut full = plain.to_vec();
        full.extend([
            "--resume",
            "s-1",
            "--model",
            "opus",
            "--append-system-prompt",
            "be brief",
        ]);
        assert_eq!(
            build_args(&turn(Some("s-1"), Some("opus"), Some("be brief"))),
            full
        );
    }

    /// `turn(resume, model, None)` in `mode`.
    fn turn_in(mode: TurnMode, resume: Option<&str>, model: Option<&str>) -> TurnRequest {
        TurnRequest {
            mode,
            ..turn(resume, model, None)
        }
    }

    #[test]
    fn each_mode_s_command_line_is_what_it_was() {
        let start = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ];
        let plan = [
            "--permission-mode",
            "plan",
            "--permission-prompts",
            "none",
            "--strict-mcp-config",
            "--setting-sources",
            "project,local",
        ];
        let ask = [
            "--tools",
            "Read,Grep,Glob",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--strict-mcp-config",
            "--setting-sources",
            "project,local",
        ];
        let end = ["--resume", "s-1", "--model", "opus", "--effort", "high"];
        let hooks_off = ["--settings", r#"{"disableAllHooks":true}"#];
        for (mode, line) in [(TurnMode::Plan, &plan[..]), (TurnMode::Ask, &ask[..])] {
            let plain: Vec<&str> = start
                .iter()
                .chain(line)
                .chain(&hooks_off)
                .copied()
                .collect();
            assert_eq!(build_args(&turn_in(mode, None, None)), plain, "{mode:?}");
            let mut req = turn_in(mode, Some("s-1"), Some("opus"));
            req.effort = Some(Effort::High);
            let full: Vec<&str> = start
                .iter()
                .chain(line)
                .chain(&end)
                .chain(&hooks_off)
                .copied()
                .collect();
            let args = build_args(&req);
            assert_eq!(args, full, "{mode:?}");
            assert!(
                !args
                    .iter()
                    .any(|arg| arg == "--dangerously-skip-permissions"),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn only_a_turn_s_own_option_refused_as_unknown_is_read() {
        let ask = build_args(&turn_in(TurnMode::Ask, None, None));
        let agent = build_args(&turn(None, None, None));
        let refused = "claude exited with exit status: 1; stderr: error: unknown option '--tools'";
        assert_eq!(refused_turn_option(refused, &ask), Some("--tools"));
        // Agent's line holds no `--tools`.
        assert_eq!(refused_turn_option(refused, &agent), None);
        // Not an option of any turn's line.
        let other =
            "claude exited with exit status: 1; stderr: error: unknown option '--frobnicate'";
        assert_eq!(refused_turn_option(other, &ask), None);
        // No stderr tail in the message: nothing the program printed.
        assert_eq!(
            refused_turn_option("error: unknown option '--tools'", &ask),
            None
        );
        // Every option a turn's line can hold, in each mode, is one the match
        // knows, a host turn's options with them.
        let host = TurnOptions {
            thinking_display: true,
            todo_tools: true,
            plugin_dir: true,
        };
        for mode in TurnMode::ALL {
            let mut req = turn_in(mode, Some("s-1"), Some("opus"));
            req.effort = Some(Effort::Max);
            req.system_prompt_append = Some("be brief".into());
            for arg in build_args(&req).into_iter().chain(turn_line(&req, host)) {
                if arg.starts_with("--") {
                    assert!(TURN_OPTIONS.contains(&arg.as_str()), "{mode:?}: {arg}");
                }
            }
        }
    }

    #[test]
    fn a_host_turn_s_refused_thinking_display_is_its_own_option() {
        let host = TurnOptions {
            thinking_display: true,
            todo_tools: true,
            plugin_dir: true,
        };
        let line = turn_line(&turn(None, None, None), host);
        let refused = "claude exited with exit status: 1; stderr: \
            error: unknown option '--thinking-display'";
        assert_eq!(
            refused_turn_option(refused, &line),
            Some("--thinking-display")
        );
        // A line without it: not this turn's option.
        let plain = turn_line(&turn(None, None, None), TurnOptions::default());
        assert_eq!(refused_turn_option(refused, &plain), None);
    }

    #[test]
    fn a_turn_names_each_other_folder_then_its_settings_file() {
        let mut req = turn(None, None, Some("brief"));
        req.copies = TurnCopies {
            add_dirs: vec![PathBuf::from("/w/shop-api"), PathBuf::from("/w/shop-meta")],
            deny: vec!["Bash(rm -rf*)".to_owned()],
            settings_file: Some(PathBuf::from("/run/turn-settings/a.json")),
            links_from_set: true,
            ..TurnCopies::default()
        };
        let args = build_args(&req);
        let at = args.iter().position(|a| a == "--add-dir").unwrap();
        assert_eq!(
            &args[at..at + 6],
            [
                "--add-dir",
                "/w/shop-api",
                "--add-dir",
                "/w/shop-meta",
                "--settings",
                "/run/turn-settings/a.json"
            ]
        );
        // The append stays last; no rule's text is on the line.
        assert_eq!(args[args.len() - 2], "--append-system-prompt");
        assert!(!args.iter().any(|a| a.contains("rm -rf")));
    }

    #[test]
    fn a_turn_with_no_other_folder_and_no_rule_is_what_it_was() {
        let req = turn(Some("s1"), Some("opus"), Some("brief"));
        assert_eq!(req.copies, TurnCopies::default());
        assert_eq!(
            build_args(&req),
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--dangerously-skip-permissions",
                "--resume",
                "s1",
                "--model",
                "opus",
                "--append-system-prompt",
                "brief",
            ]
        );
    }

    #[test]
    fn a_refused_add_dir_or_settings_is_the_turn_s_own_option() {
        let mut req = turn(None, None, None);
        req.copies.add_dirs = vec![PathBuf::from("/w/shop-api")];
        req.copies.settings_file = Some(PathBuf::from("/run/turn-settings/a.json"));
        let args = build_args(&req);
        for option in ["--add-dir", "--settings"] {
            let failure =
                format!("claude exited with 1{STDERR_TAIL}error: unknown option '{option}'");
            assert_eq!(refused_turn_option(&failure, &args), Some(option));
        }
    }

    #[test]
    fn turn_copies_print_counts_only() {
        let copies = TurnCopies {
            add_dirs: vec![PathBuf::from("/w/shop-api")],
            deny: vec!["Read(//w/shop-api/secret.txt)".to_owned()],
            settings_file: Some(PathBuf::from("/run/turn-settings/a.json")),
            links_from_set: true,
            ..TurnCopies::default()
        };
        let printed = format!("{copies:?}");
        for word in ["shop-api", "secret", "turn-settings", "/w"] {
            assert!(!printed.contains(word), "{printed}");
        }
    }

    #[test]
    fn a_structured_command_line_is_what_it_was() {
        let schema = serde_json::json!({"type": "object"}).to_string();
        let plain = [
            "-p",
            "--output-format",
            "json",
            "--json-schema",
            schema.as_str(),
            "--restricted",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--settings",
            r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#,
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "Read,Grep,Glob",
        ];
        assert_eq!(build_structured_args(&polish_like(None, None)), plain);
        let mut full = plain.to_vec();
        full.extend(["--model", "haiku", "--append-system-prompt", "terse"]);
        assert_eq!(
            build_structured_args(&polish_like(Some("haiku"), Some("terse"))),
            full
        );
    }

    #[test]
    fn only_the_recorded_refusal_of_one_of_its_own_options_is_an_unknown_option() {
        let args = build_structured_args(&structured(None));
        for (tail, option) in [
            ("error: unknown option '--restricted'", "--restricted"),
            (
                "a warning\nerror: unknown option '--permission-prompts'",
                "--permission-prompts",
            ),
            (
                "error: unknown option '--strict-mcp-config' (Did you mean --mcp-config?)",
                "--strict-mcp-config",
            ),
        ] {
            assert_eq!(refused_option(tail, &args), Some(option), "{tail}");
        }
        for tail in [
            "",
            "error: the service is busy",
            "error: option '--model <model>' argument missing",
            // Another form, another case, not at the line's start.
            "Error: Unknown option: --permission-prompts",
            "Error: unknown option '--restricted'",
            " error: unknown option '--restricted'",
            "warning: error: unknown option '--restricted'",
            // Not a long option, or no closing quote.
            "error: unknown option '-p'",
            "error: unknown option '--restricted",
            // Not an option of this command line.
            "error: unknown option '--add-dir'",
            "error: unknown option '--model'",
            "error: unknown option '--restricted-more'",
        ] {
            assert_eq!(refused_option(tail, &args), None, "{tail}");
        }
        // `--model` is one when the command line holds it.
        let with_model = build_structured_args(&structured(Some("haiku")));
        assert_eq!(
            refused_option("error: unknown option '--model'", &with_model),
            Some("--model")
        );
        // Every option the command line can hold is one the match knows.
        let mut full = structured(Some("haiku"));
        full.system_prompt_append = Some("terse".into());
        for arg in build_structured_args(&full) {
            if arg.starts_with("--") {
                assert!(STRUCTURED_OPTIONS.contains(&arg.as_str()), "{arg}");
            }
        }
    }

    #[test]
    fn claude_is_given_the_agent_s_environment() {
        use std::ffi::OsStr;

        use helmsmith_contracts::secret::Secret;

        // The real path, through `std::env::vars_os()`. It changes nothing
        // and looks only at the names it chose: `PATH`, which cargo runs
        // every test with, and its own. What the builder drops is proved
        // below with a snapshot of the test's own.
        let harness = ClaudeCodeHarness::new(PathBuf::from("claude"));
        // Made up.
        let given = AgentEnv::new(vec![(
            "A1_CLAUDE_COMMAND_VAR".into(),
            Secret::new("given-5ecret"),
        )]);
        let cmd = harness.command(vec!["-p".into()], Path::new("."), &given);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |name: &str| envs.get(OsStr::new(name)).copied();
        // Cleared, then built: an inherited variable is one of the
        // command's own entries, and nothing is removed by name.
        assert!(
            envs.contains_key(OsStr::new("PATH")),
            "the daemon's PATH is not among the command's own variables"
        );
        assert!(
            envs.values().all(Option::is_some),
            "nothing is removed by name"
        );
        assert_eq!(
            val("A1_CLAUDE_COMMAND_VAR"),
            Some(Some(OsStr::new("given-5ecret")))
        );
        // A value goes into the environment only, never onto the command line.
        assert!(cmd.as_std().get_args().all(|arg| arg != "given-5ecret"));
    }

    #[test]
    fn claude_is_given_claude_code_s_sign_in_rule() {
        use std::collections::HashMap;
        use std::ffi::{OsStr, OsString};

        use helmsmith_contracts::secret::Secret;

        // A daemon's environment of the test's own (every value made up):
        // the process's environment is neither read nor changed. A turn and
        // a structured run build their commands alike, through `command`.
        let daemon: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
            ("HELMSMITH_SECRET_X__TOKEN", "plugin-5ecret"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let harness = ClaudeCodeHarness::new(PathBuf::from("claude"));
        let given = AgentEnv::new(vec![(
            "CLAUDE_CODE_OAUTH_TOKEN".into(),
            Secret::new("assigned-5ecret"),
        )]);
        let cmd = harness.command_from(vec!["-p".into()], Path::new("."), &given, daemon);
        let envs: HashMap<&OsStr, Option<&OsStr>> = cmd.as_std().get_envs().collect();
        // The assigned token, and none of the daemon's sign-in or plugin
        // secret.
        let want: HashMap<&OsStr, Option<&OsStr>> = [
            ("PATH", "/usr/bin"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
            helmsmith_kernel::child_env::NO_MISE_INSTALL_ON_RUN,
        ]
        .into_iter()
        .map(|(k, v)| (OsStr::new(k), Some(OsStr::new(v))))
        .collect();
        assert_eq!(envs, want);
    }

    /// A CLI request with every field set, its values made up.
    fn cli_request() -> CliRequest {
        CliRequest {
            program: AgentProgram::ClaudeCode,
            cwd: PathBuf::from("/path/to/a"),
            session: CliSession::Resume("s-1".into()),
            model: Some("opus".into()),
            effort: Some(Effort::High),
            system_prompt_append: Some("terse".into()),
            env: AgentEnv::default(),
            snapshot: Vec::new(),
            copies: TurnCopies {
                add_dirs: vec![PathBuf::from("/path/to/b")],
                deny: vec!["Read(./.env)".into()],
                settings_file: Some(PathBuf::from("/path/to/s.json")),
                links_from_set: true,
                keep: None,
            },
            packs: helmsmith_contracts::agent::TurnPacks {
                plugin_dirs: vec![PathBuf::from("/path/to/p")],
                names: vec!["p".into()],
                mounts: Vec::new(),
            },
        }
    }

    #[test]
    fn a_cli_line_is_a_turn_s_without_its_head() {
        assert_eq!(
            cli_line(&cli_request(), true),
            [
                "--resume",
                "s-1",
                "--model",
                "opus",
                "--effort",
                "high",
                "--add-dir",
                "/path/to/b",
                "--settings",
                "/path/to/s.json",
                "--plugin-dir",
                "/path/to/p",
                "--append-system-prompt",
                "terse"
            ]
        );
        // A new session is named up front.
        let new = CliRequest {
            session: CliSession::New("0b6c-new".into()),
            ..cli_request()
        };
        assert_eq!(cli_line(&new, false)[..2], ["--session-id", "0b6c-new"]);
    }

    #[test]
    fn a_cli_line_never_holds_a_turn_s_options() {
        let line = cli_line(&cli_request(), true);
        for option in [
            "-p",
            "--output-format",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions",
            "--permission-mode",
            "--permission-prompts",
            "--tools",
            "--strict-mcp-config",
            "--setting-sources",
            "--thinking-display",
        ] {
            assert!(!line.iter().any(|arg| arg == option), "{option}");
        }
    }

    #[test]
    fn a_cli_line_leaves_out_a_model_that_is_not_a_model_name() {
        let req = CliRequest {
            model: Some("opus; rm -rf".into()),
            ..cli_request()
        };
        let line = cli_line(&req, false);
        assert!(!line.iter().any(|arg| arg == "--model"), "{line:?}");
        assert!(line.iter().any(|arg| arg == "--effort"));
    }

    #[test]
    fn a_cli_launch_has_the_turn_s_environment() {
        let mut harness = ClaudeCodeHarness::new(PathBuf::from("/path/to/claude"));
        harness.rules = Arc::new(
            SignInRules::new(vec![
                ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN),
                ProgramSignIn {
                    program: AgentProgram::Agy,
                    variables: vec!["GEMINI_API_KEY".into()],
                    folder: None,
                },
            ])
            .unwrap(),
        );
        harness.fixed_env = vec![("CLAUDE_FIXED".into(), "fixed".into())];
        let assigned = CliRequest {
            env: given(&[
                ("CLAUDE_CONFIG_DIR", "/path/to/scratch/config"),
                ("GEMINI_API_KEY", "other-5ecret"),
            ]),
            snapshot: os(&[
                ("PATH", "/usr/bin:/bin"),
                ("HOME", "/path/to/scratch/home"),
                ("CLAUDE_CONFIG_DIR", "/path/to/inherited"),
            ]),
            ..cli_request()
        };
        let launch = harness.cli_launch(assigned).unwrap();
        assert_eq!(launch.file, PathBuf::from("/path/to/claude"));
        let env: std::collections::HashMap<_, _> = launch.env.iter().cloned().collect();
        let val = |name: &str| env.get(&OsString::from(name)).cloned();
        assert_eq!(
            val("CLAUDE_CONFIG_DIR"),
            Some("/path/to/scratch/config".into())
        );
        assert_eq!(val("CLAUDE_FIXED"), Some("fixed".into()));
        assert_eq!(val("GEMINI_API_KEY"), None, "another program's sign-in");
        assert_eq!(
            launch.config_dir,
            Some(PathBuf::from("/path/to/scratch/config"))
        );
        // With no configuration folder set, the scratch home's.
        let home_only = CliRequest {
            snapshot: os(&[("HOME", "/path/to/scratch/home")]),
            ..cli_request()
        };
        let launch = ClaudeCodeHarness::new(PathBuf::from("claude"))
            .cli_launch(home_only)
            .unwrap();
        assert_eq!(
            launch.config_dir,
            Some(PathBuf::from("/path/to/scratch/home/.claude"))
        );
        assert!(launch.args.iter().all(|arg| arg != "-p"));
    }

    #[test]
    fn a_cli_request_s_debug_prints_no_value() {
        let req = CliRequest {
            cwd: PathBuf::from("/path/to/secret"),
            system_prompt_append: Some("sk-test-0123456789".into()),
            env: given(&[("CLAUDE_CODE_OAUTH_TOKEN", "sk-test-0123456789")]),
            snapshot: os(&[("HOME", "/path/to/secret")]),
            ..cli_request()
        };
        let launch = ClaudeCodeHarness::new(PathBuf::from("/path/to/secret"))
            .cli_launch(req.clone())
            .unwrap();
        for printed in [format!("{req:?}"), format!("{launch:?}")] {
            assert!(!printed.contains("sk-test-0123456789"), "{printed}");
            assert!(!printed.contains("/path/to/secret"), "{printed}");
        }
    }

    fn claude_rules() -> SignInRules {
        SignInRules::new(vec![ProgramSignIn::from_rule(
            AgentProgram::ClaudeCode,
            &CLAUDE_CODE_SIGN_IN,
        )])
        .unwrap()
    }

    fn container_run() -> helmsmith_contracts::agent::ContainerRun {
        helmsmith_contracts::agent::ContainerRun {
            file: PathBuf::from("/path/to/docker"),
            image: "helmsmith-agent:1".into(),
            labels: helmsmith_contracts::isolation::container::Labels {
                home: "0123456789abcdef".into(),
                agent: "1a2b3c4d-5e6f-4a8b-9c0d-112233445566".parse().unwrap(),
            },
            limits: helmsmith_contracts::isolation::container::Limits {
                memory_mb: 4096,
                cpus: 2.0,
            },
            in_flight: helmsmith_contracts::isolation::container::InFlight::default(),
            remove: remove_nothing,
            // The built image's today.
            image_claude: Some(Version::new(2, 1, 337)),
        }
    }

    /// These tests build commands and start no container: nothing to remove.
    fn remove_nothing(_file: PathBuf, _name: String) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    fn given(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|&(k, v)| (k.to_owned(), helmsmith_contracts::secret::Secret::new(v)))
                .collect(),
        )
    }

    fn os(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|&(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    /// The command's own variables, sorted: what the process is given.
    fn explicit_env(cmd: &Command) -> Vec<(String, String)> {
        let mut vars: Vec<_> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
            })
            .collect();
        vars.sort();
        vars
    }

    #[test]
    fn a_container_turn_s_command_is_the_engine_s_with_names_only() {
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: Vec::new(),
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let req = TurnRequest {
            env: given(&[("CLAUDE_CODE_OAUTH_TOKEN", "sa-given-5d2a")]),
            place: TurnPlace::Container(container_run()),
            ..turn(None, None, None)
        };
        let snapshot = [
            ("PATH", "/usr/bin"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"),
            ("DOCKER_PASSWORD", "leak-1"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "host-token"),
        ];
        let run = container_run();
        let cmd = harness
            .container_command_from(&req, &run, os(&snapshot))
            .unwrap();
        assert_eq!(cmd.as_std().get_program(), "/path/to/docker");
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            turn_args(
                &run.labels,
                run.limits,
                &run.image,
                &[
                    "CLAUDE_CODE_OAUTH_TOKEN".into(),
                    "MISE_NOT_FOUND_AUTO_INSTALL".into()
                ],
                &[],
                "claude",
                &build_args(&req)
            )
        );
        assert!(args
            .iter()
            .all(|a| !a.contains("sa-given-5d2a") && !a.contains("host-token")));
        let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect()
        };
        assert_eq!(
            explicit_env(&cmd),
            pairs(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "sa-given-5d2a"),
                ("DOCKER_HOST", "unix:///path/to/docker.sock"),
                ("MISE_NOT_FOUND_AUTO_INSTALL", "false"),
                ("PATH", "/usr/bin")
            ])
        );
        assert_eq!(cmd.as_std().get_current_dir(), Some(Path::new(".")));
    }

    #[test]
    fn a_container_turn_carries_the_mode_s_line() {
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: Vec::new(),
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let req = TurnRequest {
            place: TurnPlace::Container(container_run()),
            ..turn_in(TurnMode::Plan, None, None)
        };
        let cmd = harness
            .container_command_from(&req, &container_run(), os(&[("PATH", "/usr/bin")]))
            .unwrap();
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--permission-mode", "plan"]),
            "{args:?}"
        );
        assert!(
            !args.iter().any(|a| a == "--dangerously-skip-permissions"),
            "{args:?}"
        );
    }

    #[test]
    fn a_container_never_overrides_the_engine_s_own_variables() {
        for name in ["HOME", "DOCKER_HOST", "PATH"] {
            let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
                program: AgentProgram::ClaudeCode,
                fixed_env: vec![(name.to_owned(), "fixed-5ecret-value".to_owned())],
                default_model: None,
                rules: Arc::new(claude_rules()),
            });
            let req = TurnRequest {
                place: TurnPlace::Container(container_run()),
                ..turn(None, None, None)
            };
            let refused = harness
                .container_command_from(&req, &container_run(), os(&[("PATH", "/usr/bin")]))
                .unwrap_err();
            assert!(matches!(refused, HarnessError::Failed(_)), "{name}");
            assert!(!refused.to_string().contains("fixed-5ecret-value"));
        }
        // A given variable of the same kind is refused alike.
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: Vec::new(),
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let req = TurnRequest {
            env: given(&[("DOCKER_HOST", "tcp://other.invalid:2375")]),
            place: TurnPlace::Container(container_run()),
            ..turn(None, None, None)
        };
        let refused = harness
            .container_command_from(&req, &container_run(), os(&[]))
            .unwrap_err();
        assert!(!refused.to_string().contains("other.invalid"));
    }

    #[test]
    fn a_harness_prints_the_names_of_its_fixed_variables_and_never_a_value() {
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: vec![("SA_FIXED_NAME".to_owned(), "fixed-5ecret-value".to_owned())],
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let text = format!("{harness:?}");
        assert!(text.contains("SA_FIXED_NAME"), "{text}");
        assert!(!text.contains("fixed-5ecret-value"), "{text}");
    }

    #[test]
    fn a_container_run_prints_the_agent_and_the_limits_only() {
        let text = format!("{:?}", TurnPlace::Container(container_run()));
        assert!(text.contains("1a2b3c4d") && text.contains("4096"), "{text}");
        assert!(
            !text.contains("/path/to/docker") && !text.contains("helmsmith-agent"),
            "{text}"
        );
    }

    /// A harness made by hand that has read `version`.
    fn harness_at(version: Option<Version>) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            version,
            ..ClaudeCodeHarness::new(PathBuf::from("claude"))
        }
    }

    fn container_place() -> TurnPlace {
        TurnPlace::Container(container_run())
    }

    /// A sandboxed turn's place of `kind`, its run built as `sandbox_place`
    /// builds it: `made_with: None`.
    fn sandbox_place(kind: SandboxKind) -> TurnPlace {
        sandbox_place_over(
            kind,
            Arc::new(helmsmith_contracts::isolation::fake::FakeSandbox::new()),
        )
    }

    /// As [`sandbox_place`], over `adapter`.
    fn sandbox_place_over(
        kind: SandboxKind,
        adapter: Arc<helmsmith_contracts::isolation::fake::FakeSandbox>,
    ) -> TurnPlace {
        use helmsmith_contracts::isolation::{SandboxRun, SandboxedAgent};
        use helmsmith_protocol::agent::Isolation;
        use helmsmith_protocol::ids::AgentId;
        use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy};

        let policy = (kind == SandboxKind::StrandsBox).then_some(BoxPolicy::Scoped);
        TurnPlace::Sandboxed(Arc::new(SandboxRun {
            agent: SandboxedAgent {
                id: AgentId::new(),
                kind,
                sandbox: AgentSandbox {
                    provider: kind,
                    policy,
                },
                isolation: Isolation::Worktree,
                program: AgentProgram::ClaudeCode,
                folder: PathBuf::from("/path/to/work"),
                repository: PathBuf::from("/path/to/repository"),
                branch: None,
                tool: PathBuf::from("/path/to/tool"),
                fixed_env: Vec::new(),
                made_with: None,
                others: Vec::new(),
                copy_grants: Vec::new(),
            },
            adapter,
            routes: helmsmith_contracts::isolation::routes::RouteTable::default(),
            env: AgentEnv::default(),
            run_id: OnceLock::new(),
        }))
    }

    /// A command whose own variables are exactly `vars`, as a turn's command
    /// sets each one. It is never started, and the folder is read from what
    /// the command sets alone, so nothing it would inherit needs clearing.
    fn command_with(vars: &[(&str, &str)]) -> Command {
        let mut cmd = Command::new("claude");
        for (name, value) in vars {
            cmd.env(name, value);
        }
        cmd
    }

    #[test]
    fn a_host_turn_of_2_1_341_gets_both_and_an_older_or_unknown_version_neither() {
        let both = TurnOptions {
            thinking_display: true,
            todo_tools: true,
            plugin_dir: false,
        };
        for mode in [TurnMode::Agent, TurnMode::Plan] {
            for (version, want) in [
                (Some(Version::new(2, 1, 341)), both),
                (
                    Some(Version::new(2, 2, 0)),
                    TurnOptions {
                        plugin_dir: true,
                        ..both
                    },
                ),
                (Some(Version::new(2, 1, 340)), TurnOptions::default()),
                (None, TurnOptions::default()),
            ] {
                assert_eq!(
                    harness_at(version.clone()).turn_options(&TurnPlace::Host, mode),
                    want,
                    "{mode:?} {version:?}"
                );
            }
        }
    }

    #[test]
    fn a_container_and_every_sandbox_get_neither() {
        // the box's own turn is tested in `sandbox_seam.rs`; each sandboxed run here is built
        // as `sandbox_place` builds it: `made_with: None`
        let h = harness_at(Some(Version::new(2, 1, 341)));
        for mode in TurnMode::ALL {
            assert_eq!(
                h.turn_options(&container_place(), mode),
                TurnOptions::default(),
                "{mode:?}"
            );
            for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
                assert_eq!(
                    h.turn_options(&sandbox_place(kind), mode),
                    TurnOptions::default(),
                    "{mode:?} {kind:?}"
                );
            }
        }
    }

    #[test]
    fn the_option_ends_the_turn_line_and_the_structured_line_is_unchanged() {
        let both = TurnOptions {
            thinking_display: true,
            todo_tools: true,
            plugin_dir: false,
        };
        let line = turn_line(&turn(None, None, None), both);
        assert_eq!(line[line.len() - 2..], ["--thinking-display", "summarized"]);
        assert_eq!(
            turn_line(&turn(None, None, None), TurnOptions::default()),
            build_args(&turn(None, None, None))
        );
        // the structured line is pinned by `a_structured_command_line_is_what_it_was`
    }

    #[test]
    fn the_configuration_folder_is_read_from_the_command() {
        assert_eq!(
            config_folder_of(&command_with(&[
                ("CLAUDE_CONFIG_DIR", "/config"),
                ("HOME", "/home/user")
            ])),
            Some("/config".into())
        );
        assert_eq!(
            config_folder_of(&command_with(&[
                ("CLAUDE_CONFIG_DIR", ""),
                ("HOME", "/home/user")
            ])),
            Some("/home/user/.claude".into())
        );
        assert_eq!(
            config_folder_of(&command_with(&[("HOME", "/home/user")])),
            Some("/home/user/.claude".into()),
            "no CLAUDE_CONFIG_DIR at all"
        );
        assert_eq!(
            config_folder_of(&command_with(&[("HOME", "")])),
            None,
            "an empty HOME is no folder"
        );
        assert_eq!(config_folder_of(&command_with(&[])), None);
    }

    #[test]
    fn every_place_s_reader_knows_the_mode() {
        // every command here sets a configuration folder: only the host's is the program's
        let cmd = command_with(&[("CLAUDE_CONFIG_DIR", "/config"), ("HOME", "/home/user")]);
        for (where_, place, config_dir) in [
            ("the host", TurnPlace::Host, Some(PathBuf::from("/config"))),
            ("a container", container_place(), None),
            (
                "Docker Sandboxes",
                sandbox_place(SandboxKind::DockerSandboxes),
                None,
            ),
            ("Strands Box", sandbox_place(SandboxKind::StrandsBox), None),
        ] {
            for mode in TurnMode::ALL {
                let req = TurnRequest {
                    place: place.clone(),
                    ..turn_in(mode, None, None)
                };
                let lines = reader_of(&req, &cmd);
                let facts = lines.cards.facts();
                assert_eq!(
                    (facts.mode, facts.config_dir.clone()),
                    (mode, config_dir.clone()),
                    "{where_}"
                );
            }
        }
    }

    #[test]
    fn only_a_host_reader_makes_links_from_the_set_and_only_when_its_turn_says_so() {
        let cmd = command_with(&[]);
        for (where_, place, from_set) in [
            ("the host", TurnPlace::Host, true),
            ("a container", container_place(), false),
            (
                "Docker Sandboxes",
                sandbox_place(SandboxKind::DockerSandboxes),
                false,
            ),
            ("Strands Box", sandbox_place(SandboxKind::StrandsBox), false),
        ] {
            let mut req = TurnRequest {
                place,
                ..turn(None, None, None)
            };
            req.copies.links_from_set = true;
            assert_eq!(
                reader_of(&req, &cmd).cards.facts().links_from_set,
                from_set,
                "{where_}"
            );
            req.copies.links_from_set = false;
            assert!(
                !reader_of(&req, &cmd).cards.facts().links_from_set,
                "{where_}"
            );
        }
    }

    /// A turn with two packs, `/p/superpowers/<c1>` and `/p/mattpocock-skills/<c2>`.
    fn with_packs(mut req: TurnRequest) -> TurnRequest {
        req.packs = helmsmith_contracts::agent::TurnPacks {
            plugin_dirs: vec![
                PathBuf::from("/p/superpowers/c1"),
                PathBuf::from("/p/mattpocock-skills/c2"),
            ],
            names: vec!["superpowers".into(), "mattpocock-skills".into()],
            mounts: Vec::new(),
        };
        req
    }

    #[test]
    fn a_host_turn_at_the_floor_names_each_pack_folder_before_the_append() {
        let req = with_packs(turn(None, Some("opus"), Some("be brief")));
        let options =
            harness_at(Some(MIN_PLUGIN_DIR_VERSION)).turn_options(&TurnPlace::Host, req.mode);
        assert!(options.plugin_dir);
        let line = turn_line(&req, options);
        let at = line
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .unwrap();
        assert_eq!(
            line[at - 4..at],
            [
                "--plugin-dir",
                "/p/superpowers/c1",
                "--plugin-dir",
                "/p/mattpocock-skills/c2"
            ]
        );
    }

    #[test]
    fn below_the_floor_or_unknown_no_pack_is_named() {
        let req = with_packs(turn(None, None, None));
        for version in [Some(Version::new(2, 1, 347)), None] {
            let options = harness_at(version.clone()).turn_options(&TurnPlace::Host, req.mode);
            assert!(!options.plugin_dir, "{version:?}");
            let line = turn_line(&req, options);
            assert!(!line.iter().any(|arg| arg == "--plugin-dir"), "{version:?}");
            assert_eq!(line, turn_line(&turn(None, None, None), options));
        }
    }

    #[test]
    fn a_refused_plugin_dir_is_the_turn_s_own_option() {
        let req = with_packs(turn(None, None, None));
        let line = build_args_with(&req, true);
        let failure =
            format!("claude exited with 1{STDERR_TAIL}error: unknown option '--plugin-dir'");
        assert_eq!(refused_turn_option(&failure, &line), Some("--plugin-dir"));
    }

    #[test]
    fn turn_packs_print_counts_only() {
        let req = with_packs(turn(None, None, None));
        let mut packs = req.packs;
        packs.mounts.push(helmsmith_contracts::agent::PackMount {
            host: PathBuf::from("/p/superpowers/c1"),
            inside: PathBuf::from("/helmsmith/skill-packs/superpowers"),
        });
        let printed = format!("{packs:?} {:?}", packs.mounts[0]);
        for word in ["superpowers", "/p", "helmsmith"] {
            assert!(!printed.contains(word), "{printed}");
        }
    }

    #[test]
    fn a_container_or_sandbox_line_names_no_pack_folder_yet() {
        let h = harness_at(Some(MIN_PLUGIN_DIR_VERSION));
        let mut req = with_packs(turn(None, None, None));
        req.place = container_place();
        assert!(!h.turn_options(&req.place, req.mode).plugin_dir);
        for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
            assert!(!h.turn_options(&sandbox_place(kind), req.mode).plugin_dir);
        }
        // The line the container would run, its image's program 2.1.337.
        let TurnPlace::Container(run) = &req.place else {
            unreachable!("a container's place")
        };
        let args = container_args(&req, run);
        assert!(!args.iter().any(|arg| arg == "--plugin-dir"), "{args:?}");
    }

    #[test]
    fn an_agent_turn_s_line_has_no_settings_and_a_file_is_the_one_settings() {
        assert!(!build_args(&turn(None, None, None))
            .iter()
            .any(|arg| arg == "--settings"));
        for mode in TurnMode::ALL {
            let mut req = turn_in(mode, None, None);
            req.copies.settings_file = Some(PathBuf::from("/run/turn-settings/a.json"));
            let args = build_args(&req);
            let at: Vec<usize> = args
                .iter()
                .enumerate()
                .filter(|(_, arg)| *arg == "--settings")
                .map(|(at, _)| at)
                .collect();
            assert_eq!(at.len(), 1, "{mode:?}: {args:?}");
            assert_eq!(args[at[0] + 1], "/run/turn-settings/a.json", "{mode:?}");
        }
    }

    #[test]
    fn a_container_and_each_sandbox_s_ask_line_carries_hooks_off() {
        use helmsmith_contracts::isolation::fake::FakeCall;
        let hooks_off = ["--settings", r#"{"disableAllHooks":true}"#];
        let harness = harness_at(Some(Version::new(2, 1, 348)));
        for mode in [TurnMode::Ask, TurnMode::Plan] {
            let req = TurnRequest {
                place: container_place(),
                ..turn_in(mode, None, None)
            };
            let cmd = harness
                .container_command_from(&req, &container_run(), os(&[("PATH", "/usr/bin")]))
                .unwrap();
            let args: Vec<String> = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert!(
                args.windows(2).any(|pair| pair == hooks_off),
                "{mode:?}: {args:?}"
            );
            for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
                let fake = Arc::new(helmsmith_contracts::isolation::fake::FakeSandbox::new());
                let place = sandbox_place_over(kind, fake.clone());
                let TurnPlace::Sandboxed(run) = &place else {
                    unreachable!("a sandboxed place")
                };
                let req = TurnRequest {
                    place: place.clone(),
                    ..turn_in(mode, None, None)
                };
                let _ = harness.sandboxed_command(&req, run);
                let given = fake.calls().into_iter().find_map(|call| match call {
                    FakeCall::TurnCommand { args, .. } => Some(args),
                    _ => None,
                });
                let given = given.unwrap();
                assert!(
                    given.windows(2).any(|pair| pair == hooks_off),
                    "{mode:?} {kind:?}: {given:?}"
                );
            }
        }
    }

    /// A container turn of two packs, its image's program at `image_claude`.
    fn container_turn_with_packs(image_claude: Option<Version>) -> (TurnRequest, ContainerRun) {
        use helmsmith_contracts::isolation::container::PACKS_INSIDE;
        let mut run = container_run();
        run.image_claude = image_claude;
        let mut req = TurnRequest {
            place: TurnPlace::Container(run.clone()),
            ..turn(None, None, None)
        };
        for (pack, host) in [("a", "/p/a/c1"), ("b", "/p/b/c2")] {
            let inside = PathBuf::from(format!("{PACKS_INSIDE}/{pack}"));
            req.packs.plugin_dirs.push(inside.clone());
            req.packs.mounts.push(PackMount {
                host: PathBuf::from(host),
                inside,
            });
        }
        (req, run)
    }

    fn container_args(req: &TurnRequest, run: &ContainerRun) -> Vec<String> {
        let harness = harness_at(Some(MIN_PLUGIN_DIR_VERSION));
        let cmd = harness
            .container_command_from(req, run, os(&[("PATH", "/usr/bin")]))
            .unwrap();
        cmd.as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_container_turn_at_the_floor_mounts_and_names_the_inside_folders() {
        let (req, run) = container_turn_with_packs(Some(MIN_PLUGIN_DIR_VERSION));
        assert!(
            harness_at(None)
                .turn_options(&req.place, req.mode)
                .plugin_dir
        );
        let args = container_args(&req, &run);
        for mount in [
            "/p/a/c1:/helmsmith/skill-packs/a:ro",
            "/p/b/c2:/helmsmith/skill-packs/b:ro",
        ] {
            assert!(
                args.windows(2).any(|pair| pair == ["-v", mount]),
                "{args:?}"
            );
        }
        let image = args
            .iter()
            .position(|arg| arg == "helmsmith-agent:1")
            .unwrap();
        let program = &args[image + 2..];
        let at = program
            .iter()
            .position(|arg| arg == "--plugin-dir")
            .unwrap();
        assert_eq!(
            program[at..at + 4],
            [
                "--plugin-dir",
                "/helmsmith/skill-packs/a",
                "--plugin-dir",
                "/helmsmith/skill-packs/b"
            ]
        );
    }

    #[test]
    fn with_today_s_image_a_container_turn_gets_neither_mounts_nor_plugin_dirs() {
        let (req, run) = container_turn_with_packs(Some(Version::new(2, 1, 337)));
        assert!(
            !harness_at(None)
                .turn_options(&req.place, req.mode)
                .plugin_dir
        );
        let args = container_args(&req, &run);
        assert!(!args.iter().any(|arg| arg.ends_with(":ro")), "{args:?}");
        assert!(!args.iter().any(|arg| arg == "--plugin-dir"), "{args:?}");
    }

    #[test]
    fn a_person_s_own_image_gets_no_packs_even_at_the_floor() {
        // The harness's own program is past the floor; the image's is not known.
        let (req, run) = container_turn_with_packs(None);
        assert!(
            !harness_at(Some(MIN_PLUGIN_DIR_VERSION))
                .turn_options(&req.place, req.mode)
                .plugin_dir
        );
        let args = container_args(&req, &run);
        assert!(!args.iter().any(|arg| arg.ends_with(":ro")), "{args:?}");
        assert!(!args.iter().any(|arg| arg == "--plugin-dir"), "{args:?}");
    }

    #[test]
    fn a_container_turn_s_refused_plugin_dir_is_its_own_option() {
        let (req, run) = container_turn_with_packs(Some(MIN_PLUGIN_DIR_VERSION));
        let line = build_args_with(&req, container_takes_packs(&run));
        let failure =
            format!("claude exited with 1{STDERR_TAIL}error: unknown option '--plugin-dir'");
        assert_eq!(refused_turn_option(&failure, &line), Some("--plugin-dir"));
        // Below the floor the line holds no `--plugin-dir`: a refusal of it is not the turn's.
        let (req, run) = container_turn_with_packs(Some(Version::new(2, 1, 337)));
        let line = build_args_with(&req, container_takes_packs(&run));
        assert_eq!(refused_turn_option(&failure, &line), None);
    }
}
