use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_protocol::agent::{
    Agent, AgentPatch, AgentState, ChatMessage, CloseAgentRequest, CreateAgentRequest,
    DeliverAnswer, ListAgentsQuery, ListMessagesQuery, SendMessageRequest, TurnMode,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, MessageId};
use tokio::sync::broadcast::{self, error::RecvError};

use super::agent_files::AgentIntents;
use crate::rows::agents::AgentRows;
use crate::rows::messages::MessageRows;
use crate::ui_stream::{Chunk, PartData, ThinkingData, DONE_SSE, STREAM_HEADER};
use crate::{AgentService, ServiceError};
use helmsmith_kernel::events::{DeltaHub, DeltaItem, DeltaRx, EventBus, TurnDelta};
use helmsmith_kernel::http::{
    agent_id, detached, json_body, not_found, parse_cursor, query, ApiBytes, ApiError, ApiPath,
    CursorKey, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, MAX_MESSAGE_LIMIT,
};
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;

/// What the agents' routes use.
#[derive(Clone)]
pub struct AgentRoutes {
    pub service: AgentService,
    pub store: Store,
    /// The intents an agent's folder's routes read.
    pub intents: Arc<dyn AgentIntents>,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub tasks: TaskScope,
}

/// The agents' routes and their chat.
pub fn routes(state: AgentRoutes) -> Router {
    Router::new()
        .route("/v1/agents", post(create_agent).get(list_agents))
        .route("/v1/agents/{id}", get(get_agent).patch(patch_agent))
        .route("/v1/agents/{id}/close", post(close_agent))
        .route("/v1/agents/{id}/deliver", post(deliver_agent))
        .route(
            "/v1/agents/{id}/messages",
            post(send_message).get(list_messages),
        )
        .route("/v1/agents/{id}/messages/{seq}", get(get_message))
        .route("/v1/agents/{id}/chat", post(chat))
        .with_state(state)
}

