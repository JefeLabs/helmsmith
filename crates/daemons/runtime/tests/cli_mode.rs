//! An agent's CLI through the daemon: the daemon's own program, with the CLI's stand-in
//! (`tests/bin/fake-claude-cli`) as its Claude Code.
//!
//! Nothing here reaches the person's Claude Code folder: each world's daemon has a scratch
//! `HOME`, an assigned `CLAUDE_CONFIG_DIR` and `FAKE_CLI_SCRATCH`, all under the world's own
//! temporary folder, and the stand-in refuses to write anywhere else.

mod common;
#[path = "common/flows.rs"]
mod flows_support;

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use flows_support::Must;
use futures::{SinkExt as _, StreamExt as _};
use helmsmith_client::{ensure_daemon_with, Client, EnsureError, SpawnOptions};
use helmsmith_protocol::agent::{AddSourceControl, Agent, AgentState};
use helmsmith_protocol::daemon::read_lockfile;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{Terminal, TerminalKind};
use helmsmith_protocol::VERSION;
use helmsmith_runtime::agents::rows::cli::{CliMark, CliRows};
use helmsmith_runtime::store::Store;
use helmsmith_test_support::{
    daemon_bin, init_repo, no_agy_or_codex, pid_alive, runs_the_daemon_of, stop_daemon,
    wait_until_ended, without_shell_keys, TestHome, READY_PATIENCE,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout_at;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::header;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// How long any one thing is waited for: only an upper bound, for a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// The daemon's variable the assigned `CLAUDE_CONFIG_DIR` is read from.
const CONFIG_VARIABLE: &str = "CLI_TEST_CONFIG";

/// The CLI's stand-in.
fn stand_in() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/bin/fake-claude-cli")
}

/// A turn's stream that starts the session `fake-session` (the stand-in runs fake-claude for
/// a turn).
fn hello_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude_stream_hello.jsonl")
}

/// The stand-in's project folder in the scratch configuration folder.
fn project(scratch: &Scratch) -> PathBuf {
    scratch.config.join("projects/-stand-in")
}

/// Where Claude Code keeps `session`'s log.
fn session_log(scratch: &Scratch, session: &str) -> PathBuf {
    project(scratch).join(format!("{session}.jsonl"))
}

/// Log lines of `session` written now: `prompt` typed and `reply` answered, their ids
/// starting `tag`. `head` comes first when given (a `derived-from` entry).
fn exchange(session: &str, tag: &str, prompt: &str, reply: &str, head: Option<Value>) -> String {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let lines = [
        head,
        Some(json!({
            "parentUuid": null, "isSidechain": false, "cwd": "/path/to/shop-web",
            "sessionId": session, "type": "user",
            "message": {"role": "user", "content": prompt},
            "uuid": format!("{tag}-u"), "timestamp": now,
        })),
        Some(json!({
            "parentUuid": format!("{tag}-u"), "isSidechain": false, "cwd": "/path/to/shop-web",
            "sessionId": session, "type": "assistant",
            "message": {"id": format!("msg_{tag}"), "role": "assistant",
                "content": [{"type": "text", "text": reply}],
                "usage": {"input_tokens": 20, "output_tokens": 6}},
            "uuid": format!("{tag}-a"), "timestamp": now,
        })),
    ];
    lines
        .into_iter()
        .flatten()
        .map(|line| format!("{line}\n"))
        .collect()
}

/// A `derived-from` entry naming `from` as the session a `/clear` left.
fn cleared_from(session: &str, from: &str) -> Value {
    json!({"type": "derived-from", "v": 1, "sessionId": session,
        "sessions": [{"type": "claude_code_session", "id": from, "via": "clear"}]})
}

