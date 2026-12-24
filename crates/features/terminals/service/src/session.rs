//! One terminal: a shell in a PTY, the two threads that read and write it, and the pump,
//! the one task that owns what is kept of its output and ends it.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use axum::body::Bytes;
use helmsmith_kernel::child_env::{leader_has_ended, GroupKiller};
use helmsmith_kernel::process;
use helmsmith_protocol::ids::TerminalId;
use helmsmith_protocol::terminal::{TerminalSize, MAX_TERMINAL_SIDE};
use portable_pty::{
    native_pty_system, Child, CommandBuilder, ExitStatus, MasterPty, PtyPair, PtySize,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};

use crate::ring::Ring;
use crate::{EndCause, Ended, Launch, TerminalConfig, TerminalError};

/// How long after a terminal has ended its threads may still run before the log says
/// `terminal_threads_linger`.
pub const LINGER_LOG_AFTER: Duration = Duration::from_secs(5);

/// The most one read of the PTY takes.
const READ_BYTES: usize = 16 * 1024;
/// The chunks read and not yet taken by the pump.
const OUTPUT_CHUNKS: usize = 64;
/// The input frames handed over and not yet written.
const INPUT_FRAMES: usize = 64;
/// The questions a pump may have waiting; more wait to be asked.
const CONTROL_QUEUE: usize = 8;
/// How often the pump looks whether the shell has ended.
const LEADER_POLL: Duration = Duration::from_millis(250);
/// The messages waiting for the socket that is attached.
const SOCKET_MESSAGES: usize = 16;
/// How long the last output of a shell that has ended is still given to a socket that takes
/// it slowly, or read from a job that keeps the terminal open and prints on.
const LAST_OUTPUT_FOR: Duration = Duration::from_secs(5);
/// How long a full socket is given to make room for the terminal's end.
const ENDED_WITHIN: Duration = Duration::from_secs(1);

/// How many terminals take a place, and how many of their threads run.
#[derive(Default)]
pub(crate) struct Counts {
    occupied: AtomicUsize,
    threads: AtomicUsize,
}

#[cfg(test)]
impl Counts {
    pub(crate) fn threads(&self) -> usize {
        self.threads.load(Ordering::SeqCst)
    }
}

/// A terminal's place among those the daemon may have. Its entry in the table and each of
/// its threads hold it, so a closed terminal whose threads still run (a job the person
/// detached keeps the PTY open) is counted until they end.
pub(crate) struct Slot(Arc<Counts>);

