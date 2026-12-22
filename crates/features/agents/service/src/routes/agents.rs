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
use helmsmith_chat_adapters::ag_ui::AgUi;
use helmsmith_chat_adapters::ai_sdk::{AiSdk, STREAM_HEADER};
use helmsmith_chat_adapters::{ChatEncoder, Flow, FrameView};
use helmsmith_protocol::agent::{
    Agent, AgentPatch, ChatMessage, CloseAgentRequest, CreateAgentRequest, DeliverAnswer,
    ListAgentsQuery, ListMessagesQuery, SendMessageRequest, TurnMode,
};
use helmsmith_protocol::chat::{AgUiRunInput, ByeReason, TurnError, TurnOutcome};
use helmsmith_protocol::ids::{AgentId, MessageId};
use tokio::sync::broadcast::{self, error::RecvError};

use super::agent_files::AgentIntents;
use crate::rows::agents::AgentRows;
use crate::rows::messages::MessageRows;
use crate::{AgentService, ServiceError};
use helmsmith_kernel::events::{DeltaHub, DeltaRx, EventBus, TurnDelta};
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
        .route("/v1/agents/{id}/chat/ag-ui", post(ag_ui_chat))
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
/// The stream only reads the agent's hub, which carries the turn's frames in
/// the order they happened; the turn runs in the service's own task, so
/// dropping the response never cancels it. Subscribing happens before
/// `send_message` so no frame is missed.
pub(super) async fn chat(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Response, ApiError> {
    let id = agent_id(&id)?;
    let (text, mode) = message_body(&body)?;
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

/// `POST /v1/agents/{id}/chat/ag-ui`: sends the last message of an AG-UI
/// run's input, in its mode, and streams the turn as that run's AG-UI 1.0
/// events. The input is read for its text and mode alone
/// ([`AgUiRunInput::text_and_mode`]); a refusal is a 400 before any stream,
/// as `/chat`'s errors are. As `/chat`, it subscribes to the hub before it
/// sends, and dropping the response never cancels the turn. A client sends
/// only its last message: the history is the agent's own, and a body over
/// 1 MiB is refused (the AG-UI adapter's guide, `helmsmith_chat_adapters::ag_ui`).
pub(super) async fn ag_ui_chat(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Response, ApiError> {
    let id = agent_id(&id)?;
    let input: AgUiRunInput = json_body(&body)?;
    let (text, mode) = input
        .text_and_mode(id)
        .map_err(|refusal| ApiError::new(StatusCode::BAD_REQUEST, refusal.code, refusal.message))?;
    let deltas = s.deltas.subscribe(id);
    let svc = s.service.clone();
    let msg = detached(&s.tasks, async move {
        svc.send_message_as(id, text, mode).await
    })
    .await?;
    let svc = s.service;
    let encoder = AgUi::new(&id.to_string(), &input.run_id);
    let stream = chat_stream(ChatStream::with_encoder(
        id,
        msg.id,
        deltas,
        Box::new(move || svc.turn_in_flight(id)),
        Box::new(encoder),
    ));
    Ok((
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

pub(super) const KEEP_ALIVE: Duration = Duration::from_secs(15);
pub(super) const KEEP_ALIVE_SSE: &str = ": keep-alive\n\n";

/// Reads the agent's hub for one chat turn and hands each frame of that
/// turn to its encoder, which gives the SSE strings.
pub(super) struct ChatStream {
    agent: AgentId,
    deltas: DeltaRx,
    in_flight: Box<dyn Fn() -> bool + Send>,
    pub(super) pending: VecDeque<String>,
    encoder: Box<dyn ChatEncoder + Send>,
    /// Id of the user message that started this turn: only the frames of
    /// this turn are read.
    fence: MessageId,
    finished: bool,
}

impl ChatStream {
    /// The stream of the turn `fence` of `agent`, its frames encoded as the
    /// AI SDK stream.
    pub(super) fn new(
        agent: AgentId,
        fence: MessageId,
        deltas: DeltaRx,
        in_flight: Box<dyn Fn() -> bool + Send>,
    ) -> Self {
        let message_id = uuid::Uuid::new_v4().to_string();
        Self::with_encoder(
            agent,
            fence,
            deltas,
            in_flight,
            Box::new(AiSdk::new(&message_id)),
        )
    }

    /// The stream of the turn `fence` of `agent`, its frames encoded by
    /// `encoder`, which has given what the stream begins with.
    pub(super) fn with_encoder(
        agent: AgentId,
        fence: MessageId,
        deltas: DeltaRx,
        in_flight: Box<dyn Fn() -> bool + Send>,
        mut encoder: Box<dyn ChatEncoder + Send>,
    ) -> Self {
        let mut opened = Vec::new();
        encoder.open(&mut opened);
        Self {
            agent,
            deltas,
            in_flight,
            pending: opened.into(),
            encoder,
            fence,
            finished: false,
        }
    }

    /// Hands `frame` to the encoder; the stream is finished once the
    /// encoder says so.
    fn encode(&mut self, frame: &FrameView<'_>) {
        if self.finished {
            return;
        }
        let mut out = Vec::new();
        let flow = self.encoder.frame(frame, &mut out);
        self.pending.extend(out);
        self.finished = flow == Flow::Done;
    }

    fn on_delta(&mut self, delta: &TurnDelta) {
        if delta.agent_id != self.agent || delta.turn != Some(self.fence) {
            return;
        }
        self.encode(&FrameView::of(&delta.frame));
    }

    /// The route's own goodbye: the hub lagged or closed under the stream.
    /// A close does not come while the stream is open: the `in_flight`
    /// check holds the service, and so the hub. A daemon that stops ends the
    /// turn instead, which ends the stream `failed`; a `closing` goodbye
    /// needs a writer of its own on the hub.
    fn bye(&mut self, reason: ByeReason) {
        self.encode(&FrameView::Bye { reason });
    }

    /// The turn is gone with no end on the hub: it ends as a failed one.
    fn vanished(&mut self) {
        let error = TurnError::turn_failed();
        let turn = self.fence.to_string();
        self.encode(&FrameView::TurnEnded {
            turn: turn.into(),
            outcome: TurnOutcome::Failed,
            error: Some(&error),
        });
    }

    /// Reads every frame already on the hub, until the stream finishes.
    fn drain_deltas(&mut self) {
        while !self.finished {
            match self.deltas.try_recv() {
                Ok(delta) => self.on_delta(&delta),
                Err(broadcast::error::TryRecvError::Lagged(_)) => self.bye(ByeReason::Lagged),
                Err(broadcast::error::TryRecvError::Closed) => self.bye(ByeReason::Closing),
                Err(broadcast::error::TryRecvError::Empty) => return,
            }
        }
    }
}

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
                received = st.deltas.recv() => match received {
                    Ok(delta) => st.on_delta(&delta),
                    Err(RecvError::Lagged(_)) => st.bye(ByeReason::Lagged),
                    Err(RecvError::Closed) => st.bye(ByeReason::Closing),
                },
                _ = tick.tick() => {
                    // Safety net: a turn that ended without its end on the
                    // hub must not leave the stream open forever. Check the
                    // turn first, then drain what is already queued: a turn's
                    // end is on the hub before its slot is free, so a turn
                    // that finished is never mislabeled.
                    if (st.in_flight)() {
                        st.pending.push_back(KEEP_ALIVE_SSE.to_string());
                    } else {
                        st.drain_deltas();
                        st.vanished();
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
