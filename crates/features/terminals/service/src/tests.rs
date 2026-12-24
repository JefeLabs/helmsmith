//! The terminals with no socket attached, over stand-in shells. What a terminal printed is
//! never in a failure's message: a stand-in prints its folder and its environment.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use helmsmith_kernel::child_env::terminal_process_env;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{TerminalKind, TerminalSize, MAX_FRAME_BYTES, REPLAY_BYTES};
use helmsmith_test_support::{pid_alive, shell_script, wait_until_ended};
use tokio::time::{sleep, timeout, Instant};

use super::{EndCause, Launch, TerminalConfig, TerminalError, TerminalLimits, TerminalService};

/// Prints its folder and its environment, then answers each line it reads.
const ECHO: &str = "printf 'ready\\n'; printf 'dir:%s\\n' \"$(pwd -P)\"; env; \
                    while IFS= read -r line; do printf 'got:%s\\n' \"$line\"; done";
/// Starts a process of its own group, then ends with 3 at its first line.
const EXIT: &str =
    "sleep 300 & printf 'child:%s\\n' \"$!\"; printf 'ready\\n'; read -r line; exit 3";
/// Prints without end.
const FLOOD: &str = "while :; do printf '%01024d\\n' 0; done";
/// A sidekick's stand-in: its folder, its arguments' count, and the names (never the values)
/// of the sign-in variables it was given; then it ends with 3 at its first line.
const SIDEKICK: &str = "printf 'sidekick:%s\\n' \"$(pwd -P)\"; printf 'args:%s\\n' \"$#\"; \
                        env | cut -d= -f1 | grep -E '^(CLAUDE_|ANTHROPIC_)' | sed 's/^/var:/'; \
                        printf 'ready\\n'; read -r line; exit 3";
/// Never reads its input.
const IGNORE: &str = "printf 'ready\\n'; sleep 300";
/// Starts a job in a group of its own that keeps the terminal open, as an interactive
/// shell's background job does.
const KEEP: &str = "set -m; sleep 300 & printf 'job:%s\\n' \"$!\"; printf 'ready\\n'; read -r line";

const SIZE: TerminalSize = TerminalSize { cols: 80, rows: 24 };
/// How long any one thing is waited for: only an upper bound, for a busy machine.
const PATIENCE: Duration = Duration::from_secs(10);

/// A service whose shell is a stand-in, and a scratch folder it and the agents' folders are
/// in.
struct World {
    service: TerminalService,
    dir: tempfile::TempDir,
}

impl World {
    fn new(body: &str) -> Self {
        Self::with(body, TerminalLimits::default())
    }

    fn with(body: &str, limits: TerminalLimits) -> Self {
        Self::made(body, limits, None)
    }

    /// A world whose sidekick's program is a stand-in running `sidekick`.
    fn with_sidekick(body: &str, sidekick: &str, limits: TerminalLimits) -> Self {
        Self::made(body, limits, Some(sidekick))
    }

    fn made(body: &str, limits: TerminalLimits, sidekick: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let shell = shell_script(&dir.path().join("shell"), body);
        let sidekick = sidekick.map(|body| shell_script(&dir.path().join("claude"), body));
        let home = dir.path().join("person");
        let folder = dir.path().join("shop-web");
        for made in [&home, &folder] {
            std::fs::create_dir(made).unwrap();
        }
        let snapshot = [
            ("PATH", OsString::from("/usr/bin:/bin")),
            ("HOME", home.into()),
            ("HELMSMITH_SECRET_CANARY__KEY", "canary-secret".into()),
        ];
        let env = terminal_process_env(snapshot.map(|(name, value)| (name.into(), value)));
        let service = TerminalService::new(TerminalConfig {
            shell,
            env,
            limits,
            sidekick,
        });
        Self { service, dir }
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("shop-web")
    }

    fn open(&self, agent: AgentId) -> TerminalId {
        self.service
            .open(agent, &self.folder(), SIZE, &Launch::Shell)
            .unwrap()
            .id
    }

    fn write(&self, agent: AgentId, id: TerminalId, text: &'static str) {
        let input = self.service.input_of(agent, id).unwrap();
        input
            .try_write(Bytes::from_static(text.as_bytes()))
            .unwrap();
    }

