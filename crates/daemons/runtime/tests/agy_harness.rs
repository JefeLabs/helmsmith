//! agy's adapter runs a turn and a structured run: its folders, its logs, its
//! command line, its environment, the schema file, how a structured run ends,
//! and what it does with a run that never begins; and agy's plan run, which
//! reads `/usage`. Every turn and structured run runs `fake-agy` through a
//! wrapper, with a made-up snapshot of the daemon's environment, so the shell
//! that runs cargo decides nothing.

mod common;

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use helmsmith_agent_agy::agy::{
    AgyFolders, AgyHarness, FOLDER_GONE, FOLDER_UNMADE, LOGS_KEPT, PLAN_LOGS_KEPT, SCHEMA_UNWRITTEN,
};
use helmsmith_agent_agy::agy_usage::{read_usage, run_plan, PLAN_RUN_TIMEOUT};
use helmsmith_contracts::agent::{
    HarnessError, HarnessEvent, PlanRunAnswer, Refusal, StructuredRequest, StructuredResult,
    TurnCopies, TurnPlace, TurnRequest,
};
use helmsmith_plugin_host::Secret;
use helmsmith_protocol::agent::{AgentProgram, Effort, TurnMode};
use helmsmith_protocol::limits::TurnUsage;
use helmsmith_protocol::secrets::{ProgramSignIn, SignInRules};
use helmsmith_runtime::polish::pass1_schema;
use helmsmith_runtime::secrets::AgentEnv;
use helmsmith_test_support::{agy_fixture, fake_agy, shell_script};
use serde_json::json;

/// How long a test waits for what it is about to happen.
const PATIENCE: Duration = Duration::from_secs(60);
const MODEL: &str = "gemini-4-carbon-low";
const RESUMED_ID: &str = "11111111-2222-4333-8444-555555555555";

struct Env {
    dir: tempfile::TempDir,
    home: PathBuf,
    harness: AgyHarness,
}

