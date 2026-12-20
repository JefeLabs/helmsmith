//! What a chat asks of the daemon: the stored messages of an agent, the last
//! of them, a message sent with its reply streamed back, and the agent's own
//! model and thinking level set.
//!
//! Nothing here logs. A message, a chunk of a reply, a model's name and a
//! refusal's sentence are text a person wrote or chose or an agent said; a
//! failure is told to the caller as a [`LinkError`], which logs by its kind
//! and code only.

use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::stream::LocalBoxStream;
use futures::{FutureExt as _, Stream, StreamExt as _};
use helmsmith_client::{Client, ClientError, ReplyChunk};
use helmsmith_protocol::agent::{Agent, AgentPatch, ChatMessage, TurnMode};
use helmsmith_protocol::ids::AgentId;
use tokio::sync::{mpsc, Notify};

use super::{tell_if_lost, CommandSource, DaemonLink, LinkError, Runner};

/// The chunks of a reply, as they come. Ends after the reply's last chunk, or
/// with an error. Dropping it stops reading at once; the turn goes on in the
/// daemon.
pub type ReplyChunks = LocalBoxStream<'static, Result<ReplyChunk, LinkError>>;

/// What a chat asks of the daemon. [`DaemonLink`] is the production
/// implementation; headless tests inject a fake through
/// `ShellOptions::chat_commands`. The futures are `'static` and need not be
/// `Send`, as for [`AgentCommands`](super::AgentCommands).
pub trait ChatCommands {
    /// The stored messages of `agent` after `after_seq`, every page. Reads only.
    fn messages(
        &self,
        agent: AgentId,
        after_seq: u64,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>>;

    /// The last `keep` messages of `agent`. Reads only.
    fn last_messages(
        &self,
        agent: AgentId,
        keep: usize,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>>;

    /// Sends `text`, its turn to run in `mode`, and answers, once the daemon
    /// has taken it, with the reply's chunks. Dropping the chunks stops
    /// reading at once; the turn goes on in the daemon.
    fn chat(
        &self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
    ) -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>>;

    /// Sets `agent`'s own model and thinking level as `patch` says (a member
    /// left out is kept, `null` returns it to the runtime's), and answers with
    /// the agent as the daemon then holds it. Its next turn uses the choice.
    fn choose(
        &self,
        agent: AgentId,
        patch: AgentPatch,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
}

/// The shell's access to [`ChatCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait ChatCommandsOf: CommandSource {
    /// A chat's commands: the ones the shell was given, else the link's; None
    /// while there is neither.
    fn chat_commands(&self) -> Option<&dyn ChatCommands> {
        match self.given().get::<Rc<dyn ChatCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn ChatCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> ChatCommandsOf for T {}

impl ChatCommands for DaemonLink {
    fn messages(
        &self,
        agent: AgentId,
        after_seq: u64,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.messages(agent, after_seq).await?) })
            .boxed_local()
    }

    fn last_messages(
        &self,
        agent: AgentId,
        keep: usize,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.last_messages(agent, keep).await?) })
            .boxed_local()
    }

    fn chat(
        &self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
    ) -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>> {
        stream(self.runner(), move |c| async move {
            c.chat(agent, &text, mode).await
        })
        .boxed_local()
    }

    fn choose(
        &self,
        agent: AgentId,
        patch: AgentPatch,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.patch_agent(agent, &patch).await?) })
            .boxed_local()
    }
}

/// Runs `opening` on the link's runtime and answers, once it has opened,
/// with the chunks that follow. A caller that drops this future before it
/// answers ends the request at once.
///
/// # Errors
/// [`LinkError::NotConnected`] while the link is not connected,
/// [`LinkError::Stopped`] when the link stopped before the request opened,
/// and the opening's own failure.
async fn stream<S, F, Fut>(runner: Runner, opening: F) -> Result<ReplyChunks, LinkError>
where
    S: Stream<Item = Result<ReplyChunk, ClientError>> + Unpin + Send + 'static,
    F: FnOnce(Client) -> Fut,
    Fut: Future<Output = Result<S, ClientError>> + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (answer, answered) = oneshot::channel();
    runner.spawn_with(move |client, lost| open_and_forward(opening(client), answer, tx, lost))?;
    match answered.await {
        Ok(Ok(())) => Ok(futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed_local()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(LinkError::Stopped),
    }
}

