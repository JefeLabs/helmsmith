//! What a test's thread logs, for the tests that check a line was written,
//! or that no line holds a value.
//!
//! One subscriber serves the whole test binary, set once: a second
//! `set_global_default` would panic, so every test of the crate's own
//! modules captures through this one.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(test)]
use std::time::Duration;
use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;

thread_local! {
    /// Where this thread's log lines go while a test captures them, and
    /// the most verbose level it keeps.
    static CAPTURING: RefCell<Option<(Log, Level)>> = const { RefCell::new(None) };
}

/// The most verbose level the binary's subscriber writes, fixed by the
/// first capture of the binary.
static MOST_VERBOSE: OnceLock<Level> = OnceLock::new();

/// The lines logged on a test's thread while its [`Capturing`] lives (a
/// `#[tokio::test]` runs the code under test on its thread).
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<u8>>>);

/// Writes a line of `level` to the capture of the thread it is on, if
/// there is one and it keeps that level.
struct ThreadLog {
    level: Level,
}

/// Makes a [`ThreadLog`] for each line, knowing the line's level.
struct ThreadLogs;

impl<'a> MakeWriter<'a> for ThreadLogs {
    type Writer = ThreadLog;

    fn make_writer(&'a self) -> ThreadLog {
        ThreadLog { level: Level::INFO }
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> ThreadLog {
        ThreadLog {
            level: *meta.level(),
        }
    }
}

impl std::io::Write for ThreadLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // This subscriber serves every test of the binary: a line logged
        // while a thread's locals are torn down is dropped, not a panic that
        // would end the whole run.
        let _ = CAPTURING.try_with(|capturing| {
            if let Some((log, keeps)) = &*capturing.borrow() {
                // `tracing` orders a more verbose level as greater.
                if self.level > *keeps {
                    return;
                }
                // Nothing under the lock can leave the bytes half written.
                log.0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Ends the thread's capture when dropped.
pub struct Capturing;

impl Drop for Capturing {
    fn drop(&mut self) {
        let _ = CAPTURING.try_with(|capturing| *capturing.borrow_mut() = None);
    }
}

impl Log {
    /// Captures what this thread logs at `info` and above (what the daemon
    /// writes) until the guard is dropped.
    ///
    /// A subscriber set for one thread is not enough while tests run side
    /// by side: `tracing` remembers per log line whether anyone listens, and
    /// a line another thread reaches first is remembered as unheard.
    pub fn capture() -> (Log, Capturing) {
        Self::capture_at(Level::INFO)
    }

    /// Captures what this thread logs at `debug` and above until the guard
    /// is dropped. The binary's subscriber writes `debug` only when its
    /// first capture asks for it, so a binary that keeps `debug` lines
    /// captures with this from its first test on; a capture of `info`
    /// there still keeps `info` and above only.
    ///
    /// # Panics
    ///
    /// When an earlier capture of the binary set its subscriber to `info`:
    /// the `debug` lines would be lost.
    pub fn capture_debug() -> (Log, Capturing) {
        Self::capture_at(Level::DEBUG)
    }

    fn capture_at(keeps: Level) -> (Log, Capturing) {
        let most = *MOST_VERBOSE.get_or_init(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(keeps)
                .with_writer(ThreadLogs)
                .finish();
            tracing::subscriber::set_global_default(subscriber).unwrap_or_else(|e| {
                panic!("no other test of this binary sets a global subscriber: {e}")
            });
            keeps
        });
        assert!(
            keeps <= most,
            "this test binary's first capture kept {most} and above, so {keeps} lines are lost: \
             capture with capture_debug from its first test on"
        );
        // Lines reached before the subscriber was set are asked about again.
        tracing::callsite::rebuild_interest_cache();
        let log = Log::default();
        CAPTURING.with(|capturing| *capturing.borrow_mut() = Some((log.clone(), keeps)));
        (log, Capturing)
    }

    /// The lines logged that contain `text`.
    pub fn lines(&self, text: &str) -> Vec<String> {
        // What `tracing` writes is UTF-8 text.
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner()))
            .lines()
            .filter(|line| line.contains(text))
            .map(str::to_owned)
            .collect()
    }
}

/// Writes a line through [`ThreadLog`] when dropped, and sends whether the
/// thread's capture was already torn down and whether the write went
/// through without a panic.
#[cfg(test)]
struct WritesWhenDropped(std::sync::mpsc::Sender<(bool, bool)>);

#[cfg(test)]
impl Drop for WritesWhenDropped {
    fn drop(&mut self) {
        let capture_gone = CAPTURING.try_with(|_| ()).is_err();
        let wrote = std::panic::catch_unwind(|| {
            std::io::Write::write(
                &mut ThreadLog { level: Level::INFO },
                b"logged at the thread's end\n",
            )
            .is_ok()
        })
        .unwrap_or(false);
        let _ = self.0.send((capture_gone, wrote));
    }
}

#[test]
fn a_line_logged_while_a_threads_locals_are_torn_down_is_dropped() {
    thread_local! {
        static LAST: RefCell<Option<WritesWhenDropped>> = const { RefCell::new(None) };
    }
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // A thread's locals are torn down newest first: the capture, then
        // the line that writes at its drop.
        LAST.with(|last| *last.borrow_mut() = Some(WritesWhenDropped(sent)));
        CAPTURING.with(|capturing| capturing.borrow_mut().take());
    })
    .join()
    .unwrap();
    let (capture_gone, wrote) = received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        capture_gone,
        "the line is written after the capture is gone"
    );
    assert!(wrote, "the line is dropped, not a panic");
}