impl Env {
    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn args(&self) -> Vec<String> {
        std::fs::read_to_string(self.file("args"))
            .unwrap_or_else(|e| panic!("agy recorded no arguments: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The names of agy's environment in its last run, never a value.
    fn names(&self) -> Vec<String> {
        std::fs::read_to_string(self.file("env-names"))
            .unwrap_or_else(|e| panic!("agy recorded no names: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The run's own log, from its `--log-file`.
    fn log_of(&self, args: &[String]) -> PathBuf {
        let at = args
            .iter()
            .position(|arg| arg == "--log-file")
            .unwrap_or_else(|| panic!("no --log-file in {args:?}"));
        PathBuf::from(&args[at + 1])
    }
}

/// `value` as one single-quoted `sh` word.
fn sh_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// agy's sign-in rule, as its embedded manifest has it.
fn agy_rules() -> Arc<SignInRules> {
    Arc::new(
        SignInRules::new(vec![ProgramSignIn {
            program: AgentProgram::Agy,
            variables: vec![
                "AGY_ADC_AUTH".to_owned(),
                "GEMINI_API_KEY".to_owned(),
                "GOOGLE_GEMINI_BASE_URL".to_owned(),
            ],
            folder: None,
        }])
        .unwrap_or_else(|e| panic!("agy's rule: {e}")),
    )
}

/// A wrapper that exports the records' files and `vars`, then runs fake-agy,
/// and a temp home whose folders are the daemon's own layout.
fn setup(vars: &[(&str, &str)]) -> Env {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no temp folder: {e}"));
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no temp home: {e}"));
    let mut body = String::new();
    for (name, file) in [
        ("FAKE_AGY_ARGS_FILE", "args"),
        ("FAKE_AGY_STDIN_FILE", "stdin"),
        ("FAKE_AGY_ENV_VALUES_FILE", "env-values"),
        ("FAKE_AGY_ENV_NAMES_FILE", "env-names"),
        ("FAKE_AGY_TERM_FILE", "term"),
        ("FAKE_AGY_SLEEPING_FILE", "sleeping"),
        ("FAKE_AGY_SCHEMA_COPY", "schema-copy"),
        ("FAKE_AGY_CWD_FILE", "cwd"),
        ("FAKE_AGY_USAGE_LOG", "usage-log"),
        ("FAKE_AGY_PID_FILE", "pid"),
    ] {
        body.push_str(&format!(
            "export {name}={}\n",
            sh_quoted(&dir.path().join(file).to_string_lossy())
        ));
    }
    for (name, value) in vars {
        body.push_str(&format!("export {name}={}\n", sh_quoted(value)));
    }
    body.push_str(&format!(
        "exec {} \"$@\"",
        sh_quoted(&fake_agy().to_string_lossy())
    ));
    let wrapper = shell_script(&dir.path().join("agy"), &body);
    let folders = AgyFolders {
        home: home.join("agy-home"),
        kept: false,
        plan: home.join("agy-plan"),
        logs: home.join("logs").join("agy"),
        schemas: home.join("run").join("schemas"),
    };
    let mut harness = AgyHarness::new(wrapper, folders);
    harness.default_model = Some(MODEL.to_owned());
    Env { dir, home, harness }
}

/// The fixture `name` as the run's output.
fn fixture(name: &str) -> (&'static str, String) {
    ("FAKE_AGY_FIXTURE", agy_fixture(name).display().to_string())
}

fn req(env: &Env, prompt: &str) -> TurnRequest {
    TurnRequest {
        program: AgentProgram::Agy,
        prompt: prompt.to_owned(),
        cwd: env.dir.path().to_path_buf(),
        resume_session_id: None,
        model: None,
        effort: None,
        system_prompt_append: None,
        env: AgentEnv::default(),
        place: TurnPlace::Host,
        mode: TurnMode::Agent,
        copies: TurnCopies::default(),
        packs: helmsmith_contracts::agent::TurnPacks::default(),
    }
}

/// A made-up snapshot of the daemon's environment: `PATH` (the test's own)
/// and `HOME` (the temp home).
fn snapshot(env: &Env) -> Vec<(OsString, OsString)> {
    vec![
        (
            OsString::from("PATH"),
            std::env::var_os("PATH").unwrap_or_default(),
        ),
        (OsString::from("HOME"), env.home.clone().into_os_string()),
    ]
}

async fn run(env: &Env, r: TurnRequest) -> Vec<HarnessEvent> {
    run_with(env, r, snapshot(env)).await
}

async fn run_with(
    env: &Env,
    r: TurnRequest,
    snapshot: Vec<(OsString, OsString)>,
) -> Vec<HarnessEvent> {
    match env.harness.run_turn_from(r, snapshot).await {
        Ok(stream) => tokio::time::timeout(PATIENCE, stream.collect())
            .await
            .unwrap_or_else(|_| panic!("the turn did not end")),
        Err(e) => panic!("the turn was refused: {e}"),
    }
}

/// The text of the settings option of `args`, parsed.
fn settings_of(args: &[String]) -> serde_json::Value {
    let at = args
        .iter()
        .position(|arg| arg == "--settings")
        .unwrap_or_else(|| panic!("no --settings in {args:?}"));
    serde_json::from_str(&args[at + 1]).unwrap_or_else(|e| panic!("--settings: {e}"))
}

/// Whether `name` is a log's name: `20261129T120000Z-` and 8 hex digits,
/// `.log`.
fn is_log_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 29
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'T'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'Z'
        && bytes[16] == b'-'
        && bytes[17..25]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        && &bytes[25..] == b".log"
}

fn mode_of(path: &Path) -> u32 {
    let meta = std::fs::metadata(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    meta.permissions().mode() & 0o777
}

async fn wait_for(path: &Path) {
    let start = std::time::Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < PATIENCE,
            "{} never appeared",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn every_run_has_its_own_folder_and_a_log_of_its_own() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    run(&env, req(&env, "hello")).await;
    let args = env.args();
    let log = env.log_of(&args);
    let expected_head = [
        "--gemini_dir".to_owned(),
        env.home.join("agy-home").display().to_string(),
        "--log-file".to_owned(),
        log.display().to_string(),
        "--input-format".to_owned(),
        "stream-json".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--dangerously-skip-permissions".to_owned(),
        "--settings".to_owned(),
    ];
    assert_eq!(args[..10], expected_head, "{args:?}");
    assert_eq!(args[11..], ["--model", MODEL], "{args:?}");
    assert_eq!(
        settings_of(&args),
        json!({"artifactReviewPolicy": "always-proceed"})
    );
    // Never `-p` (the prompt is on stdin), never `--effort`.
    assert!(!args.iter().any(|arg| arg == "-p"), "{args:?}");
    assert!(!args.iter().any(|arg| arg == "--effort"), "{args:?}");

    assert_eq!(
        log.parent(),
        Some(env.home.join("logs").join("agy").as_path())
    );
    let name = log.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    assert!(is_log_name(name), "{name}");
    assert_eq!(mode_of(&env.home.join("agy-home")), 0o700);
    assert_eq!(mode_of(&env.home.join("logs").join("agy")), 0o700);
    let inside = std::fs::read_dir(env.home.join("agy-home"))
        .unwrap()
        .count();
    assert_eq!(inside, 0, "the harness wrote nothing in agy's own folder");

    // An effort level is no option of agy's.
    let mut r = req(&env, "hello");
    r.effort = Some(Effort::High);
    run(&env, r).await;
    assert!(!env.args().iter().any(|arg| arg == "--effort"));
}

#[tokio::test]
async fn a_resumed_turn_adds_its_conversation() {
    let (name, value) = fixture("agy_stream_resumed.jsonl");
    let env = setup(&[(name, &value)]);
    let mut r = req(&env, "again");
    r.resume_session_id = Some(RESUMED_ID.to_owned());
    run(&env, r).await;
    let args = env.args();
    assert!(
        args.ends_with(&["--conversation".to_owned(), RESUMED_ID.to_owned()]),
        "{args:?}"
    );
    // A new turn has none.
    run(&env, req(&env, "first")).await;
    assert!(!env.args().iter().any(|arg| arg == "--conversation"));
}

#[tokio::test]
async fn an_agy_turn_takes_no_other_folder() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    run(&env, req(&env, "first")).await;
    let plain = env.args();
    let mut r = req(&env, "first");
    r.copies = TurnCopies {
        add_dirs: vec![PathBuf::from("/w/shop-api")],
        deny: vec!["Bash(rm*)".to_owned()],
        settings_file: Some(PathBuf::from("/w/run/a.json")),
        links_from_set: true,
        ..TurnCopies::default()
    };
    run(&env, r).await;
    let with = env.args();
    assert_eq!(with.len(), plain.len());
    assert_eq!(settings_of(&with), settings_of(&plain));
    assert!(
        !with.iter().any(|a| a.contains("/w/") || a == "--add-dir"),
        "{with:?}"
    );
}

#[tokio::test]
async fn the_prompt_is_one_stream_json_line_on_stdin() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    run(&env, req(&env, "say \"hi\"\nplease")).await;
    let stdin = std::fs::read_to_string(env.file("stdin")).unwrap();
    assert_eq!(
        stdin,
        "{\"event\":\"user\",\"message\":{\"content\":\"say \\\"hi\\\"\\nplease\"}}\n"
    );
}

#[tokio::test]
async fn the_append_opens_only_the_first_message() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    // What stdin holds, read without a panic of its own: a run that wrote
    // nothing or something else gives `None`, and the assertion fails on that.
    let content = |env: &Env| -> Option<String> {
        let line = std::fs::read_to_string(env.file("stdin")).ok()?;
        let value: serde_json::Value = serde_json::from_str(line.trim_end()).ok()?;
        Some(value["message"]["content"].as_str()?.to_owned())
    };
    let mut r = req(&env, "hello");
    r.system_prompt_append = Some("Be brief.".to_owned());
    run(&env, r).await;
    assert_eq!(content(&env).as_deref(), Some("Be brief.\n\nhello"));
    let mut r = req(&env, "hello");
    r.system_prompt_append = Some("Be brief.".to_owned());
    r.resume_session_id = Some(RESUMED_ID.to_owned());
    run(&env, r).await;
    assert_eq!(content(&env).as_deref(), Some("hello"));
}

#[tokio::test]
async fn a_gemini_key_in_the_environment_names_the_provider() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let mut env = setup(&[(name, &value), ("FAKE_AGY_ENV_VALUES", "GEMINI_API_KEY")]);
    env.harness.rules = agy_rules();
    let mut r = req(&env, "hello");
    r.env = AgentEnv::new(vec![(
        "GEMINI_API_KEY".to_owned(),
        Secret::new("made-up-gemini-key"),
    )]);
    run(&env, r).await;
    assert_eq!(
        settings_of(&env.args()),
        json!({"artifactReviewPolicy": "always-proceed", "modelProvider": "gemini"})
    );
    let values = std::fs::read_to_string(env.file("env-values")).unwrap();
    assert_eq!(values.trim_end(), "GEMINI_API_KEY=made-up-gemini-key");
    assert_eq!(env.harness.key_use.on_key(), Some(true));

    // Without it: no provider named, and the answer follows.
    run(&env, req(&env, "hello")).await;
    assert_eq!(
        settings_of(&env.args()),
        json!({"artifactReviewPolicy": "always-proceed"})
    );
    assert_eq!(env.harness.key_use.on_key(), Some(false));
}

#[tokio::test]
async fn an_inherited_gemini_key_counts() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let mut env = setup(&[(name, &value)]);
    env.harness.rules = agy_rules();
    let mut inherited = snapshot(&env);
    inherited.push((
        OsString::from("GEMINI_API_KEY"),
        OsString::from("made-up-inherited-key"),
    ));
    run_with(&env, req(&env, "hello"), inherited).await;
    assert_eq!(
        settings_of(&env.args()),
        json!({"artifactReviewPolicy": "always-proceed", "modelProvider": "gemini"})
    );
    assert_eq!(env.harness.key_use.on_key(), Some(true));
}

/// `GOOGLE_API_KEY` is not one of agy's sign-in variables: one the daemon
/// inherits reaches agy as any of its variables does, also when `[agent_env]`
/// gives agy a key, and agy's key use is never read from it.
#[tokio::test]
async fn an_inherited_google_key_reaches_agy_and_is_not_its_key() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let mut env = setup(&[(name, &value)]);
    env.harness.rules = agy_rules();
    let mut inherited = snapshot(&env);
    inherited.push((
        OsString::from("GOOGLE_API_KEY"),
        OsString::from("made-up-inherited-google-key"),
    ));
    let has = |env: &Env, key: &str| env.names().iter().any(|name| name == key);
    run_with(&env, req(&env, "hello"), inherited.clone()).await;
    assert!(
        has(&env, "GOOGLE_API_KEY"),
        "GOOGLE_API_KEY did not reach agy"
    );
    assert_eq!(
        settings_of(&env.args()),
        json!({"artifactReviewPolicy": "always-proceed"})
    );
    assert_eq!(env.harness.key_use.on_key(), Some(false));

    let mut r = req(&env, "hello");
    r.env = AgentEnv::new(vec![(
        "GEMINI_API_KEY".to_owned(),
        Secret::new("made-up-stored-key"),
    )]);
    run_with(&env, r, inherited).await;
    assert!(
        has(&env, "GOOGLE_API_KEY"),
        "a sign-in in [agent_env] removed GOOGLE_API_KEY"
    );
    assert_eq!(env.harness.key_use.on_key(), Some(true));
}

