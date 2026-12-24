//! HTTP and WebSocket API.
//!
//! Every route, including `/v1/health` and `/v1/events` before its upgrade, sits
//! behind one bearer-token middleware. Mutating service calls run in a spawned
//! task that is awaited: hyper cancels a handler future when the client
//! disconnects, which would otherwise abort the call midway and leave partial
//! state (a created worktree without an agent, a message without a turn). The
//! three plugin reads run the same way, so that a caller that gives up does not
//! end a command's version check before its answer is kept.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket};
use axum::extract::{DefaultBodyLimit, FromRef, Request, State};
use axum::http::request::Parts;
use axum::http::{header, Extensions, HeaderMap, HeaderValue, Method, StatusCode, Uri, Version};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use helmsmith_kernel::mask::Masker;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::daemon::{EventsQuery, Health, HostInfo, IdentifyQuery, IdentifyResponse};
use helmsmith_protocol::plugin::Catalog;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio::sync::broadcast::error::RecvError;
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::agents::rows::agents::isolation_agents;
use crate::artifacts::ArtifactsService;
use crate::events::{BusError, DeltaHub, EventBus, Subscription};
use crate::feedback::FeedbackService;
use crate::flows::FlowsService;
use crate::git;
use crate::intents::rows::intents::agent_intents;
use crate::intents::IntentService;
use crate::limits::LimitsMonitor;
use crate::live::LiveService;
use crate::monitors::MonitorService;
use crate::plugins::PluginManager;
use crate::record_link_sources::StoreLinkSources;
use crate::routines::RoutineService;
use crate::secrets::SecretsService;
use crate::service::{AgentService, AgentServiceSessions};
use crate::sign_ins::SignInService;
use crate::skill_packs::SkillPacksService;
use crate::store::Store;
use crate::tasks::TaskScope;
use crate::terminals::TerminalService;
use crate::ui_stream::STREAM_HEADER;
use helmsmith_programs_service::ProgramService;

pub(super) const COMPRESSION_MIN_BYTES: u64 = 1024;
pub(super) const WS_MAX_MESSAGE_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub service: AgentService,
    pub intents: IntentService,
    pub feedback: FeedbackService,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub store: Store,
    pub plugins: PluginManager,
    pub secrets: SecretsService,
    pub limits: Option<LimitsMonitor>,
    pub programs: Option<ProgramService>,
    pub sign_ins: Option<SignInService>,
    /// The monitors; routes answer `503 monitors_unavailable` where it is
    /// `None`.
    pub monitors: Option<MonitorService>,
    /// The flows; routes answer `503 flows_unavailable` where it is `None`.
    pub flows: Option<FlowsService>,
    /// The flows' runs; routes answer `503 flow_runs_unavailable` where it is
    /// `None`.
    pub flow_runs: Option<FlowRuns>,
    /// The agents' terminals; routes answer `503 terminals_unavailable` where
    /// it is `None`.
    pub terminals: Option<TerminalService>,
    /// The live sources; the live socket answers `503 live_unavailable` where
    /// it is `None`.
    pub live: Option<LiveService>,
    /// The skill packs; routes answer `503 skill_packs_unavailable` where it
    /// is `None`.
    pub skill_packs: Option<SkillPacksService>,
    /// The artifacts; routes answer `503 artifacts_unavailable` where it is
    /// `None`.
    pub artifacts: Option<ArtifactsService>,
    /// The routines; routes answer `503 routines_unavailable` where it is
    /// `None`.
    pub routines: Option<RoutineService>,
    pub tasks: TaskScope,
    pub token: Arc<str>,
    /// Identifies this daemon process; see `lifecycle::generate_instance_id`.
    pub instance_id: Arc<str>,
    pub ws_clients: Arc<AtomicUsize>,
    pub started_at: Instant,
}

/// The API as the loopback port serves it: every route behind the token
/// check, with CORS and the loopback `Host` header check outside it.
pub fn router(state: AppState) -> Router {
    routes(&state, true)
        .layer(cors_layer())
        .layer(middleware::from_fn(require_loopback_host))
}

