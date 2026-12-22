//! What a terminal tab asks of the daemon: a new terminal, a socket on one, and its end.
//!
//! Nothing here logs a byte of input or output, or a terminal's size. A failure is told to
//! the caller, which logs it by its kind and code only.

use std::rc::Rc;
use std::sync::Arc;

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::stream::LocalBoxStream;
use futures::{FutureExt as _, StreamExt as _};
use helmsmith_client::{
    Client, TerminalEvent, TerminalInput, TerminalSocket, TerminalStreamError, TERMINAL_SILENCE,
};
use helmsmith_desktop::link::{tell_if_lost, CommandSource, DaemonLink, LinkError};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{Terminal, TerminalKind, TerminalSize};
use tokio::sync::{mpsc, Notify};

/// The events a terminal's socket gives that wait for the view: a view that falls behind
/// slows the socket, and through it the daemon's pump.
const EVENTS_WAITING: usize = 64;

/// Why a terminal's socket ended, or why it could not be had.
#[derive(Debug)]
pub enum PipeError {
    /// The link's failure: not connected, stopped, or the daemon's or the transport's.
    Link(LinkError),
    /// The socket's own end: taken over, closed, silent or failed.
    Stream(TerminalStreamError),
}

impl From<LinkError> for PipeError {
    fn from(error: LinkError) -> Self {
        Self::Link(error)
    }
}

impl From<TerminalStreamError> for PipeError {
    fn from(error: TerminalStreamError) -> Self {
        Self::Stream(error)
    }
}

impl PipeError {
    /// The failure as the app's log gives it: its kind and code, never a daemon's message.
    pub fn logged(&self) -> String {
        match self {
            Self::Link(error) => error.logged(),
            Self::Stream(TerminalStreamError::TakenOver) => "taken over".to_owned(),
            Self::Stream(TerminalStreamError::Closed { code, .. }) => format!("closed {code}"),
            Self::Stream(TerminalStreamError::Transport(_)) => "the socket failed".to_owned(),
            Self::Stream(TerminalStreamError::Decode(_)) => "a frame could not be read".to_owned(),
            Self::Stream(TerminalStreamError::Gone) => "the socket is gone".to_owned(),
            Self::Stream(TerminalStreamError::Silent) => "the socket went silent".to_owned(),
        }
    }
}

/// What a terminal's socket says, until it ends; dropping it lets the socket go.
pub type TerminalEvents = LocalBoxStream<'static, Result<TerminalEvent, PipeError>>;

/// A terminal's socket as a tab holds it: what comes, and where input goes.
pub struct TerminalPipe {
    pub events: TerminalEvents,
    pub input: TerminalInput,
}

/// What a terminal tab asks of the daemon. [`DaemonLink`] is the production implementation;
/// headless tests give a fake through the shell's options.
pub trait TerminalCommands {
    /// Starts a terminal running `kind` for `agent` of `size`.
    fn open(
        &self,
        agent: AgentId,
        size: TerminalSize,
        kind: TerminalKind,
    ) -> LocalBoxFuture<'static, Result<Terminal, LinkError>>;

    /// Opens a socket on `terminal`, taking it from any socket before.
    fn attach(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> LocalBoxFuture<'static, Result<TerminalPipe, LinkError>>;

    /// Ends `terminal`.
    fn close(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>>;
}

/// The shell's access to [`TerminalCommands`].
pub trait TerminalCommandsOf: CommandSource {
    /// A terminal's commands: the ones the shell was given, else the link's; none while there
    /// is neither.
    fn terminal_commands(&self) -> Option<&dyn TerminalCommands> {
        match self.given().get::<Rc<dyn TerminalCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn TerminalCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> TerminalCommandsOf for T {}

impl TerminalCommands for DaemonLink {
    fn open(
        &self,
        agent: AgentId,
        size: TerminalSize,
        kind: TerminalKind,
    ) -> LocalBoxFuture<'static, Result<Terminal, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.open_terminal(agent, size, kind).await?) })
            .boxed_local()
    }

    fn attach(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> LocalBoxFuture<'static, Result<TerminalPipe, LinkError>> {
        let runner = self.runner();
        async move {
            let (answer, answered) = oneshot::channel();
            let (tx, mut rx) = mpsc::channel(EVENTS_WAITING);
            runner.spawn_with(move |client, lost| {
                attach_and_forward(client, agent, terminal, answer, tx, lost)
            })?;
            match answered.await {
                Ok(Ok(input)) => Ok(TerminalPipe {
                    events: futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed_local(),
                    input,
                }),
                Ok(Err(error)) => Err(error),
                Err(_) => Err(LinkError::Stopped),
            }
        }
        .boxed_local()
    }

    fn close(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.close_terminal(agent, terminal).await?) })
            .boxed_local()
    }
}

/// The task [`DaemonLink::attach`] spawns on the link's runtime: opens the socket, answers
/// with its input, then hands on each event, awaiting room for it, until the socket ends or
/// the tab lets the pipe go. A socket that failed or went silent tells the link its
/// connection may be lost.
async fn attach_and_forward(
    client: Client,
    agent: AgentId,
    terminal: TerminalId,
    mut answer: oneshot::Sender<Result<TerminalInput, LinkError>>,
    tx: mpsc::Sender<Result<TerminalEvent, PipeError>>,
    lost: Option<Arc<Notify>>,
) {
    let opened = {
        let opening = client.attach_terminal(agent, terminal, TERMINAL_SILENCE);
        tokio::pin!(opening);
        tokio::select! {
            biased;
            () = answer.cancellation() => return,
            opened = &mut opening => opened,
        }
    };
    let TerminalSocket { input, mut output } = match opened {
        Ok(socket) => socket,
        Err(error) => {
            tell_if_lost(&error, lost.as_deref());
            let _ = answer.send(Err(LinkError::Client(error)));
            return;
        }
    };
    if answer.send(Ok(input)).is_err() {
        return;
    }
    loop {
        let next = tokio::select! {
            biased;
            () = tx.closed() => return,
            next = output.next() => next,
        };
        let Some(item) = next else {
            return;
        };
        let item = item.map_err(|error| {
            if matches!(
                error,
                TerminalStreamError::Transport(_) | TerminalStreamError::Silent
            ) {
                if let Some(lost) = &lost {
                    lost.notify_one();
                }
            }
            PipeError::Stream(error)
        });
        let last = item.is_err() || matches!(item, Ok(TerminalEvent::Ended { .. }));
        if tx.send(item).await.is_err() || last {
            return;
        }
    }
}