/// A variable of this process's own environment, set for a test: what it held
/// before is put back when this is dropped (or the variable removed, if it
/// held nothing), also when an assertion fails first.
struct ProcessVar {
    name: &'static str,
    earlier: Option<OsString>,
}

impl ProcessVar {
    fn set(name: &'static str, value: &str) -> ProcessVar {
        let earlier = std::env::var_os(name);
        std::env::set_var(name, value);
        ProcessVar { name, earlier }
    }
}

impl Drop for ProcessVar {
    fn drop(&mut self) {
        match &self.earlier {
            Some(value) => std::env::set_var(self.name, value),
            None => std::env::remove_var(self.name),
        }
    }
}

#[test]
fn a_process_variable_is_put_back_as_it_was() {
    const NAME: &str = "AGY_HARNESS_PUT_BACK";
    let earlier = ProcessVar::set(NAME, "made-up-earlier");
    let later = ProcessVar::set(NAME, "made-up-later");
    assert_eq!(std::env::var_os(NAME), Some("made-up-later".into()));
    drop(later);
    assert_eq!(std::env::var_os(NAME), Some("made-up-earlier".into()));
    drop(earlier);
    assert_eq!(std::env::var_os(NAME), None);
}

/// The adapter is handed a snapshot of the daemon's environment and gives agy
/// what is built from it and nothing else: a key set in this process's own
/// environment but outside the snapshot never reaches agy, and a stored key
/// the person chose does. In the daemon the snapshot is the process's own
/// environment, so a key it inherits does reach agy
/// (`an_inherited_gemini_key_counts`). Only names are recorded, never a value.
#[tokio::test]
async fn a_key_outside_the_snapshot_never_reaches_agy_and_a_stored_one_does() {
    let _gemini = ProcessVar::set("GEMINI_API_KEY", "made-up-daemon-gemini-key");
    let _google = ProcessVar::set("GOOGLE_API_KEY", "made-up-daemon-google-key");
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let mut env = setup(&[(name, &value)]);
    env.harness.rules = agy_rules();
    // A failure names the variable alone: the list would be this machine's.
    let has = |env: &Env, key: &str| env.names().iter().any(|name| name == key);
    run(&env, req(&env, "hello")).await;
    assert!(has(&env, "PATH"), "the snapshot's PATH did not reach agy");
    for key in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
        assert!(!has(&env, key), "{key} reached agy");
    }
    assert_eq!(env.harness.key_use.on_key(), Some(false));

    let mut r = req(&env, "hello");
    r.env = AgentEnv::new(vec![(
        "GEMINI_API_KEY".to_owned(),
        Secret::new("made-up-stored-key"),
    )]);
    run(&env, r).await;
    assert!(
        has(&env, "GEMINI_API_KEY"),
        "the stored key did not reach agy"
    );
    assert!(!has(&env, "GOOGLE_API_KEY"), "GOOGLE_API_KEY reached agy");
    assert_eq!(env.harness.key_use.on_key(), Some(true));
}

#[tokio::test]
async fn the_fixed_variables_reach_agy_over_the_agents() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let mut env = setup(&[
        (name, &value),
        ("FAKE_AGY_ENV_VALUES", "AGY_CLI_DISABLE_AUTO_UPDATE"),
    ]);
    env.harness.fixed_env = vec![("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())];
    let mut r = req(&env, "hello");
    r.env = AgentEnv::new(vec![(
        "AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(),
        Secret::new("false"),
    )]);
    run(&env, r).await;
    let values = std::fs::read_to_string(env.file("env-values")).unwrap();
    assert_eq!(values.trim_end(), "AGY_CLI_DISABLE_AUTO_UPDATE=true");
}

#[tokio::test]
async fn a_turn_gives_the_parsers_events() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    let got = run(&env, req(&env, "hello")).await;
    assert_eq!(
        got,
        [
            HarnessEvent::SessionStarted {
                session_id: RESUMED_ID.into()
            },
            HarnessEvent::TextBlockStarted,
            HarnessEvent::AssistantText {
                text: "hello".into()
            },
            HarnessEvent::AssistantText { text: "\n".into() },
            HarnessEvent::Usage(TurnUsage {
                input_tokens: 9511,
                output_tokens: 1,
                cache_creation_tokens: 0,
                cache_read_tokens: 0,
                cost_usd: None,
            }),
            HarnessEvent::TurnCompleted {
                session_id: RESUMED_ID.into(),
                is_error: false,
                result_text: Some("hello\n".into()),
            },
        ]
    );
}

#[tokio::test]
async fn a_refused_turn_fails_with_its_one_line() {
    let (name, value) = fixture("agy_stream_key_refused.jsonl");
    let env = setup(&[(name, &value), ("FAKE_AGY_EXIT", "3")]);
    let got = run(&env, req(&env, "hello")).await;
    let at = |wanted: fn(&HarnessEvent) -> bool| {
        got.iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("an event is missing from {got:?}"))
    };
    let refusal = at(|e| matches!(e, HarnessEvent::Refusal(Refusal::AuthenticationFailed)));
    let completed = at(|e| matches!(e, HarnessEvent::TurnCompleted { is_error: true, .. }));
    let failed = at(|e| matches!(e, HarnessEvent::Failed { .. }));
    assert!(refusal < completed && completed < failed, "{got:?}");
}

#[tokio::test]
async fn a_signed_out_turn_reads_not_signed_in() {
    let (name, value) = fixture("agy_stream_signed_out.jsonl");
    let env = setup(&[(name, &value), ("FAKE_AGY_EXIT", "1")]);
    let got = run(&env, req(&env, "hello")).await;
    // As `a_refused_turn_fails_with_its_one_line` reads the key's refusal.
    let at = |wanted: fn(&HarnessEvent) -> bool| {
        got.iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("an event is missing from {got:?}"))
    };
    let refusal = at(|e| matches!(e, HarnessEvent::Refusal(Refusal::NotSignedIn)));
    let completed = at(|e| matches!(e, HarnessEvent::TurnCompleted { is_error: true, .. }));
    assert!(refusal < completed, "{got:?}");
}

/// A run that prints its `init` line and then nothing, with a first-step limit
/// of 300 ms: the events it gave, and the run's own log.
async fn stuck_at_init(env: &mut Env) -> (Vec<HarnessEvent>, PathBuf) {
    env.harness.first_step = Duration::from_millis(300);
    let got = run(env, req(env, "hello")).await;
    let log = env.log_of(&env.args());
    (got, log)
}

#[tokio::test]
async fn a_turn_stuck_at_init_ends_at_the_first_step_limit() {
    let (name, value) = fixture("agy_stream_init_only.jsonl");
    let mut env = setup(&[(name, &value), ("FAKE_AGY_SLEEP", "30")]);
    let (got, log) = stuck_at_init(&mut env).await;
    let Some(HarnessEvent::Failed { message }) = got.last() else {
        panic!("the run did not end with a failure: {got:?}");
    };
    assert_eq!(
        message,
        &format!(
            "agy did not start the turn within 2 minutes. Its log is {} on this runtime.",
            log.display()
        )
    );
    wait_for(&env.file("term")).await;
    assert!(
        !got.iter().any(|event| matches!(
            event,
            HarnessEvent::Stopped | HarnessEvent::TurnCompleted { .. }
        )),
        "{got:?}"
    );
}

#[tokio::test]
async fn the_first_step_sentence_names_the_log_and_the_daemon_log_does_not() {
    let (name, value) = fixture("agy_stream_init_only.jsonl");
    let mut env = setup(&[(name, &value), ("FAKE_AGY_SLEEP", "30")]);
    let logs = common::logs::logs();
    let (got, _) = stuck_at_init(&mut env).await;
    assert!(
        matches!(got.last(), Some(HarnessEvent::Failed { message }) if message.contains("logs/agy")),
        "the chat's sentence names the log: {got:?}"
    );
    let text = logs.text();
    let home = env.home.display().to_string();
    for line in text.lines() {
        assert!(!line.contains("logs/agy"), "{line}");
        assert!(!line.contains(&home), "{line}");
    }
}