pub(super) async fn create_agent(
    State(s): State<AgentRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Agent>, ApiError> {
    let CreateAgentRequest {
        repo_id,
        base,
        program,
        isolation,
        sandbox,
    } = json_body(&body)?;
    let svc = s.service;
    detached(&s.tasks, async move {
        svc.create_agent_with_sandbox(repo_id, base.as_deref(), program, isolation, sandbox)
            .await
    })
    .await
    .map(Json)
}

pub(super) async fn list_agents(
    State(s): State<AgentRoutes>,
    uri: Uri,
) -> Result<Json<Vec<Agent>>, ApiError> {
    let q: ListAgentsQuery = query(&uri)?;
    if q.limit.is_none() && q.after.is_none() {
        return Ok(Json(s.store.list_agents(q.include_closed).await?));
    }
    let limit = q
        .limit
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let after = match q.after.as_deref() {
        None => None,
        Some(raw) => match parse_cursor::<AgentId>(raw, "agent")? {
            CursorKey::TimestampAndId(at, id) => Some((at, id)),
            CursorKey::IdOnly(id) => {
                let agent = s
                    .store
                    .get_agent(id)
                    .await?
                    .ok_or(ServiceError::AgentNotFound)?;
                Some((agent.created_at, agent.id))
            }
        },
    };
    Ok(Json(
        s.store
            .list_agents_page(q.include_closed, after, limit)
            .await?,
    ))
}

pub(super) async fn get_agent(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Agent>, ApiError> {
    let id = agent_id(&id)?;
    let agent = s
        .store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    Ok(Json(agent))
}

/// Sets the agent's own model and thinking level (`AgentPatch`): a member
/// left out keeps what is stored, `null` returns it to the runtime's. Answers
/// the agent as it is then. Runs detached, so a client that goes away leaves
/// no write half made and no event unsaid.
pub(super) async fn patch_agent(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Agent>, ApiError> {
    let id = agent_id(&id)?;
    let patch: AgentPatch = json_body(&body)?;
    let svc = s.service;
    detached(&s.tasks, async move { svc.update_agent(id, patch).await })
        .await
        .map(Json)
}

/// Closes an agent. The body is optional: an old client sends none, which
/// closes as ever (`discard_undelivered` false).
pub(super) async fn close_agent(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let id = agent_id(&id)?;
    // An empty or whitespace-only body is no body (the old route read none).
    let req: CloseAgentRequest = if body.iter().all(u8::is_ascii_whitespace) {
        CloseAgentRequest::default()
    } else {
        json_body(&body)?
    };
    let svc = s.service;
    detached(&s.tasks, async move {
        svc.close_agent_with(id, req.discard_undelivered).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Pushes a container agent's branch. Takes no body; runs detached, so a
/// client that goes away leaves neither a half-made push nor a delivery
/// that was not saved.
pub(super) async fn deliver_agent(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<DeliverAnswer>, ApiError> {
    let id = agent_id(&id)?;
    let svc = s.service;
    let answer = detached(&s.tasks, async move { svc.deliver(id).await }).await?;
    Ok(Json(answer))
}

pub(super) async fn send_message(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<ChatMessage>), ApiError> {
    let id = agent_id(&id)?;
    let (text, mode) = message_body(&body)?;
    let svc = s.service;
    let msg = detached(&s.tasks, async move {
        svc.send_message_as(id, text, mode).await
    })
    .await?;
    Ok((StatusCode::ACCEPTED, Json(msg)))
}

/// The text and the mode of a message to an agent, from the body of either
/// route that sends one; a body without a mode is Agent. Text of nothing but
/// white space is refused here, before a message is stored or a turn
/// started, and a mode word this build does not know is a body that does
/// not read.
pub(super) fn message_body(body: &Bytes) -> Result<(String, TurnMode), ApiError> {
    let SendMessageRequest { text, mode } = json_body(body)?;
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("text must not be empty"));
    }
    Ok((text, mode.unwrap_or(TurnMode::Agent)))
}

/// Sends a message and streams the reply as an AI SDK UI message stream.
///
/// The stream only observes the event bus; the turn runs in the service's own
/// task, so dropping the response never cancels it. Subscribing happens before
/// `send_message` so no delta is missed.
pub(super) async fn chat(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Response, ApiError> {
    let id = agent_id(&id)?;
    let (text, mode) = message_body(&body)?;
    // `subscribe(None)` cannot fail (only resuming with `since` can).
    let sub = s
        .bus
        .subscribe(None)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let deltas = s.deltas.subscribe(id);
    let svc = s.service.clone();
    let msg = detached(&s.tasks, async move {
        svc.send_message_as(id, text, mode).await
    })
    .await?;
    let svc = s.service;
    let stream = chat_stream(ChatStream::new(
        id,
        msg.id,
        sub.live,
        deltas,
        Box::new(move || svc.turn_in_flight(id)),
    ));
    Ok((
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
            (
                header::HeaderName::from_static(STREAM_HEADER.0),
                STREAM_HEADER.1,
            ),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

pub(super) const KEEP_ALIVE: Duration = Duration::from_secs(15);
pub(super) const KEEP_ALIVE_SSE: &str = ": keep-alive\n\n";

/// The most bytes one `text-delta` or `reasoning-delta` carries: a longer
/// text is sent as several of the same id, each cut at a character's
/// boundary.
pub(super) const DELTA_MAX: usize = 64 * 1024;

/// What a chat stream has open: a text or a thought, by its row's id.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Text(MessageId),
    Thought(MessageId),
}

/// Observes the event bus and per-agent delta hub for one chat turn and yields SSE strings.
pub(super) struct ChatStream {
    agent: AgentId,
    live: broadcast::Receiver<Event>,
    deltas: DeltaRx,
    deltas_closed: bool,
    in_flight: Box<dyn Fn() -> bool + Send>,
    pub(super) pending: VecDeque<String>,
    open: Option<Open>,
    /// Id of the user message that started this turn. Events of this agent
    /// published before it were published by an earlier turn (it publishes
    /// everything before releasing the agent, and our message is appended
    /// after our reservation), so they are ignored until it is seen.
    fence: MessageId,
    fenced: bool,
    finished: bool,
}

impl ChatStream {
    pub(super) fn new(
        agent: AgentId,
        fence: MessageId,
        live: broadcast::Receiver<Event>,
        deltas: DeltaRx,
        in_flight: Box<dyn Fn() -> bool + Send>,
    ) -> Self {
        let mut me = Self {
            agent,
            live,
            deltas,
            deltas_closed: false,
            in_flight,
            pending: VecDeque::new(),
            open: None,
            fence,
            fenced: false,
            finished: false,
        };
        me.push(&Chunk::Start {
            message_id: uuid::Uuid::new_v4().to_string(),
        });
        me.push(&Chunk::StartStep);
        me
    }

    fn push(&mut self, chunk: &Chunk) {
        self.pending.push_back(chunk.to_sse());
    }

    fn finish(&mut self, error: Option<&str>) {
        self.end_open();
        if let Some(error) = error {
            self.push(&Chunk::Error {
                error_text: error.into(),
            });
        }
        self.push(&Chunk::FinishStep);
        self.push(&Chunk::Finish);
        self.pending.push_back(DONE_SSE.to_string());
        self.finished = true;
    }

    /// Ends the text or thought that is open, if one is.
    fn end_open(&mut self) {
        match self.open.take() {
            Some(Open::Text(id)) => self.push(&Chunk::TextEnd { id: id.to_string() }),
            Some(Open::Thought(id)) => self.push(&Chunk::ReasoningEnd { id: id.to_string() }),
            None => {}
        }
    }

    /// Opens `open`, ending what else is open; nothing when it is open.
    fn open(&mut self, open: Open) {
        if self.open == Some(open) {
            return;
        }
        self.end_open();
        match open {
            Open::Text(id) => self.push(&Chunk::TextStart { id: id.to_string() }),
            Open::Thought(id) => self.push(&Chunk::ReasoningStart { id: id.to_string() }),
        }
        self.open = Some(open);
    }

    /// More of the text or thought `open`, opened first if it is not.
    fn delta(&mut self, open: Open, text: &str) {
        if text.is_empty() {
            return;
        }
        self.open(open);
        for piece in pieces(text) {
            let chunk = match open {
                Open::Text(id) => Chunk::TextDelta {
                    id: id.to_string(),
                    delta: piece.to_owned(),
                },
                Open::Thought(id) => Chunk::ReasoningDelta {
                    id: id.to_string(),
                    delta: piece.to_owned(),
                },
            };
            self.push(&chunk);
        }
    }

    /// A part row; one with no kind or no part sends nothing. A new card
    /// (`rev` 0) ends what is open first; a change of one written while a
    /// text or a thought is open leaves it open, so its next delta goes on
    /// under the same id.
    fn part(&mut self, row: ChatMessage) {
        let (Some(kind), Some(part)) = (row.kind, row.part) else {
            return;
        };
        if row.rev == 0 {
            self.end_open();
        }
        let data = PartData {
            seq: row.seq,
            rev: row.rev,
            kind,
            part,
        };
        self.push(&Chunk::DataPart {
            id: row.id.to_string(),
            data,
        });
    }

    fn on_delta(&mut self, delta: TurnDelta) {
        if delta.agent_id != self.agent || delta.message_id != self.fence {
            return;
        }
        match delta.item {
            DeltaItem::Text { id, text } => self.delta(Open::Text(id), &text),
            DeltaItem::ThoughtStarted { id } => self.open(Open::Thought(id)),
            DeltaItem::Thought { id, text } => self.delta(Open::Thought(id), &text),
            DeltaItem::ThoughtTokens { id, estimated } => self.push(&Chunk::DataThinking {
                id: id.to_string(),
                data: ThinkingData {
                    estimated_tokens: estimated,
                },
                transient: true,
            }),
            DeltaItem::Ended { id } => {
                if matches!(self.open, Some(Open::Text(open) | Open::Thought(open)) if open == id) {
                    self.end_open();
                }
            }
            DeltaItem::Part(row) => self.part(*row),
        }
    }

    fn drain_deltas(&mut self) {
        loop {
            match self.deltas.try_recv() {
                Ok(delta) => self.on_delta(delta),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.finish(Some(LAGGED));
                    return;
                }
                Err(_) => return,
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event.kind {
            EventKind::MessageAppended(m) if m.agent_id == self.agent && m.id == self.fence => {
                self.fenced = true;
            }
            _ if !self.fenced => {}
            EventKind::AgentUpdated(agent) if agent.id == self.agent => match agent.state {
                AgentState::Done => {
                    self.drain_deltas();
                    if !self.finished {
                        self.finish(None);
                    }
                }
                AgentState::Dead => {
                    self.drain_deltas();
                    if !self.finished {
                        self.finish(Some(STOPPED));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// `text` in pieces of at most [`DELTA_MAX`] bytes, each cut at a
/// character's boundary.
fn pieces(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let mut end = text.len().min(DELTA_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, rest) = text.split_at(end);
        text = rest;
        Some(piece)
    })
}

pub(super) const LAGGED: &str =
    "The stream fell behind; the full reply will appear when the agent finishes.";
pub(super) const STOPPED: &str = "The agent stopped unexpectedly.";

pub(super) fn chat_stream(
    state: ChatStream,
) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + KEEP_ALIVE, KEEP_ALIVE);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    futures::stream::unfold((state, tick), |(mut st, mut tick)| async move {
        loop {
            if let Some(out) = st.pending.pop_front() {
                return Some((Ok(Bytes::from(out)), (st, tick)));
            }
            if st.finished {
                return None;
            }
            tokio::select! {
                received = st.live.recv() => match received {
                    Ok(event) => st.on_event(event),
                    Err(RecvError::Lagged(_)) => st.finish(Some(LAGGED)),
                    Err(RecvError::Closed) => st.finish(Some("The event stream closed.")),
                },
                received = async {
                    if st.deltas_closed {
                        std::future::pending().await
                    } else {
                        st.deltas.recv().await
                    }
                } => match received {
                    Ok(delta) => st.on_delta(delta),
                    Err(RecvError::Lagged(_)) => st.finish(Some(LAGGED)),
                    Err(RecvError::Closed) => {
                        st.deltas_closed = true;
                    }
                },
                _ = tick.tick() => {
                    // Safety net: a turn that ended without a terminal event
                    // must not leave the stream open forever. Check the turn
                    // first, then drain what is already queued, so a turn
                    // that finished is never mislabeled.
                    if (st.in_flight)() {
                        st.pending.push_back(KEEP_ALIVE_SSE.to_string());
                    } else {
                        st.drain_deltas();
                        while !st.finished {
                            match st.live.try_recv() {
                                Ok(event) => st.on_event(event),
                                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                                    st.finish(Some(LAGGED));
                                }
                                Err(_) => break,
                            }
                        }
                        if !st.finished {
                            st.finish(Some(STOPPED));
                        }
                    }
                }
            }
        }
    })
}

pub(super) async fn list_messages(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<Vec<ChatMessage>>, ApiError> {
    let id = agent_id(&id)?;
    let q: ListMessagesQuery = query(&uri)?;
    s.store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    let limit = q.limit.clamp(1, MAX_MESSAGE_LIMIT);
    Ok(Json(s.store.list_messages(id, q.after, limit).await?))
}

/// The refusal of a message's number that is not digits alone.
const MESSAGE_NOT_A_NUMBER: &str = "a message's number is a whole number";

/// `GET /v1/agents/{id}/messages/{seq}`: one message of the agent with its
/// part whole, where a listing folds it. A number that names no message of
/// the agent (0, or one too large for any) is a 404.
pub(super) async fn get_message(
    State(s): State<AgentRoutes>,
    ApiPath((id, seq)): ApiPath<(String, String)>,
) -> Result<Json<ChatMessage>, ApiError> {
    let id = agent_id(&id)?;
    if seq.is_empty() || !seq.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad_request(MESSAGE_NOT_A_NUMBER));
    }
    s.store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    // Digits alone fail to parse only when they are too many.
    let Ok(seq) = seq.parse::<u64>() else {
        return Err(not_found().await);
    };
    match s.store.get_message(id, seq).await? {
        Some(message) => Ok(Json(message)),
        None => Err(not_found().await),
    }
}