    /// The terminal's kept output once it holds `marker`.
    async fn ring_with(&self, agent: AgentId, id: TerminalId, marker: &str) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (bytes, _) = self.service.ring_of(agent, id).await.unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.contains(marker) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "no {marker:?} in {} bytes",
                bytes.len()
            );
            sleep(Duration::from_millis(20)).await;
        }
    }

    /// The process id printed after `marker`.
    async fn pid_after(&self, agent: AgentId, id: TerminalId, marker: &str) -> u32 {
        // `ready` comes after it, so the number is whole.
        let text = self.ring_with(agent, id, "ready").await;
        let line = text.lines().find_map(|line| line.strip_prefix(marker));
        line.unwrap().trim().parse().unwrap()
    }
}

/// Waits until `holds`, for at most `within`.
async fn eventually(what: &str, within: Duration, holds: impl Fn() -> bool) {
    let deadline = Instant::now() + within;
    while !holds() {
        assert!(Instant::now() < deadline, "not in {within:?}: {what}");
        sleep(Duration::from_millis(20)).await;
    }
}

fn limits(per_agent: usize, total: usize) -> TerminalLimits {
    TerminalLimits {
        per_agent,
        total,
        ..TerminalLimits::default()
    }
}

/// A full input frame of whole lines. A terminal that waits for a line drops what comes
/// after a line too long for it; a whole line nobody reads makes it stop reading instead.
fn lines_frame() -> Bytes {
    let line = [b'a'; 63].into_iter().chain(*b"\r");
    line.cycle()
        .take(MAX_FRAME_BYTES)
        .collect::<Vec<_>>()
        .into()
}

/// A job in a group of its own, killed when dropped: nothing else ends it.
struct Job(u32);