#[tokio::test]
async fn the_fifty_newest_logs_are_kept() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    let logs = env.home.join("logs").join("agy");
    std::fs::create_dir_all(&logs).unwrap();
    let made_up = |n: usize| format!("20261101T0000{n:02}Z-{n:08x}.log");
    for n in 0..55 {
        std::fs::write(logs.join(made_up(n)), "an old log\n").unwrap();
    }
    std::fs::write(logs.join("notes.txt"), "not a log\n").unwrap();
    run(&env, req(&env, "hello")).await;
    let mut names: Vec<String> = std::fs::read_dir(&logs)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let kept: Vec<&String> = names.iter().filter(|n| n.ends_with(".log")).collect();
    assert_eq!(kept.len(), LOGS_KEPT, "{names:?}");
    assert!(names.contains(&"notes.txt".to_owned()), "{names:?}");
    // The six oldest are gone, and the run's own is there.
    for n in 0..6 {
        assert!(!names.contains(&made_up(n)), "{names:?}");
    }
    assert!(names.contains(&made_up(6)));
    let own = env.log_of(&env.args());
    assert!(names.contains(&own.file_name().unwrap().to_string_lossy().into_owned()));
}

#[tokio::test]
async fn a_folder_that_cannot_be_made_fails_with_fixed_words() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    // `logs/agy` is a file, not a folder.
    std::fs::create_dir_all(env.home.join("logs")).unwrap();
    std::fs::write(env.home.join("logs").join("agy"), "a file\n").unwrap();
    match env
        .harness
        .run_turn_from(req(&env, "hello"), snapshot(&env))
        .await
    {
        Err(HarnessError::Failed(text)) => assert_eq!(text, FOLDER_UNMADE),
        Err(other) => panic!("not the fixed words: {other}"),
        Ok(_) => panic!("the turn ran"),
    }
    assert!(!env.file("args").exists(), "nothing ran");
}

/// agy's own folder kept in an old home after a move, then gone: a turn, a
/// structured run and a plan run never make it (nor the old home above it),
/// and the turn and the structured run say why agy cannot start.
#[tokio::test]
async fn a_kept_folder_that_is_gone_is_never_made_and_says_so() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let mut env = setup(&[(name, &value)]);
    let old = env.dir.path().join("old");
    env.harness.folders.home = old.join("agy-home");
    env.harness.folders.kept = true;
    match env
        .harness
        .run_turn_from(req(&env, "hello"), snapshot(&env))
        .await
    {
        Err(HarnessError::Failed(text)) => assert_eq!(text, FOLDER_GONE),
        Err(other) => panic!("not the fixed words: {other}"),
        Ok(_) => panic!("the turn ran"),
    }
    match env
        .harness
        .run_structured_from(structured_req(&env), snapshot(&env))
        .await
    {
        Err(HarnessError::Failed(text)) => assert_eq!(text, FOLDER_GONE),
        Err(other) => panic!("not the fixed words: {other}"),
        Ok(_) => panic!("the run ran"),
    }
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: false }
    );
    assert!(!old.exists(), "the old home was made again");
    assert!(!env.file("args").exists(), "agy ran");
    // There, it is used as it is.
    std::fs::create_dir_all(old.join("agy-home")).unwrap();
    let ran = env
        .harness
        .run_turn_from(req(&env, "hello"), snapshot(&env))
        .await;
    assert!(ran.is_ok(), "a kept folder that is there was refused");
}

// The structured run: a polish pass.

const PROMPT: &str = "Return the title probe, kind task, current behavior none, and no questions.";

/// A structured run's own limit in these tests, which is not a polish pass's:
/// roomy, since one run of fake-agy has taken seconds on a busy machine, and
/// under [`PATIENCE`], so a run that hangs is ended by its limit and not by
/// the test's wait. A test of the limit itself sets a short one.
const RUN_LIMIT: Duration = Duration::from_secs(40);

/// A structured run with pass 1's schema and the tests' limit.
fn structured_req(env: &Env) -> StructuredRequest {
    StructuredRequest {
        program: AgentProgram::Agy,
        prompt: PROMPT.to_owned(),
        cwd: env.dir.path().to_path_buf(),
        schema: pass1_schema(None),
        model: None,
        effort: None,
        system_prompt_append: None,
        timeout: RUN_LIMIT,
        env: AgentEnv::default(),
    }
}

/// How `r`'s structured run ended, given the made-up snapshot.
async fn structured(env: &Env, r: StructuredRequest) -> Result<StructuredResult, HarnessError> {
    tokio::time::timeout(PATIENCE, env.harness.run_structured_from(r, snapshot(env)))
        .await
        .unwrap_or_else(|_| panic!("the structured run did not end"))
}

/// The fixture's own `result.structured_output`, from its last line.
fn fixture_answer(name: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(agy_fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let last = text.lines().last().unwrap_or_default();
    let line: serde_json::Value =
        serde_json::from_str(last).unwrap_or_else(|e| panic!("{name}'s result: {e}"));
    line["result"]["structured_output"].clone()
}

/// The value that follows `option` in `args`, if any.
fn value_of<'a>(args: &'a [String], option: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == option)?;
    args.get(at + 1).map(String::as_str)
}

/// The daemon's schema folder.
fn schemas(env: &Env) -> PathBuf {
    env.home.join("run").join("schemas")
}