/// The texts of `rows`.
fn texts(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| row["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The scratch folders a world's daemon is given.
struct Scratch {
    /// The world's own temporary folder.
    root: PathBuf,
    home: PathBuf,
    config: PathBuf,
    args: PathBuf,
}

impl Scratch {
    fn of(test_home: &TestHome) -> Scratch {
        let root = test_home.scratch().to_owned();
        Scratch {
            home: root.join("person"),
            config: root.join("config"),
            args: root.join("cli-args"),
            root,
        }
    }
}

/// A daemon whose Claude Code is the CLI's stand-in, and an agent with a session.
struct World {
    home: TestHome,
    scratch: Scratch,
    options: SpawnOptions,
    client: Client,
    port: u16,
    token: String,
    agent: Agent,
}

impl World {
    async fn start() -> World {
        Self::start_with(Vec::new()).await
    }

    /// [`World::start`], the daemon given `extra` variables too.
    async fn start_with(extra: Vec<(OsString, OsString)>) -> World {
        let home = TestHome::new();
        let scratch = Scratch::of(&home);
        Self::started(home, scratch, extra).await
    }

    async fn started(home: TestHome, scratch: Scratch, extra: Vec<(OsString, OsString)>) -> World {
        for made in [&scratch.home, &scratch.config] {
            std::fs::create_dir_all(made).must();
        }
        // The daemon makes its home only when there is none: one made here is private.
        std::fs::create_dir_all(home.path()).must();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).must();
        let secrets = home.path().join("secrets.toml");
        let table = format!("[agent_env]\nCLAUDE_CONFIG_DIR = {{ env = \"{CONFIG_VARIABLE}\" }}\n");
        std::fs::write(&secrets, table).must();
        std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(0o600)).must();
        let mut args: Vec<OsString> = vec![
            "--claude-bin".into(),
            stand_in().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ];
        args.extend(no_agy_or_codex(home.path()));
        let options = without_shell_keys(&SpawnOptions {
            args,
            env: vec![
                ("HOME".into(), scratch.home.clone().into()),
                (CONFIG_VARIABLE.into(), scratch.config.clone().into()),
                ("FAKE_CLI_SCRATCH".into(), scratch.root.clone().into()),
                ("FAKE_CLI_ARGS_FILE".into(), scratch.args.clone().into()),
                ("FAKE_CLAUDE_FIXTURE".into(), hello_fixture().into()),
            ]
            .into_iter()
            .chain(extra)
            .collect(),
        });
        let client = started_daemon(&home, &options).await;
        let info = read_lockfile(home.path()).must().must();
        let agent = agent_with_a_session(&home, &client).await;
        // The log Claude Code keeps of the agent's session: its first turn's (the stand-in's
        // fake-claude writes none).
        let session = agent.harness_session_id.clone().must();
        std::fs::create_dir_all(project(&scratch)).must();
        std::fs::write(session_log(&scratch, &session), "").must();
        World {
            client,
            port: info.port,
            token: info.token.expose().to_owned(),
            agent,
            home,
            scratch,
            options,
        }
    }

    /// The daemon started again on the same home.
    async fn restart(&mut self) {
        self.client = started_daemon(&self.home, &self.options).await;
        let info = read_lockfile(self.home.path()).must().must();
        self.port = info.port;
        self.token = info.token.expose().to_owned();
    }

    /// The daemon killed with no chance to clean up (SIGKILL), once the lockfile's process is
    /// seen to be this home's daemon.
    fn kill_daemon(&self) {
        use rustix::process::{kill_process, Pid, Signal};
        let info = read_lockfile(self.home.path()).must().must();
        assert!(
            runs_the_daemon_of(info.pid, self.home.path()),
            "not this home's daemon"
        );
        let pid = i32::try_from(info.pid).ok().and_then(Pid::from_raw).must();
        kill_process(pid, Signal::KILL).must();
        wait_until_ended(info.pid, PATIENCE).must();
    }

    /// The store of the stopped daemon's home, read directly.
    async fn store(&self) -> Store {
        Store::open(&self.home.path().join("smithagents.db"))
            .await
            .must()
    }

    /// The agent's CLI rows, through the daemon.
    async fn cli_rows(&self) -> Vec<Value> {
        self.cli_rows_of(self.agent.id).await
    }

    /// Agent `id`'s CLI rows, through the daemon.
    async fn cli_rows_of(&self, id: AgentId) -> Vec<Value> {
        let (status, body) = self
            .ask("GET", &format!("/v1/agents/{id}/messages"), None)
            .await;
        assert_eq!(status, 200, "{body}");
        body.as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|row| row["from_cli"] == json!(true))
            .collect()
    }

    /// Waits until the agent is out of CLI mode.
    async fn until_out_of_cli(&self) {
        self.until_out_of_cli_of(self.agent.id).await;
    }

    /// Waits until agent `id` is out of CLI mode.
    async fn until_out_of_cli_of(&self, id: AgentId) {
        let deadline = Instant::now() + PATIENCE;
        while self.client.get_agent(id).await.must().in_cli.is_some() {
            assert!(Instant::now() < deadline, "the agent stayed in CLI");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn terminals(&self) -> String {
        format!("/v1/agents/{}/terminals", self.agent.id)
    }

    /// One request to the daemon: the answer's status and JSON (`null` when it has none).
    async fn ask(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map_or_else(String::new, |body| body.to_string());
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
             Authorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{body}",
            self.token,
            body.len()
        );
        let exchange = async {
            let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.must();
            stream.write_all(request.as_bytes()).await.must();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).await.must();
            answer
        };
        let answer = tokio::time::timeout(PATIENCE, exchange).await.must();
        let (head, body) = answer.split_once("\r\n\r\n").must();
        let status = head.split_whitespace().nth(1).must().parse().must();
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    /// `POST …/terminals` of `kind`: the status and the answer.
    async fn open_kind(&self, kind: &str) -> (u16, Value) {
        let body = json!({"size": {"cols": 80, "rows": 24}, "kind": kind});
        self.ask("POST", &self.terminals(), Some(body)).await
    }

    async fn open_cli(&self) -> Terminal {
        self.open_cli_of(self.agent.id).await
    }

    /// Opens agent `id`'s CLI. The agent's first turn lets it go just after its state reads
    /// done: an open refused for that turn is tried again, for a while.
    async fn open_cli_of(&self, id: AgentId) -> Terminal {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let body = json!({"size": {"cols": 80, "rows": 24}, "kind": "cli"});
            let (status, body) = self
                .ask("POST", &format!("/v1/agents/{id}/terminals"), Some(body))
                .await;
            let turn_ending = status == 409
                && body["message"] == json!("a turn is already in progress for this agent");
            if turn_ending && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            assert_eq!(status, 201, "{body}");
            return serde_json::from_value(body).must();
        }
    }

    /// Ends agent `id`'s CLI from the chat, and waits until its work is in the chat.
    async fn end_cli_of(&self, id: AgentId, terminal: TerminalId) {
        let (status, _) = self
            .ask(
                "DELETE",
                &format!("/v1/agents/{id}/terminals/{terminal}"),
                None,
            )
            .await;
        assert_eq!(status, 204);
        self.until_out_of_cli_of(id).await;
    }

    async fn connect(&self, terminal: TerminalId) -> Socket {
        self.connect_of(self.agent.id, terminal).await
    }

    async fn connect_of(&self, id: AgentId, terminal: TerminalId) -> Socket {
        let path = format!("/v1/agents/{id}/terminals/{terminal}/stream");
        let mut request = format!("ws://127.0.0.1:{}{path}", self.port)
            .into_client_request()
            .must();
        let bearer = format!("Bearer {}", self.token).parse().must();
        request.headers_mut().insert(header::AUTHORIZATION, bearer);
        let (socket, _) = tokio_tungstenite::connect_async(request).await.must();
        Socket(socket)
    }

    async fn agent_now(&self) -> Agent {
        self.client.get_agent(self.agent.id).await.must()
    }
}

