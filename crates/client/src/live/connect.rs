//! One live connection, and what opens one.

use async_trait::async_trait;
use futures::stream::BoxStream;
use helmsmith_protocol::live::{LiveClientFrame, LiveServerFrame};
use tokio::sync::mpsc;

use crate::error::ClientError;
use crate::Client;

/// One live connection: frames to send, and the frames it gives, owned
/// together. Dropping it closes the connection.
pub struct LiveConnection {
    pub send: mpsc::Sender<LiveClientFrame>,
    pub frames: BoxStream<'static, LiveIncoming>,
}

/// What a live connection gives.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveIncoming {
    Frame(LiveServerFrame),
    /// A ping or a pong: the daemon is there, with nothing to say.
    Alive,
    /// The connection ended; nothing follows.
    Closed,
}

/// What opens live connections: the client, or a test's stand-in.
#[async_trait]
pub trait LiveConnector: Send + Sync + 'static {
    /// # Errors
    ///
    /// The daemon's refusal or the transport's.
    async fn connect(&self) -> Result<LiveConnection, ClientError>;
}

#[async_trait]
impl LiveConnector for Client {
    async fn connect(&self) -> Result<LiveConnection, ClientError> {
        self.open_live().await
    }
}