/// The names of the files in the schema folder; none when it is not there.
fn schema_files(env: &Env) -> Vec<String> {
    std::fs::read_dir(schemas(env))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn usage(input: u64, output: u64, cache_read: u64) -> Option<TurnUsage> {
    Some(TurnUsage {
        input_tokens: input,
        output_tokens: output,
        cache_creation_tokens: 0,
        cache_read_tokens: cache_read,
        cost_usd: None,
    })
}

/// What a polish pass gives agy as `--settings`, without a key.
fn polish_settings() -> serde_json::Value {
    json!({
        "agentMode": "",
        "toolPermission": "request-review",
        "permissions": {"deny": ["write_file(*)", "command(*)", "mcp(*)", "execute_url(*)"]}
    })
}

#[tokio::test]
async fn a_structured_run_has_the_polish_flags_and_a_schema_file() {
    let (name, value) = fixture("agy_stream_structured.jsonl");
    let mut env = setup(&[(name, &value)]);
    env.harness.rules = agy_rules();
    let got = structured(&env, structured_req(&env)).await;
    assert!(got.is_ok(), "{got:?}");
    let args = env.args();
    let log = env.log_of(&args);
    let schema = PathBuf::from(value_of(&args, "--json-schema").unwrap_or_default());
    assert_eq!(schema.parent(), Some(schemas(&env).as_path()), "{args:?}");
    assert_eq!(schema.extension().and_then(|e| e.to_str()), Some("json"));
    // The turn's command line without the permission bypass, the schema file
    // before the settings; never `-p` (the prompt is on stdin).
    let head = [
        "--gemini_dir".to_owned(),
        env.home.join("agy-home").display().to_string(),
        "--log-file".to_owned(),
        log.display().to_string(),
        "--input-format".to_owned(),
        "stream-json".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--json-schema".to_owned(),
        schema.display().to_string(),
        "--settings".to_owned(),
    ];
    assert_eq!(args.get(..11), Some(&head[..]), "{args:?}");
    assert_eq!(
        args.get(12..),
        Some(&["--model".to_owned(), MODEL.to_owned()][..]),
        "{args:?}"
    );
    assert_eq!(settings_of(&args), polish_settings());
    let copy = std::fs::read_to_string(env.file("schema-copy")).unwrap_or_default();
    let copied: serde_json::Value = serde_json::from_str(&copy).unwrap_or_default();
    assert_eq!(
        copied,
        pass1_schema(None),
        "agy was given the request's schema"
    );
    let stdin = std::fs::read_to_string(env.file("stdin")).unwrap_or_default();
    assert_eq!(stdin.lines().count(), 1, "{stdin}");
    let line: serde_json::Value = serde_json::from_str(stdin.trim_end()).unwrap_or_default();
    assert_eq!(
        line,
        json!({"event": "user", "message": {"content": PROMPT}})
    );
    assert_eq!(env.harness.key_use.on_key(), Some(false));

    // On a key: the provider is named, and the key's use is recorded.
    let mut r = structured_req(&env);
    r.env = AgentEnv::new(vec![(
        "GEMINI_API_KEY".to_owned(),
        Secret::new("made-up-gemini-key"),
    )]);
    let got = structured(&env, r).await;
    assert!(got.is_ok(), "{got:?}");
    let mut on_key = polish_settings();
    on_key["modelProvider"] = json!("gemini");
    assert_eq!(settings_of(&env.args()), on_key);
    assert_eq!(env.harness.key_use.on_key(), Some(true));
}

#[tokio::test]
async fn the_answer_is_the_results_structured_output() {
    let (name, value) = fixture("agy_stream_structured.jsonl");
    let env = setup(&[(name, &value)]);
    let got = structured(&env, structured_req(&env)).await;
    let answer = fixture_answer("agy_stream_structured.jsonl");
    assert!(answer.is_object(), "the fixture holds an answer");
    assert_eq!(
        got.as_ref().ok().map(|r| &r.value),
        Some(&answer),
        "{got:?}"
    );
    assert_eq!(got.ok().and_then(|r| r.usage), usage(9706, 31, 0));
}

#[tokio::test]
async fn a_denied_tool_does_not_fail_the_run() {
    let (name, value) = fixture("agy_stream_structured_denied.jsonl");
    let env = setup(&[(name, &value)]);
    let got = structured(&env, structured_req(&env)).await;
    let answer = fixture_answer("agy_stream_structured_denied.jsonl");
    assert_eq!(
        got.as_ref().ok().map(|r| &r.value),
        Some(&answer),
        "{got:?}"
    );
    assert_eq!(
        got.ok().and_then(|r| r.usage),
        usage(9721 + 2307, 126, 7675)
    );
}

#[tokio::test]
async fn a_result_without_structured_output_is_invalid_output() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    let got = structured(&env, structured_req(&env)).await;
    assert!(
        matches!(got, Err(HarnessError::InvalidOutput(_))),
        "{got:?}"
    );
}

#[tokio::test]
async fn an_error_result_fails_the_run() {
    let (name, value) = fixture("agy_stream_key_refused.jsonl");
    let env = setup(&[(name, &value), ("FAKE_AGY_EXIT", "3")]);
    // The line the parser gives the refused key's result, as a turn reads it.
    let turn = run(&env, req(&env, "hello")).await;
    let line = turn
        .iter()
        .find_map(|event| match event {
            HarnessEvent::TurnCompleted {
                is_error: true,
                result_text: Some(text),
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the turn gave no error result: {turn:?}"));
    let got = structured(&env, structured_req(&env)).await;
    assert!(
        matches!(&got, Err(HarnessError::Refused(text)) if *text == line),
        "{got:?}"
    );

    // An error result with no refusal fails with its text: here a stop.
    let (name, value) = fixture("agy_stream_interrupted.jsonl");
    let env = setup(&[(name, &value)]);
    let got = structured(&env, structured_req(&env)).await;
    assert!(
        matches!(&got, Err(HarnessError::Failed(text)) if text == "the turn was interrupted"),
        "{got:?}"
    );
}

/// A model agy does not know: agy refuses it before any turn.
const UNKNOWN_MODEL: &str = "gemini-3.8-flash-low";

/// What a turn on [`UNKNOWN_MODEL`] fails with.
const UNKNOWN_MODEL_TEXT: &str = "agy does not know the model gemini-3.8-flash-low. Choose \
     another where this agent's model is set: on the agent, on the operation or flow step that \
     started it, or for agy in Agent defaults.";

/// What a polish pass on [`UNKNOWN_MODEL`] fails with: its model is agy's in
/// Agent defaults.
const UNKNOWN_MODEL_PASS_TEXT: &str =
    "agy does not know the model gemini-3.8-flash-low, agy's model in Agent defaults. Choose \
     another there.";

#[tokio::test]
async fn a_model_agy_does_not_know_fails_a_turn_and_a_pass_with_the_daemons_sentence() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value), ("FAKE_AGY_REFUSE_MODEL", UNKNOWN_MODEL)]);
    let mut turn = req(&env, "hello");
    turn.model = Some(UNKNOWN_MODEL.into());
    let got = run(&env, turn).await;
    let refused = got
        .iter()
        .position(|e| matches!(e, HarnessEvent::OptionRefused));
    let failed = got.iter().position(|e| {
        matches!(e, HarnessEvent::TurnCompleted { is_error: true, result_text: Some(text), .. }
            if text == UNKNOWN_MODEL_TEXT)
    });
    assert!(
        matches!((refused, failed), (Some(refused), Some(failed)) if refused < failed),
        "{got:?}"
    );
    // A polish pass fails with its own sentence, as a plain failure (no
    // refusal of the sign-in).
    let mut pass = structured_req(&env);
    pass.model = Some(UNKNOWN_MODEL.into());
    let got = structured(&env, pass).await;
    assert!(
        matches!(&got, Err(HarnessError::Failed(text)) if text == UNKNOWN_MODEL_PASS_TEXT),
        "{got:?}"
    );
}

/// agy's refusals of [`UNKNOWN_MODEL`], by version: the fixture it printed
/// on stdout, if any, and the one it printed on stderr. agy 1.5.30's were
/// recorded (a result line, and the words with its list of models on
/// stderr); agy 1.6.1's is the words alone on stderr, as seen on a real run
/// (exit 1, no turn), followed by its list of models as `agy models` gives
/// it: more lines than a failure's stderr tail keeps.
const REFUSALS: [(&str, Option<&str>, &str); 2] = [
    (
        "1.5.30",
        Some("agy_model_refused_1_5_30.jsonl"),
        "agy_model_refused_1_5_30.stderr",
    ),
    ("1.6.1", None, "agy_model_refused_1_6_1.stderr"),
];

/// Whether `got` refuses the model once, as an option, before the end that
/// says the daemon's sentence: an error result's, or a failure's.
fn refused_with_the_sentence(got: &[HarnessEvent]) -> bool {
    let refused: Vec<usize> = got
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, HarnessEvent::OptionRefused))
        .map(|(at, _)| at)
        .collect();
    let ended = got.iter().position(|e| match e {
        HarnessEvent::TurnCompleted {
            is_error: true,
            result_text: Some(text),
            ..
        } => text == UNKNOWN_MODEL_TEXT,
        HarnessEvent::Failed { message } => message == UNKNOWN_MODEL_TEXT,
        _ => false,
    });
    matches!((refused.as_slice(), ended), ([refused], Some(ended)) if refused < &ended)
}

