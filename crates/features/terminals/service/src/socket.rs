//! A terminal's WebSocket: output and input as binary frames, everything else as JSON text
//! frames ([`TerminalServerFrame`], [`TerminalClientFrame`]).

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket};
use helmsmith_protocol::terminal::{
    TerminalClientFrame, TerminalServerFrame, TerminalSize, CLOSE_TAKEN_OVER, MAX_FRAME_BYTES,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval, interval_at, sleep_until, timeout, timeout_at, Instant};
use tokio::time::{Interval, MissedTickBehavior};

use crate::{Attachment, Output, TerminalError, TerminalInput};

/// How often a terminal's socket is pinged.
pub const PING_EVERY: Duration = Duration::from_secs(20);
/// A socket from which no frame of any kind has come for this long is let go: its peer is
/// gone.
pub const SILENCE_LIMIT: Duration = Duration::from_secs(45);
/// How often a drop of input looks whether the shell has read what was before it.
const DRAIN_POLL: Duration = Duration::from_millis(50);
/// How long a peer is given to take the socket's close.
const CLOSING_FOR: Duration = Duration::from_secs(1);

/// How a socket finds out that its peer is gone.
#[derive(Debug, Clone, Copy)]
struct Liveness {
    ping_every: Duration,
    silence_limit: Duration,
}

/// Serves `attachment` on `socket` until the terminal ends, another socket takes it, or the
/// peer goes. Only the first of these ends the terminal.
///
/// The first frame names how many bytes of replay follow, so its peer draws them without
/// answering what programs once asked in them.
pub async fn serve(socket: WebSocket, attachment: Attachment) {
    let liveness = Liveness {
        ping_every: PING_EVERY,
        silence_limit: SILENCE_LIMIT,
    };
    serve_with(socket, attachment, liveness).await;
}

async fn serve_with(socket: WebSocket, attachment: Attachment, liveness: Liveness) {
    let Attachment {
        replay,
        cut,
        output,
        input,
        taken_over,
    } = attachment;
    let mut line = Line {
        socket,
        taken_over: Some(taken_over),
        silence_limit: liveness.silence_limit,
        heard_by: Instant::now() + liveness.silence_limit,
    };
    let mut output = Outgoing {
        from: output,
        held: None,
    };
    let done = match line.send_replay(replay, cut).await {
        Ok(()) => line.carry(&mut output, &input, liveness.ping_every).await,
        Err(done) => done,
    };
    // The terminal is detached before the close is waited for.
    drop((output, input));
    line.close(done).await;
}

/// Why a socket is no longer served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    /// The peer closed it, broke off or fell silent.
    PeerGone,
    TakenOver,
    /// The terminal ended, and the peer was told.
    Ended,
}

/// A socket and what ends it from this side.
struct Line {
    socket: WebSocket,
    /// `None` once the terminal has let go of it, which is no takeover.
    taken_over: Option<oneshot::Receiver<()>>,
    silence_limit: Duration,
    /// When the peer counts as gone, unless a frame of its comes first.
    heard_by: Instant,
}

impl Line {
    /// The replay's frame, then the replay in binary frames.
    async fn send_replay(&mut self, replay: Vec<u8>, cut: bool) -> Result<(), Done> {
        let bytes = replay.len() as u64;
        self.send(text(&TerminalServerFrame::Replay { cut, bytes }))
            .await?;
        let mut replay = Bytes::from(replay);
        while !replay.is_empty() {
            let frame = replay.split_to(replay.len().min(MAX_FRAME_BYTES));
            self.send(Message::Binary(frame)).await?;
        }
        Ok(())
    }

    /// Carries input and output until something ends the socket.
    async fn carry(
        &mut self,
        output: &mut Outgoing,
        input: &TerminalInput,
        ping_every: Duration,
    ) -> Done {
        let mut gate = InputGate::default();
        let mut pings = ticks(interval_at(Instant::now() + ping_every, ping_every));
        let mut looks = ticks(interval(DRAIN_POLL));
        loop {
            let sent = tokio::select! {
                // In this order. A takeover first: a peer with a frame always ready must not
                // keep it from being seen. Then a frame that has already come counts before
                // the silence is judged. Nothing here stays ready for ever and keeps the
                // output waiting: each frame read is consumed, and each tick is due once an
                // interval. A peer that sends without pause delays only its own output.
                biased;
                () = told(&mut self.taken_over) => return Done::TakenOver,
                frame = self.socket.recv() => {
                    let Some(Ok(frame)) = frame else {
                        return Done::PeerGone;
                    };
                    self.heard_by = Instant::now() + self.silence_limit;
                    match self.take(frame, input, &mut gate) {
                        Ok(None) => Ok(()),
                        Ok(Some(bytes)) => self.send(dropped(bytes)).await,
                        Err(done) => Err(done),
                    }
                }
                () = sleep_until(self.heard_by) => return Done::PeerGone,
                _ = looks.tick(), if gate.is_dropping() => match gate.drained(input) {
                    Some(bytes) => self.send(dropped(bytes)).await,
                    None => Ok(()),
                },
                _ = pings.tick() => self.send(Message::Ping(Bytes::new())).await,
                next = output.next() => match next {
                    Output::Bytes(bytes) => self.send(Message::Binary(bytes)).await,
                    Output::Ended { code } => {
                        let ended = self.send(text(&TerminalServerFrame::Ended { code })).await;
                        return ended.err().unwrap_or(Done::Ended);
                    }
                },
            };
            if let Err(done) = sent {
                return done;
            }
        }
    }

