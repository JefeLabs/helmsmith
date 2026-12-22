//! The live socket, `GET /v1/live`: the token in its header only.

use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use helmsmith_protocol::live::{LiveClientFrame, LiveServerFrame, LIVE_PATH, MAX_RESET_BYTES};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use super::Client;
use crate::error::ClientError;
use crate::live::{LiveConnection, LiveIncoming};

/// The silence after which a live connection counts as lost: the daemon
/// pings every 20 s.
pub const LIVE_SILENCE: Duration = Duration::from_secs(45);
/// The most frames waiting for the socket's writer.
const WRITES_WAITING: usize = 64;
/// A frame of the daemon's is at most a reset; this leaves room around it.
const MAX_LIVE_FRAME_BYTES: usize = MAX_RESET_BYTES + 64 * 1024;

impl Client {
    /// The live socket, over the way every request takes (loopback, a Unix
    /// socket, the relay), with the token in its header only. Its writer runs
    /// on the current tokio runtime.
    ///
    /// # Errors
    ///
    /// The daemon's refusal before the upgrade (`live_unavailable`,
    /// `too_many_live_connections`), [`ClientError::Timeout`] when the
    /// handshake took too long, or the transport's.
    pub async fn open_live(&self) -> Result<LiveConnection, ClientError> {
        let request = self.socket_request(LIVE_PATH)?;
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(MAX_LIVE_FRAME_BYTES);
        config.max_frame_size = Some(MAX_LIVE_FRAME_BYTES);

        #[cfg(unix)]
        if let Some(socket_path) = &self.unix_socket {
            let connect = async {
                let stream = tokio::net::UnixStream::connect(socket_path)
                    .await
                    .map_err(tungstenite::Error::Io)?;
                tokio_tungstenite::client_async_with_config(request, stream, Some(config)).await
            };
            let socket = self.finish_handshake(connect).await?;
            return Ok(connection(socket));
        }

        let handshake = tokio_tungstenite::connect_async_with_config(request, Some(config), true);
        let socket = self.finish_handshake(handshake).await?;
        Ok(connection(socket))
    }
}

/// A socket as a live connection: a writer task for the frames sent, and
/// the frames read as they come.
fn connection<S>(socket: S) -> LiveConnection
where
    S: futures::Stream<Item = Result<Message, tungstenite::Error>>
        + futures::Sink<Message, Error = tungstenite::Error>
        + Send
        + 'static,
{
    let (mut writes, frames) = socket.split();
    let (send, mut waiting) = mpsc::channel::<LiveClientFrame>(WRITES_WAITING);
    tokio::spawn(async move {
        while let Some(frame) = waiting.recv().await {
            // The frames are the protocol's own types: they always encode.
            let Ok(text) = serde_json::to_string(&frame) else {
                continue;
            };
            if writes.send(Message::Text(text.into())).await.is_err() {
                return;
            }
        }
        let _ = writes.close().await;
    });
    let frames = futures::stream::unfold((frames, false), |(mut frames, over)| async move {
        if over {
            return None;
        }
        loop {
            let incoming = match frames.next().await {
                Some(Ok(Message::Text(text))) => {
                    // A frame this build does not read (a newer daemon's) is skipped.
                    match serde_json::from_str::<LiveServerFrame>(&text) {
                        Ok(frame) => LiveIncoming::Frame(frame),
                        Err(_) => continue,
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => LiveIncoming::Alive,
                Some(Ok(Message::Frame(_))) => continue,
                Some(Ok(Message::Binary(_) | Message::Close(_)) | Err(_)) | None => {
                    return Some((LiveIncoming::Closed, (frames, true)));
                }
            };
            return Some((incoming, (frames, false)));
        }
    });
    LiveConnection {
        send,
        frames: frames.boxed(),
    }
}
