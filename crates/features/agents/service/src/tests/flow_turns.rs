//! What a flow's step runner asks of the agents: a message sent once under an id it
//! chose.

use super::*;
use crate::turn_watch::{TurnOver, TurnWatch};
use helmsmith_limits_service::program_hold::RunEnd;
use helmsmith_protocol::agent::TurnMode;

/// `fx`'s harness answers one turn per entry of `replies`.
async fn world(replies: &[&str]) -> Fx {
    let turns = replies
        .iter()
        .map(|reply| vec![started("s1"), text(reply), completed("s1", None)])
        .collect();
    fixture(turns).await
}

#[tokio::test]
async fn a_message_sent_once_is_not_sent_again() {
    let fx = world(&["Hi."]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let id = MessageId::new();
    let mut rx = fx.live();
    let first = fx
        .svc
        .send_message_once(agent.id, "go".into(), id, None)
        .await
        .unwrap();
    let Sent::Started(sent) = first else {
        panic!("the first send was not started");
    };
    assert_eq!((sent.id, sent.text.as_str()), (id, "go"));
    assert_eq!(sent.mode, Some(TurnMode::Agent));
    until_turn_ends(&mut rx, agent.id).await;
    let again = fx
        .svc
        .send_message_once(agent.id, "go".into(), id, None)
        .await
        .unwrap();
    let Sent::AlreadySent(kept) = again else {
        panic!("the second send was started");
    };
    assert_eq!(kept.id, id);
    assert_eq!(fx.harness.requests().len(), 1);
    let users = fx
        .messages(agent.id)
        .await
        .into_iter()
        .filter(|(role, _)| *role == Role::User)
        .count();
    assert_eq!(users, 1);
}

#[tokio::test]
async fn a_message_sent_again_while_its_turn_runs_is_already_sent() {
    let fx = world(&[]).await;
    fx.harness.pending_turn();
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let id = MessageId::new();
    let first = fx
        .svc
        .send_message_once(agent.id, "go".into(), id, None)
        .await
        .unwrap();
    assert!(matches!(first, Sent::Started(_)));
    let again = fx
        .svc
        .send_message_once(agent.id, "go".into(), id, None)
        .await
        .unwrap();
    assert!(matches!(again, Sent::AlreadySent(_)));
}

#[tokio::test]
async fn one_message_id_sent_to_two_agents_is_refused_for_the_second() {
    let fx = world(&["Hi."]).await;
    let one = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let two = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let id = MessageId::new();
    let mut rx = fx.live();
    let first = fx
        .svc
        .send_message_once(one.id, "go".into(), id, None)
        .await
        .unwrap();
    assert!(matches!(first, Sent::Started(_)));
    until_turn_ends(&mut rx, one.id).await;
    let second = fx
        .svc
        .send_message_once(two.id, "go".into(), id, None)
        .await;
    assert!(
        matches!(second, Err(ServiceError::MessageIdTaken)),
        "{second:?}"
    );
    assert!(
        fx.messages(two.id).await.is_empty(),
        "agent 2 has no new message"
    );
    assert_eq!(fx.harness.requests().len(), 1);
    let refused = ServiceError::MessageIdTaken;
    assert_eq!(
        (refused.status_and_code(), refused.to_string().as_str()),
        (
            (StatusCode::CONFLICT, "message_id_taken"),
            "That message id belongs to another agent."
        )
    );
}

#[tokio::test]
async fn a_message_is_read_by_its_id_alone() {
    let fx = world(&[]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let kept = fx
        .store
        .append_message(agent.id, Role::Tool, "a line")
        .await
        .unwrap();
    let read = fx.store.message_by_id(kept.id).await.unwrap().unwrap();
    assert_eq!((read.agent_id, read.text.as_str()), (agent.id, "a line"));
    assert!(fx
        .store
        .message_by_id(MessageId::new())
        .await
        .unwrap()
        .is_none());
}

/// One call the watch was told, with what the store held at that moment.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Began {
        agent: AgentId,
        message: MessageId,
        state: AgentState,
        message_kept: bool,
    },
    Ended {
        agent: AgentId,
        message: MessageId,
        over: TurnOver,
        state: AgentState,
        replies: Vec<String>,
    },
    Closed {
        agent: AgentId,
        closed: bool,
    },
}