/// The API as the HTTPS listener serves it: every route behind the token
/// check, with strict CORS outside it (and no loopback `Host` check, since
/// remote clients address the listener by its host or IP). `/v1/identify` is
/// never unauthenticated on the remote HTTPS listener.
pub fn https_router(state: AppState) -> Router {
    // CORS is added after (so outside) auth: preflights carry no token and
    // must be answered before `authenticate` runs, and 401s still get the
    // CORS headers so an allowed origin can read them.
    routes(&state, false).layer(cors_layer())
}

/// Every route, behind the token check (an unknown path and a method a
/// route does not take included: the layer wraps the fallbacks too). The
/// routes that read the whole state are here; each feature's come from its
/// route file, over the part of the state it uses.
pub(super) fn routes(state: &AppState, allow_identify: bool) -> Router {
    Router::new()
        .route("/v1/identify", get(identify))
        .route("/v1/health", get(health))
        .route("/v1/catalog", get(catalog))
        .route("/v1/events", get(events))
        .with_state(state.clone())
        .merge(repos::routes(RepositoryRoutes::from_ref(state)))
        .merge(hosts::routes(RepositoryRoutes::from_ref(state)))
        .merge(agents::routes(AgentRoutes::from_ref(state)))
        .merge(agent_files::routes(AgentRoutes::from_ref(state)))
        .merge(terminals::routes(TerminalRoutes::from_ref(state)))
        .merge(sandbox_records::routes(IsolationRoutes::from_ref(state)))
        .merge(container_image::routes(IsolationRoutes::from_ref(state)))
        .merge(intents::routes(IntentRoutes::from_ref(state)))
        .merge(feedback::routes(FeedbackRoutes::from_ref(state)))
        .merge(plugins::routes(PluginRoutes::from_ref(state)))
        .merge(actions::routes(PluginRoutes::from_ref(state)))
        .merge(secrets::routes(SecretRoutes::from_ref(state)))
        .merge(sign_ins::routes(SignInRoutes::from_ref(state)))
        .merge(skill_packs::routes(SkillPackRoutes::from_ref(state)))
        .merge(artifacts::routes(ArtifactRoutes::from_ref(state)))
        .merge(routines::routes(RoutineRoutes::from_ref(state)))
        .merge(monitors::routes(MonitorRoutes::from_ref(state)))
        .merge(flows::routes(FlowRoutes::from_ref(state)))
        .merge(flow_runs::routes(FlowRunRoutes::from_ref(state)))
        .merge(operations::routes(OperationRoutes::from_ref(state)))
        .merge(live::routes(LiveRoutes::from_ref(state)))
        .fallback(not_found)
        .layer(middleware::from_fn(map_method_not_allowed))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(compression_layer())
        .layer(middleware::from_fn_with_state(
            AuthConfig {
                token: Arc::clone(&state.token),
                allow_identify,
            },
            authenticate,
        ))
}

impl FromRef<AppState> for PluginRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            plugins: s.plugins.clone(),
            tasks: s.tasks.clone(),
            links: Arc::new(StoreLinkSources(s.store.clone())),
        }
    }
}

impl FromRef<AppState> for SecretRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            secrets: s.secrets.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for IsolationRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            paths: s.intents.paths().clone(),
            programs: s
                .programs
                .clone()
                .map(|programs| Arc::new(programs) as Arc<dyn ImageBuild>),
            store: s.store.clone(),
            agents: isolation_agents(&s.store),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for RepositoryRoutes {
    fn from_ref(s: &AppState) -> Self {
        let gathered = s.clone();
        Self {
            store: s.store.clone(),
            plugins: s.plugins.clone(),
            secrets: s.secrets.clone(),
            repo_coord: s.service.repo_coord().clone(),
            tasks: s.tasks.clone(),
            sign_in_rows: Arc::new(move || {
                let s = gathered.clone();
                Box::pin(async move { sign_in_rows(&s).await })
            }),
        }
    }
}

impl FromRef<AppState> for SignInRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            sign_ins: s.sign_ins.clone(),
            sessions: Arc::new(AgentServiceSessions(s.service.clone())),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for ArtifactRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            artifacts: s.artifacts.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for RoutineRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            routines: s.routines.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for SkillPackRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            skill_packs: s.skill_packs.clone(),
            tasks: s.tasks.clone(),
            mask: Some(Arc::new(ClaudeCodeMask(s.service.clone()))),
            limit: git::local_timeout(),
        }
    }
}

