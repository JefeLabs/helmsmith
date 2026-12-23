//! The daemon's terminals: the shells it runs in agents' folders, each in a PTY of its own.
//!
//! A terminal is the daemon's, not a connection's: it lives until it is closed, its agent is
//! closed, the daemon stops, its shell ends, or nothing has been attached to it for
//! [`TerminalLimits::detached_for`]. A daemon that crashes ends them too: the system hangs up
//! a session when the last descriptor of its PTY's other side closes.
//!
//! Nothing here logs a folder, a shell's program, a size or a byte of what is typed or
//! printed, nor a [`portable_pty::CommandBuilder`], whose `Debug` shows its environment: a
//! terminal is named by its id, and a failure by its [`io::ErrorKind`].

mod ring;
mod session;
mod shell;
pub mod socket;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::{join_all, BoxFuture};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{
    Terminal, TerminalKind, TerminalSize, MAX_TERMINALS, MAX_TERMINALS_PER_AGENT,
    MAX_TERMINAL_SIDE, REPLAY_BYTES,
};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use session::{Attachment, Output, TerminalInput, LINGER_LOG_AFTER};
pub use shell::{resolve_shell, ShellNotExecutable};

use session::{Control, Counts, NotStarted, Slot};

/// How long a terminal nothing is attached to is kept.
const DETACHED_FOR: Duration = Duration::from_secs(10 * 60);

/// Whether an agent is open.
pub type StillOpen = Arc<dyn Fn(AgentId) -> BoxFuture<'static, bool> + Send + Sync>;

/// What every terminal of a daemon is started with.
pub struct TerminalConfig {
    /// The shell's program: [`resolve_shell`]'s answer, found once at the daemon's start.
    pub shell: PathBuf,
    /// [`terminal_process_env`](helmsmith_kernel::child_env::terminal_process_env) of the
    /// daemon's environment.
    pub env: Vec<(OsString, OsString)>,
    pub limits: TerminalLimits,
    /// The program a sidekick runs: the daemon's own Claude Code (`--claude-bin`). `None`:
    /// this daemon starts no sidekick.
    pub sidekick: Option<PathBuf>,
}

/// What a new terminal runs.
#[derive(Clone)]
pub enum Launch {
    /// The shell, as a login shell.
    Shell,
    /// A sidekick: [`TerminalConfig::sidekick`], with `env` as its whole environment: the
    /// shell's ([`TerminalService::process_env`]) made a turn's of Claude Code, with its
    /// sign-in. Never logged: the values are secrets.
    Sidekick { env: Vec<(OsString, OsString)> },
    /// A program its caller built: `file` with `args`, `env` as its whole environment, in the
    /// terminal's folder. `keep` is held until the program has been reaped (the files its
    /// line names, for one). Never logged: the arguments and values can be secrets.
    Program {
        kind: TerminalKind,
        file: PathBuf,
        args: Vec<OsString>,
        env: Vec<(OsString, OsString)>,
        keep: Option<Arc<dyn std::any::Any + Send + Sync>>,
    },
}

impl Launch {
    /// The kind the wire names it by.
    pub fn kind(&self) -> TerminalKind {
        match self {
            Self::Shell => TerminalKind::Shell,
            Self::Sidekick { .. } => TerminalKind::Sidekick,
            Self::Program { kind, .. } => *kind,
        }
    }
}

impl std::fmt::Debug for Launch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A sidekick's variables are secrets, and a program's arguments may be: only their
        // counts are shown.
        match self {
            Self::Shell => f.write_str("Shell"),
            Self::Sidekick { env } => f
                .debug_struct("Sidekick")
                .field("variables", &env.len())
                .finish(),
            Self::Program {
                kind, args, env, ..
            } => f
                .debug_struct("Program")
                .field("kind", &kind_word(*kind))
                .field("arguments", &args.len())
                .field("variables", &env.len())
                .finish_non_exhaustive(),
        }
    }
}

/// The word the wire names `kind` by.
fn kind_word(kind: TerminalKind) -> &'static str {
    match kind {
        TerminalKind::Shell => "shell",
        TerminalKind::Sidekick => "sidekick",
        TerminalKind::Cli => "cli",
    }
}

