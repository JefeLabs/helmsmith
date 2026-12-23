//! The API's state for a test, built in one place: a field added to
//! `AppState` is added here, not in every test's fixture.

use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Instant;

use helmsmith_runtime::api::AppState;
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intents::IntentService;
use helmsmith_runtime::plugins::PluginManager;
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::AgentService;
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;

/// The services every `AppState` holds, and the daemon's token.
pub struct Services {
    pub service: AgentService,
    pub intents: IntentService,
    pub feedback: FeedbackService,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub store: Store,
    pub plugins: PluginManager,
    pub secrets: SecretsService,
    pub tasks: TaskScope,
    pub token: &'static str,
}

/// The state over `services`, with every optional service absent; a test
/// that needs one sets its field afterwards.
pub fn app_state(services: Services) -> AppState {
    let Services {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        tasks,
        token,
    } = services;
    AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        flows: None,
        flow_runs: None,
        terminals: None,
        live: None,
        skill_packs: None,
        artifacts: None,
        routines: None,
        tasks,
        token: Arc::from(token),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    }
}