    /// What the peer sent; answers the bytes of input it must be told were dropped.
    fn take(
        &self,
        frame: Message,
        input: &TerminalInput,
        gate: &mut InputGate,
    ) -> Result<Option<u64>, Done> {
        match frame {
            // Past the limit it is never given to the shell, as one that does not fit.
            Message::Binary(bytes) if bytes.len() > MAX_FRAME_BYTES => Ok(Some(bytes.len() as u64)),
            Message::Binary(bytes) => Ok(gate.offer(input, bytes)),
            Message::Text(text) => {
                // One this daemon does not know is a newer client's: skipped.
                if let Ok(TerminalClientFrame::Resize { cols, rows }) = serde_json::from_str(&text)
                {
                    input.resize(TerminalSize { cols, rows });
                }
                Ok(None)
            }
            Message::Close(_) => Err(Done::PeerGone),
            Message::Ping(_) | Message::Pong(_) => Ok(None),
        }
    }

    /// Sends `frame`, giving it up when another socket takes the terminal or the peer has
    /// been silent too long: a peer that stopped reading holds up neither.
    async fn send(&mut self, frame: Message) -> Result<(), Done> {
        tokio::select! {
            biased;
            () = told(&mut self.taken_over) => Err(Done::TakenOver),
            sent = timeout_at(self.heard_by, self.socket.send(frame)) => match sent {
                Ok(Ok(())) => Ok(()),
                _ => Err(Done::PeerGone),
            },
        }
    }

    /// Closes the socket with the code of `done`, and reads on for a moment until the peer
    /// has closed too: a connection dropped with something unread in it is reset, which can
    /// take the last frames away from the peer.
    async fn close(mut self, done: Done) {
        let (code, reason) = match done {
            Done::PeerGone => return,
            Done::TakenOver => (CLOSE_TAKEN_OVER, "taken_over"),
            Done::Ended => (close_code::NORMAL, ""),
        };
        let close = Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        }));
        let closing = async {
            if self.socket.send(close).await.is_ok() {
                while let Some(Ok(_)) = self.socket.recv().await {}
            }
        };
        let _ = timeout(CLOSING_FOR, closing).await;
    }
}