#[tokio::test]
async fn each_recorded_refusal_of_a_model_reads_as_the_daemons_sentence() {
    for (version, stdout, stderr) in REFUSALS {
        let words = std::fs::read_to_string(agy_fixture(stderr))
            .unwrap_or_else(|e| panic!("{stderr}: {e}"));
        let printed = stdout.map(fixture);
        let mut vars = vec![
            ("FAKE_AGY_STDERR", words.trim_end()),
            ("FAKE_AGY_EXIT", "1"),
        ];
        vars.extend(printed.iter().map(|(name, value)| (*name, value.as_str())));
        let env = setup(&vars);
        assert!(
            words.lines().count() > 20,
            "{version}: its list is longer than the tail"
        );
        let mut turn = req(&env, "hello");
        turn.model = Some(UNKNOWN_MODEL.into());
        let got = run(&env, turn).await;
        assert!(refused_with_the_sentence(&got), "{version}: {got:?}");
        let mut pass = structured_req(&env);
        pass.model = Some(UNKNOWN_MODEL.into());
        let got = structured(&env, pass).await;
        assert!(
            matches!(&got, Err(HarnessError::Failed(text)) if text == UNKNOWN_MODEL_PASS_TEXT),
            "{version}: {got:?}"
        );
    }
}

/// Whether `got` ends as any failed run: no refused option, and a failure
/// that keeps agy's exit status and its stderr's tail.
fn failed_as_any_run(got: &[HarnessEvent]) -> bool {
    !got.contains(&HarnessEvent::OptionRefused)
        && matches!(got.last(), Some(HarnessEvent::Failed { message })
            if message.starts_with("agy exited with") && message.contains("; stderr: "))
}

#[tokio::test]
async fn a_refusal_of_another_model_on_stderr_is_any_failure() {
    // agy refuses a model, but not the one this run was given.
    let words = std::fs::read_to_string(agy_fixture("agy_model_refused_1_6_1.stderr"))
        .unwrap_or_else(|e| panic!("the refusal: {e}"));
    let env = setup(&[
        ("FAKE_AGY_STDERR", words.trim_end()),
        ("FAKE_AGY_EXIT", "1"),
    ]);
    let mut turn = req(&env, "hello");
    turn.model = Some("gemini-4-carbon-low".into());
    let got = run(&env, turn).await;
    assert!(failed_as_any_run(&got), "{got:?}");
}