/// What masks the skill packs' answers: the runtime's Claude Code agent
/// environment, the values a Claude Code turn is given, since a Claude Code
/// turn is who reads a pack.
struct ClaudeCodeMask(AgentService);

#[async_trait::async_trait]
impl SkillTextMask for ClaudeCodeMask {
    async fn masker(&self) -> Result<Masker, ApiError> {
        let env = self
            .0
            .admitted_env(AgentProgram::ClaudeCode)
            .await
            .map_err(ApiError::from)?;
        Ok(Masker::new(&env))
    }

    fn text(&self, read: &[u8], whole: bool, masker: &Masker) -> FileText {
        crate::agents::agent_files::text_of(read, whole, masker)
    }
}

impl FromRef<AppState> for FlowRunRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            runs: s.flow_runs.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for FlowRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            flows: s.flows.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for MonitorRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            monitors: s.monitors.clone(),
            plugins: s.plugins.clone(),
            store: s.store.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for AgentRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            service: s.service.clone(),
            store: s.store.clone(),
            intents: agent_intents(&s.store),
            bus: s.bus.clone(),
            deltas: s.deltas.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for LiveRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            live: s.live.clone(),
        }
    }
}

impl FromRef<AppState> for TerminalRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            service: s.service.clone(),
            intents: agent_intents(&s.store),
            terminals: s.terminals.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for IntentRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            intents: s.intents.clone(),
            limits: s.limits.clone(),
            plugins: s.plugins.clone(),
            programs: s.programs.clone(),
            store: s.store.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for OperationRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            bus: s.bus.clone(),
            intents: s.intents.clone(),
            monitors: s.monitors.clone(),
            plugins: s.plugins.clone(),
            service: s.service.clone(),
            store: s.store.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

impl FromRef<AppState> for FeedbackRoutes {
    fn from_ref(s: &AppState) -> Self {
        Self {
            feedback: s.feedback.clone(),
            service: s.service.clone(),
            tasks: s.tasks.clone(),
        }
    }
}

/// Compresses eligible API responses (`gzip` or `zstd`) at or above
/// [`COMPRESSION_MIN_BYTES`] when `Accept-Encoding` permits.
///
/// Never compresses WebSocket upgrades (`/v1/events`), SSE / streaming chat
/// responses (`text/event-stream` or `x-vercel-ai-ui-message-stream`), or
/// binary payloads (`image/png`, `image/jpeg`, `image/webp`, `image/gif`,
/// `application/octet-stream`, etc.). Compresses `application/json`, `text/*`
/// (except `text/event-stream`), and `image/svg+xml`.
pub(super) fn compression_layer() -> CompressionLayer<impl Predicate> {
    let predicate = SizeAbove::new(COMPRESSION_MIN_BYTES)
        .and(NotForContentType::GRPC)
        .and(NotForContentType::IMAGES)
        .and(NotForContentType::SSE)
        .and(compressible_response);
    CompressionLayer::new()
        .gzip(true)
        .zstd(true)
        .compress_when(predicate)
}

fn compressible_response(
    status: StatusCode,
    _version: Version,
    headers: &HeaderMap,
    _extensions: &Extensions,
) -> bool {
    if status == StatusCode::SWITCHING_PROTOCOLS || headers.contains_key(header::UPGRADE) {
        return false;
    }
    if headers.contains_key(STREAM_HEADER.0) {
        return false;
    }
    let Some(content_type) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if media_type.eq_ignore_ascii_case("text/event-stream") {
        return false;
    }
    media_type.eq_ignore_ascii_case("application/json")
        || media_type.eq_ignore_ascii_case("image/svg+xml")
        || media_type
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("text/"))
}

pub(super) fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(is_loopback_or_app_origin))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
        .max_age(Duration::from_secs(600))
}

pub(super) fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

