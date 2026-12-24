//! Scripted in-memory harness for tests.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::stream::{self, BoxStream, StreamExt};
use helmsmith_contracts::agent::{
    CliLaunch, CliLog, CliLogRequest, CliRequest, Harness, HarnessError, HarnessEvent,
    StructuredRequest, StructuredResult, TurnRequest,
};
use helmsmith_protocol::limits::TurnUsage;

/// One scripted turn: its events, or a turn held open.
#[derive(Debug)]
enum Script {
    Events(Vec<HarnessEvent>),
    /// Answers `SessionStarted`, then waits until [`FakeHarness::end_pending_turn`]
    /// gives it its events or its stream is dropped.
    Pending,
}

/// `mutex` held, whatever a panic left in it.
fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The session id a held-open turn starts and its scripted end completes.
pub const PENDING_SESSION: &str = "fake-pending-session";

/// Replays pre-scripted turns and records every request it receives.
#[derive(Debug, Clone)]
pub struct FakeHarness {
    scripts: Arc<Mutex<VecDeque<Script>>>,
    /// The held-open turns that run, oldest first.
    pending: Arc<Mutex<VecDeque<UnboundedSender<HarnessEvent>>>>,
    requests: Arc<Mutex<Vec<TurnRequest>>>,
    delay: Duration,
    structured: Arc<Mutex<VecDeque<Result<serde_json::Value, HarnessError>>>>,
    structured_requests: Arc<Mutex<Vec<StructuredRequest>>>,
    structured_usage: Arc<Mutex<Option<TurnUsage>>>,
    cli_launches: Arc<Mutex<VecDeque<Result<CliLaunch, HarnessError>>>>,
    cli_logs: Arc<Mutex<VecDeque<Result<CliLog, HarnessError>>>>,
    cli_requests: Arc<Mutex<Vec<CliRequest>>>,
    cli_log_requests: Arc<Mutex<Vec<CliLogRequest>>>,
}

impl FakeHarness {
    /// Each `run_turn` call consumes the next script, in order.
    pub fn scripted(turns: Vec<Vec<HarnessEvent>>) -> Self {
        Self {
            scripts: Arc::new(Mutex::new(turns.into_iter().map(Script::Events).collect())),
            pending: Arc::default(),
            requests: Arc::new(Mutex::new(Vec::new())),
            delay: Duration::ZERO,
            structured: Arc::default(),
            structured_requests: Arc::default(),
            structured_usage: Arc::default(),
            cli_launches: Arc::default(),
            cli_logs: Arc::default(),
            cli_requests: Arc::default(),
            cli_log_requests: Arc::default(),
        }
    }

    /// The next `cli_launch` answers `launch`; with none scripted, it fails.
    pub fn script_cli_launch(&self, launch: Result<CliLaunch, HarnessError>) {
        locked(&self.cli_launches).push_back(launch);
    }

    /// Each `cli_log` call consumes the next entry, in order; with none left, it answers an
    /// empty log of the session it was given.
    pub fn script_cli_log(&self, logs: Vec<Result<CliLog, HarnessError>>) {
        locked(&self.cli_logs).extend(logs);
    }

    /// Every CLI request, in order.
    pub fn cli_requests(&self) -> Vec<CliRequest> {
        locked(&self.cli_requests).clone()
    }

    /// Every request to read a CLI's log, in order.
    pub fn cli_log_requests(&self) -> Vec<CliLogRequest> {
        locked(&self.cli_log_requests).clone()
    }

    /// Sleep this long before yielding each event.
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Each `run_structured` call consumes the next entry, in order.
    pub fn script_structured(&self, results: Vec<Result<serde_json::Value, HarnessError>>) {
        self.structured.lock().unwrap().extend(results);
    }

    /// Every structured result from now on carries `usage`.
    pub fn set_structured_usage(&self, usage: Option<TurnUsage>) {
        *self.structured_usage.lock().unwrap() = usage;
    }