/// A watch that writes down each call and what the store held then.
struct Recording {
    store: Store,
    told: std::sync::Mutex<Vec<Told>>,
}

impl Recording {
    fn told(&self) -> Vec<Told> {
        self.told
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn keep(&self, told: Told) {
        self.told
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(told);
    }

    async fn stored(&self, agent: AgentId) -> Agent {
        match self.store.get_agent(agent).await {
            Ok(Some(agent)) => agent,
            _ => panic!("the watched agent did not read"),
        }
    }
}

#[async_trait]
impl TurnWatch for Recording {
    async fn began(&self, agent: &Agent, message: MessageId) {
        let stored = self.stored(agent.id).await;
        let kept = self
            .store
            .message_by_id(message)
            .await
            .is_ok_and(|read| read.is_some());
        self.keep(Told::Began {
            agent: agent.id,
            message,
            state: stored.state,
            message_kept: kept,
        });
    }

    async fn ended(&self, agent: &Agent, message: MessageId, over: TurnOver) {
        let stored = self.stored(agent.id).await;
        let replies = self
            .store
            .list_messages(agent.id, 0, 100)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.role == Role::Assistant)
            .map(|m| m.text)
            .collect();
        self.keep(Told::Ended {
            agent: agent.id,
            message,
            over,
            state: stored.state,
            replies,
        });
    }

    async fn closed(&self, agent: &Agent) {
        let stored = self.stored(agent.id).await;
        self.keep(Told::Closed {
            agent: agent.id,
            closed: stored.closed_at.is_some(),
        });
    }
}