/// Why a terminal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCause {
    /// Its program ended, or let its terminal go. `code`: its exit code, when no signal
    /// ended it.
    ByItself { code: Option<i32> },
    /// It was closed: asked to, its agent closed, or nothing attached for too long.
    Closed,
    /// The daemon stops ([`TerminalService::shutdown`]); a terminal that ends in any way
    /// once that has begun reads this.
    Shutdown,
}

/// How and when a terminal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub cause: EndCause,
    pub at: DateTime<Utc>,
}

/// A terminal's end, to wait for: told once its process has been reaped.
pub struct TerminalEnd(Option<watch::Receiver<Option<Ended>>>);

impl TerminalEnd {
    /// How and when the terminal ended, once it has; at once, as closed now, for a terminal
    /// that is gone.
    pub async fn ended(self) -> Ended {
        let gone = || Ended {
            cause: EndCause::Closed,
            at: Utc::now(),
        };
        let Some(mut told) = self.0 else {
            return gone();
        };
        let told = told.wait_for(Option::is_some).await.map(|ended| *ended);
        match told {
            Ok(Some(ended)) => ended,
            Ok(None) | Err(_) => gone(),
        }
    }
}

impl std::fmt::Debug for TerminalEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TerminalEnd")
    }
}

/// A terminal just opened, with what tells its end and the process it runs (which leads
/// its group).
#[derive(Debug)]
pub struct Watched {
    pub terminal: Terminal,
    pub end: TerminalEnd,
    pub leader: Option<u32>,
}

/// How many terminals there may be, and how much of each is kept for how long.
#[derive(Debug, Clone, Copy)]
pub struct TerminalLimits {
    /// The most terminals of one agent.
    pub per_agent: usize,
    /// The most terminals of the daemon, a closed one counted until its threads end.
    pub total: usize,
    /// The most bytes kept of a terminal's output.
    pub replay_bytes: usize,
    /// How long a terminal with nothing attached is kept.
    pub detached_for: Duration,
}

impl Default for TerminalLimits {
    fn default() -> Self {
        Self {
            per_agent: MAX_TERMINALS_PER_AGENT,
            total: MAX_TERMINALS,
            replay_bytes: REPLAY_BYTES,
            detached_for: DETACHED_FOR,
        }
    }
}

/// Why a terminal could not be opened, found or written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TerminalError {
    #[error("no such terminal")]
    NotFound,
    /// The agent has as many terminals as one may.
    #[error("too many terminals are open")]
    AgentLimit,
    /// The daemon has as many terminals as it may.
    #[error("too many terminals are open")]
    Limit,
    #[error("the agent's folder is gone")]
    FolderGone,
    #[error("a terminal's columns and rows are each between 1 and {MAX_TERMINAL_SIDE}")]
    InvalidSize,
    /// The shell does not read its input, and what may wait for it is full. Never answered
    /// to a request.
    #[error("the terminal's input is full")]
    InputFull,
    /// Another attach has taken the terminal. Never answered to a request.
    #[error("the terminal was taken by another attach")]
    TakenOver,
    #[error("the shell could not be started")]
    NotStarted(io::ErrorKind),
    /// The daemon has begun to stop: nothing would end a terminal opened now.
    #[error("this daemon runs no terminals")]
    Stopping,
    /// A sidekick was asked for, and the runtime's Claude Code is not ready: its sign-in is
    /// held or cannot be resolved, or this daemon has no program for it.
    #[error("claude code is not ready on this runtime")]
    SidekickUnavailable,
    /// A CLI was asked for in a folder a sidekick runs in, or one that holds it or is held
    /// by it.
    #[error("a sidekick runs in this folder")]
    SidekickInFolder,
    /// A sidekick was asked for in a folder a CLI runs in, or one that holds it or is held
    /// by it.
    #[error("{}", helmsmith_protocol::cli::SIDEKICK_IN_CLI_SENTENCE)]
    FolderInCli,
}

