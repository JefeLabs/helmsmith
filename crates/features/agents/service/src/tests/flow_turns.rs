//! What a flow's step runner asks of the agents: a message sent once under an id it
//! chose.

use super::*;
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