/// Waits, within 10 s, until `holds` holds.
async fn until(mut holds: impl FnMut() -> bool) {
    tokio::time::timeout(TURN_TIMEOUT, async {
        while !holds() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("what the test waits for did not come within 10 s"));
}

fn recording(fx: &Fx) -> Arc<Recording> {
    let watch = Arc::new(Recording {
        store: fx.store.clone(),
        told: std::sync::Mutex::default(),
    });
    fx.svc.set_turn_watch(Some(watch.clone()));
    watch
}

#[tokio::test]
async fn the_watch_sees_a_turn_begin_and_end_in_order() {
    let fx = fixture(vec![
        vec![started("s1"), text("Hi."), completed("s1", None)],
        vec![failed("it broke")],
    ])
    .await;
    let watch = recording(&fx);
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let m = fx.svc.send_message(agent.id, "go".into()).await.unwrap().id;
    until_turn_ends(&mut rx, agent.id).await;
    until(|| watch.told().len() == 2).await;
    assert_eq!(
        watch.told(),
        [
            Told::Began {
                agent: agent.id,
                message: m,
                state: AgentState::Working,
                message_kept: true,
            },
            Told::Ended {
                agent: agent.id,
                message: m,
                over: TurnOver::Done,
                state: AgentState::Done,
                replies: vec!["Hi.".to_owned()],
            },
        ]
    );
    let m2 = fx
        .svc
        .send_message(agent.id, "again".into())
        .await
        .unwrap()
        .id;
    until(|| watch.told().len() == 4).await;
    let told = watch.told();
    assert!(
        matches!(
            told.last(),
            Some(Told::Ended { message, over: TurnOver::Dead, state: AgentState::Dead, .. }) if *message == m2
        ),
        "{told:?}"
    );
}

#[tokio::test]
async fn the_watch_sees_a_close() {
    let fx = fixture(vec![]).await;
    let watch = recording(&fx);
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    fx.svc.close_agent(agent.id).await.unwrap();
    assert_eq!(
        watch.told(),
        [Told::Closed {
            agent: agent.id,
            closed: true
        }]
    );
}

#[tokio::test]
async fn a_stopped_turn_leaves_the_agent_done_and_counts_nothing() {
    let fx = world(&[]).await;
    let watch = recording(&fx);
    fx.harness.pending_turn();
    fx.harness
        .push_turn(vec![started("s2"), text("Later."), completed("s2", None)]);
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let m = fx.svc.send_message(agent.id, "go".into()).await.unwrap().id;
    until(|| fx.harness.pending_turns() == 1).await;
    assert!(fx.svc.stop_turn(agent.id).await.unwrap());
    // It returns once the end is kept.
    assert_eq!(fx.agent(agent.id).await.state, AgentState::Done);
    assert!(!fx.svc.turn_in_flight(agent.id));
    // Its own line, a notice: nothing failed.
    let rows = fx.store.list_messages(agent.id, 0, 100).await.unwrap();
    let last = rows.last().cloned().unwrap();
    assert_eq!(
        (last.role, last.kind, last.text.as_str()),
        (
            Role::Tool,
            Some(helmsmith_protocol::parts::PartKind::Notice),
            "The flow stopped this step."
        )
    );
    assert!(rows
        .iter()
        .all(|m| !m.text.starts_with("Agent process failed")));
    let stopped: Vec<Told> = watch
        .told()
        .into_iter()
        .filter(|t| {
            matches!(
                t,
                Told::Ended {
                    over: TurnOver::Stopped,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(stopped.len(), 1);
    assert!(
        matches!(&stopped[0], Told::Ended { message, state: AgentState::Done, .. } if *message == m)
    );
    assert_eq!(
        fx.svc
            .run_end_of(&TurnEnd::Stopped, &RunWatch::default(), TurnMode::Agent),
        RunEnd::NotCounted
    );
    assert_eq!(
        fx.svc
            .signal_of(&TurnEnd::Stopped, &RunWatch::default(), TurnMode::Agent),
        None
    );
    // The person can still write to it.
    fx.svc.send_message(agent.id, "go on".into()).await.unwrap();
    until(|| fx.harness.requests().len() == 2).await;
    until(|| !fx.svc.turn_in_flight(agent.id)).await;
    until(|| watch.told().len() == 4).await;
    assert!(!fx.svc.stop_turn(agent.id).await.unwrap());
}

#[tokio::test]
async fn turn_end_after_reads_the_turn_s_own_end() {
    let fx = world(&["Hi."]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let answered = fx.svc.send_message(agent.id, "go".into()).await.unwrap().id;
    until_turn_ends(&mut rx, agent.id).await;
    assert!(fx.store.turn_end_after(agent.id, answered).await.unwrap());
    // A turn that failed: its failure line ends it.
    let failed = fx
        .svc
        .send_message(agent.id, "again".into())
        .await
        .unwrap()
        .id;
    until_turn_ends(&mut rx, agent.id).await;
    assert!(fx.store.turn_end_after(agent.id, failed).await.unwrap());
    // A message stored with no turn run, then a later message answered.
    let alone = MessageId::new();
    fx.store
        .append_message_with_id(agent.id, alone, Role::User, "never ran", None)
        .await
        .unwrap();
    assert!(!fx.store.turn_end_after(agent.id, alone).await.unwrap());
    fx.store
        .append_message(agent.id, Role::User, "a later one")
        .await
        .unwrap();
    fx.store
        .append_message(agent.id, Role::Assistant, "its reply")
        .await
        .unwrap();
    assert!(!fx.store.turn_end_after(agent.id, alone).await.unwrap());
}

#[tokio::test]
async fn last_reply_is_the_newest_assistant_text_after_the_newest_user_message() {
    let fx = world(&[]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let store = &fx.store;
    assert!(store.last_reply(agent.id).await.unwrap().is_none());
    store
        .append_message(agent.id, Role::User, "first")
        .await
        .unwrap();
    store
        .append_message(agent.id, Role::Assistant, "old answer")
        .await
        .unwrap();
    store
        .append_message(agent.id, Role::User, "second")
        .await
        .unwrap();
    assert!(store.last_reply(agent.id).await.unwrap().is_none());
    store
        .append_message(agent.id, Role::Assistant, "Looking.")
        .await
        .unwrap();
    store
        .append_message(agent.id, Role::Tool, "Read: a.txt")
        .await
        .unwrap();
    store
        .append_message(agent.id, Role::Assistant, "Made it.")
        .await
        .unwrap();
    store
        .append_message(agent.id, Role::Tool, "a tool after")
        .await
        .unwrap();
    let reply = store.last_reply(agent.id).await.unwrap().unwrap();
    assert_eq!(reply.text, "Made it.");
}
