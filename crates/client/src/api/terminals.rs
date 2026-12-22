//! An agent's terminals: open, list and close them, and a terminal's socket.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::{Sink, SinkExt as _, Stream, StreamExt as _};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{
    OpenTerminalRequest, Terminal, TerminalClientFrame, TerminalKind, TerminalList,
    TerminalServerFrame, TerminalSize, CLOSE_TAKEN_OVER, MAX_FRAME_BYTES,
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use super::Client;
use crate::error::{ClientError, TerminalStreamError};

/// The silence after which the app gives a terminal's socket up: the daemon pings every
/// 20 s.
pub const TERMINAL_SILENCE: Duration = Duration::from_secs(45);
/// The frames waiting for the socket's writer.
const WRITES_WAITING: usize = 64;

type Frames = Pin<Box<dyn Stream<Item = Result<Message, tungstenite::Error>> + Send>>;
type Writes = Pin<Box<dyn Sink<Message, Error = tungstenite::Error> + Send>>;

/// A terminal's socket: where to write, and what comes.
pub struct TerminalSocket {
    pub input: TerminalInput,
    pub output: TerminalOutput,
}

/// Where a terminal's input and its size go. Cheap to clone.
#[derive(Clone)]
pub struct TerminalInput {
    to: mpsc::Sender<Message>,
}

impl TerminalInput {
    /// Sends `bytes` in order, in frames of at most `MAX_FRAME_BYTES`: so `bytes` of at most
    /// that many go as one frame, which the daemon gives the shell whole or not at all.
    ///
    /// # Errors
    ///
    /// [`TerminalStreamError::Gone`] once the socket's writer has ended.
    pub async fn write(&self, bytes: Vec<u8>) -> Result<(), TerminalStreamError> {
        for frame in bytes.chunks(MAX_FRAME_BYTES) {
            self.send(Message::Binary(frame.to_vec().into())).await?;
        }
        Ok(())
    }

    /// Gives the terminal a new size.
    ///
    /// # Errors
    ///
    /// [`TerminalStreamError::Gone`] once the socket's writer has ended.
    pub async fn resize(&self, size: TerminalSize) -> Result<(), TerminalStreamError> {
        let frame = TerminalClientFrame::Resize {
            cols: size.cols,
            rows: size.rows,
        };
        // Only numbers: it always writes.
        let text = serde_json::to_string(&frame).unwrap_or_default();
        self.send(Message::Text(text.into())).await
    }

    async fn send(&self, frame: Message) -> Result<(), TerminalStreamError> {
        self.to
            .send(frame)
            .await
            .map_err(|_| TerminalStreamError::Gone)
    }
}

/// A frame a terminal's input sent, as a test reads it.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SentFrame {
    /// Bytes for the shell.
    Input(Vec<u8>),
    /// A new size.
    Resize(TerminalSize),
}

/// What a test's [`TerminalInput`] sent, in order.
#[cfg(any(test, feature = "test-support"))]
pub struct SentFrames(mpsc::Receiver<Message>);

#[cfg(any(test, feature = "test-support"))]
impl SentFrames {
    /// The next frame sent, if one is waiting.
    pub fn try_next(&mut self) -> Option<SentFrame> {
        loop {
            match self.0.try_recv().ok()? {
                Message::Binary(bytes) => return Some(SentFrame::Input(bytes.to_vec())),
                Message::Text(text) => {
                    if let Ok(TerminalClientFrame::Resize { cols, rows }) =
                        serde_json::from_str(text.as_str())
                    {
                        return Some(SentFrame::Resize(TerminalSize { cols, rows }));
                    }
                }
                _ => {}
            }
        }
    }

