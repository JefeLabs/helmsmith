//! Keeps a container from outliving what started it.
//!
//! A turn's container, or a one-shot one, is in the daemon's in-flight set
//! from the moment it is armed. When its turn is given up (the stream is
//! dropped), when it fails, or when its one-shot call is dropped or times
//! out, `rm -f <name>` runs, so no container of an agent is left running.
//! A normal end disarms the guard: the engine's `--rm` has removed it.
//! The removal itself is the [`Remove`] the guard was armed with.
//!
//! Nothing here logs, and no `Debug` prints a name or a path.

use std::fmt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::stream::BoxStream;
use futures::Stream;

use super::container::InFlight;
use crate::agent::HarnessEvent;

/// The time the guard's and the stop path's `rm -f` have.
pub const REMOVE_TIMEOUT: Duration = Duration::from_secs(10);

/// Removes the container `name` with the engine `file`: `rm -f <name>`, at
/// most [`REMOVE_TIMEOUT`], any failure (a container already gone among
/// them) ignored. The container engine's own is the server's
/// `engine::call::remove_one`.
pub type Remove = fn(file: PathBuf, name: String) -> BoxFuture<'static, ()>;

/// Removes one container by name unless disarmed; the name is in the
/// in-flight set from `arm` to `remove` or `disarm`. Dropped while armed, it
/// spawns `remove` on the current runtime (with none, the name stays in the
/// set for the stop path). `Debug` prints nothing but the type's name.
pub struct ContainerGuard {
    armed: Option<Armed>,
}

struct Armed {
    file: PathBuf,
    name: String,
    /// The generation of this guard's entry in `in_flight`: its end takes
    /// out that entry only, never a newer one of the same name.
    generation: u64,
    in_flight: InFlight,
    remove: Remove,
}

impl fmt::Debug for ContainerGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerGuard").finish()
    }
}

impl ContainerGuard {
    /// Notes `name` in `in_flight` (with `file`, the engine that removes it)
    /// and answers the guard that removes it with `remove`.
    pub fn arm(in_flight: &InFlight, file: &Path, name: &str, remove: Remove) -> ContainerGuard {
        let generation = in_flight.insert(name, file);
        ContainerGuard {
            armed: Some(Armed {
                file: file.to_owned(),
                name: name.to_owned(),
                generation,
                in_flight: in_flight.clone(),
                remove,
            }),
        }
    }

    /// Runs the guard's [`Remove`] (`rm -f <name>`, at most
    /// [`REMOVE_TIMEOUT`]; any failure, a container already gone among them,
    /// is ignored); then the name leaves the set.
    pub async fn remove(mut self) {
        if let Some(armed) = self.armed.take() {
            armed.remove().await;
        }
    }

    /// The name leaves the set; nothing runs.
    pub fn disarm(mut self) {
        if let Some(armed) = self.armed.take() {
            armed.in_flight.remove_if(&armed.name, armed.generation);
        }
    }
}

impl Armed {
    async fn remove(self) {
        self.in_flight.begin_removal(&self.name, self.generation);
        (self.remove)(self.file, self.name.clone()).await;
        self.in_flight.remove_if(&self.name, self.generation);
    }
}

impl Drop for ContainerGuard {
    fn drop(&mut self) {
        spawn_removal(self.armed.take());
    }
}

/// Removes the container of `armed` on the current runtime. The removal is
/// noted as begun before this returns, so the agent's next turn, which waits
/// for it ([`InFlight::removed`]), cannot start in between. With no runtime
/// the name stays in the set, for the stop path.
fn spawn_removal(armed: Option<Armed>) {
    let Some(armed) = armed else {
        return;
    };
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        armed.in_flight.begin_removal(&armed.name, armed.generation);
        runtime.spawn(armed.remove());
    }
}

/// `events`, passed through. After a `Failed` the container is removed (a
/// spawned task); at the end with no `Failed`, the guard is disarmed; dropped
/// before its end, the guard's own `Drop` removes it.
pub fn guarded(
    events: BoxStream<'static, HarnessEvent>,
    guard: ContainerGuard,
) -> BoxStream<'static, HarnessEvent> {
    Box::pin(Guarded {
        events,
        guard: Some(guard),
    })
}

struct Guarded {
    events: BoxStream<'static, HarnessEvent>,
    guard: Option<ContainerGuard>,
}

impl Stream for Guarded {
    type Item = HarnessEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<HarnessEvent>> {
        let this = self.get_mut();
        let polled = this.events.as_mut().poll_next(cx);
        match &polled {
            Poll::Ready(Some(HarnessEvent::Failed { .. })) => {
                // Dropping the guard spawns its removal.
                drop(this.guard.take());
            }
            Poll::Ready(None) => {
                if let Some(guard) = this.guard.take() {
                    guard.disarm();
                }
            }
            _ => {}
        }
        polled
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};

    use futures::future::BoxFuture;

    use super::*;

    /// What [`noting_remove`] was asked to remove, in order.
    static REMOVED: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

    fn noting_remove(file: PathBuf, name: String) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            REMOVED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((file, name));
        })
    }

    fn no_remove(_: PathBuf, _: String) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    #[tokio::test]
    async fn a_removed_guard_runs_the_remover_it_was_given_then_empties_the_set() {
        let in_flight = InFlight::default();
        let guard = ContainerGuard::arm(
            &in_flight,
            Path::new("/path/marker"),
            "sa-removed",
            noting_remove,
        );
        guard.remove().await;
        let removed = REMOVED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert_eq!(
            removed,
            [(PathBuf::from("/path/marker"), "sa-removed".to_owned())]
        );
        assert!(in_flight.names().is_empty());
    }

    #[test]
    fn a_guard_prints_its_type_only_and_disarming_empties_the_set() {
        let in_flight = InFlight::default();
        let guard = ContainerGuard::arm(
            &in_flight,
            Path::new("/path/marker"),
            "sa-name-marker",
            no_remove,
        );
        assert_eq!(in_flight.names(), ["sa-name-marker"]);
        assert_eq!(format!("{guard:?}"), "ContainerGuard");
        guard.disarm();
        assert!(in_flight.names().is_empty());
    }

    #[test]
    fn a_guard_dropped_with_no_runtime_leaves_its_name_for_the_stop_path() {
        let in_flight = InFlight::default();
        drop(ContainerGuard::arm(
            &in_flight,
            Path::new("/path/marker"),
            "sa-left",
            no_remove,
        ));
        assert_eq!(in_flight.names(), ["sa-left"]);
    }
}