pub(super) fn is_valid_loopback_host(raw: &str) -> bool {
    if raw.is_empty()
        || raw.contains('@')
        || raw.contains('/')
        || raw.chars().any(char::is_whitespace)
    {
        return false;
    }
    if let Some(after_bracket) = raw.strip_prefix("[::1]") {
        return match after_bracket {
            "" => true,
            rest => rest.strip_prefix(':').is_some_and(is_valid_port),
        };
    }
    let (host, port) = match raw.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (raw, None),
    };
    let host_ok = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
    host_ok && port.is_none_or(is_valid_port)
}

pub(super) fn is_loopback_or_app_origin(origin: &HeaderValue, _parts: &Parts) -> bool {
    let Ok(s) = origin.to_str() else {
        return false;
    };
    if s == "helmsmith://app" {
        return true;
    }
    let Some(rest) = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"))
    else {
        return false;
    };
    is_valid_loopback_host(rest)
}

pub(super) async fn require_loopback_host(req: Request<Body>, next: Next) -> Response {
    let allowed = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(is_valid_loopback_host);
    if !allowed {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden_host",
            "host header is not allowed",
        )
        .into_response();
    }
    next.run(req).await
}

pub(super) async fn map_method_not_allowed(req: Request<Body>, next: Next) -> Response {
    let res = next.run(req).await;
    if res.status() != StatusCode::METHOD_NOT_ALLOWED {
        return res;
    }
    let allow = res.headers().get(header::ALLOW).cloned();
    let mut out = ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "method not allowed",
    )
    .into_response();
    if let Some(allow) = allow {
        out.headers_mut().insert(header::ALLOW, allow);
    }
    out
}

mod auth;
mod connection;
pub use connection::report_work_in_flight;
#[cfg(test)]
mod error;
mod events;
mod gathered;
use helmsmith_agents_service::routes::terminals::{self, TerminalRoutes};
use helmsmith_agents_service::routes::{agent_files, agents};
use helmsmith_artifacts_service::routes::{self as artifacts, ArtifactRoutes};
use helmsmith_feedback_service::routes::feedback;
use helmsmith_flows_service::routes::flows::{self, FlowRoutes};
use helmsmith_flows_service::routes::runs::{self as flow_runs, FlowRunRoutes};
use helmsmith_flows_service::runs::FlowRuns;
use helmsmith_intents_service::routes::intents;
use helmsmith_isolation_service::routes::{container_image, sandbox_records};
pub(crate) use helmsmith_kernel::http;
use helmsmith_live_service::routes::live::{self, LiveRoutes};
use helmsmith_monitors_service::routes::monitors;
use helmsmith_operations_service::routes::operations;
use helmsmith_plugins_service::routes::{actions, plugins};
use helmsmith_repositories_service::routes::{hosts, repos};
use helmsmith_routines_service::routes::{self as routines, RoutineRoutes};
use helmsmith_secrets_service::routes as secrets;
use helmsmith_sign_ins_service::routes as sign_ins;
use helmsmith_skill_packs_service::routes::{self as skill_packs, SkillPackRoutes, SkillTextMask};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tls_events_tests;

#[allow(unused_imports)]
use actions::*;
#[allow(unused_imports)]
use agent_files::*;
#[allow(unused_imports)]
use agents::*;
#[allow(unused_imports)]
use auth::*;
#[allow(unused_imports)]
use connection::*;
#[allow(unused_imports)]
use container_image::*;
#[allow(unused_imports)]
use events::*;
#[allow(unused_imports)]
use feedback::*;
#[allow(unused_imports)]
use gathered::*;
#[allow(unused_imports)]
use hosts::*;
#[allow(unused_imports)]
use http::*;
#[allow(unused_imports)]
use intents::*;
#[allow(unused_imports)]
use monitors::*;
#[allow(unused_imports)]
use operations::*;
#[allow(unused_imports)]
use plugins::*;
#[allow(unused_imports)]
use repos::*;
#[allow(unused_imports)]
use sandbox_records::*;
#[allow(unused_imports)]
use secrets::*;
#[allow(unused_imports)]
use sign_ins::*;

#[cfg(test)]
pub(crate) use events::{serve_socket, Liveness};
pub use events::{WS_PING_EVERY, WS_SILENCE_LIMIT};
pub use http::ApiError;