    pub fn structured_calls(&self) -> Vec<StructuredRequest> {
        self.structured_requests.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<TurnRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// Adds one scripted turn after those queued.
    pub fn push_turn(&self, events: Vec<HarnessEvent>) {
        locked(&self.scripts).push_back(Script::Events(events));
    }

    /// The next turn answers `SessionStarted` ([`PENDING_SESSION`]), then waits until
    /// [`Self::end_pending_turn`] ends it or its stream is dropped.
    pub fn pending_turn(&self) {
        locked(&self.scripts).push_back(Script::Pending);
    }

    /// Ends the oldest held-open turn whose stream is still read with `events`; `false`
    /// when none runs.
    pub fn end_pending_turn(&self, events: Vec<HarnessEvent>) -> bool {
        let mut pending = locked(&self.pending);
        while let Some(turn) = pending.pop_front() {
            if turn.is_closed() {
                continue;
            }
            for event in events {
                let _ = turn.unbounded_send(event);
            }
            return true;
        }
        false
    }

    /// How many held-open turns run, their streams still read.
    pub fn pending_turns(&self) -> usize {
        let mut pending = locked(&self.pending);
        pending.retain(|turn| !turn.is_closed());
        pending.len()
    }
}

#[async_trait]
impl Harness for FakeHarness {
    async fn run_turn(
        &self,
        mut req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        // The turn's settings file goes when the stream answered is dropped, as a real run
        // holds it until its program is reaped; the requests kept hold none.
        let keep = req.copies.keep.take();
        self.requests.lock().unwrap().push(req);
        let script = locked(&self.scripts).pop_front();
        let events = match script {
            Some(Script::Events(events)) => events,
            Some(Script::Pending) => {
                let (tx, rx) = unbounded();
                locked(&self.pending).push_back(tx);
                let started = HarnessEvent::SessionStarted {
                    session_id: PENDING_SESSION.into(),
                };
                return Ok(stream::once(async move { started })
                    .chain(rx)
                    .map(move |event| {
                        let _keep = &keep;
                        event
                    })
                    .boxed());
            }
            None => vec![HarnessEvent::Failed {
                message: "FakeHarness: no scripted turn left".into(),
            }],
        };
        let delay = self.delay;
        Ok(stream::iter(events)
            .then(move |event| {
                let _keep = &keep;
                async move {
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    event
                }
            })
            .boxed())
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        self.structured_requests.lock().unwrap().push(req);
        let next = self.structured.lock().unwrap().pop_front();
        match next {
            Some(Ok(value)) => Ok(StructuredResult {
                value,
                usage: *self.structured_usage.lock().unwrap(),
            }),
            Some(Err(e)) => Err(e),
            None => Err(HarnessError::InvalidOutput(
                "no scripted structured result".into(),
            )),
        }
    }

    async fn cli_launch(&self, req: CliRequest) -> Result<CliLaunch, HarnessError> {
        locked(&self.cli_requests).push(req);
        locked(&self.cli_launches)
            .pop_front()
            .unwrap_or_else(|| Err(HarnessError::Failed("FakeHarness: no scripted CLI".into())))
    }