/// A daemon of `home`, started with `options`.
async fn started_daemon(home: &TestHome, options: &SpawnOptions) -> Client {
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        match ensure_daemon_with(home.path(), daemon_bin(), VERSION, options).await {
            Ok(client) => return client,
            Err(EnsureError::StartTimeout { .. }) if Instant::now() < deadline => {}
            Err(e) => panic!("the daemon did not start: {e}"),
        }
    }
}

/// A new agent of a scratch repository, whose first turn (the stand-in's fake-claude) started
/// its session.
async fn agent_with_a_session(home: &TestHome, client: &Client) -> Agent {
    let folder = home.scratch().join("shop-web");
    init_repo(&folder);
    let repo = client.add_repo(&folder, AddSourceControl::Git).await.must();
    let agent = client.create_agent(repo.id).await.must();
    client.send_message(agent.id, "hello").await.must();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let now = client.get_agent(agent.id).await.must();
        let done = !matches!(now.state, AgentState::Working | AgentState::Quiet);
        if done && now.harness_session_id.is_some() {
            return now;
        }
        assert!(
            Instant::now() < deadline,
            "the agent's first turn did not end"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Socket {
    /// What it prints until that holds `marker`.
    async fn read_until(&mut self, marker: &str) -> String {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        let mut text = String::new();
        while !text.contains(marker) {
            match timeout_at(deadline, self.0.next()).await.must() {
                Some(Ok(Message::Binary(more))) => text.push_str(&String::from_utf8_lossy(&more)),
                Some(Ok(_)) => {}
                other => panic!(
                    "it ended with no {marker:?}: {:?}",
                    other.map(|m| m.is_ok())
                ),
            }
        }
        text
    }

    async fn write(&mut self, text: &'static str) {
        self.0.send(Message::binary(text)).await.must();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_terminal_runs_the_stand_in_with_the_line() {
    let w = World::start().await;
    let session = w.agent.harness_session_id.clone().must();
    let terminal = w.open_cli().await;
    assert_eq!(terminal.kind, TerminalKind::Cli);
    let mut socket = w.connect(terminal.id).await;
    socket.read_until("cli-ready").await;
    socket.write("ping\r").await;
    socket.read_until("got:ping").await;
    let args = std::fs::read_to_string(&w.scratch.args).must();
    let args: Vec<&str> = args.lines().collect();
    assert!(!args.contains(&"-p"), "{args:?}");
    assert_eq!(args[..2], ["--resume", session.as_str()]);
    assert_eq!(w.agent_now().await.in_cli, Some(terminal.id));
    let (status, body) = w
        .ask(
            "POST",
            &format!("/v1/agents/{}/messages", w.agent.id),
            Some(json!({"text": "hi"})),
        )
        .await;
    assert_eq!(
        (status, body["error"].clone(), body["message"].clone()),
        (
            409,
            json!("turn_in_progress"),
            json!(format!("{} is in CLI mode.", w.agent.name))
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_to_chat_ends_cli_and_frees_the_agent() {
    let w = World::start().await;
    let terminal = w.open_cli().await;
    let (status, _) = w
        .ask(
            "DELETE",
            &format!("{}/{}", w.terminals(), terminal.id),
            None,
        )
        .await;
    assert_eq!(status, 204);
    let deadline = Instant::now() + PATIENCE;
    while w.agent_now().await.in_cli.is_some() {
        assert!(Instant::now() < deadline, "the agent stayed in CLI");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The session's log holds nothing since the open: only the divider is in the chat.
    let (status, body) = w
        .ask("GET", &format!("/v1/agents/{}/messages", w.agent.id), None)
        .await;
    assert_eq!(status, 200, "{body}");
    let rows = body.as_array().cloned().unwrap_or_default();
    let dividers = rows
        .iter()
        .filter(|row| row["from_cli"] == json!(true))
        .count();
    assert_eq!(dividers, 1, "{body}");
    let (status, body) = w
        .ask(
            "POST",
            &format!("/v1/agents/{}/messages", w.agent.id),
            Some(json!({"text": "next"})),
        )
        .await;
    assert!((200..300).contains(&status), "{status}: {body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sidekick_is_refused_while_cli_is_open() {
    let w = World::start().await;
    w.open_cli().await;
    let (status, body) = w.open_kind("sidekick").await;
    assert_eq!(
        (status, body["error"].clone(), body["message"].clone()),
        (
            409,
            json!("sidekick_in_cli"),
            json!("A sidekick cannot open while this folder is in CLI mode.")
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_route_s_400_names_cli() {
    let w = World::start().await;
    let (status, body) = w
        .ask("POST", &w.terminals(), Some(json!({"kind": "repl"})))
        .await;
    assert_eq!(status, 400);
    let message = body["message"].as_str().must();
    assert!(message.contains("\"cli\""), "{message}");
}

/// Whether `path` lies under `folder`.
fn under(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder)
}

/// The world's daemon is given only scratch folders: its `HOME`, its `CLAUDE_CONFIG_DIR` and
/// `FAKE_CLI_SCRATCH` are under the world's own temporary folder, and its `HOME` is not this
/// process's.
fn assert_scratch(scratch: &Scratch, own_home: Option<&Path>) {
    for (what, path) in [
        ("HOME", &scratch.home),
        ("CLAUDE_CONFIG_DIR", &scratch.config),
        ("FAKE_CLI_SCRATCH", &scratch.root),
    ] {
        assert!(
            under(path, &scratch.root),
            "{what} is not under the scratch folder"
        );
    }
    if let Some(own) = own_home {
        assert_ne!(scratch.home.as_path(), own, "HOME is this process's own");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_world_has_scratch_folders() {
    let w = World::start().await;
    let own = std::env::var_os("HOME").map(PathBuf::from);
    assert_scratch(&w.scratch, own.as_deref());
    drop(w.home);
}

/// Runs the stand-in alone, its configuration folder `config` (none when `None`).
fn run_stand_in(scratch: &Path, config: Option<&Path>) -> std::process::ExitStatus {
    let mut command = Command::new(stand_in());
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("FAKE_CLI_SCRATCH", scratch)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(config) = config {
        command.env("CLAUDE_CONFIG_DIR", config);
    }
    command.arg("--resume").arg("0b6c-session");
    command.status().must()
}

#[test]
fn the_stand_in_writes_nowhere_outside_its_scratch() {
    let scratch = tempfile::tempdir().must();
    let decoy = tempfile::tempdir().must();
    let status = run_stand_in(scratch.path(), Some(decoy.path()));
    assert_eq!(status.code(), Some(97));
    assert!(
        std::fs::read_dir(decoy.path()).must().next().is_none(),
        "it wrote outside its scratch"
    );
    assert_eq!(run_stand_in(scratch.path(), None).code(), Some(97));
    // Inside its scratch it runs, and ends at the end of its input.
    let inside = scratch.path().join("config");
    assert_eq!(run_stand_in(scratch.path(), Some(&inside)).code(), Some(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_graceful_stop_leaves_the_mark_for_the_next_start() {
    let mut w = World::start().await;
    let terminal = w.open_cli().await;
    stop_daemon(w.home.path());
    {
        let store = w.store().await;
        let mark = store.cli_mark(w.agent.id).await.must();
        assert_eq!(
            mark.map(|m| m.terminal),
            Some(terminal.id),
            "the stop cleared the mark"
        );
        store.close().await;
    }
    w.restart().await;
    w.until_out_of_cli().await;
    assert_eq!(w.cli_rows().await.len(), 1, "one divider");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_imports_an_open_cli_before_any_turn() {
    let mut w = World::start().await;
    w.open_cli().await;
    w.kill_daemon();
    w.restart().await;
    // A message at once is refused for CLI, or taken only once the import is done.
    let (status, body) = w
        .ask(
            "POST",
            &format!("/v1/agents/{}/messages", w.agent.id),
            Some(json!({"text": "after"})),
        )
        .await;
    if status == 409 {
        assert_eq!(
            body["message"],
            json!(format!("{} is in CLI mode.", w.agent.name))
        );
    } else {
        assert!((200..300).contains(&status), "{status}: {body}");
    }
    w.until_out_of_cli().await;
    let rows = w.cli_rows().await;
    assert_eq!(rows.len(), 1, "one divider");
    if status != 409 {
        let (_, all) = w
            .ask("GET", &format!("/v1/agents/{}/messages", w.agent.id), None)
            .await;
        let seq_of = |text: &str| {
            all.as_array()
                .must()
                .iter()
                .find(|row| row["text"] == json!(text))
                .map(|row| row["seq"].as_u64().must())
        };
        assert!(
            rows[0]["seq"].as_u64() < seq_of("after"),
            "the turn ran before the import"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_left_running_by_a_killed_daemon_is_ended_first() {
    let home_pid = |w: &World| w.scratch.root.join("cli-pid");
    let mut w = World::start_with(vec![("FAKE_CLI_IGNORE_HUP".into(), "1".into())]).await;
    let pid_file = home_pid(&w);
    // The pid file is the stand-in's own: set for this world's CLIs only.
    w.options
        .env
        .push(("FAKE_CLI_PID_FILE".into(), pid_file.clone().into()));
    stop_daemon(w.home.path());
    w.restart().await;
    let terminal = w.open_cli().await;
    let mut socket = w.connect(terminal.id).await;
    socket.read_until("cli-ready").await;
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .must()
        .trim()
        .parse()
        .must();
    w.kill_daemon();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(pid_alive(pid), "the hang-up ended it: nothing to prove");
    w.restart().await;
    wait_until_ended(pid, PATIENCE).must();
    w.until_out_of_cli().await;
    assert_eq!(w.cli_rows().await.len(), 1, "one divider");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mark_whose_process_is_another_is_never_signalled() {
    let mut w = World::start().await;
    let mut other = Command::new("/bin/sh")
        .args(["-c", "sleep 60"])
        .stdin(Stdio::null())
        .spawn()
        .must();
    stop_daemon(w.home.path());
    {
        let store = w.store().await;
        let mark = CliMark {
            terminal: TerminalId::new(),
            session: w.agent.harness_session_id.clone(),
            progress: None,
            opened_at: chrono::Utc::now(),
            folder: w.agent.worktree_path.clone(),
            config_dir: Some(w.scratch.config.clone()),
            process: Some(helmsmith_kernel::child_env::ProcessMark {
                pid: other.id(),
                started: "Thu Jan  1 00:00:00 1970".into(),
            }),
        };
        store.set_cli_mark(w.agent.id, &mark).await.must();
        store.close().await;
    }
    w.restart().await;
    w.until_out_of_cli().await;
    assert!(
        other.try_wait().must().is_none(),
        "another's process was signalled"
    );
    assert_eq!(w.cli_rows().await.len(), 1, "one divider");
    other.kill().must();
    other.wait().must();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cli_s_log_reaches_the_chat() {
    let w = World::start().await;
    let session = w.agent.harness_session_id.clone().must();
    let terminal = w.open_cli().await;
    let lines = exchange(
        &session,
        "m1",
        "Add a footer to the page.",
        "The footer is in place.",
        None,
    );
    std::fs::write(session_log(&w.scratch, &session), lines).must();
    w.end_cli_of(w.agent.id, terminal.id).await;
    let rows = texts(&w.cli_rows().await);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[0].starts_with("In CLI"), "{rows:?}");
    assert_eq!(
        rows[1..],
        ["Add a footer to the page.", "The footer is in place."]
    );
    assert_eq!(w.agent_now().await.harness_session_id, Some(session));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_session_in_the_same_folder_is_never_imported_or_stored() {
    let w = World::start().await;
    let session = w.agent.harness_session_id.clone().must();
    let terminal = w.open_cli().await;
    let own = exchange(
        &session,
        "m1",
        "Add a footer to the page.",
        "The footer is in place.",
        None,
    );
    std::fs::write(session_log(&w.scratch, &session), own).must();
    // The person's own Claude Code in the same folder, written later, linked to nothing.
    let foreign = exchange("f-person", "f1", "Foreign prompt.", "Foreign reply.", None);
    std::fs::write(session_log(&w.scratch, "f-person"), foreign).must();
    w.end_cli_of(w.agent.id, terminal.id).await;
    let rows = texts(&w.cli_rows().await);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains("Foreign")), "{rows:?}");
    assert_eq!(w.agent_now().await.harness_session_id, Some(session));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_clear_reaches_the_chat_with_cleared_between() {
    let w = World::start().await;
    let session = w.agent.harness_session_id.clone().must();
    let terminal = w.open_cli().await;
    let first = exchange(
        &session,
        "m1",
        "Add a footer to the page.",
        "The footer is in place.",
        None,
    );
    std::fs::write(session_log(&w.scratch, &session), first).must();
    let next = "0b6c0000-0000-4000-8000-000000000002";
    let head = Some(cleared_from(next, &session));
    let second = exchange(
        next,
        "m2",
        "Start the header again.",
        "The header is new.",
        head,
    );
    std::fs::write(session_log(&w.scratch, next), second).must();
    w.end_cli_of(w.agent.id, terminal.id).await;
    let rows = texts(&w.cli_rows().await);
    assert_eq!(
        rows[1..],
        [
            "Add a footer to the page.",
            "The footer is in place.",
            helmsmith_protocol::cli::CLEARED,
            "Start the header again.",
            "The header is new.",
        ],
        "{rows:?}"
    );
    assert_eq!(
        w.agent_now().await.harness_session_id.as_deref(),
        Some(next),
        "the agent goes on in the session CLI ended on"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_cli_of_a_new_agent_reaches_the_chat() {
    let w = World::start().await;
    let fresh = w.client.create_agent(w.agent.repo_id).await.must();
    assert!(fresh.harness_session_id.is_none());
    let terminal = w.open_cli_of(fresh.id).await;
    let mut socket = w.connect_of(fresh.id, terminal.id).await;
    socket.read_until("cli-ready").await;
    let args = std::fs::read_to_string(&w.scratch.args).must();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args[0], "--session-id", "{args:?}");
    let session = args[1].to_owned();
    assert!(!args.contains(&"--resume"), "{args:?}");
    std::fs::write(
        session_log(&w.scratch, &session),
        exchange(
            &session,
            "n1",
            "Sketch the shop's page.",
            "A sketch is ready.",
            None,
        ),
    )
    .must();
    w.end_cli_of(fresh.id, terminal.id).await;
    let rows = texts(&w.cli_rows_of(fresh.id).await);
    assert_eq!(
        rows[1..],
        ["Sketch the shop's page.", "A sketch is ready."],
        "{rows:?}"
    );
    let now = w.client.get_agent(fresh.id).await.must();
    assert_eq!(now.harness_session_id, Some(session));
}