impl TerminalError {
    /// The stable code this error is answered and logged with.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "terminal_not_found",
            Self::AgentLimit | Self::Limit => "terminal_limit",
            Self::FolderGone => "terminal_folder_gone",
            Self::InvalidSize => "invalid_terminal_size",
            Self::InputFull => "terminal_input_full",
            Self::TakenOver => "terminal_taken_over",
            Self::NotStarted(_) => "terminal_not_started",
            Self::Stopping => "terminals_unavailable",
            Self::SidekickUnavailable => "sidekick_unavailable",
            Self::SidekickInFolder => helmsmith_protocol::cli::CLI_UNAVAILABLE,
            Self::FolderInCli => helmsmith_protocol::cli::SIDEKICK_IN_CLI,
        }
    }
}

/// One running terminal, as the table has it.
struct Entry {
    id: TerminalId,
    agent: AgentId,
    created_at: DateTime<Utc>,
    control: mpsc::Sender<Control>,
    input: TerminalInput,
    kind: TerminalKind,
    /// The folder it was opened in, made absolute with `.` and `..` taken out.
    folder: PathBuf,
    /// Told once it has ended.
    end: watch::Receiver<Option<Ended>>,
    _slot: Arc<Slot>,
}

impl Entry {
    fn terminal(&self) -> Terminal {
        Terminal {
            id: self.id,
            agent_id: self.agent,
            size: self.input.size(),
            created_at: self.created_at,
            attached: self.input.attached(),
            kind: self.kind,
        }
    }
}

struct Inner {
    config: TerminalConfig,
    /// The running terminals, oldest first.
    table: Mutex<Vec<Entry>>,
    counts: Arc<Counts>,
    /// Set under the table's lock when the daemon begins to stop.
    stopping: Arc<AtomicBool>,
}

impl Inner {
    fn table(&self) -> MutexGuard<'_, Vec<Entry>> {
        // An entry is added or removed whole, so a poisoned lock is still usable.
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The daemon's terminals. Cheap to clone; every clone is the same terminals.
#[derive(Clone)]
pub struct TerminalService(Arc<Inner>);

impl TerminalService {
    pub fn new(config: TerminalConfig) -> Self {
        Self(Arc::new(Inner {
            config,
            table: Mutex::default(),
            counts: Arc::default(),
            stopping: Arc::new(AtomicBool::new(false)),
        }))
    }

    /// What a shell is given: the daemon's environment without its own variables, read once
    /// at its start. A sidekick's environment is made from it.
    pub fn process_env(&self) -> Vec<(OsString, OsString)> {
        self.0.config.env.clone()
    }

    /// Starts a shell in `folder`, for `agent`, on the current tokio runtime.
    ///
    /// # Errors
    ///
    /// As [`Self::open_watched`].
    pub fn open(
        &self,
        agent: AgentId,
        folder: &Path,
        size: TerminalSize,
        launch: &Launch,
    ) -> Result<Terminal, TerminalError> {
        self.open_watched(agent, folder, size, launch)
            .map(|watched| watched.terminal)
    }