    /// Every frame waiting, in order.
    pub fn drain(&mut self) -> Vec<SentFrame> {
        std::iter::from_fn(|| self.try_next()).collect()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl TerminalInput {
    /// An input with no socket: what it sends waits in the [`SentFrames`] for a test to read.
    pub fn for_test() -> (Self, SentFrames) {
        Self::for_test_with(4096)
    }

    /// [`Self::for_test`] whose frames wait in at most `capacity` places: a socket a test
    /// can make hang by reading none.
    pub fn for_test_with(capacity: usize) -> (Self, SentFrames) {
        let (to, sent) = mpsc::channel(capacity);
        (Self { to }, SentFrames(sent))
    }
}

/// What a terminal's socket gives, its replay's length first. It ends after the terminal's
/// end or a clean close; any other end of the socket is an error, then the end.
pub struct TerminalOutput {
    inner: Pin<Box<dyn Stream<Item = Result<TerminalEvent, TerminalStreamError>> + Send>>,
}

impl Stream for TerminalOutput {
    type Item = Result<TerminalEvent, TerminalStreamError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

/// One thing a terminal's socket says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// First: the next `bytes` bytes are old output, to draw without answering what was
    /// asked in it. `cut`: older output was no longer kept.
    Replay { cut: bool, bytes: u64 },
    /// Output, in order.
    Bytes(Vec<u8>),
    /// This many bytes of input were dropped: the shell does not read it.
    InputDropped { bytes: u64 },
    /// The last: `code` is the shell's exit code, `None` when it was killed or closed.
    Ended { code: Option<i32> },
}

impl Client {
    /// Starts a terminal of `kind` for the agent: `POST /v1/agents/{id}/terminals`.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`terminal_unavailable`, `terminal_flow_step`,
    /// `terminal_folder_gone`, `terminal_limit`, `invalid_terminal_size`,
    /// `terminal_not_started`, `terminals_unavailable`, `sidekick_unavailable`, and an
    /// agent's own) or the transport's.
    pub async fn open_terminal(
        &self,
        agent: AgentId,
        size: TerminalSize,
        kind: TerminalKind,
    ) -> Result<Terminal, ClientError> {
        let url = self.url(&format!("/v1/agents/{agent}/terminals"));
        let body = OpenTerminalRequest { size, kind };
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    /// The agent's running terminals, oldest first.
    ///
    /// # Errors
    ///
    /// The daemon's refusal or the transport's.
    pub async fn list_terminals(&self, agent: AgentId) -> Result<Vec<Terminal>, ClientError> {
        let url = self.url(&format!("/v1/agents/{agent}/terminals"));
        let list: TerminalList = self.fetch_read(self.http.get(url)).await?;
        Ok(list.terminals)
    }

    /// Ends the terminal; answered once it has ended.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`terminal_not_found`, and an agent's own) or the transport's.
    pub async fn close_terminal(
        &self,
        agent: AgentId,
        terminal: TerminalId,
    ) -> Result<(), ClientError> {
        let url = self.url(&format!("/v1/agents/{agent}/terminals/{terminal}"));
        self.send_mutation(self.http.delete(url)).await
    }

    /// Opens the terminal's socket, over the way every request takes (loopback, a Unix
    /// socket, the relay), and takes the terminal from any socket before it. The socket's
    /// writer runs on the current tokio runtime. Its output yields
    /// `Err(TerminalStreamError::Silent)` and ends when no frame of any kind, pings
    /// included, has come for `silence`.
    ///
    /// # Errors
    ///
    /// The daemon's refusal before the upgrade (`terminal_not_found`, and the others of
    /// [`Self::open_terminal`]), [`ClientError::Timeout`] when the handshake took too long,
    /// or the transport's.
    pub async fn attach_terminal(
        &self,
        agent: AgentId,
        terminal: TerminalId,
        silence: Duration,
    ) -> Result<TerminalSocket, ClientError> {
        let path = format!("/v1/agents/{agent}/terminals/{terminal}/stream");
        let (writes, frames) = self.open_socket(&path).await?;
        let (to, waiting) = mpsc::channel(WRITES_WAITING);
        tokio::spawn(write_all(writes, waiting));
        Ok(TerminalSocket {
            input: TerminalInput { to },
            output: TerminalOutput {
                inner: Box::pin(terminal_events_of(frames, silence)),
            },
        })
    }

    /// A WebSocket on `path`, its handshake done, split in its two ways.
    async fn open_socket(&self, path: &str) -> Result<(Writes, Frames), ClientError> {
        let request = self.socket_request(path)?;
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(MAX_FRAME_BYTES * 2);
        config.max_frame_size = Some(MAX_FRAME_BYTES * 2);

        #[cfg(unix)]
        if let Some(socket_path) = &self.unix_socket {
            let connect = async {
                let stream = tokio::net::UnixStream::connect(socket_path)
                    .await
                    .map_err(tungstenite::Error::Io)?;
                tokio_tungstenite::client_async_with_config(request, stream, Some(config)).await
            };
            let (writes, frames) = self.finish_handshake(connect).await?.split();
            return Ok((Box::pin(writes), Box::pin(frames)));
        }

        let handshake = tokio_tungstenite::connect_async_with_config(request, Some(config), true);
        let (writes, frames) = self.finish_handshake(handshake).await?.split();
        Ok((Box::pin(writes), Box::pin(frames)))
    }
}

/// The socket's writer: each frame in order, until the input is dropped or a write fails.
async fn write_all(mut writes: Writes, mut waiting: mpsc::Receiver<Message>) {
    while let Some(frame) = waiting.recv().await {
        if writes.send(frame).await.is_err() {
            return;
        }
    }
    let _ = writes.close().await;
}

/// What one frame of a terminal's socket means.
enum Step {
    Event(TerminalEvent),
    Skip,
    CleanClose,
    Error(TerminalStreamError),
}

/// The frames as events: each frame read restarts the `silence`. Ends after the terminal's
/// end, a clean close or an error.
fn terminal_events_of(
    frames: Frames,
    silence: Duration,
) -> impl Stream<Item = Result<TerminalEvent, TerminalStreamError>> + Send + 'static {
    futures::stream::unfold((frames, false), move |(mut frames, over)| async move {
        if over {
            return None;
        }
        loop {
            let Ok(next) = tokio::time::timeout(silence, frames.next()).await else {
                tracing::debug!("no frame on a terminal's socket in time: it counts as lost");
                return Some((Err(TerminalStreamError::Silent), (frames, true)));
            };
            let Some(frame) = next else {
                let ended = TerminalStreamError::Transport("the connection ended".into());
                return Some((Err(ended), (frames, true)));
            };
            match step(frame) {
                Step::Event(event) => {
                    let last = matches!(event, TerminalEvent::Ended { .. });
                    return Some((Ok(event), (frames, last)));
                }
                Step::Skip => {}
                Step::CleanClose => return None,
                Step::Error(error) => return Some((Err(error), (frames, true))),
            }
        }
    })
}

fn step(frame: Result<Message, tungstenite::Error>) -> Step {
    match frame {
        Ok(Message::Binary(bytes)) => Step::Event(TerminalEvent::Bytes(bytes.into())),
        Ok(Message::Text(text)) => text_step(&text),
        Ok(Message::Close(Some(close))) => {
            let code: u16 = close.code.into();
            if code == CLOSE_TAKEN_OVER {
                Step::Error(TerminalStreamError::TakenOver)
            } else if code == 1000 {
                Step::CleanClose
            } else {
                let reason = close.reason.to_string();
                Step::Error(TerminalStreamError::Closed { code, reason })
            }
        }
        Ok(Message::Close(None)) => Step::CleanClose,
        Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => Step::Skip,
        Err(e) => Step::Error(TerminalStreamError::Transport(e.to_string())),
    }
}

/// A text frame: one this build does not know (a newer daemon's) is skipped.
fn text_step(text: &str) -> Step {
    match serde_json::from_str::<TerminalServerFrame>(text) {
        Ok(TerminalServerFrame::Replay { cut, bytes }) => {
            Step::Event(TerminalEvent::Replay { cut, bytes })
        }
        Ok(TerminalServerFrame::InputDropped { bytes }) => {
            Step::Event(TerminalEvent::InputDropped { bytes })
        }
        Ok(TerminalServerFrame::Ended { code }) => Step::Event(TerminalEvent::Ended { code }),
        Err(e) => {
            let kind = serde_json::from_str::<serde_json::Value>(text)
                .ok()
                .and_then(|value| value.get("type")?.as_str().map(str::to_owned));
            match kind.filter(|kind| !KNOWN.contains(&kind.as_str())) {
                Some(kind) => {
                    tracing::debug!("skipping a terminal frame of unknown type {kind:?}");
                    Step::Skip
                }
                None => Step::Error(TerminalStreamError::Decode(e.to_string())),
            }
        }
    }
}

/// The text frames' types this build reads.
const KNOWN: [&str; 3] = ["replay", "input_dropped", "ended"];

#[cfg(test)]
mod tests {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;

    use super::*;

    fn events(frames: Vec<Message>) -> Vec<Result<TerminalEvent, TerminalStreamError>> {
        let frames: Frames = Box::pin(futures::stream::iter(frames.into_iter().map(Ok)));
        let silence = Duration::from_secs(45);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(terminal_events_of(frames, silence).collect())
    }

    #[test]
    fn frames_read_as_the_wire_has_them() {
        let read = events(vec![
            Message::text(r#"{"type":"replay","cut":true,"bytes":3}"#),
            Message::binary(b"abc".to_vec()),
            Message::text(r#"{"type":"from_the_future","x":1}"#),
            Message::Ping(Default::default()),
            Message::text(r#"{"type":"input_dropped","bytes":9}"#),
            Message::text(r#"{"type":"ended","code":3}"#),
            Message::binary(b"after".to_vec()),
        ]);
        assert_eq!(
            read,
            [
                Ok(TerminalEvent::Replay {
                    cut: true,
                    bytes: 3
                }),
                Ok(TerminalEvent::Bytes(b"abc".to_vec())),
                Ok(TerminalEvent::InputDropped { bytes: 9 }),
                Ok(TerminalEvent::Ended { code: Some(3) }),
            ],
            "unknown types and pings skipped, nothing after the end"
        );
    }

    #[test]
    fn each_close_reads_as_what_it_means() {
        let close = |code: u16, reason: &str| {
            Message::Close(Some(CloseFrame {
                code: CloseCode::from(code),
                reason: reason.to_owned().into(),
            }))
        };
        assert_eq!(
            events(vec![close(4001, "taken_over")]),
            [Err(TerminalStreamError::TakenOver)]
        );
        assert_eq!(events(vec![close(1000, "")]), []);
        assert_eq!(events(vec![Message::Close(None)]), []);
        assert_eq!(
            events(vec![close(1011, "broken")]),
            [Err(TerminalStreamError::Closed {
                code: 1011,
                reason: "broken".into()
            })]
        );
        assert_eq!(
            events(vec![Message::binary(b"x".to_vec())]),
            [
                Ok(TerminalEvent::Bytes(b"x".to_vec())),
                Err(TerminalStreamError::Transport(
                    "the connection ended".into()
                ))
            ]
        );
        let broken = events(vec![Message::text(r#"{"type":"ended","code":"x"}"#)]);
        assert!(matches!(broken[..], [Err(TerminalStreamError::Decode(_))]));
    }
}