impl Slot {
    /// A place, when fewer than `total` are taken.
    pub(crate) fn take(counts: &Arc<Counts>, total: usize) -> Option<Arc<Self>> {
        let free = |occupied: usize| (occupied < total).then_some(occupied + 1);
        counts
            .occupied
            .try_update(Ordering::SeqCst, Ordering::SeqCst, free)
            .ok()?;
        Some(Arc::new(Self(Arc::clone(counts))))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.occupied.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Held by a terminal's thread for as long as it runs.
struct Running(Arc<Slot>);

impl Running {
    fn new(slot: &Arc<Slot>) -> Self {
        slot.0.threads.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(slot))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0 .0.threads.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the service asks of a terminal's pump.
pub(crate) enum Control {
    /// End the terminal; answered once it has ended.
    Close(oneshot::Sender<()>),
    /// Take the terminal for a new socket.
    Attach(oneshot::Sender<Attachment>),
    #[cfg(test)]
    Snapshot(oneshot::Sender<(Vec<u8>, bool)>),
}

/// A terminal as the one socket attached to it has it. Dropping it detaches the terminal.
pub struct Attachment {
    /// Every byte kept from before the first one `output` gives; the socket names their
    /// length.
    pub replay: Vec<u8>,
    /// Older output was no longer kept.
    pub cut: bool,
    pub output: mpsc::Receiver<Output>,
    pub input: TerminalInput,
    /// Told when another attach takes the terminal. An error says only that the terminal
    /// ended first.
    pub taken_over: oneshot::Receiver<()>,
}

/// What a terminal gives the socket attached to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Bytes(Bytes),
    /// The last one. `code`: the shell's exit code, when it ended by itself and no signal
    /// ended it.
    Ended {
        code: Option<i32>,
    },
}

/// Both ends of a terminal its holders write to and size, until it ends.
struct Shared {
    /// The way to the writer's thread; taken at the ending, so the thread ends then whoever
    /// still holds the input.
    writer: Mutex<Option<mpsc::Sender<Bytes>>>,
    queued: AtomicUsize,
    screen: Mutex<Screen>,
    /// Whether a socket is attached, as the pump last had it.
    attached: AtomicBool,
    /// The number of the attach whose input is taken; changed under both locks, so a
    /// write or a size is checked against it and given in one step.
    attach: AtomicU64,
}

struct Screen {
    /// The PTY's side the daemon holds; taken at the ending.
    master: Option<Box<dyn MasterPty + Send>>,
    /// The size it was last given.
    size: TerminalSize,
}

/// Where a terminal's input goes, for one attach of it. Cheap to clone; every clone is the
/// same attach's. Once another attach takes the terminal, nothing of this one's is taken.
#[derive(Clone)]
pub struct TerminalInput {
    shared: Arc<Shared>,
    /// The attach this input is for.
    attach: u64,
}

impl TerminalInput {
    fn new(
        writer: mpsc::Sender<Bytes>,
        master: Option<Box<dyn MasterPty + Send>>,
        size: TerminalSize,
    ) -> Self {
        let shared = Arc::new(Shared {
            writer: Mutex::new(Some(writer)),
            queued: AtomicUsize::new(0),
            screen: Mutex::new(Screen { master, size }),
            attached: AtomicBool::new(false),
            attach: AtomicU64::new(0),
        });
        Self { shared, attach: 0 }
    }

    /// Hands `bytes` to the terminal's writer, whole, and never waits.
    ///
    /// # Errors
    ///
    /// [`TerminalError::InputFull`] when as many frames as may wait do, since the shell does
    /// not read; [`TerminalError::TakenOver`] when another attach has taken the terminal;
    /// [`TerminalError::NotFound`] when the terminal has ended. The bytes are dropped, all
    /// of them.
    pub fn try_write(&self, bytes: Bytes) -> Result<(), TerminalError> {
        let writer = lock(&self.shared.writer);
        let writer = writer.as_ref().ok_or(TerminalError::NotFound)?;
        if !self.is_current() {
            return Err(TerminalError::TakenOver);
        }
        // Counted first: the writer may take it off before `try_send` returns.
        self.shared.queued.fetch_add(1, Ordering::SeqCst);
        writer.try_send(bytes).map_err(|refused| {
            self.shared.queued.fetch_sub(1, Ordering::SeqCst);
            match refused {
                mpsc::error::TrySendError::Full(_) => TerminalError::InputFull,
                mpsc::error::TrySendError::Closed(_) => TerminalError::NotFound,
            }
        })
    }

    /// The frames handed over and not yet written or dropped.
    pub fn queued(&self) -> usize {
        self.shared.queued.load(Ordering::SeqCst)
    }

    /// Gives the terminal a new size. One with a side of 0 (a hidden tab's) is ignored, and
    /// a side past [`MAX_TERMINAL_SIDE`] is cut to it; so is any once another attach has
    /// taken the terminal.
    pub fn resize(&self, size: TerminalSize) {
        if size.cols == 0 || size.rows == 0 {
            return;
        }
        let size = TerminalSize {
            cols: size.cols.min(MAX_TERMINAL_SIDE),
            rows: size.rows.min(MAX_TERMINAL_SIDE),
        };
        let mut screen = lock(&self.shared.screen);
        if !self.is_current() {
            return;
        }
        let resized = screen.master.as_ref().map(|m| m.resize(pty_size(size)));
        if matches!(resized, Some(Ok(()))) {
            screen.size = size;
        }
    }

    /// Whether no attach has come after this input's. Asked under the lock of what it then
    /// gives, which an attach takes too.
    fn is_current(&self) -> bool {
        self.shared.attach.load(Ordering::SeqCst) == self.attach
    }

    /// The input of the next attach: every earlier one's is refused from now on.
    fn next_attach(&self) -> Self {
        let _writer = lock(&self.shared.writer);
        let _screen = lock(&self.shared.screen);
        let attach = self.shared.attach.fetch_add(1, Ordering::SeqCst) + 1;
        Self {
            shared: Arc::clone(&self.shared),
            attach,
        }
    }

    pub(crate) fn size(&self) -> TerminalSize {
        lock(&self.shared.screen).size
    }

    pub(crate) fn attached(&self) -> bool {
        self.shared.attached.load(Ordering::SeqCst)
    }

    /// Lets the PTY go: nothing more is written, and the writer's thread ends once it has
    /// written what waits or been refused.
    fn end(&self) {
        lock(&self.shared.writer).take();
        lock(&self.shared.screen).master.take();
    }
}

/// The writer's end of an input whose terminal is not there.
#[cfg(test)]
pub(crate) struct TestWriter {
    frames: mpsc::Receiver<Bytes>,
    input: TerminalInput,
}

#[cfg(test)]
impl TestWriter {
    /// Takes one frame, as the writer's thread does.
    pub(crate) fn write_one(&mut self) -> Bytes {
        let frame = self.frames.try_recv().unwrap();
        self.input.shared.queued.fetch_sub(1, Ordering::SeqCst);
        frame
    }
}

#[cfg(test)]
impl TerminalInput {
    /// An input of no terminal, with room for `capacity` frames.
    pub(crate) fn for_test(capacity: usize) -> (Self, TestWriter) {
        let (writer, frames) = mpsc::channel(capacity);
        let size = TerminalSize { cols: 80, rows: 24 };
        let input = Self::new(writer, None, size);
        let writer = TestWriter {
            frames,
            input: input.clone(),
        };
        (input, writer)
    }
}

/// Each lock here guards one plain value, whole at every moment, so a poisoned one is still
/// usable.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn pty_size(size: TerminalSize) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// The exit code of a terminal whose folder was gone when its shell was to start.
const FOLDER_GONE_EXIT: &str = "97";

/// Why a terminal did not start.
pub(crate) enum NotStarted {
    /// The folder went before the shell could start in it.
    FolderGone,
    Failed(io::ErrorKind),
}

impl From<io::ErrorKind> for NotStarted {
    fn from(kind: io::ErrorKind) -> Self {
        Self::Failed(kind)
    }
}

/// Where a terminal tells how it ended, and whether the daemon stops.
pub(crate) struct Watch {
    pub(crate) told: tokio::sync::watch::Sender<Option<Ended>>,
    pub(crate) stopping: Arc<AtomicBool>,
}

/// A terminal started: how it is asked and written to, and its process.
pub(crate) struct Started {
    pub(crate) control: mpsc::Sender<Control>,
    pub(crate) input: TerminalInput,
    /// The process it runs, which leads its group.
    pub(crate) leader: Option<u32>,
}

/// Starts the shell of `config` in `folder` with its threads and its pump, and answers how
/// it is asked and written to. Its end is told on `watch` once its process has been reaped,
/// then `on_end` runs, before anyone who asked for that is answered.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn(
    config: &TerminalConfig,
    id: TerminalId,
    folder: &Path,
    size: TerminalSize,
    launch: &Launch,
    slot: &Arc<Slot>,
    watch: Watch,
    on_end: impl FnOnce() + Send + 'static,
) -> Result<Started, NotStarted> {
    let pty = open_pty(size)?;
    let from_shell = pty.master.try_clone_reader().map_err(|e| kind_of(&e))?;
    let to_shell = pty.master.take_writer().map_err(|e| kind_of(&e))?;

    // The threads come before the shell: one that cannot be made leaves no shell behind, and
    // a shell that cannot be started leaves a PTY whose sides close, which ends both.
    let (chunks, output) = mpsc::channel(OUTPUT_CHUNKS);
    let running = Running::new(slot);
    std::thread::Builder::new()
        .name("terminal-read".to_owned())
        .spawn(move || read_to_end(from_shell, &chunks, running))
        .map_err(|e| e.kind())?;
    let (writer, frames) = mpsc::channel(INPUT_FRAMES);
    let input = TerminalInput::new(writer, Some(pty.master), size);
    let running = Running::new(slot);
    let shared = Arc::clone(&input.shared);
    std::thread::Builder::new()
        .name("terminal-write".to_owned())
        .spawn(move || write_all_of(to_shell, frames, &shared, running))
        .map_err(|e| e.kind())?;

    #[cfg(test)]
    removed_before_spawn();
    let starting = process::starting();
    let child = pty
        .slave
        .spawn_command(command(config, folder, launch))
        .map_err(|e| {
            input.end();
            kind_of(&e)
        })?;
    drop(starting);
    // The shell alone holds it now, so its end is seen as the output's.
    drop(pty.slave);
    // Gone since it was looked at: what started there ends before it can be the shell.
    if !folder.is_dir() {
        let mut child = child;
        let mut group = GroupKiller::of(child.process_id());
        group.kill();
        let _ = child.wait();
        group.disarm();
        input.end();
        return Err(NotStarted::FolderGone);
    }

    let (control, asked) = mpsc::channel(CONTROL_QUEUE);
    let limits = &config.limits;
    let leader = child.process_id();
    let pump = Pump {
        id,
        group: GroupKiller::of(leader),
        leader,
        child,
        input: input.clone(),
        asked,
        output,
        ring: Ring::new(limits.replay_bytes),
        attached: None,
        pending: None,
        detached_for: limits.detached_for,
        detached_until: Instant::now() + limits.detached_for,
        slot: Arc::downgrade(slot),
        watch,
        keep: match launch {
            Launch::Program { keep, .. } => keep.clone(),
            Launch::Shell | Launch::Sidekick { .. } => None,
        },
    };
    tokio::spawn(pump.run(on_end));
    Ok(Started {
        control,
        input,
        leader,
    })
}

#[cfg(test)]
thread_local! {
    /// A folder a test removes right before the next shell on this thread starts.
    static REMOVE_BEFORE_SPAWN: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Removes `folder` right before the next shell this thread starts.
#[cfg(test)]
pub(crate) fn remove_before_spawn(folder: &Path) {
    REMOVE_BEFORE_SPAWN.with(|next| *next.borrow_mut() = Some(folder.to_owned()));
}

#[cfg(test)]
fn removed_before_spawn() {
    if let Some(folder) = REMOVE_BEFORE_SPAWN.with(|next| next.borrow_mut().take()) {
        std::fs::remove_dir(folder).unwrap();
    }
}

/// A new PTY of `size`. Its two descriptors are marked to close when a program starts only
/// just after they are opened, so it is made while no program starts: a child that kept
/// them could read the person's terminal and type into its shell.
pub(crate) fn open_pty(size: TerminalSize) -> Result<PtyPair, io::ErrorKind> {
    process::with_no_program_starting(|| native_pty_system().openpty(pty_size(size)))
        .map_err(|e| kind_of(&e))
}

/// What `launch` runs in `folder`: the shell of `config` as a login shell with the configured
/// environment, a sidekick's program with no argument (a fresh session) with its own, or a
/// program with its arguments and its own; nothing else. The caller has seen that `folder` is
/// one, and that a sidekick has a program.
fn command(config: &TerminalConfig, folder: &Path, launch: &Launch) -> CommandBuilder {
    // The system's own shell goes into the folder first, and only there becomes the program:
    // a folder that is gone by then ends it with its own code. Given a folder that is not
    // there, `portable-pty` would start in the person's home without a word. A program's
    // arguments are the script's positional parameters, never part of its text.
    let (program, script, env, args): (&Path, String, &[(OsString, OsString)], &[OsString]) =
        match launch {
            Launch::Shell => (
                &config.shell,
                format!("cd -- \"$1\" || exit {FOLDER_GONE_EXIT}; exec \"$0\" -l"),
                &config.env,
                &[],
            ),
            Launch::Sidekick { env } => (
                config.sidekick.as_deref().unwrap_or(&config.shell),
                format!("cd -- \"$1\" || exit {FOLDER_GONE_EXIT}; exec \"$0\""),
                env,
                &[],
            ),
            Launch::Program {
                file, args, env, ..
            } => (
                file,
                format!("cd -- \"$1\" || exit {FOLDER_GONE_EXIT}; shift; exec \"$0\" \"$@\""),
                env,
                args,
            ),
        };
    let mut command = CommandBuilder::new("/bin/sh");
    command.args([OsStr::new("-c"), OsStr::new(&script)]);
    command.args([program.as_os_str(), folder.as_os_str()]);
    command.args(args);
    // A builder starts from this process's own environment.
    command.env_clear();
    for (name, value) in env {
        command.env(name, value);
    }
    command.env("SHELL", &config.shell);
    command.cwd(folder);
    command
}

/// The kind of the I/O error behind one of `portable-pty`'s, whose text can name a path.
fn kind_of(
    error: &(impl std::ops::Deref<Target = dyn std::error::Error + Send + Sync> + ?Sized),
) -> io::ErrorKind {
    error
        .downcast_ref::<io::Error>()
        .map_or(io::ErrorKind::Other, io::Error::kind)
}

/// The reader's thread: what the PTY gives, in chunks, until it ends or the pump is gone.
fn read_to_end(mut from: Box<dyn Read + Send>, chunks: &mpsc::Sender<Bytes>, _running: Running) {
    let mut buffer = vec![0; READ_BYTES];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return,
            Ok(read) => {
                let chunk = Bytes::copy_from_slice(&buffer[..read]);
                if chunks.blocking_send(chunk).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// The writer's thread: each frame whole, until the terminal has ended. A write that fails
/// ends nothing: `to` types a line's end and an end of input when it is dropped, which a
/// shell that still runs must never get, so the frames after it are taken and dropped.
fn write_all_of(
    mut to: Box<dyn Write + Send>,
    mut frames: mpsc::Receiver<Bytes>,
    shared: &Shared,
    _running: Running,
) {
    let mut failed = false;
    while let Some(frame) = frames.blocking_recv() {
        failed = failed || to.write_all(&frame).and_then(|()| to.flush()).is_err();
        shared.queued.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Why a terminal ends.
enum End {
    /// Its shell ended, or let its terminal go.
    ByItself,
    /// It was closed, or nothing was attached for too long.
    Closed(Option<oneshot::Sender<()>>),
}

/// The socket attached to a terminal.
struct Attached {
    to: mpsc::Sender<Output>,
    taken_over: oneshot::Sender<()>,
}

/// What a terminal's one task owns.
struct Pump {
    id: TerminalId,
    // Before the child, so dropped before it: the group is killed while its leader is not
    // yet reaped and the id is still its own.
    group: GroupKiller,
    leader: Option<u32>,
    child: Box<dyn Child + Send + Sync>,
    input: TerminalInput,
    asked: mpsc::Receiver<Control>,
    output: mpsc::Receiver<Bytes>,
    ring: Ring,
    attached: Option<Attached>,
    /// A chunk the ring has and the attached socket has no room for yet. No more is read
    /// until it has, so a slow socket makes the shell wait, as a real terminal does.
    pending: Option<Bytes>,
    detached_for: Duration,
    /// When a terminal with nothing attached ends; says nothing while a socket is.
    detached_until: Instant,
    slot: Weak<Slot>,
    watch: Watch,
    /// What the program's caller holds until it has been reaped.
    keep: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

impl Pump {
    async fn run(mut self, on_end: impl FnOnce() + Send) {
        let end = self.pump().await;
        self.end(end, on_end).await;
    }

    /// Keeps the terminal's output and gives it to the attached socket, until something ends
    /// the terminal. It waits for a socket only as one of the things it waits for, so a
    /// close, a new attach and the looks are served whatever the socket does.
    async fn pump(&mut self) -> End {
        let mut looks = tokio::time::interval(LEADER_POLL);
        looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut ending = LastOutput::default();
        loop {
            tokio::select! {
                // In this order: a shell that prints without end is always ready, and must
                // hold up neither a question nor the looks.
                biased;
                asked = self.asked.recv() => match asked {
                    Some(Control::Close(reply)) => return End::Closed(Some(reply)),
                    Some(Control::Attach(reply)) => self.attach(reply),
                    #[cfg(test)]
                    Some(Control::Snapshot(reply)) => {
                        let _ = reply.send(self.ring.snapshot());
                    }
                    // The service is gone.
                    None => return End::Closed(None),
                },
                // A socket that goes while the shell is quiet is let go at once.
                () = gone(self.attached.as_ref()) => self.detach(),
                _ = looks.tick() => {
                    // A look never reaps: the ending's wait is the only one that does.
                    let waits = self.pending.is_some();
                    if self.leader.is_none_or(leader_has_ended) && ending.is_over(waits) {
                        return End::ByItself;
                    }
                }
                () = tokio::time::sleep_until(self.detached_until), if self.attached.is_none() => {
                    return End::Closed(None);
                }
                () = room(self.attached.as_ref()), if self.pending.is_some() => {
                    if let Some(pending) = self.pending.take() {
                        self.give(pending);
                        ending.moved();
                    }
                }
                chunk = self.output.recv(), if self.pending.is_none() => match chunk {
                    Some(chunk) => {
                        self.ring.push(&chunk);
                        self.give(chunk);
                        ending.moved();
                    }
                    None => return End::ByItself,
                },
            }
        }
    }

    /// Takes the terminal for a new socket: the ring has everything the old one was not
    /// given yet.
    fn attach(&mut self, reply: oneshot::Sender<Attachment>) {
        self.detach();
        let (to, output) = mpsc::channel(SOCKET_MESSAGES);
        let (tell, taken_over) = oneshot::channel();
        let (replay, cut) = self.ring.snapshot();
        let attachment = Attachment {
            replay,
            cut,
            output,
            input: self.input.next_attach(),
            taken_over,
        };
        // Whoever asked may have gone meanwhile.
        if reply.send(attachment).is_ok() {
            self.attached = Some(Attached {
                to,
                taken_over: tell,
            });
            self.input.shared.attached.store(true, Ordering::SeqCst);
        }
    }

    /// Lets the attached socket go, telling it so if it is still there, and begins the time
    /// a terminal with none is kept.
    fn detach(&mut self) {
        self.pending = None;
        if let Some(old) = self.attached.take() {
            let _ = old.taken_over.send(());
            self.input.shared.attached.store(false, Ordering::SeqCst);
        }
        self.detached_until = Instant::now() + self.detached_for;
    }

    /// Gives `chunk`, which the ring has, to the attached socket; one it has no room for is
    /// kept until it has.
    fn give(&mut self, chunk: Bytes) {
        let Some(attached) = &self.attached else {
            return;
        };
        match attached.to.try_send(Output::Bytes(chunk)) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(Output::Bytes(chunk))) => {
                self.pending = Some(chunk);
            }
            Err(_) => self.detach(),
        }
    }

    /// Ends the shell's group and reaps the shell, tells the attached socket, then lets the
    /// PTY and the place go.
    async fn end(self, end: End, on_end: impl FnOnce() + Send) {
        let Self {
            id,
            mut group,
            mut child,
            input,
            mut output,
            attached,
            slot,
            watch,
            keep,
            ..
        } = self;
        let ending = async {
            group.hang_up();
            group.stop().await;
            group.kill();
            // Reaped off the runtime. A shell that was killed ends at once.
            let reaped = tokio::task::spawn_blocking(move || child.wait()).await;
            group.disarm();
            reaped
        };
        tokio::pin!(ending);
        let reaped = loop {
            tokio::select! {
                reaped = &mut ending => break reaped,
                // What it still prints is read on: on macOS a process cannot end while its
                // terminal holds output nobody reads.
                Some(_) = output.recv() => {}
            }
        };
        // The reader sees its end at its next chunk, and the writer its own.
        drop(output);
        input.end();
        drop(keep);
        let code = match (&end, reaped) {
            (End::ByItself, Ok(Ok(status))) => code_of(&status),
            _ => None,
        };
        let cause = if watch.stopping.load(Ordering::SeqCst) {
            EndCause::Shutdown
        } else {
            match end {
                End::ByItself => EndCause::ByItself { code },
                End::Closed(_) => EndCause::Closed,
            }
        };
        if let Some(attached) = attached {
            let told = attached.to.send(Output::Ended { code });
            let _ = tokio::time::timeout(ENDED_WITHIN, told).await;
        }
        watch.told.send_replace(Some(Ended {
            cause,
            at: chrono::Utc::now(),
        }));
        on_end();
        tracing::info!(terminal_id = %id, "a terminal ended");
        tokio::spawn(tell_if_threads_linger(id, slot));
        if let End::Closed(Some(reply)) = end {
            let _ = reply.send(());
        }
    }
}

/// How long the last output of a shell that has ended is still handled. It is normally over
/// when the PTY says so, which comes after the last byte; a job that keeps the PTY open
/// keeps that from coming.
#[derive(Default)]
struct LastOutput {
    /// When the shell was first seen ended.
    since: Option<Instant>,
    /// Output was read or given since the last look.
    moved: bool,
}

impl LastOutput {
    fn moved(&mut self) {
        self.moved = true;
    }

    /// Asked at each look once the shell has ended: whether it has gone on for
    /// [`LAST_OUTPUT_FOR`], or nothing moved since the look before and nothing `waits` for
    /// the socket.
    fn is_over(&mut self, waits: bool) -> bool {
        let moved = std::mem::take(&mut self.moved);
        match self.since {
            None => {
                self.since = Some(Instant::now());
                false
            }
            Some(since) => (!moved && !waits) || since.elapsed() >= LAST_OUTPUT_FOR,
        }
    }
}

/// Resolves once the attached socket is gone; never with none attached.
async fn gone(attached: Option<&Attached>) {
    match attached {
        Some(attached) => attached.to.closed().await,
        None => std::future::pending().await,
    }
}

/// Resolves once the attached socket has room for a message, or is gone; never with none
/// attached. Only the pump sends to it, so the room is still there when it does.
async fn room(attached: Option<&Attached>) {
    match attached {
        Some(attached) => drop(attached.to.reserve().await),
        None => std::future::pending().await,
    }
}

/// The exit code of a shell that ended by itself; `None` when a signal ended it, which
/// `portable-pty` gives the code 1 as well.
fn code_of(status: &ExitStatus) -> Option<i32> {
    if status.signal().is_some() {
        return None;
    }
    i32::try_from(status.exit_code()).ok()
}

/// Logs a terminal whose threads still run [`LINGER_LOG_AFTER`] its ending: a job detached
/// from the shell keeps its PTY open.
async fn tell_if_threads_linger(id: TerminalId, slot: Weak<Slot>) {
    tokio::time::sleep(LINGER_LOG_AFTER).await;
    if slot.strong_count() > 0 {
        tracing::warn!(terminal_id = %id, "terminal_threads_linger");
    }
}
