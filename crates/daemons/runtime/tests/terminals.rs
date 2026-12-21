//! An agent's terminals through the daemon: the routes, the socket, and what ends one.
//!
//! The first tests run the daemon's own program over a stand-in shell, with a scratch folder
//! as the person's home and made-up secrets in its environment. A stand-in prints its folder
//! and its environment, so what a terminal printed is never in a failure's message. The last
//! ones run the routes in process, for what only a store's rows make: a flow run's step
//! agent and a container's.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flow_steps.rs"]
mod flow_steps;
#[path = "common/flows.rs"]
mod flows_support;

use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use axum::http::Method;
use flow_runs::{agent, flow, seq, state_with_runs, trigger};
use flow_steps::StepWorld;
use flows_support::{call, Must};
use futures::{SinkExt as _, StreamExt as _};
use helmsmith_client::{ensure_daemon_with, Client, EnsureError, SpawnOptions};
use helmsmith_kernel::child_env::terminal_process_env;
use helmsmith_protocol::agent::{AddSourceControl, Agent, Isolation};
use helmsmith_protocol::daemon::read_lockfile;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{
    Terminal, TerminalList, TerminalServerFrame, CLOSE_TAKEN_OVER, MAX_TERMINALS_PER_AGENT,
};
use helmsmith_protocol::VERSION;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::api::router;
use helmsmith_runtime::terminals::{TerminalConfig, TerminalLimits, TerminalService};
use helmsmith_test_support::{
    daemon_bin, drop_shell_keys, fake_claude, init_repo, no_agy_or_codex, shell_script,
    stand_in_shell, stop_daemon, wait_until_ended, without_shell_keys, TestHome, READY_PATIENCE,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout_at;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::header;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// Prints its folder and its environment, then answers each line it reads.
const ECHO: &str =
    "printf 'ready\\n'; printf 'dir:%s\\n' \"$(pwd -P)\"; env; printf 'printed\\n'; \
                    while IFS= read -r line; do printf 'got:%s\\n' \"$line\"; done";
/// Prints without end.
const FLOOD: &str = "while :; do printf '%01024d\\n' 0; done";

/// How long any one thing is waited for: only an upper bound, for a busy machine.
const PATIENCE: Duration = Duration::from_secs(20);

/// A daemon over a stand-in shell, and an agent of a scratch repository.
struct World {
    home: TestHome,
    client: Client,
    port: u16,
    token: String,
    agent: Agent,
}

impl World {
    async fn start(shell: &str) -> World {
        let home = TestHome::new();
        let shell = shell_script(&home.scratch().join("shell"), shell);
        let person = home.scratch().join("person");
        std::fs::create_dir(&person).must();
        let mut args: Vec<OsString> = vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
            "--terminal-shell".into(),
            shell.into(),
        ];
        args.extend(no_agy_or_codex(home.path()));
        let options = without_shell_keys(&SpawnOptions {
            args,
            env: vec![
                ("HOME".into(), person.into()),
                (
                    "HELMSMITH_SECRET_CANARY__KEY".into(),
                    "canary-secret".into(),
                ),
                ("HELMSMITH_GIT_TOKEN".into(), "canary-token".into()),
            ],
        });
        let deadline = Instant::now() + READY_PATIENCE;
        let client = loop {
            match ensure_daemon_with(home.path(), daemon_bin(), VERSION, &options).await {
                Ok(client) => break client,
                Err(EnsureError::StartTimeout { .. }) if Instant::now() < deadline => {}
                Err(e) => panic!("the daemon did not start: {e}"),
            }
        };
        let info = read_lockfile(home.path()).must().must();
        let agent = new_agent(&home, &client, "shop-web").await;
        World {
            client,
            port: info.port,
            token: info.token.expose().to_owned(),
            agent,
            home,
        }
    }

    fn terminals(&self) -> String {
        terminals_of(self.agent.id)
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

    async fn open(&self) -> Terminal {
        let (status, body) = self
            .ask("POST", &self.terminals(), Some(size(80, 24)))
            .await;
        assert_eq!(status, 201, "{}", body["error"]);
        serde_json::from_value(body).must()
    }

    async fn list(&self) -> Vec<Terminal> {
        let (status, body) = self.ask("GET", &self.terminals(), None).await;
        assert_eq!(status, 200, "{}", body["error"]);
        serde_json::from_value::<TerminalList>(body)
            .must()
            .terminals
    }

    async fn connect(&self, terminal: TerminalId) -> Socket {
        let path = format!("{}/{terminal}/stream", self.terminals());
        let mut request = format!("ws://127.0.0.1:{}{path}", self.port)
            .into_client_request()
            .must();
        let bearer = format!("Bearer {}", self.token).parse().must();
        request.headers_mut().insert(header::AUTHORIZATION, bearer);
        let (socket, _) = tokio_tungstenite::connect_async(request).await.must();
        Socket(socket)
    }

    /// A socket on `terminal`, its replay read; what that held.
    async fn attach(&self, terminal: TerminalId) -> (Socket, String) {
        let mut socket = self.connect(terminal).await;
        let replayed = socket.replay().await;
        (socket, replayed)
    }
}

async fn new_agent(home: &TestHome, client: &Client, name: &str) -> Agent {
    let folder = home.scratch().join(name);
    init_repo(&folder);
    let repo = client.add_repo(&folder, AddSourceControl::Git).await.must();
    client.create_agent(repo.id).await.must()
}

fn terminals_of(agent: AgentId) -> String {
    format!("/v1/agents/{agent}/terminals")
}

fn size(cols: u16, rows: u16) -> Value {
    json!({"size": {"cols": cols, "rows": rows}})
}

struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Socket {
    /// The next frame that is not a ping or a pong.
    async fn next(&mut self) -> Message {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            match timeout_at(deadline, self.0.next()).await.must() {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(frame) => return frame.must(),
                None => panic!("the socket ended"),
            }
        }
    }

    async fn write(&mut self, text: &'static str) {
        self.0.send(Message::binary(text)).await.must();
    }

    /// The replay's frame, the first, and exactly the bytes it names.
    async fn replay(&mut self) -> String {
        let first: Value = match self.next().await {
            Message::Text(text) => serde_json::from_str(&text).must(),
            _ => panic!("the first frame is not text"),
        };
        assert_eq!(
            (&first["type"], &first["cut"]),
            (&json!("replay"), &json!(false))
        );
        let bytes = first["bytes"].as_u64().must();
        let mut replayed = Vec::new();
        while (replayed.len() as u64) < bytes {
            match self.next().await {
                Message::Binary(more) => replayed.extend_from_slice(&more),
                _ => panic!("a frame inside the replay is not binary"),
            }
        }
        assert_eq!(replayed.len() as u64, bytes);
        String::from_utf8_lossy(&replayed).into_owned()
    }

    /// What it prints until that holds `marker`, after `before`.
    async fn read_until(&mut self, before: String, marker: &str) -> String {
        let mut text = before;
        while !text.contains(marker) {
            match self.next().await {
                Message::Binary(more) => text.push_str(&String::from_utf8_lossy(&more)),
                _ => panic!("it ended with no {marker:?} in {} bytes", text.len()),
            }
        }
        text
    }

    /// The first text frame from here, and then its close code.
    async fn ended(&mut self) -> (String, u16) {
        let last = loop {
            match self.next().await {
                Message::Binary(_) => {}
                Message::Text(text) => break text.as_str().to_owned(),
                _ => panic!("it closed with no end"),
            }
        };
        (last, self.close_code().await)
    }

    async fn close_code(&mut self) -> u16 {
        loop {
            match self.next().await {
                Message::Close(frame) => return frame.must().code.into(),
                Message::Binary(_) => {}
                _ => panic!("a frame after the end"),
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_opens_in_the_agent_s_folder_and_echoes() {
    let world = World::start(ECHO).await;
    assert!(world.list().await.is_empty());
    let opened = world.open().await;
    assert_eq!(opened.agent_id, world.agent.id);
    assert_eq!((opened.size.cols, opened.size.rows), (80, 24));

    let (mut socket, replayed) = world.attach(opened.id).await;
    socket.write("ls-marker\r").await;
    let text = socket.read_until(replayed, "got:ls-marker").await;
    let folder = std::fs::canonicalize(&world.agent.worktree_path).unwrap();
    let folder = format!("dir:{}\r\n", folder.display());
    assert!(text.contains(&folder), "it opens in the agent's folder");
    let listed = world.list().await;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].id == opened.id && listed[0].attached);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_daemon_secret_and_no_path_reach_the_shell_or_the_log() {
    let world = World::start(ECHO).await;
    let terminal = world.open().await.id;
    let (mut socket, replayed) = world.attach(terminal).await;
    socket.write("ls-marker\r").await;
    let text = socket.read_until(replayed, "got:ls-marker").await;
    assert!(text.contains("printed") && text.contains("TERM=xterm-256color"));
    assert!(!text.contains("canary"), "a daemon's secret reached it");
    assert!(
        !text.contains("HELMSMITH_"),
        "a daemon's variable reached it"
    );

    let (status, _) = world
        .ask("DELETE", &format!("{}/{terminal}", world.terminals()), None)
        .await;
    assert_eq!(status, 204);
    let log = world.home.log();
    assert!(log.contains(&terminal.to_string()), "it is named by its id");
    let folder = world.agent.worktree_path.to_str().unwrap();
    let shell = world.home.scratch().join("shell");
    for (what, text) in [
        ("the agent's folder", folder),
        ("the shell", shell.to_str().unwrap()),
        ("a secret", "canary"),
        ("what was typed", "ls-marker"),
        ("the token", &world.token),
    ] {
        assert!(!log.contains(text), "the log holds {what}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_agent_kills_its_terminals() {
    let world = World::start(ECHO).await;
    let first = world.open().await.id;
    world.open().await;
    let (mut socket, _) = world.attach(first).await;
    world.client.close_agent(world.agent.id).await.unwrap();
    let (last, code) = socket.ended().await;
    assert_eq!(
        (last.as_str(), code),
        (r#"{"type":"ended","code":null}"#, 1000)
    );
    let (status, body) = world.ask("GET", &world.terminals(), None).await;
    assert_eq!((status, &body["error"]), (409, &json!("agent_closed")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reattach_gets_the_replay_and_the_shell_lives_on() {
    let world = World::start(ECHO).await;
    let terminal = world.open().await.id;
    let (mut socket, replayed) = world.attach(terminal).await;
    socket.write("one\r").await;
    socket.read_until(replayed, "got:one").await;
    drop(socket);
    let (mut socket, replayed) = world.attach(terminal).await;
    assert!(replayed.contains("got:one"));
    socket.write("two\r").await;
    let live = socket.read_until(String::new(), "got:two").await;
    assert!(!live.contains("got:one"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_socket_takes_over_the_first() {
    let world = World::start(ECHO).await;
    let terminal = world.open().await.id;
    let (mut first, _) = world.attach(terminal).await;
    let (mut second, _) = world.attach(terminal).await;
    assert_eq!(first.close_code().await, CLOSE_TAKEN_OVER);
    second.write("still\r").await;
    second.read_until(String::new(), "got:still").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flooding_terminal_leaves_the_daemon_answering() {
    let world = World::start(FLOOD).await;
    let terminal = world.open().await.id;
    let _unread = world.connect(terminal).await;
    for _ in 0..10 {
        let asked = Instant::now();
        let (status, _) = world.ask("GET", "/v1/health", None).await;
        assert_eq!(status, 200);
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_refusals_have_their_codes() {
    let world = World::start(ECHO).await;
    let other = new_agent(&world.home, &world.client, "shop-api").await;
    let terminals = world.terminals();
    let mut ids = Vec::new();
    for _ in 0..MAX_TERMINALS_PER_AGENT {
        ids.push(world.open().await.id);
    }
    let unknown = TerminalId::new();
    let theirs = format!("{}/{}", terminals_of(other.id), ids[0]);
    for (method, path, body, status, code) in [
        (
            "DELETE",
            format!("{terminals}/{unknown}"),
            None,
            404,
            "terminal_not_found",
        ),
        // Another agent's terminal is not found under this one.
        ("DELETE", theirs, None, 404, "terminal_not_found"),
        ("DELETE", format!("{terminals}/x"), None, 400, "bad_request"),
        (
            "POST",
            terminals.clone(),
            Some(size(80, 24)),
            409,
            "terminal_limit",
        ),
        (
            "POST",
            terminals.clone(),
            Some(size(0, 24)),
            400,
            "invalid_terminal_size",
        ),
        (
            "POST",
            terminals.clone(),
            Some(json!({})),
            400,
            "bad_request",
        ),
        (
            "POST",
            terminals_of(AgentId::new()),
            Some(size(80, 24)),
            404,
            "agent_not_found",
        ),
    ] {
        let (answered, body) = world.ask(method, &path, body).await;
        assert_eq!(
            (answered, &body["error"]),
            (status, &json!(code)),
            "{method}"
        );
    }
    assert_eq!(world.list().await.len(), MAX_TERMINALS_PER_AGENT);

    // The socket's refusals are plain answers, before the upgrade.
    let mut request = format!("ws://127.0.0.1:{}{terminals}/{unknown}/stream", world.port)
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {}", world.token).parse().unwrap();
    request.headers_mut().insert(header::AUTHORIZATION, bearer);
    let refused = tokio_tungstenite::connect_async(request).await;
    let Err(tokio_tungstenite::tungstenite::Error::Http(answer)) = refused else {
        panic!("a socket on a terminal that is not there");
    };
    assert_eq!(answer.status(), 404);

    std::fs::rename(&other.worktree_path, world.home.scratch().join("moved")).unwrap();
    let (status, body) = world
        .ask("POST", &terminals_of(other.id), Some(size(80, 24)))
        .await;
    assert_eq!(
        (status, &body["error"]),
        (409, &json!("terminal_folder_gone"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_ends_the_terminal() {
    let world = World::start(ECHO).await;
    let terminal = world.open().await.id;
    let (mut socket, _) = world.attach(terminal).await;
    let path = format!("{}/{terminal}", world.terminals());
    let (status, _) = world.ask("DELETE", &path, None).await;
    assert_eq!(status, 204);
    let (last, code) = socket.ended().await;
    let last: TerminalServerFrame = serde_json::from_str(&last).unwrap();
    assert_eq!(
        (last, code),
        (TerminalServerFrame::Ended { code: None }, 1000)
    );
    assert!(world.list().await.is_empty());
}

/// Its shell is asked to end, so whoever is attached is told, and nothing of it is left.
#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_that_stops_ends_its_terminals() {
    let world = World::start("printf 'pid:%s\\nready\\n' \"$$\"; sleep 300").await;
    let terminal = world.open().await.id;
    let (mut socket, replayed) = world.attach(terminal).await;
    let text = socket.read_until(replayed, "ready").await;
    let shell = text.lines().find_map(|line| line.strip_prefix("pid:"));
    let shell: u32 = shell.unwrap().trim().parse().unwrap();
    let home = world.home.path().to_owned();
    let stopping = tokio::task::spawn_blocking(move || stop_daemon(&home));
    let (last, code) = socket.ended().await;
    assert_eq!(
        (last.as_str(), code),
        (r#"{"type":"ended","code":null}"#, 1000)
    );
    wait_until_ended(shell, PATIENCE).unwrap();
    stopping.await.unwrap();
}

/// A daemon given a file that is no program stops at its start and names no path. It is
/// started as every test daemon is, with a scratch home folder and each program's flag, and
/// waited for within a bound: should the check ever come later, it still runs no real
/// program and leaves nothing running.
#[test]
fn a_shell_that_is_no_program_stops_the_start() {
    let home = TestHome::new();
    let plain = home.scratch().join("plain");
    std::fs::write(&plain, "not a program\n").unwrap();
    let person = home.scratch().join("person");
    std::fs::create_dir(&person).unwrap();
    let said_to = home.scratch().join("stderr");
    let mut command = Command::new(daemon_bin());
    drop_shell_keys(&mut command)
        .arg("--home")
        .arg(home.path())
        .arg("--claude-bin")
        .arg(fake_claude())
        .args(no_agy_or_codex(home.path()))
        .args(["--idle-timeout-secs", "5", "--terminal-shell"])
        .arg(&plain)
        .env("HOME", &person)
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&said_to).unwrap());
    let mut daemon = command.spawn().unwrap();
    let deadline = Instant::now() + PATIENCE;
    let stopped = loop {
        if let Some(status) = daemon.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = daemon.kill();
            let _ = daemon.wait();
            panic!("the daemon did not stop within {PATIENCE:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(!stopped.success());
    let said = std::fs::read_to_string(&said_to).unwrap();
    assert!(said.contains("helmsmithd: the terminal shell given is not an executable file\n"));
    assert!(!said.contains(plain.to_str().unwrap()), "it names no path");
    assert!(!home.path().exists(), "nothing was made");
}

/// The world of the in-process tests. It gives this whole process another home folder, so
/// the daemon's program, which cargo may have to build, is found before that.
async fn in_process() -> StepWorld {
    daemon_bin();
    StepWorld::with_steps().await
}

/// The terminals of an in-process daemon, over the stand-in every test daemon is given.
fn terminals() -> TerminalService {
    let path = [(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    TerminalService::new(TerminalConfig {
        shell: stand_in_shell().to_owned(),
        env: terminal_process_env(path),
        limits: TerminalLimits::default(),
    })
}

/// `POST` of a terminal for `agent`: the status and the error's code.
async fn opened(app: &axum::Router, agent: AgentId) -> (u16, Value) {
    let path = terminals_of(agent);
    let (status, body) = call(app, Method::POST, &path, Some(size(80, 24))).await;
    (status, body["error"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flow_run_s_step_agent_is_refused_a_terminal() {
    let s = in_process().await;
    let run = s
        .start_flow(flow(vec![trigger("t"), agent("a")], vec![seq("t", "a")]))
        .await;
    let step = s.agent_of(&run, "a").await;
    let persons = s.fx.agents.create_agent(s.web.id).await.unwrap();
    let terminals = terminals();
    let mut state = state_with_runs(&s).await;
    state.terminals = Some(terminals.clone());
    let app = router(state);

    assert_eq!(opened(&app, step).await, (409, json!("terminal_flow_step")));
    assert!(terminals.list(step).is_empty());
    let (status, body) = call(&app, Method::GET, &terminals_of(step), None).await;
    assert_eq!(
        (status, &body["error"]),
        (409, &json!("terminal_flow_step"))
    );
    assert_eq!(opened(&app, persons.id).await, (201, Value::Null));
    terminals.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_container_agent_is_refused_and_a_daemon_with_no_terminals_says_so() {
    let s = in_process().await;
    let persons = s.fx.agents.create_agent(s.web.id).await.unwrap();
    let contained = Agent {
        id: AgentId::new(),
        name: "Venus".into(),
        isolation: Isolation::Container,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        ..persons.clone()
    };
    s.fx.store.insert_agent(&contained).await.unwrap();
    let mut state = state_with_runs(&s).await;
    let without = router(state.clone());
    let refused = (503, json!("terminals_unavailable"));
    assert_eq!(opened(&without, persons.id).await, refused);

    state.terminals = Some(terminals());
    let app = router(state);
    let refused = (409, json!("terminal_unavailable"));
    assert_eq!(opened(&app, contained.id).await, refused);
}
