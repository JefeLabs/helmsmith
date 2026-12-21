//! One terminal: a shell in a PTY, the two threads that read and write it, and the pump,
//! the one task that owns what is kept of its output and ends it.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use axum::body::Bytes;
use helmsmith_kernel::child_env::{leader_has_ended, GroupKiller};
use helmsmith_protocol::ids::TerminalId;
use helmsmith_protocol::terminal::{TerminalSize, MAX_TERMINAL_SIDE};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};

use crate::ring::Ring;
use crate::{TerminalConfig, TerminalError};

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
    #[cfg(test)]
    Snapshot(oneshot::Sender<(Vec<u8>, bool)>),
}

/// Both ends of a terminal its holders write to and size, until it ends.
struct Shared {
    /// The way to the writer's thread; taken at the ending, so the thread ends then whoever
    /// still holds the input.
    writer: Mutex<Option<mpsc::Sender<Bytes>>>,
    queued: AtomicUsize,
    screen: Mutex<Screen>,
}

struct Screen {
    /// The PTY's side the daemon holds; taken at the ending.
    master: Option<Box<dyn MasterPty + Send>>,
    /// The size it was last given.
    size: TerminalSize,
}

/// Where a terminal's input goes. Cheap to clone; every clone is the same terminal's.
#[derive(Clone)]
pub struct TerminalInput(Arc<Shared>);

impl TerminalInput {
    fn new(
        writer: mpsc::Sender<Bytes>,
        master: Box<dyn MasterPty + Send>,
        size: TerminalSize,
    ) -> Self {
        Self(Arc::new(Shared {
            writer: Mutex::new(Some(writer)),
            queued: AtomicUsize::new(0),
            screen: Mutex::new(Screen {
                master: Some(master),
                size,
            }),
        }))
    }

    /// Hands `bytes` to the terminal's writer, whole, and never waits.
    ///
    /// # Errors
    ///
    /// [`TerminalError::InputFull`] when as many frames as may wait do, since the shell does
    /// not read; [`TerminalError::NotFound`] when the terminal has ended. The bytes are
    /// dropped, all of them.
    pub fn try_write(&self, bytes: Bytes) -> Result<(), TerminalError> {
        let writer = lock(&self.0.writer);
        let writer = writer.as_ref().ok_or(TerminalError::NotFound)?;
        // Counted first: the writer may take it off before `try_send` returns.
        self.0.queued.fetch_add(1, Ordering::SeqCst);
        writer.try_send(bytes).map_err(|refused| {
            self.0.queued.fetch_sub(1, Ordering::SeqCst);
            match refused {
                mpsc::error::TrySendError::Full(_) => TerminalError::InputFull,
                mpsc::error::TrySendError::Closed(_) => TerminalError::NotFound,
            }
        })
    }

    /// The frames handed over and not yet written or dropped.
    pub fn queued(&self) -> usize {
        self.0.queued.load(Ordering::SeqCst)
    }

    /// Gives the terminal a new size. One with a side of 0 (a hidden tab's) is ignored, and
    /// a side past [`MAX_TERMINAL_SIDE`] is cut to it.
    pub fn resize(&self, size: TerminalSize) {
        if size.cols == 0 || size.rows == 0 {
            return;
        }
        let size = TerminalSize {
            cols: size.cols.min(MAX_TERMINAL_SIDE),
            rows: size.rows.min(MAX_TERMINAL_SIDE),
        };
        let mut screen = lock(&self.0.screen);
        let resized = screen.master.as_ref().map(|m| m.resize(pty_size(size)));
        if matches!(resized, Some(Ok(()))) {
            screen.size = size;
        }
    }

    pub(crate) fn size(&self) -> TerminalSize {
        lock(&self.0.screen).size
    }