/// The task [`stream`] spawns on the link's runtime: awaits
/// `opening` (in production `client.chat(agent, &text, mode)`) against
/// `answer.cancellation()`, answers it, then forwards the reply.
///
/// A caller that goes (its tab closed) ends the task and the request at once.
/// The daemon's send runs detached, so the turn goes on. An opening error
/// passes through [`tell_if_lost`] and is the answer. When the opening
/// succeeds but the answer cannot be delivered, the response is dropped.
async fn open_and_forward<F, S>(
    opening: F,
    mut answer: oneshot::Sender<Result<(), LinkError>>,
    tx: mpsc::UnboundedSender<Result<ReplyChunk, LinkError>>,
    lost: Option<Arc<Notify>>,
) where
    F: Future<Output = Result<S, ClientError>>,
    S: Stream<Item = Result<ReplyChunk, ClientError>> + Unpin,
{
    let opened = {
        tokio::pin!(opening);
        tokio::select! {
            biased;
            () = answer.cancellation() => return,
            opened = &mut opening => opened,
        }
    };
    match opened {
        Err(error) => {
            tell_if_lost(&error, lost.as_deref());
            let _ = answer.send(Err(LinkError::Client(error)));
        }
        Ok(chunks) => {
            if answer.send(Ok(())).is_ok() {
                forward_reply(chunks, tx, lost).await;
            }
        }
    }
}

/// Sends each item of `chunks`, mapped into [`LinkError::Client`], through
/// `tx`, until the reply ends, an item is an error (it is sent, and an error
/// that says the connection was lost is told to the link) or the receiver
/// goes: it does not wait for the next item then.
async fn forward_reply<S>(
    mut chunks: S,
    tx: mpsc::UnboundedSender<Result<ReplyChunk, LinkError>>,
    lost: Option<Arc<Notify>>,
) where
    S: Stream<Item = Result<ReplyChunk, ClientError>> + Unpin,
{
    loop {
        let item = tokio::select! {
            biased;
            () = tx.closed() => return,
            item = chunks.next() => item,
        };
        match item {
            Some(Ok(chunk)) => {
                if tx.send(Ok(chunk)).is_err() {
                    return;
                }
            }
            Some(Err(error)) => {
                tell_if_lost(&error, lost.as_deref());
                let _ = tx.send(Err(LinkError::Client(error)));
                return;
            }
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures::stream::Pending;
    use tokio::sync::mpsc::error::TryRecvError;

    use super::*;

    type Chunks = Pending<Result<ReplyChunk, ClientError>>;

    #[tokio::test]
    async fn a_forwarder_ends_when_its_receiver_goes_while_the_body_waits() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let forwarder = tokio::spawn(forward_reply(futures::stream::pending(), tx, None));
        // The forwarder runs, and waits on the body, before the receiver goes.
        tokio::task::yield_now().await;
        assert!(
            matches!(rx.try_recv(), Err(TryRecvError::Empty)),
            "the forwarder sent something"
        );
        drop(rx);
        let ended = tokio::time::timeout(Duration::from_secs(1), forwarder).await;
        assert!(
            matches!(ended, Ok(Ok(()))),
            "the forwarder is still waiting on the body"
        );
    }

    #[tokio::test]
    async fn an_opening_ends_when_its_caller_goes() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (answer, answered) = oneshot::channel();
        let opening = tokio::spawn(open_and_forward(
            futures::future::pending::<Result<Chunks, ClientError>>(),
            answer,
            tx,
            None,
        ));
        // The opening runs, and waits, before its caller goes.
        tokio::task::yield_now().await;
        drop(answered);
        let ended = tokio::time::timeout(Duration::from_secs(1), opening).await;
        assert!(matches!(ended, Ok(Ok(()))), "the opening is still waiting");
    }

    #[tokio::test]
    async fn an_opening_that_loses_its_connection_tells_the_link() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (answer, answered) = oneshot::channel();
        let lost = Arc::new(Notify::new());
        let error = ClientError::Transport("the connection went".to_owned());
        assert!(error.is_connection_lost());
        open_and_forward(
            async move { Err::<Chunks, _>(error) },
            answer,
            tx,
            Some(Arc::clone(&lost)),
        )
        .await;
        let told = tokio::time::timeout(Duration::from_secs(1), lost.notified()).await;
        assert!(told.is_ok(), "the link was not told");
        assert!(
            matches!(
                answered.await,
                Ok(Err(LinkError::Client(ClientError::Transport(_))))
            ),
            "the answer is not the opening's error"
        );
    }

    #[tokio::test]
    async fn a_reply_that_loses_its_connection_tells_the_link() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let lost = Arc::new(Notify::new());
        let error = ClientError::Transport("the connection went".to_owned());
        assert!(error.is_connection_lost());
        let chunks = futures::stream::iter([Ok(ReplyChunk::Text("Hi".to_owned())), Err(error)]);
        forward_reply(chunks, tx, Some(Arc::clone(&lost))).await;
        let told = tokio::time::timeout(Duration::from_secs(1), lost.notified()).await;
        assert!(told.is_ok(), "the link was not told");
        assert!(
            matches!(rx.try_recv(), Ok(Ok(ReplyChunk::Text(_)))),
            "the chunk before the error was not forwarded"
        );
        assert!(
            matches!(
                rx.try_recv(),
                Ok(Err(LinkError::Client(ClientError::Transport(_))))
            ),
            "the error was not forwarded"
        );
    }
}