/// An interval whose missed ticks are not made up for.
fn ticks(mut interval: Interval) -> Interval {
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

fn text(frame: &TerminalServerFrame) -> Message {
    // Only numbers and names: it always writes.
    Message::Text(serde_json::to_string(frame).unwrap_or_default().into())
}

fn dropped(bytes: u64) -> Message {
    text(&TerminalServerFrame::InputDropped { bytes })
}

/// Resolves when another socket has taken the terminal, and never when the terminal ended
/// first: its end comes as its last output.
async fn told(taken_over: &mut Option<oneshot::Receiver<()>>) {
    if let Some(told) = taken_over {
        let taken = told.await.is_ok();
        // It has answered, and must not be asked again.
        *taken_over = None;
        if taken {
            return;
        }
    }
    std::future::pending().await
}

/// A terminal's output, put together into frames.
struct Outgoing {
    from: mpsc::Receiver<Output>,
    /// What was read and did not go into the frame before.
    held: Option<Output>,
}

impl Outgoing {
    /// The next frame's bytes: what is ready, up to [`MAX_FRAME_BYTES`]; or the terminal's
    /// end. Dropped while it waits, it has taken nothing.
    async fn next(&mut self) -> Output {
        let first = match self.held.take() {
            Some(held) => held,
            None => self.read().await,
        };
        let Output::Bytes(first) = first else {
            return first;
        };
        let mut frame = Vec::from(first);
        while let Ok(more) = self.from.try_recv() {
            match more {
                Output::Bytes(more) if frame.len() + more.len() <= MAX_FRAME_BYTES => {
                    frame.extend_from_slice(&more);
                }
                more => {
                    self.held = Some(more);
                    break;
                }
            }
        }
        Output::Bytes(frame.into())
    }

    /// A terminal that lets go without an end has ended, and no more is known.
    async fn read(&mut self) -> Output {
        self.from
            .recv()
            .await
            .unwrap_or(Output::Ended { code: None })
    }
}

/// What becomes of input after some was dropped: all of it is dropped until the shell has
/// read what came before the drop. What is lost is then always the end of what was sent and
/// never a hole in it, so two parts of one input never join into a command nobody typed.
#[derive(Default)]
struct InputGate {
    /// `Some` while input is dropped: the bytes dropped since the peer was last told.
    dropping: Option<u64>,
}

impl InputGate {
    fn is_dropping(&self) -> bool {
        self.dropping.is_some()
    }

    /// Hands `bytes` on, or drops them. Answers their length when they begin a drop, for the
    /// peer to be told at once: a shell that never reads again never ends one.
    fn offer(&mut self, input: &TerminalInput, bytes: Bytes) -> Option<u64> {
        let length = bytes.len() as u64;
        if let Some(dropped) = &mut self.dropping {
            *dropped += length;
            return None;
        }
        match input.try_write(bytes) {
            Err(TerminalError::InputFull) => {
                self.dropping = Some(0);
                Some(length)
            }
            // An ended terminal's end is on its way.
            _ => None,
        }
    }

    /// Ends the drop once everything handed on before it was written. Answers the bytes
    /// dropped since the peer was told, when there were any.
    fn drained(&mut self, input: &TerminalInput) -> Option<u64> {
        if input.queued() > 0 {
            return None;
        }
        self.dropping.take().filter(|&dropped| dropped > 0)
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::Duration;

    use axum::body::Bytes;
    use axum::extract::ws::WebSocketUpgrade;
    use axum::routing::get;
    use axum::Router;
    use helmsmith_protocol::ids::AgentId;
    use helmsmith_protocol::terminal::TerminalSize;
    use helmsmith_test_support::shell_script;
    use tokio::time::{sleep, Instant};

    use super::{serve_with, InputGate, Liveness};
    use crate::{Launch, TerminalConfig, TerminalInput, TerminalLimits, TerminalService};

    #[test]
    fn input_after_a_drop_is_dropped_until_the_queue_drains() {
        let (input, mut writer) = TerminalInput::for_test(2);
        let mut gate = InputGate::default();
        let offer = |gate: &mut InputGate, text: &'static str| {
            gate.offer(&input, Bytes::from_static(text.as_bytes()))
        };
        assert_eq!(offer(&mut gate, "a"), None);
        assert_eq!(offer(&mut gate, "b"), None);
        assert_eq!(gate.drained(&input), None, "nothing was dropped");
        // The first dropped one is told of at once.
        assert_eq!(offer(&mut gate, "c"), Some(1));
        assert_eq!(gate.drained(&input), None);
        assert_eq!(writer.write_one(), "a");
        // There is room, but what was sent before it is missing.
        assert_eq!(offer(&mut gate, "de"), None);
        assert_eq!(gate.drained(&input), None);
        assert_eq!(writer.write_one(), "b");
        assert_eq!(gate.drained(&input), Some(2), "the length of `de`");
        assert_eq!(gate.drained(&input), None);
        assert_eq!(offer(&mut gate, "f"), None);
        assert_eq!(writer.write_one(), "f");
    }

    /// Its peer answers no ping: a network that died, or a computer asleep.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_peer_that_goes_silent_is_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let service = TerminalService::new(TerminalConfig {
            shell: shell_script(&dir.path().join("shell"), "sleep 300"),
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            limits: TerminalLimits::default(),
            sidekick: None,
        });
        let agent = AgentId::new();
        let size = TerminalSize { cols: 80, rows: 24 };
        let id = service
            .open(agent, dir.path(), size, &Launch::Shell)
            .unwrap()
            .id;
        let liveness = Liveness {
            ping_every: Duration::from_millis(200),
            silence_limit: Duration::from_millis(600),
        };
        let serving = service.clone();
        let app = Router::new().route(
            "/stream",
            get(move |ws: WebSocketUpgrade| async move {
                let attachment = serving.attach(agent, id).await.unwrap();
                ws.on_upgrade(move |socket| serve_with(socket, attachment, liveness))
            }),
        );
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let url = format!("ws://{}/stream", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let attached = || service.list(agent)[0].attached;
        // Read, so its pongs are sent: kept well past the limit.
        let (mut peer, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        let reading = tokio::spawn(async move {
            use futures::StreamExt as _;
            while let Some(Ok(_)) = peer.next().await {}
        });
        sleep(liveness.silence_limit * 3).await;
        assert!(attached());
        reading.abort();
        let _ = reading.await;

        // Held and never read, so nothing comes from it.
        let (_peer, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        assert!(attached());
        let deadline = Instant::now() + Duration::from_secs(10);
        while attached() {
            assert!(Instant::now() < deadline, "still attached");
            sleep(Duration::from_millis(20)).await;
        }
    }
}