impl Drop for Job {
    fn drop(&mut self) {
        let Some(pid) = i32::try_from(self.0)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        else {
            return;
        };
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

#[test]
fn the_limits_are_the_wire_s() {
    let limits = TerminalLimits::default();
    assert_eq!((limits.per_agent, limits.total), (4, 16));
    assert_eq!(limits.replay_bytes, 256 * 1024);
    assert_eq!(limits.detached_for, Duration::from_secs(600));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_starts_in_the_folder_with_no_daemon_secret() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let opened = world
        .service
        .open(agent, &world.folder(), SIZE, &Launch::Shell)
        .unwrap();
    assert_eq!((opened.agent_id, opened.size), (agent, SIZE));
    assert!(!opened.attached);
    assert_eq!(world.service.list(agent), std::slice::from_ref(&opened));
    assert!(world.service.list(AgentId::new()).is_empty());

    world.write(agent, opened.id, "all\r");
    let text = world.ring_with(agent, opened.id, "got:all").await;
    assert!(text.contains("ready"));
    // A temporary folder can be reached through a link.
    let real = std::fs::canonicalize(world.folder()).unwrap();
    let folder = format!("dir:{}\r\n", real.display());
    assert!(text.contains(&folder), "it starts in the agent's folder");
    assert!(text.contains("TERM=xterm-256color"));
    let shell = format!("SHELL={}\r\n", world.dir.path().join("shell").display());
    assert!(text.contains(&shell), "SHELL is the program that runs");
    assert!(!text.contains("canary"), "a daemon's secret reached it");
}

#[tokio::test(flavor = "multi_thread")]
async fn input_reaches_the_shell() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let id = world.open(agent);
    world.write(agent, id, "hello\r");
    world.ring_with(agent, id, "got:hello").await;
    assert!(world.service.input_of(AgentId::new(), id).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_exits_leaves_no_group() {
    let world = World::new(EXIT);
    let agent = AgentId::new();
    let id = world.open(agent);
    let child = world.pid_after(agent, id, "child:").await;
    assert!(pid_alive(child));
    world.write(agent, id, "\r");
    wait_until_ended(child, PATIENCE).unwrap();
    eventually("the terminal leaves the list", PATIENCE, || {
        world.service.list(agent).is_empty()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_kills_the_group() {
    let world = World::new(EXIT);
    let agent = AgentId::new();
    let id = world.open(agent);
    let child = world.pid_after(agent, id, "child:").await;
    let other = world.service.close(AgentId::new(), id).await;
    assert_eq!(other, Err(TerminalError::NotFound), "another agent's");
    timeout(PATIENCE, world.service.close(agent, id))
        .await
        .unwrap()
        .unwrap();
    wait_until_ended(child, PATIENCE).unwrap();
    assert!(world.service.list(agent).is_empty());
    let again = world.service.close(agent, id).await;
    assert_eq!(again, Err(TerminalError::NotFound));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resize_to_zero_is_ignored() {
    let world = World::new("printf 'ready\\n'; while read -r line; do stty size; done");
    let agent = AgentId::new();
    let id = world.open(agent);
    world.ring_with(agent, id, "ready").await;
    let input = world.service.input_of(agent, id).unwrap();
    let given = |cols, rows| {
        input.resize(TerminalSize { cols, rows });
        world.service.list(agent)[0].size
    };
    for (cols, rows) in [(0, 0), (0, 30), (100, 0)] {
        assert_eq!(given(cols, rows), SIZE, "{cols}x{rows}");
    }
    world.write(agent, id, "\r");
    world.ring_with(agent, id, "24 80").await;

    given(100, 30);
    world.write(agent, id, "\r");
    world.ring_with(agent, id, "30 100").await;
    let cut = given(u16::MAX, 30);
    assert_eq!((cut.cols, cut.rows), (1000, 30));
    world.write(agent, id, "\r");
    world.ring_with(agent, id, "30 1000").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn input_to_a_shell_that_does_not_read_is_dropped_not_waited_for() {
    let world = World::new(IGNORE);
    let agent = AgentId::new();
    let id = world.open(agent);
    world.ring_with(agent, id, "ready").await;
    let input = world.service.input_of(agent, id).unwrap();
    let frame = lines_frame();
    let started = Instant::now();
    let answers: Vec<_> = (0..200).map(|_| input.try_write(frame.clone())).collect();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(answers.contains(&Err(TerminalError::InputFull)));
    assert!(answers.contains(&Ok(())));
    assert!((64..=65).contains(&input.queued()), "{}", input.queued());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_limits_are_kept() {
    let world = World::with(IGNORE, limits(2, 3));
    let (mercury, venus) = (AgentId::new(), AgentId::new());
    let open = |agent| {
        let opened = world
            .service
            .open(agent, &world.folder(), SIZE, &Launch::Shell);
        opened.map(|terminal| terminal.id)
    };
    let first = open(mercury).unwrap();
    let second = open(mercury).unwrap();
    assert_eq!(open(mercury), Err(TerminalError::AgentLimit));
    open(venus).unwrap();
    assert_eq!(open(venus), Err(TerminalError::Limit));
    let listed = world.service.list(mercury);
    let listed: Vec<_> = listed.iter().map(|terminal| terminal.id).collect();
    assert_eq!(listed, [first, second], "oldest first");

    let gone = world.dir.path().join("gone");
    let refused = world
        .service
        .open(venus, &gone, SIZE, &Launch::Shell)
        .unwrap_err();
    assert_eq!(refused, TerminalError::FolderGone);
    let flat = TerminalSize { cols: 0, rows: 24 };
    let refused = world
        .service
        .open(venus, &world.folder(), flat, &Launch::Shell);
    assert_eq!(refused.unwrap_err(), TerminalError::InvalidSize);

    // An agent's own limit is over once its terminal is closed.
    world.service.close(mercury, first).await.unwrap();
    eventually("a closed terminal's place is free", PATIENCE, || {
        open(mercury).is_ok()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detached_terminal_ends_after_its_time() {
    let detached_for = Duration::from_millis(300);
    let world = World::with(
        IGNORE,
        TerminalLimits {
            detached_for,
            ..TerminalLimits::default()
        },
    );
    let agent = AgentId::new();
    let started = Instant::now();
    world.open(agent);
    eventually("the terminal leaves the list", PATIENCE, || {
        world.service.list(agent).is_empty()
    })
    .await;
    assert!(started.elapsed() >= detached_for);
}

#[tokio::test(flavor = "multi_thread")]
async fn close_agent_and_shutdown_end_every_terminal() {
    let world = World::new(IGNORE);
    let (mercury, venus) = (AgentId::new(), AgentId::new());
    for agent in [mercury, venus, mercury, venus] {
        world.open(agent);
    }
    let within = |ending| timeout(PATIENCE, ending);
    within(Box::pin(world.service.close_agent(mercury)) as futures::future::BoxFuture<()>)
        .await
        .unwrap();
    assert!(world.service.list(mercury).is_empty());
    assert_eq!(world.service.list(venus).len(), 2);
    within(Box::pin(world.service.shutdown())).await.unwrap();
    assert!(world.service.list(venus).is_empty());
}

/// On one worker, so anything that held it would stop the ticks.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_flood_with_nothing_attached_keeps_the_ring_bounded_and_the_runtime_free() {
    let world = World::new(FLOOD);
    let agent = AgentId::new();
    let id = world.open(agent);
    let ticking = tokio::spawn(async {
        let every = Duration::from_millis(10);
        let mut longest = Duration::ZERO;
        let (started, mut last) = (Instant::now(), Instant::now());
        while started.elapsed() < Duration::from_secs(1) {
            sleep(every).await;
            longest = longest.max(last.elapsed());
            last = Instant::now();
        }
        longest
    });
    let longest = ticking.await.unwrap();
    assert!(longest < Duration::from_millis(500), "{longest:?}");

    let deadline = Instant::now() + PATIENCE;
    let (kept, cut) = loop {
        let (kept, cut) = world.service.ring_of(agent, id).await.unwrap();
        if cut || Instant::now() > deadline {
            break (kept.len(), cut);
        }
        sleep(Duration::from_millis(50)).await;
    };
    assert_eq!((kept, cut), (REPLAY_BYTES, true));
    timeout(PATIENCE, world.service.close(agent, id))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_a_shell_that_reads_no_input_ends_both_threads() {
    let world = World::with(IGNORE, limits(1, 1));
    let agent = AgentId::new();
    let id = world.open(agent);
    world.ring_with(agent, id, "ready").await;
    assert_eq!(world.service.threads_running(), 2);
    // Held past the close, as a socket that has not looked yet holds it.
    let input = world.service.input_of(agent, id).unwrap();
    eventually("its input is full", PATIENCE, || {
        input.try_write(lines_frame()) == Err(TerminalError::InputFull)
    })
    .await;
    timeout(PATIENCE, world.service.close(agent, id))
        .await
        .unwrap()
        .unwrap();
    eventually("both threads end", Duration::from_secs(5), || {
        world.service.threads_running() == 0
    })
    .await;
    assert_eq!(
        input.try_write(Bytes::from_static(b"late")),
        Err(TerminalError::NotFound)
    );
    world.open(agent);
}

/// On macOS the terminal is taken from every process when its session's leader ends, so the
/// threads end with the shell though the job lives on; on Linux they end with the job, and
/// the closed terminal keeps its place until then.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_keeps_the_pty_keeps_its_session_counted() {
    let world = World::with(KEEP, limits(1, 1));
    let agent = AgentId::new();
    let id = world.open(agent);
    let job = Job(world.pid_after(agent, id, "job:").await);
    timeout(PATIENCE, world.service.close(agent, id))
        .await
        .unwrap()
        .unwrap();
    assert!(world.service.list(agent).is_empty());
    assert!(pid_alive(job.0), "the person detached it");
    if cfg!(target_os = "linux") {
        let refused = world
            .service
            .open(agent, &world.folder(), SIZE, &Launch::Shell);
        assert_eq!(refused.unwrap_err(), TerminalError::Limit);
    }
    drop(job);
    eventually("both threads end", Duration::from_secs(5), || {
        world.service.threads_running() == 0
    })
    .await;
    let id = world.open(agent);
    let _job = Job(world.pid_after(agent, id, "job:").await);
    world.service.close(agent, id).await.unwrap();
}

#[test]
fn an_error_says_its_own_sentence_and_code() {
    let not_started = TerminalError::NotStarted(std::io::ErrorKind::PermissionDenied);
    for (error, sentence, code) in [
        (
            TerminalError::NotFound,
            "no such terminal",
            "terminal_not_found",
        ),
        (
            TerminalError::AgentLimit,
            "too many terminals are open",
            "terminal_limit",
        ),
        (
            TerminalError::Limit,
            "too many terminals are open",
            "terminal_limit",
        ),
        (
            TerminalError::FolderGone,
            "the agent's folder is gone",
            "terminal_folder_gone",
        ),
        (
            TerminalError::InvalidSize,
            "a terminal's columns and rows are each between 1 and 1000",
            "invalid_terminal_size",
        ),
        (
            not_started,
            "the shell could not be started",
            "terminal_not_started",
        ),
    ] {
        assert_eq!((error.to_string().as_str(), error.code()), (sentence, code));
    }
    assert_eq!(TerminalError::InputFull.code(), "terminal_input_full");
}

/// No PTY is made while the daemon starts a program, which would inherit it.
#[tokio::test(flavor = "multi_thread")]
async fn no_terminal_opens_while_a_program_starts() {
    let world = World::new(IGNORE);
    let agent = AgentId::new();
    let starting = helmsmith_kernel::process::starting();
    let service = world.service.clone();
    let folder = world.folder();
    let opening =
        tokio::task::spawn_blocking(move || service.open(agent, &folder, SIZE, &Launch::Shell));
    sleep(Duration::from_millis(300)).await;
    assert!(
        !opening.is_finished(),
        "a PTY was made while a program started"
    );
    drop(starting);
    timeout(PATIENCE, opening).await.unwrap().unwrap().unwrap();
}

/// Many times over, a program starts at the moment a terminal's PTY is made, and none of
/// them holds a terminal past its standard descriptors.
#[test]
fn no_program_inherits_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let fds: Vec<String> = (3..64).map(|fd| fd.to_string()).collect();
    let body = format!(
        "for fd in {}; do if [ -t \"$fd\" ]; then printf 'tty:%s\\n' \"$fd\"; fi; done",
        fds.join(" ")
    );
    let looks = shell_script(&dir.path().join("looks"), &body);
    for _ in 0..200 {
        let both = std::sync::Arc::new(std::sync::Barrier::new(2));
        let at_once = std::sync::Arc::clone(&both);
        let making = std::thread::spawn(move || {
            at_once.wait();
            crate::session::open_pty(SIZE).unwrap()
        });
        both.wait();
        let mut command = std::process::Command::new(&looks);
        command
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let child = helmsmith_kernel::process::spawn_std(&mut command).unwrap();
        let said = child.wait_with_output().unwrap();
        drop(making.join().unwrap());
        assert!(said.stdout.is_empty(), "a program held a terminal");
    }
}

/// The agent's folder goes just before the shell starts: the shell never starts elsewhere,
/// the person's home least of all, and the open says the folder is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_gone_at_the_start_never_starts_the_shell_elsewhere() {
    let world = World::new("printf 'started' > \"$HOME/started-in-home\"; sleep 300");
    let agent = AgentId::new();
    let folder = world.folder();
    crate::session::remove_before_spawn(&folder);
    let refused = world.service.open(agent, &folder, SIZE, &Launch::Shell);
    assert_eq!(refused.unwrap_err(), TerminalError::FolderGone);
    assert!(world.service.list(agent).is_empty());
    sleep(Duration::from_millis(500)).await;
    let marker = world.dir.path().join("person/started-in-home");
    assert!(!marker.exists(), "the shell started in the person's home");
    eventually("its threads end", PATIENCE, || {
        world.service.threads_running() == 0
    })
    .await;
}

/// Once the daemon has begun to stop, no terminal opens: nothing would end it.
#[tokio::test(flavor = "multi_thread")]
async fn no_terminal_opens_once_the_daemon_stops() {
    let world = World::new(IGNORE);
    let agent = AgentId::new();
    world.open(agent);
    timeout(PATIENCE, world.service.shutdown()).await.unwrap();
    let refused = world
        .service
        .open(agent, &world.folder(), SIZE, &Launch::Shell);
    assert_eq!(refused.unwrap_err(), TerminalError::Stopping);
    assert_eq!(TerminalError::Stopping.code(), "terminals_unavailable");
    assert!(world.service.list(agent).is_empty());
}

/// A sidekick's environment: the shell's, with what the runtime's Claude Code sign-in
/// resolves to.
fn sign_in(world: &World) -> Launch {
    let mut env = world.service.process_env();
    env.push(("CLAUDE_CONFIG_DIR".into(), "/scratch/claude-config".into()));
    Launch::Sidekick { env }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sidekick_runs_its_program_in_the_folder_with_its_sign_in() {
    let world = World::with_sidekick(ECHO, SIDEKICK, TerminalLimits::default());
    let agent = AgentId::new();
    let opened = world
        .service
        .open(agent, &world.folder(), SIZE, &sign_in(&world))
        .unwrap();
    assert_eq!(opened.kind, TerminalKind::Sidekick);
    let text = world.ring_with(agent, opened.id, "ready").await;
    let real = std::fs::canonicalize(world.folder()).unwrap();
    assert!(
        text.contains(&format!("sidekick:{}", real.display())),
        "{text}"
    );
    assert!(text.contains("args:0"), "a fresh session: no argument");
    assert!(text.contains("var:CLAUDE_CONFIG_DIR"), "its sign-in");
    assert_eq!(world.service.list(agent)[0].kind, TerminalKind::Sidekick);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_never_gets_the_sidekick_s_sign_in() {
    let world = World::with_sidekick(ECHO, SIDEKICK, TerminalLimits::default());
    let agent = AgentId::new();
    world
        .service
        .open(agent, &world.folder(), SIZE, &sign_in(&world))
        .unwrap();
    let shell = world.open(agent);
    world.write(agent, shell, "done\r");
    let text = world.ring_with(agent, shell, "got:done").await;
    assert!(!text.contains("CLAUDE_CONFIG_DIR"), "{text}");
    assert_eq!(world.service.list(agent)[1].kind, TerminalKind::Shell);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_with_no_sidekick_program_refuses_one() {
    let world = World::new(ECHO);
    let refused = world
        .service
        .open(AgentId::new(), &world.folder(), SIZE, &sign_in(&world))
        .unwrap_err();
    assert_eq!(refused, TerminalError::SidekickUnavailable);
    assert_eq!(refused.code(), "sidekick_unavailable");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sidekick_counts_against_the_agent_s_four() {
    let world = World::with_sidekick(IGNORE, SIDEKICK, TerminalLimits::default());
    let agent = AgentId::new();
    for _ in 0..3 {
        world.open(agent);
    }
    world
        .service
        .open(agent, &world.folder(), SIZE, &sign_in(&world))
        .unwrap();
    let refused = world
        .service
        .open(agent, &world.folder(), SIZE, &sign_in(&world))
        .unwrap_err();
    assert_eq!(refused, TerminalError::AgentLimit);
}

/// A program's stand-in: its folder, the count of its arguments and each on its own line, and
/// the names of the variables it was given; then it answers each line it reads, and ends
/// with 3 at `exit`.
const PROGRAM: &str = "printf 'program:%s\\n' \"$(pwd -P)\"; printf 'pid:%s\\n' \"$$\"; \
                       printf 'argc:%s\\n' \"$#\"; for a in \"$@\"; do printf 'arg:%s\\n' \"$a\"; done; \
                       env | cut -d= -f1 | sort | sed 's/^/var:/'; printf 'ready\\n'; \
                       while IFS= read -r line; do [ \"$line\" = exit ] && exit 3; \
                       printf 'got:%s\\n' \"$line\"; done";

impl World {
    /// A program of `kind` running the stand-in at `program`, with `args`, `env` and `keep`.
    fn program(
        &self,
        kind: TerminalKind,
        args: &[&str],
        env: &[(&str, &str)],
        keep: Option<Arc<dyn std::any::Any + Send + Sync>>,
    ) -> Launch {
        let file = shell_script(&self.dir.path().join("program"), PROGRAM);
        Launch::Program {
            kind,
            file,
            args: args.iter().map(OsString::from).collect(),
            env: env
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect(),
            keep,
        }
    }

    fn cli(&self) -> Launch {
        self.program(TerminalKind::Cli, &[], &[("PATH", "/usr/bin:/bin")], None)
    }

    /// A folder of the scratch folder, made.
    fn folder_at(&self, name: &str) -> PathBuf {
        let folder = self.dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_runs_with_its_arguments_in_its_folder() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let launch = world.program(
        TerminalKind::Cli,
        &["--resume", "a b", "$(x)", "--model"],
        &[("PATH", "/usr/bin:/bin"), ("CLI_GIVEN", "one")],
        None,
    );
    let opened = world
        .service
        .open(agent, &world.folder(), SIZE, &launch)
        .unwrap();
    let text = world.ring_with(agent, opened.id, "ready").await;
    let real = std::fs::canonicalize(world.folder()).unwrap();
    assert!(text.contains(&format!("program:{}\r\n", real.display())));
    assert!(text.contains("argc:4\r\n"), "four arguments");
    for arg in ["--resume", "a b", "$(x)", "--model"] {
        assert!(
            text.contains(&format!("arg:{arg}\r\n")),
            "the argument {arg:?}"
        );
    }
    let names: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim_end().strip_prefix("var:"))
        .collect();
    // The given variables, and the terminal's own: what the PTY's shell and the system add.
    for given in ["CLI_GIVEN", "PATH"] {
        assert!(names.contains(&given), "{given}: {names:?}");
    }
    assert!(
        !names.contains(&"HOME"),
        "only the given environment: {names:?}"
    );
    assert!(!text.contains("canary"), "a daemon's secret reached it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_s_kind_is_listed() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let launch = world.cli();
    let opened = world
        .service
        .open(agent, &world.folder(), SIZE, &launch)
        .unwrap();
    assert_eq!(opened.kind, TerminalKind::Cli);
    assert_eq!(world.service.list(agent)[0].kind, TerminalKind::Cli);
    assert_eq!(
        format!("{launch:?}"),
        "Program { kind: \"cli\", arguments: 0, variables: 1, .. }"
    );
}

/// The five ways a program's terminal ends, each told with its cause once its process has
/// been reaped.
#[tokio::test(flavor = "multi_thread")]
async fn the_end_is_told_however_it_ends() {
    for case in [
        "closed",
        "by itself",
        "detached",
        "agent closed",
        "shutdown",
    ] {
        let world = World::with(
            ECHO,
            TerminalLimits {
                detached_for: if case == "detached" {
                    Duration::from_millis(200)
                } else {
                    Duration::from_secs(600)
                },
                ..TerminalLimits::default()
            },
        );
        let agent = AgentId::new();
        let watched = world
            .service
            .open_watched(agent, &world.folder(), SIZE, &world.cli())
            .unwrap();
        let id = watched.terminal.id;
        let leader = watched
            .leader
            .unwrap_or_else(|| panic!("{case}: a process"));
        world.ring_with(agent, id, "ready").await;
        let expected = match case {
            "closed" => {
                world.service.close(agent, id).await.unwrap();
                EndCause::Closed
            }
            "by itself" => {
                world.write(agent, id, "exit\r");
                EndCause::ByItself { code: Some(3) }
            }
            "detached" => EndCause::Closed,
            "agent closed" => {
                world.service.close_agent(agent).await;
                EndCause::Closed
            }
            _ => {
                world.service.shutdown().await;
                EndCause::Shutdown
            }
        };
        let ended = timeout(PATIENCE, watched.end.ended())
            .await
            .unwrap_or_else(|_| panic!("{case}: no end told"));
        assert_eq!(ended.cause, expected, "{case}");
        assert!(
            !pid_alive(leader),
            "{case}: told before its process was reaped"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_answers_at_once_for_a_gone_terminal() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let before = chrono::Utc::now();
    let ended = timeout(
        Duration::from_secs(1),
        world.service.end_of(agent, TerminalId::new()).ended(),
    )
    .await
    .unwrap();
    assert_eq!(ended.cause, EndCause::Closed);
    assert!(ended.at >= before);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_program_keeps_lives_until_it_ends() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let kept: Arc<dyn std::any::Any + Send + Sync> = Arc::new(String::from("a settings file"));
    let launch = world.program(
        TerminalKind::Cli,
        &[],
        &[("PATH", "/usr/bin:/bin")],
        Some(Arc::clone(&kept)),
    );
    let watched = world
        .service
        .open_watched(agent, &world.folder(), SIZE, &launch)
        .unwrap();
    drop(launch);
    world.ring_with(agent, watched.terminal.id, "ready").await;
    assert_eq!(Arc::strong_count(&kept), 2, "held while it runs");
    world.write(agent, watched.terminal.id, "exit\r");
    timeout(PATIENCE, watched.end.ended()).await.unwrap();
    assert_eq!(Arc::strong_count(&kept), 1, "let go once it ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_counts_against_the_agent_s_terminals() {
    let world = World::new(IGNORE);
    let agent = AgentId::new();
    for _ in 0..3 {
        world.open(agent);
    }
    world
        .service
        .open(agent, &world.folder(), SIZE, &world.cli())
        .unwrap();
    let refused = world
        .service
        .open(agent, &world.folder(), SIZE, &Launch::Shell)
        .unwrap_err();
    assert_eq!(refused, TerminalError::AgentLimit);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_watched_leader_is_the_program_s_process() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let watched = world
        .service
        .open_watched(agent, &world.folder(), SIZE, &world.cli())
        .unwrap();
    let pid = world.pid_after(agent, watched.terminal.id, "pid:").await;
    assert_eq!(watched.leader, Some(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_and_a_sidekick_never_share_a_folder() {
    // (where the first runs, where the second opens, whether it opens)
    let cases = [
        ("shop-web", "shop-web", false),
        ("shop-web/app", "shop-web", false),
        ("shop-web", "shop-web/app", false),
        ("shop-web/app", "shop-web/../shop-web/app", false),
        ("shop-web/app", "shop-web/docs", true),
    ];
    for (first_cli, (first, second, opens)) in [true, false]
        .into_iter()
        .flat_map(|first_cli| cases.map(|case| (first_cli, case)))
    {
        let world = World::with_sidekick(IGNORE, SIDEKICK, TerminalLimits::default());
        let (a, b) = (world.folder_at(first), world.folder_at(second));
        let (first_launch, second_launch) = if first_cli {
            (world.cli(), sign_in(&world))
        } else {
            (sign_in(&world), world.cli())
        };
        world
            .service
            .open(AgentId::new(), &a, SIZE, &first_launch)
            .unwrap();
        let answer = world
            .service
            .open(AgentId::new(), &b, SIZE, &second_launch)
            .map(|_| ());
        let expected = match (opens, first_cli) {
            (true, _) => Ok(()),
            (false, true) => Err(TerminalError::FolderInCli),
            (false, false) => Err(TerminalError::SidekickInFolder),
        };
        assert_eq!(
            answer, expected,
            "{first} then {second}, a CLI first: {first_cli}"
        );
    }
    assert_eq!(TerminalError::FolderInCli.code(), "sidekick_in_cli");
    assert_eq!(TerminalError::SidekickInFolder.code(), "cli_unavailable");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_opens_at_once_cannot_both_pass_the_folder_rule() {
    for round in 0..20 {
        let world = Arc::new(World::with_sidekick(
            IGNORE,
            SIDEKICK,
            TerminalLimits::default(),
        ));
        let folder = world.folder();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let runtime = tokio::runtime::Handle::current();
        let open = |cli: bool| {
            let (world, folder, barrier, runtime) = (
                Arc::clone(&world),
                folder.clone(),
                Arc::clone(&barrier),
                runtime.clone(),
            );
            std::thread::spawn(move || {
                let _entered = runtime.enter();
                let launch = if cli { world.cli() } else { sign_in(&world) };
                barrier.wait();
                world
                    .service
                    .open(AgentId::new(), &folder, SIZE, &launch)
                    .is_ok()
            })
        };
        let (cli, sidekick) = (open(true), open(false));
        let opened = [cli.join().unwrap(), sidekick.join().unwrap()];
        assert_eq!(
            opened.iter().filter(|o| **o).count(),
            1,
            "round {round}: {opened:?}"
        );
        world.service.shutdown().await;
    }
}