    /// Starts what `launch` runs in `folder`, for `agent`, on the current tokio runtime, and
    /// answers it with its end and its process. A CLI and a sidekick never run in the same
    /// folder, nor in one that holds the other's: that is decided under the table's lock, so
    /// two opens at once cannot both pass.
    ///
    /// # Errors
    ///
    /// [`TerminalError::InvalidSize`], [`TerminalError::FolderGone`],
    /// [`TerminalError::SidekickInFolder`] or [`TerminalError::FolderInCli`],
    /// [`TerminalError::AgentLimit`] and [`TerminalError::Limit`] when nothing was started,
    /// in this order, [`TerminalError::Stopping`] once the daemon has begun to stop, and
    /// [`TerminalError::NotStarted`] when the system refused to.
    pub fn open_watched(
        &self,
        agent: AgentId,
        folder: &Path,
        size: TerminalSize,
        launch: &Launch,
    ) -> Result<Watched, TerminalError> {
        if !size.is_valid() {
            return Err(TerminalError::InvalidSize);
        }
        if matches!(launch, Launch::Sidekick { .. }) && self.0.config.sidekick.is_none() {
            return Err(TerminalError::SidekickUnavailable);
        }
        // Without this the shell would start in the person's home and say nothing of it.
        if !folder.is_dir() {
            return Err(TerminalError::FolderGone);
        }
        let config = &self.0.config;
        // Held until the terminal is in the table: two opens at once cannot both take the
        // last place, and a shell that ends at once is removed only after it was added.
        let mut table = self.0.table();
        if self.0.stopping.load(Ordering::SeqCst) {
            return Err(TerminalError::Stopping);
        }
        let plain = plain_folder(folder);
        folder_rule(&table, launch.kind(), &plain)?;
        let of_agent = table.iter().filter(|entry| entry.agent == agent).count();
        if of_agent >= config.limits.per_agent {
            return Err(TerminalError::AgentLimit);
        }
        let slot = Slot::take(&self.0.counts, config.limits.total).ok_or(TerminalError::Limit)?;
        let id = TerminalId::new();
        let inner = Arc::downgrade(&self.0);
        let on_end = move || {
            if let Some(inner) = inner.upgrade() {
                inner.table().retain(|entry| entry.id != id);
            }
        };
        let (told, end) = watch::channel(None);
        let watch = session::Watch {
            told,
            stopping: Arc::clone(&self.0.stopping),
        };
        let started = session::spawn(config, id, folder, size, launch, &slot, watch, on_end)
            .map_err(|refused| match refused {
                NotStarted::FolderGone => TerminalError::FolderGone,
                NotStarted::Failed(kind) => {
                    tracing::warn!(agent_id = %agent, ?kind, "terminal_not_started");
                    TerminalError::NotStarted(kind)
                }
            })?;
        let entry = Entry {
            id,
            agent,
            created_at: Utc::now(),
            control: started.control,
            input: started.input,
            kind: launch.kind(),
            folder: plain,
            end: end.clone(),
            _slot: slot,
        };
        let terminal = entry.terminal();
        table.push(entry);
        let kind = kind_word(launch.kind());
        tracing::info!(agent_id = %agent, terminal_id = %id, kind, pid = ?started.leader, "a terminal opened");
        Ok(Watched {
            terminal,
            end: TerminalEnd(Some(end)),
            leader: started.leader,
        })
    }

    /// The end of `agent`'s terminal `id`, to wait for; one that is gone answers at once.
    pub fn end_of(&self, agent: AgentId, id: TerminalId) -> TerminalEnd {
        TerminalEnd(self.of(agent, id, |entry| entry.end.clone()))
    }

    /// The running terminals of `agent`, oldest first.
    pub fn list(&self, agent: AgentId) -> Vec<Terminal> {
        self.0
            .table()
            .iter()
            .filter(|entry| entry.agent == agent)
            .map(Entry::terminal)
            .collect()
    }

    /// Ends the terminal: its shell's process group is hung up, asked to stop, and killed
    /// when it has not within [`STOP_GRACE`](helmsmith_kernel::child_env::STOP_GRACE).
    /// Answers once it has ended.
    ///
    /// # Errors
    ///
    /// [`TerminalError::NotFound`] when `agent` has no such terminal.
    pub async fn close(&self, agent: AgentId, id: TerminalId) -> Result<(), TerminalError> {
        let control = self
            .of(agent, id, |entry| entry.control.clone())
            .ok_or(TerminalError::NotFound)?;
        end(control).await;
        Ok(())
    }

    /// Takes the terminal for a new socket; the one attached before is told so
    /// ([`Attachment::taken_over`]). The replay and the change of socket are one step, so
    /// every byte the shell printed is in the replay or comes after it, once.
    ///
    /// # Errors
    ///
    /// [`TerminalError::NotFound`] when `agent` has no such terminal, or it is ending.
    pub async fn attach(
        &self,
        agent: AgentId,
        id: TerminalId,
    ) -> Result<Attachment, TerminalError> {
        let control = self
            .of(agent, id, |entry| entry.control.clone())
            .ok_or(TerminalError::NotFound)?;
        let (reply, attached) = oneshot::channel();
        control
            .send(Control::Attach(reply))
            .await
            .map_err(|_| TerminalError::NotFound)?;
        // A pump that ends drops the question.
        attached.await.map_err(|_| TerminalError::NotFound)
    }

    /// Ends every terminal of `agent`, at once, each as [`Self::close`] does.
    pub async fn close_agent(&self, agent: AgentId) {
        self.close_all(|entry| entry.agent == agent).await;
    }