    async fn cli_log(&self, req: CliLogRequest) -> Result<CliLog, HarnessError> {
        let session = req.session.clone();
        locked(&self.cli_log_requests).push(req);
        locked(&self.cli_logs).pop_front().unwrap_or_else(|| {
            Ok(CliLog {
                ended_on: session,
                ..CliLog::default()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use helmsmith_contracts::secret::agent_env::AgentEnv;
    use helmsmith_protocol::agent::AgentProgram;

    use super::*;

    fn req(prompt: &str) -> TurnRequest {
        TurnRequest {
            program: AgentProgram::ClaudeCode,
            prompt: prompt.into(),
            cwd: PathBuf::from("/tmp/x"),
            resume_session_id: None,
            model: None,
            effort: None,
            system_prompt_append: None,
            env: AgentEnv::default(),
            place: helmsmith_contracts::agent::TurnPlace::Host,
            mode: helmsmith_protocol::agent::TurnMode::Agent,
            copies: helmsmith_contracts::agent::TurnCopies::default(),
            packs: helmsmith_contracts::agent::TurnPacks::default(),
        }
    }

    fn text(t: &str) -> HarnessEvent {
        HarnessEvent::AssistantText { text: t.into() }
    }

    #[tokio::test]
    async fn replays_scripts_in_order_and_records_requests() {
        let h = FakeHarness::scripted(vec![vec![text("a"), text("b")], vec![text("c")]]);
        let first: Vec<_> = h.run_turn(req("one")).await.unwrap().collect().await;
        let second: Vec<_> = h.run_turn(req("two")).await.unwrap().collect().await;
        assert_eq!(first, vec![text("a"), text("b")]);
        assert_eq!(second, vec![text("c")]);
        let prompts: Vec<_> = h.requests().into_iter().map(|r| r.prompt).collect();
        assert_eq!(prompts, ["one", "two"]);
    }

    #[tokio::test]
    async fn structured_queue_in_order_then_invalid() {
        let h = FakeHarness::scripted(vec![]);
        h.script_structured(vec![
            Ok(serde_json::json!({"a":1})),
            Err(HarnessError::Timeout),
        ]);
        let sreq = || StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("/tmp/x"),
            schema: serde_json::json!({}),
            model: None,
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        };
        assert_eq!(
            h.run_structured(sreq()).await.unwrap().value,
            serde_json::json!({"a":1})
        );
        assert!(matches!(
            h.run_structured(sreq()).await,
            Err(HarnessError::Timeout)
        ));
        assert!(matches!(
            h.run_structured(sreq()).await,
            Err(HarnessError::InvalidOutput(_))
        ));
        assert_eq!(h.structured_calls().len(), 3);
    }

    #[tokio::test]
    async fn structured_results_carry_the_usage_set() {
        let h = FakeHarness::scripted(vec![]);
        let sreq = || StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("/tmp/x"),
            schema: serde_json::json!({}),
            model: None,
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        };
        let usage = TurnUsage {
            output_tokens: 7,
            cost_usd: Some(0.01),
            ..Default::default()
        };
        h.script_structured(vec![
            Ok(serde_json::json!({"a":1})),
            Ok(serde_json::json!({"a":2})),
            Ok(serde_json::json!({"a":3})),
        ]);
        assert_eq!(h.run_structured(sreq()).await.unwrap().usage, None);
        // Set on a clone: the usage is shared like the scripts.
        h.clone().set_structured_usage(Some(usage));
        assert_eq!(h.run_structured(sreq()).await.unwrap().usage, Some(usage));
        h.set_structured_usage(None);
        assert_eq!(h.run_structured(sreq()).await.unwrap().usage, None);
    }

    #[tokio::test]
    async fn exhausted_script_yields_failed_event() {
        let h = FakeHarness::scripted(vec![]);
        let events: Vec<_> = h.run_turn(req("x")).await.unwrap().collect().await;
        assert!(matches!(events.as_slice(), [HarnessEvent::Failed { .. }]));
    }

    #[tokio::test]
    async fn a_pushed_turn_comes_after_those_queued() {
        let h = FakeHarness::scripted(vec![vec![text("a")]]);
        h.push_turn(vec![text("b")]);
        let first: Vec<_> = h.run_turn(req("one")).await.unwrap().collect().await;
        let second: Vec<_> = h.run_turn(req("two")).await.unwrap().collect().await;
        assert_eq!((first, second), (vec![text("a")], vec![text("b")]));
    }

    #[tokio::test]
    async fn a_pending_turn_waits_until_it_is_ended() {
        let h = FakeHarness::scripted(vec![]);
        h.pending_turn();
        h.push_turn(vec![text("after")]);
        let mut held = h.run_turn(req("held")).await.unwrap();
        assert!(matches!(
            held.next().await,
            Some(HarnessEvent::SessionStarted { .. })
        ));
        let waiting = tokio::time::timeout(Duration::from_millis(50), held.next()).await;
        assert!(
            waiting.is_err(),
            "the held turn gave an event before it was ended"
        );
        assert_eq!(h.pending_turns(), 1);
        assert!(h.end_pending_turn(vec![text("done")]));
        let rest: Vec<_> = held.collect().await;
        assert_eq!(rest, vec![text("done")]);
        assert!(
            !h.end_pending_turn(vec![text("again")]),
            "no turn is held now"
        );
        let next: Vec<_> = h.run_turn(req("next")).await.unwrap().collect().await;
        assert_eq!(next, vec![text("after")]);
    }

    #[tokio::test]
    async fn a_dropped_pending_turn_is_ended_no_more() {
        let h = FakeHarness::scripted(vec![]);
        h.pending_turn();
        h.pending_turn();
        let first = h.run_turn(req("first")).await.unwrap();
        let mut second = h.run_turn(req("second")).await.unwrap();
        drop(first);
        assert_eq!(h.pending_turns(), 1);
        assert!(h.end_pending_turn(vec![text("to the second")]));
        let rest: Vec<_> = (&mut second).skip(1).collect().await;
        assert_eq!(rest, vec![text("to the second")]);
    }

    #[tokio::test]
    async fn delay_is_applied_per_event() {
        let h = FakeHarness::scripted(vec![vec![text("a"), text("b")]])
            .with_delay(Duration::from_millis(30));
        let start = Instant::now();
        let events: Vec<_> = h.run_turn(req("x")).await.unwrap().collect().await;
        assert_eq!(events.len(), 2);
        assert!(start.elapsed() >= Duration::from_millis(60));
    }

    fn cli(session: &str) -> CliRequest {
        CliRequest {
            program: AgentProgram::ClaudeCode,
            cwd: PathBuf::from("/tmp/x"),
            session: helmsmith_contracts::agent::CliSession::Resume(session.into()),
            model: None,
            effort: None,
            system_prompt_append: None,
            env: AgentEnv::default(),
            snapshot: Vec::new(),
            copies: helmsmith_contracts::agent::TurnCopies::default(),
            packs: helmsmith_contracts::agent::TurnPacks::default(),
        }
    }

    fn log_request(session: &str) -> CliLogRequest {
        CliLogRequest {
            program: AgentProgram::ClaudeCode,
            config_dir: None,
            folder: PathBuf::from("/tmp/x"),
            session: session.into(),
            existed: true,
            opened_at: Default::default(),
            after: None,
        }
    }

    #[tokio::test]
    async fn the_cli_scripts_are_replayed_in_order_and_recorded() {
        let fake = FakeHarness::scripted(vec![]);
        fake.script_cli_launch(Ok(CliLaunch {
            file: PathBuf::from("/bin/sh"),
            args: Vec::new(),
            env: Vec::new(),
            config_dir: None,
            keep: None,
        }));
        let launched = fake.cli_launch(cli("s-1")).await.unwrap();
        assert_eq!(launched.file, PathBuf::from("/bin/sh"));
        assert!(fake.cli_launch(cli("s-2")).await.is_err(), "none scripted");
        assert_eq!(fake.cli_requests().len(), 2);

        fake.script_cli_log(vec![
            Err(HarnessError::Failed("first".into())),
            Ok(CliLog {
                ended_on: "s-9".into(),
                ..CliLog::default()
            }),
        ]);
        assert!(fake.cli_log(log_request("s-1")).await.is_err());
        assert_eq!(
            fake.cli_log(log_request("s-1")).await.unwrap().ended_on,
            "s-9"
        );
        // With none left, the session it was given, and nothing in it.
        let empty = fake.cli_log(log_request("s-3")).await.unwrap();
        assert_eq!((empty.ended_on.as_str(), empty.entries.len()), ("s-3", 0));
        let asked: Vec<_> = fake
            .cli_log_requests()
            .into_iter()
            .map(|req| req.session)
            .collect();
        assert_eq!(asked, ["s-1", "s-1", "s-3"]);
    }
}