#[tokio::test]
async fn a_refusal_on_stderr_after_the_run_began_is_any_failure() {
    // The hello run's lines but its result: text first, then the refusal of
    // this very model on stderr, and exit 1.
    let hello = std::fs::read_to_string(agy_fixture("agy_stream_hello.jsonl"))
        .unwrap_or_else(|e| panic!("the hello run: {e}"));
    let began: String = hello
        .lines()
        .filter(|line| !line.contains(r#""event":"result""#))
        .map(|line| format!("{line}\n"))
        .collect();
    let words = std::fs::read_to_string(agy_fixture("agy_model_refused_1_6_1.stderr"))
        .unwrap_or_else(|e| panic!("the refusal: {e}"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
    let stdout = dir.path().join("began.jsonl");
    std::fs::write(&stdout, began).unwrap_or_else(|e| panic!("the run's lines: {e}"));
    let env = setup(&[
        ("FAKE_AGY_FIXTURE", stdout.to_string_lossy().as_ref()),
        ("FAKE_AGY_STDERR", words.trim_end()),
        ("FAKE_AGY_EXIT", "1"),
    ]);
    let mut turn = req(&env, "hello");
    turn.model = Some(UNKNOWN_MODEL.into());
    let got = run(&env, turn).await;
    assert!(
        got.iter()
            .any(|e| matches!(e, HarnessEvent::AssistantText { .. })),
        "the run began: {got:?}"
    );
    assert!(failed_as_any_run(&got), "{got:?}");
}

#[tokio::test]
async fn a_schema_file_that_cannot_be_written_fails_with_fixed_words() {
    let (name, value) = fixture("agy_stream_structured.jsonl");
    let env = setup(&[(name, &value)]);
    // `run/schemas` is a file, not a folder.
    std::fs::create_dir_all(env.home.join("run")).unwrap();
    std::fs::write(schemas(&env), "a file\n").unwrap();
    let got = structured(&env, structured_req(&env)).await;
    assert!(
        matches!(&got, Err(HarnessError::Failed(text)) if text == SCHEMA_UNWRITTEN),
        "{got:?}"
    );
    assert!(!env.file("args").exists(), "nothing ran");
}

#[tokio::test]
async fn the_schema_file_is_removed_after_success_failure_and_timeout() {
    let (name, value) = fixture("agy_stream_structured.jsonl");
    let env = setup(&[(name, &value)]);
    let got = structured(&env, structured_req(&env)).await;
    assert!(got.is_ok(), "{got:?}");
    assert!(env.file("schema-copy").is_file(), "agy was given no schema");
    assert!(schemas(&env).is_dir());
    assert_eq!(schema_files(&env), Vec::<String>::new(), "after an answer");

    let (name, value) = fixture("agy_stream_key_refused.jsonl");
    let env = setup(&[(name, &value), ("FAKE_AGY_EXIT", "3")]);
    let got = structured(&env, structured_req(&env)).await;
    assert!(matches!(got, Err(HarnessError::Refused(_))), "{got:?}");
    assert!(env.file("schema-copy").is_file(), "agy was given no schema");
    assert_eq!(schema_files(&env), Vec::<String>::new(), "after a failure");

    // agy prints its answer and does not end: the run is read to its end,
    // so its limit ends it, and agy's group is asked to stop. agy sets its
    // stop trap before it copies its schema, so once the copy is there the
    // stop is seen; a run ended before the copy is tried again, afresh and
    // with a longer limit, as a busy machine can take seconds to start agy.
    for limit in [2, 8, 20].map(Duration::from_secs) {
        let (name, value) = fixture("agy_stream_structured.jsonl");
        let env = setup(&[(name, &value), ("FAKE_AGY_SLEEP", "30")]);
        let mut r = structured_req(&env);
        r.timeout = limit;
        let got = structured(&env, r).await;
        assert!(matches!(got, Err(HarnessError::Timeout)), "{got:?}");
        assert!(schemas(&env).is_dir(), "no schema file was made");
        assert_eq!(schema_files(&env), Vec::<String>::new(), "after the limit");
        if env.file("schema-copy").is_file() {
            wait_for(&env.file("term")).await;
            return;
        }
    }
    panic!("agy never copied its schema within its limit");
}

#[tokio::test]
async fn a_dropped_structured_run_removes_its_schema_file() {
    let (name, value) = fixture("agy_stream_structured.jsonl");
    let env = setup(&[(name, &value), ("FAKE_AGY_SLEEP", "30")]);
    let run = env
        .harness
        .run_structured_from(structured_req(&env), snapshot(&env));
    // Dropped once agy has been given its schema file and waits in its
    // sleep. Dropped as soon as the copy is there, agy could still be
    // running the programs that print its lines; on a busy machine they can
    // outlast the run's stop grace, and its group is then killed before its
    // stop trap writes anything. In its sleep the trap waits on no program.
    let sleeping = env.file("sleeping");
    tokio::select! {
        got = run => panic!("the run ended: {got:?}"),
        () = wait_for(&sleeping) => {}
    }
    assert!(env.file("schema-copy").is_file(), "agy was given no schema");
    assert!(schemas(&env).is_dir(), "no schema file was made");
    assert_eq!(
        schema_files(&env),
        Vec::<String>::new(),
        "after the call was dropped"
    );
    wait_for(&env.file("term")).await;
}

#[tokio::test]
async fn a_structured_run_that_ends_with_no_result_fails() {
    // agy prints its init line and exits 0 with no result.
    let (name, value) = fixture("agy_stream_init_only.jsonl");
    let env = setup(&[(name, &value)]);
    let got = structured(&env, structured_req(&env)).await;
    assert!(
        matches!(&got, Err(HarnessError::Failed(text)) if text == "agy ended without a result"),
        "{got:?}"
    );
}

#[tokio::test]
async fn a_structured_run_stuck_at_init_is_no_first_step() {
    let (name, value) = fixture("agy_stream_init_only.jsonl");
    let mut env = setup(&[(name, &value), ("FAKE_AGY_SLEEP", "30")]);
    env.harness.first_step = Duration::from_millis(300);
    let got = structured(&env, structured_req(&env)).await;
    assert!(matches!(got, Err(HarnessError::NoFirstStep)), "{got:?}");
    assert!(schemas(&env).is_dir(), "no schema file was made");
    assert_eq!(
        schema_files(&env),
        Vec::<String>::new(),
        "the schema file is gone"
    );
}

// The plan run: `agy -p /usage`.

/// A `/usage` line that reads.
const GOOD_LINE: &str = "Gemini Models\tWeekly Limit Remaining\t50%\t2026-12-04T18:00:00Z";

/// What a plan run of `/usage` with the binding's fixed variable said, given
/// `limit`. A test whose subject is not the limit gives it [`RUN_LIMIT`].
async fn plan(env: &Env, limit: Duration) -> PlanRunAnswer {
    let args = ["-p".to_owned(), "/usage".to_owned()];
    let fixed = [("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())];
    let run = run_plan(&env.harness.bin, &args, &fixed, &env.harness.folders, limit);
    tokio::time::timeout(PATIENCE, run)
        .await
        .unwrap_or_else(|_| panic!("the plan run did not end"))
}

/// [`setup`] with `/usage` printing `text`, from a file of its own that lives
/// as long as the returned one.
fn with_usage(text: &str) -> (Env, tempfile::NamedTempFile) {
    with_usage_and(&[], text)
}

/// [`with_usage`] with `extra` added to [`setup`]'s variables.
fn with_usage_and(extra: &[(&str, &str)], text: &str) -> (Env, tempfile::NamedTempFile) {
    let file = tempfile::NamedTempFile::new().unwrap_or_else(|e| panic!("no usage file: {e}"));
    std::fs::write(file.path(), text).unwrap_or_else(|e| panic!("usage file: {e}"));
    let path = file.path().display().to_string();
    let mut vars = vec![("FAKE_AGY_USAGE", path.as_str())];
    vars.extend_from_slice(extra);
    (setup(&vars), file)
}

/// The text of `agy_usage.txt`: four windows, as `/usage` prints them.
fn usage_fixture() -> String {
    std::fs::read_to_string(agy_fixture("agy_usage.txt"))
        .unwrap_or_else(|e| panic!("agy_usage.txt: {e}"))
}

/// Whether a process of the group `leader` leads still runs: the leader
/// itself, or one it started in the background.
fn group_alive(leader: i32) -> bool {
    rustix::process::Pid::from_raw(leader)
        .is_some_and(|pid| rustix::process::test_kill_process_group(pid).is_ok())
}

#[tokio::test]
async fn a_plan_run_reads_the_usage_lines() {
    // The product's limit; the run below has the room every other test's has.
    assert_eq!(PLAN_RUN_TIMEOUT, Duration::from_secs(15));
    let env = setup(&[]);
    let got = plan(&env, RUN_LIMIT).await;
    assert!(
        matches!(&got, PlanRunAnswer::Read(readings) if readings.len() == 4),
        "{got:?}"
    );
    assert_eq!(got, PlanRunAnswer::Read(read_usage(&usage_fixture())));

    // agy's own folder and a log of its own, then the arguments.
    let usage_log = std::fs::read_to_string(env.file("usage-log")).unwrap_or_default();
    let lines: Vec<&str> = usage_log.lines().collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let words: Vec<&str> = lines[0].split(' ').collect();
    let home = env.home.join("agy-home").display().to_string();
    assert_eq!(
        words.get(..3),
        Some(&["--gemini_dir", home.as_str(), "--log-file"][..])
    );
    let log = Path::new(words.get(3).copied().unwrap_or_default());
    let plan_logs = env.home.join("logs").join("agy").join("plan");
    assert_eq!(log.parent(), Some(plan_logs.as_path()));
    assert_eq!(mode_of(&plan_logs), 0o700, "a private folder");
    let name = log.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    assert!(is_log_name(name), "{name}");
    assert_eq!(words.get(4..), Some(&["-p", "/usage"][..]));

    // In agy's plan folder, which is private and holds nothing after.
    let plan_dir = env.home.join("agy-plan");
    let cwd = std::fs::read_to_string(env.file("cwd")).unwrap_or_default();
    assert_eq!(
        Path::new(cwd.trim_end()).canonicalize().ok(),
        plan_dir.canonicalize().ok()
    );
    assert_eq!(mode_of(&plan_dir), 0o700);
    let inside = std::fs::read_dir(&plan_dir)
        .map(Iterator::count)
        .unwrap_or_else(|e| panic!("agy-plan: {e}"));
    assert_eq!(inside, 0, "the plan folder holds nothing");
}

#[tokio::test]
async fn plan_runs_keep_their_own_logs_and_remove_no_turns() {
    let env = setup(&[]);
    let logs = env.home.join("logs").join("agy");
    let plan_logs = logs.join("plan");
    std::fs::create_dir_all(&plan_logs).unwrap();
    let turn_log = |n: usize| format!("20261101T0000{n:02}Z-{n:08x}.log");
    let plan_log = |n: usize| format!("20261102T0000{n:02}Z-{n:08x}.log");
    // The turns' logs at their limit, and three plan logs over theirs.
    for n in 0..LOGS_KEPT {
        std::fs::write(logs.join(turn_log(n)), "a turn's log\n").unwrap();
    }
    for n in 0..PLAN_LOGS_KEPT + 3 {
        std::fs::write(plan_logs.join(plan_log(n)), "a plan run's log\n").unwrap();
    }
    plan(&env, RUN_LIMIT).await;
    let names_in = |folder: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    // Every turn's log is still there.
    let turns = names_in(&logs);
    for n in 0..LOGS_KEPT {
        assert!(turns.contains(&turn_log(n)), "{turns:?}");
    }
    // The plan runs keep their own number: the four oldest are gone, and the
    // run's own is there.
    let plans = names_in(&plan_logs);
    assert_eq!(plans.len(), PLAN_LOGS_KEPT, "{plans:?}");
    for n in 0..4 {
        assert!(!plans.contains(&plan_log(n)), "{plans:?}");
    }
    assert!(plans.contains(&plan_log(4)), "{plans:?}");
    let usage_log = std::fs::read_to_string(env.file("usage-log")).unwrap_or_default();
    let own = usage_log
        .split(' ')
        .nth(3)
        .and_then(|path| Path::new(path).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| panic!("{usage_log:?}"));
    assert!(plans.contains(&own), "{own} not in {plans:?}");
}

#[tokio::test]
async fn the_plan_run_has_the_check_environment() {
    assert!(
        std::env::var_os("HELMSMITH_NO_PROGRAM_LOOKUP").is_some(),
        "cargo sets one in this test's own environment"
    );
    let env = setup(&[]);
    plan(&env, RUN_LIMIT).await;
    // A failure names the variable alone: the list would be this machine's.
    let names = env.names();
    for wanted in ["AGY_CLI_DISABLE_AUTO_UPDATE", "MISE_NOT_FOUND_AUTO_INSTALL"] {
        assert!(names.iter().any(|name| name == wanted), "no {wanted}");
    }
    assert!(
        !names
            .iter()
            .any(|name| name.starts_with("SMITHAGENTS_") || name.starts_with("HELMSMITH_")),
        "a variable of the daemon's own reached agy"
    );
}

#[tokio::test]
async fn a_refused_folder_flag_is_refuses_own_folder() {
    let env = setup(&[("FAKE_AGY_REFUSE_GEMINI_DIR", "1")]);
    assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::RefusesOwnFolder);
}

#[tokio::test]
async fn four_disabled_windows_are_read_and_not_pinned() {
    let text: String = usage_fixture()
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            format!("{}\t{}\tdisabled\t\n", fields[0], fields[1])
        })
        .collect();
    assert_eq!(text.lines().count(), 4, "{text:?}");
    let (env, _usage) = with_usage(&text);
    assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Read(vec![]));
}

#[tokio::test]
async fn anything_else_is_unknown() {
    let env = setup(&[("FAKE_AGY_USAGE_EXIT", "1")]);
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: false },
        "a failure without gemini_dir"
    );
    assert!(env.file("usage-log").is_file(), "agy ran");

    let (env, _usage) = with_usage("");
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: false },
        "nothing printed"
    );
    assert!(env.file("usage-log").is_file(), "agy ran");
}