    /// Ends every terminal, at once, each as [`Self::close`] does, and opens none from now
    /// on: the daemon stops.
    pub async fn shutdown(&self) {
        // Under the table's lock: an open either is in the table, and is ended here, or
        // finds this and is refused.
        let table = self.0.table();
        self.0.stopping.store(true, Ordering::SeqCst);
        drop(table);
        self.close_all(|_| true).await;
    }

    /// Ends the terminals of each agent that `live` says was closed, until `cancel`. When
    /// events were missed, ends those of each agent that `still_open` says is not. It is a
    /// task of its own: counted among the daemon's work, it would keep the daemon from its
    /// idle exit for ever.
    pub fn follow_closes(
        &self,
        mut live: broadcast::Receiver<Event>,
        cancel: CancellationToken,
        still_open: StillOpen,
    ) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            loop {
                let received = tokio::select! {
                    () = cancel.cancelled() => return,
                    received = live.recv() => received,
                };
                match received {
                    Ok(event) => {
                        if let EventKind::AgentClosed { agent_id } = event.kind {
                            service.close_agent(agent_id).await;
                        }
                    }
                    Err(RecvError::Lagged(_)) => service.close_the_closed(&still_open).await,
                    Err(RecvError::Closed) => return,
                }
            }
        })
    }

    async fn close_the_closed(&self, still_open: &StillOpen) {
        let agents: HashSet<AgentId> = self.0.table().iter().map(|entry| entry.agent).collect();
        for agent in agents {
            if !still_open(agent).await {
                self.close_agent(agent).await;
            }
        }
    }

    async fn close_all(&self, which: impl Fn(&Entry) -> bool) {
        let controls: Vec<_> = self
            .0
            .table()
            .iter()
            .filter(|entry| which(entry))
            .map(|entry| entry.control.clone())
            .collect();
        join_all(controls.into_iter().map(end)).await;
    }

    /// `read` of `agent`'s terminal `id`; `None` when it has no such terminal.
    fn of<T>(&self, agent: AgentId, id: TerminalId, read: impl Fn(&Entry) -> T) -> Option<T> {
        self.0
            .table()
            .iter()
            .find(|entry| entry.id == id && entry.agent == agent)
            .map(read)
    }
}

/// What only this crate's tests ask.
#[cfg(test)]
impl TerminalService {
    /// What is kept of the terminal's output, and whether older output was dropped.
    pub(crate) async fn ring_of(&self, agent: AgentId, id: TerminalId) -> Option<(Vec<u8>, bool)> {
        let control = self.of(agent, id, |entry| entry.control.clone())?;
        let (reply, answer) = oneshot::channel();
        control.send(Control::Snapshot(reply)).await.ok()?;
        answer.await.ok()
    }

    pub(crate) fn input_of(&self, agent: AgentId, id: TerminalId) -> Option<TerminalInput> {
        self.of(agent, id, |entry| entry.input.clone())
    }

    /// The reader and writer threads still alive.
    pub(crate) fn threads_running(&self) -> usize {
        self.0.counts.threads()
    }
}

/// `folder` made absolute (from the daemon's own folder) with `.` and `..` taken out, by its
/// names alone: no link is read.
fn plain_folder(folder: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
    let mut plain = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            other => plain.push(other),
        }
    }
    plain
}

/// A CLI and a sidekick never run in one folder, nor in a folder that holds the other's:
/// `kind` opening in `folder` is refused when `table` has the other there.
fn folder_rule(table: &[Entry], kind: TerminalKind, folder: &Path) -> Result<(), TerminalError> {
    let (other, refused) = match kind {
        TerminalKind::Cli => (TerminalKind::Sidekick, TerminalError::SidekickInFolder),
        TerminalKind::Sidekick => (TerminalKind::Cli, TerminalError::FolderInCli),
        TerminalKind::Shell => return Ok(()),
    };
    let shared = |entry: &Entry| {
        entry.kind == other
            && (entry.folder.starts_with(folder) || folder.starts_with(&entry.folder))
    };
    if table.iter().any(shared) {
        return Err(refused);
    }
    Ok(())
}

/// Asks a terminal to end and waits until it has. One that is ending already drops the
/// question once it has ended, which is the same answer.
async fn end(control: mpsc::Sender<Control>) {
    let (reply, ended) = oneshot::channel();
    if control.send(Control::Close(reply)).await.is_ok() {
        let _ = ended.await;
    }
}