    /// Lets the PTY go: nothing more is written, and the writer's thread ends once it has
    /// written what waits or been refused.
    fn end(&self) {
        lock(&self.0.writer).take();
        lock(&self.0.screen).master.take();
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

/// Starts the shell of `config` in `folder` with its threads and its pump, and answers how
/// it is asked and written to. `on_end` runs once it has ended, before anyone who asked for
/// that is answered.
pub(crate) fn spawn(
    config: &TerminalConfig,
    id: TerminalId,
    folder: &Path,
    size: TerminalSize,
    slot: &Arc<Slot>,
    on_end: impl FnOnce() + Send + 'static,
) -> Result<(mpsc::Sender<Control>, TerminalInput), io::ErrorKind> {
    let pty = native_pty_system()
        .openpty(pty_size(size))
        .map_err(|e| kind_of(&e))?;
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
    let input = TerminalInput::new(writer, pty.master, size);
    let running = Running::new(slot);
    let shared = Arc::clone(&input.0);
    std::thread::Builder::new()
        .name("terminal-write".to_owned())
        .spawn(move || write_all_of(to_shell, frames, &shared, running))
        .map_err(|e| e.kind())?;

    let child = pty
        .slave
        .spawn_command(command(config, folder))
        .map_err(|e| {
            input.end();
            kind_of(&e)
        })?;
    // The shell alone holds it now, so its end is seen as the output's.
    drop(pty.slave);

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
        detached_until: Instant::now() + limits.detached_for,
        slot: Arc::downgrade(slot),
    };
    tokio::spawn(pump.run(on_end));
    Ok((control, input))
}

/// The shell of `config` as a login shell in `folder`, with the configured environment and
/// nothing else. The caller has seen that `folder` is one.
fn command(config: &TerminalConfig, folder: &Path) -> CommandBuilder {
    let mut command = CommandBuilder::new(&config.shell);
    command.arg("-l");
    // A builder starts from this process's own environment.
    command.env_clear();
    for (name, value) in &config.env {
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
    detached_until: Instant,
    slot: Weak<Slot>,
}

impl Pump {
    async fn run(mut self, on_end: impl FnOnce() + Send) {
        let end = self.pump().await;
        self.end(end, on_end).await;
    }

    /// Keeps the terminal's output until something ends it.
    async fn pump(&mut self) -> End {
        let mut looks = tokio::time::interval(LEADER_POLL);
        looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // In this order: a shell that prints without end is always ready, and must
                // hold up neither a close nor the looks.
                biased;
                asked = self.asked.recv() => match asked {
                    Some(Control::Close(reply)) => return End::Closed(Some(reply)),
                    #[cfg(test)]
                    Some(Control::Snapshot(reply)) => {
                        let _ = reply.send(self.ring.snapshot());
                    }
                    // The service is gone.
                    None => return End::Closed(None),
                },
                _ = looks.tick() => {
                    // A look never reaps: the ending's wait is the only one that does. A job
                    // that keeps the PTY open keeps the output open past the shell's end.
                    if self.leader.is_none_or(leader_has_ended) {
                        return End::ByItself;
                    }
                }
                () = tokio::time::sleep_until(self.detached_until) => return End::Closed(None),
                chunk = self.output.recv() => match chunk {
                    Some(chunk) => self.ring.push(&chunk),
                    None => return End::ByItself,
                },
            }
        }
    }

    /// Ends the shell's group and reaps the shell, then lets the PTY and the place go.
    async fn end(self, end: End, on_end: impl FnOnce() + Send) {
        let Self {
            id,
            mut group,
            mut child,
            input,
            mut output,
            slot,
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
        loop {
            tokio::select! {
                _ = &mut ending => break,
                // What it still prints is read on: on macOS a process cannot end while its
                // terminal holds output nobody reads.
                Some(_) = output.recv() => {}
            }
        }
        // The reader sees its end at its next chunk, and the writer its own.
        drop(output);
        input.end();
        on_end();
        tracing::info!(terminal_id = %id, "a terminal ended");
        tokio::spawn(tell_if_threads_linger(id, slot));
        if let End::Closed(Some(reply)) = end {
            let _ = reply.send(());
        }
    }
}

/// Logs a terminal whose threads still run [`LINGER_LOG_AFTER`] its ending: a job detached
/// from the shell keeps its PTY open.
async fn tell_if_threads_linger(id: TerminalId, slot: Weak<Slot>) {
    tokio::time::sleep(LINGER_LOG_AFTER).await;
    if slot.strong_count() > 0 {
        tracing::warn!(terminal_id = %id, "terminal_threads_linger");
    }
}