#[tokio::test]
async fn text_without_a_window_or_a_run_past_the_limit_is_pinned() {
    let (env, _usage) = with_usage("a made-up answer of the model\n");
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: true }
    );

    // Past its limit its whole group is killed, the `sleep` it left running
    // in the background too. The pid is written once that `sleep` runs; on a
    // busy machine 300 ms may end agy before: then a longer limit is tried,
    // until one did.
    let env = setup(&[("FAKE_AGY_USAGE_SLEEP", "30")]);
    let pid_file = env.file("pid");
    for limit in [300, 2_000, 10_000].map(Duration::from_millis) {
        let _ = std::fs::remove_file(&pid_file);
        assert_eq!(
            plan(&env, limit).await,
            PlanRunAnswer::Unknown { pinned: true },
            "{limit:?}"
        );
        let written = std::fs::read_to_string(&pid_file).unwrap_or_default();
        let Ok(pid) = written.trim().parse::<i32>() else {
            continue;
        };
        let start = std::time::Instant::now();
        while group_alive(pid) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "agy's group still runs"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        return;
    }
    panic!("agy never reached its sleep");
}

#[tokio::test]
async fn the_plan_run_logs_no_line_of_agy() {
    let logs = common::logs::logs();
    let env = setup(&[]);
    let got = plan(&env, RUN_LIMIT).await;
    assert!(
        matches!(&got, PlanRunAnswer::Read(readings) if readings.len() == 4),
        "{got:?}"
    );
    let text = logs.text();
    assert!(
        text.contains("agy's plan run was read"),
        "the run's own line was captured"
    );
    // The test's folder holds the home, the program and the usage files.
    let dir = env.dir.path().display().to_string();
    for line in text.lines() {
        assert!(!line.contains("Gemini Models"), "{line}");
        assert!(!line.contains(&dir), "{line}");
    }
}

#[tokio::test]
async fn only_the_first_4_kib_is_read() {
    assert_eq!(read_usage(GOOD_LINE).len(), 1, "the last line reads");
    let filler = format!("{}\n", "x".repeat(99)).repeat(50);
    assert_eq!(filler.len(), 5_000);
    let (env, _usage) = with_usage(&format!("{filler}{GOOD_LINE}\n"));
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: true }
    );
}

#[tokio::test]
async fn a_usage_that_fails_with_agys_refusal_reads_it() {
    let cases = [
        ("error: authentication required", "1", Refusal::NotSignedIn),
        (
            "error: Error 400, Message: API key not valid. Please pass a valid API key.",
            "3",
            Refusal::AuthenticationFailed,
        ),
    ];
    for (stderr, exit, want) in cases {
        let env = setup(&[
            ("FAKE_AGY_USAGE", "/dev/null"),
            ("FAKE_AGY_USAGE_STDERR", stderr),
            ("FAKE_AGY_USAGE_EXIT", exit),
        ]);
        assert_eq!(
            plan(&env, RUN_LIMIT).await,
            PlanRunAnswer::Refused(want),
            "{stderr}"
        );
    }
}

#[tokio::test]
async fn a_refusal_on_a_failed_usages_output_reads_too_but_not_at_exit_0() {
    // A file of `authentication required\n`, as `with_usage` makes one.
    let (env, _usage) =
        with_usage_and(&[("FAKE_AGY_USAGE_EXIT", "1")], "authentication required\n");
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Refused(Refusal::NotSignedIn)
    );
    let (env, _usage) = with_usage("authentication required\n");
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: true },
        "exit 0: maybe a model's answer"
    );
}

/// The text of the log the last plan run of `env` was given (`--log-file`).
fn plan_log_text(env: &Env) -> String {
    let usage_log = std::fs::read_to_string(env.file("usage-log")).unwrap_or_default();
    let run = usage_log.lines().last().unwrap_or_default();
    let log = run
        .split(' ')
        .nth(3)
        .unwrap_or_else(|| panic!("no run's log in the usage log: {usage_log:?}"));
    std::fs::read_to_string(log).unwrap_or_else(|e| panic!("the run's own log: {e}"))
}

#[tokio::test]
async fn agys_not_logged_in_line_is_never_a_reading() {
    // agy's log says this in every signed-in run, as its standard error
    // might: nothing reads it.
    let line = "You are not logged into Antigravity";
    let env = setup(&[("FAKE_AGY_USAGE_STDERR", line), ("FAKE_AGY_LOG_LINE", line)]);
    let got = plan(&env, RUN_LIMIT).await;
    assert!(
        matches!(&got, PlanRunAnswer::Read(readings) if readings.len() == 4),
        "{got:?}"
    );
    assert!(plan_log_text(&env).contains(line), "the run's log has it");
    let env = setup(&[
        ("FAKE_AGY_USAGE", "/dev/null"),
        ("FAKE_AGY_USAGE_STDERR", line),
        ("FAKE_AGY_LOG_LINE", line),
        ("FAKE_AGY_USAGE_EXIT", "1"),
    ]);
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: false }
    );
    assert!(plan_log_text(&env).contains(line), "the run's log has it");
}

#[tokio::test]
async fn a_failure_that_names_neither_refusal_is_unknown() {
    let env = setup(&[
        ("FAKE_AGY_USAGE", "/dev/null"),
        ("FAKE_AGY_USAGE_STDERR", "error: made-up failure"),
        ("FAKE_AGY_USAGE_EXIT", "1"),
    ]);
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Unknown { pinned: false }
    );
}

#[tokio::test]
async fn agys_own_folder_refusal_reads_before_a_refusal_of_its_sign_in() {
    let env = setup(&[
        ("FAKE_AGY_USAGE", "/dev/null"),
        (
            "FAKE_AGY_USAGE_STDERR",
            "error: unknown flag: --gemini_dir\nerror: authentication required",
        ),
        ("FAKE_AGY_USAGE_EXIT", "1"),
    ]);
    assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::RefusesOwnFolder);
}

#[tokio::test]
async fn a_refusal_on_standard_error_reads_before_one_on_the_output() {
    let (env, _usage) = with_usage_and(
        &[
            ("FAKE_AGY_USAGE_STDERR", "error: authentication required"),
            ("FAKE_AGY_USAGE_EXIT", "1"),
        ],
        "API key not valid\n",
    );
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Refused(Refusal::NotSignedIn)
    );
}

#[tokio::test]
async fn a_refused_plan_run_logs_its_kind_and_none_of_its_text() {
    let logs = common::logs::logs();
    let env = setup(&[
        ("FAKE_AGY_USAGE", "/dev/null"),
        (
            "FAKE_AGY_USAGE_STDERR",
            "error: authentication required (made-up-trail-5ecret)",
        ),
        ("FAKE_AGY_USAGE_EXIT", "1"),
    ]);
    assert_eq!(
        plan(&env, RUN_LIMIT).await,
        PlanRunAnswer::Refused(Refusal::NotSignedIn)
    );
    let text = logs.text();
    assert!(
        !logs
            .lines_with(&["agy refused its sign-in", "NotSignedIn"])
            .is_empty(),
        "the kind is logged"
    );
    assert!(!text.contains("made-up-trail-5ecret"), "no text of agy's");
}
