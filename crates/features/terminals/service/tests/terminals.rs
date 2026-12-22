//! Terminals with something attached: the replay, the takeover, a reader that stalls or goes,
//! and the end.

mod common;

use std::time::Duration;

use common::{ended, eventually, read_until, write, World, ECHO, EXIT, FLOOD, IGNORE, PATIENCE};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::terminal::TerminalSize;
use helmsmith_terminals_service::{Output, TerminalError, TerminalLimits};
use tokio::time::{sleep, timeout, Instant};

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_exits_ends_with_its_code() {
    let world = World::new(EXIT);
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut attached = world.attach(agent, id).await;
    read_until(&mut attached, "ready", PATIENCE).await;
    write(&attached, "\r");
    assert_eq!(ended(&mut attached, PATIENCE).await, Some(3));
    let gone = world.service.attach(agent, id).await;
    assert!(matches!(gone, Err(TerminalError::NotFound)));
}

/// What a shell prints last is given before its end. How much waits for a reader that stalled
/// depends on how much each read of the PTY takes, so several amounts are printed: with some,
/// the shell has ended meanwhile; with others, it waits too.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_output_comes_before_the_end() {
    for kib in [30, 60, 120, 240, 480] {
        let world = World::new(&format!(
            "read -r line; i=0; while [ $i -lt {kib} ]; do i=$((i+1)); \
             printf '%01024d\\n' 0; done; printf 'last\\n'"
        ));
        let agent = AgentId::new();
        let id = world.open(agent);
        let mut attached = world.attach(agent, id).await;
        write(&attached, "\r");
        sleep(Duration::from_millis(800)).await;
        let text = read_until(&mut attached, "last", PATIENCE).await;
        assert!(text.len() > kib * 1024, "{kib}: {} bytes", text.len());
        assert_eq!(ended(&mut attached, PATIENCE).await, Some(0), "{kib}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_killed_by_a_signal_ends_with_no_code() {
    let world = World::new("printf 'ready\\n'; read -r line; kill -KILL $$");
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut attached = world.attach(agent, id).await;
    read_until(&mut attached, "ready", PATIENCE).await;
    write(&attached, "\r");
    assert_eq!(ended(&mut attached, PATIENCE).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_sends_ended_with_no_code() {
    // Its own end at the hang-up has a code, which is not the answer: it was closed.
    for body in [EXIT, "trap 'exit 4' HUP; printf 'ready\\n'; read -r line"] {
        let world = World::new(body);
        let agent = AgentId::new();
        let id = world.open(agent);
        let mut attached = world.attach(agent, id).await;
        read_until(&mut attached, "ready", PATIENCE).await;
        let closing = world.service.close(agent, id);
        timeout(PATIENCE, closing).await.unwrap().unwrap();
        assert_eq!(ended(&mut attached, PATIENCE).await, None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_attach_takes_over_and_gets_the_replay() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let id = world.open(agent);
    let other = world.service.attach(AgentId::new(), id).await;
    assert!(matches!(other, Err(TerminalError::NotFound)), "another's");

    let mut first = world.attach(agent, id).await;
    write(&first, "one\r");
    read_until(&mut first, "got:one", PATIENCE).await;
    let mut second = world.attach(agent, id).await;
    let told = timeout(PATIENCE, &mut first.taken_over).await.unwrap();
    assert_eq!(told, Ok(()));
    assert!(!second.cut);
    let replay = String::from_utf8_lossy(&second.replay).into_owned();
    assert!(replay.contains("ready") && replay.contains("got:one"));
    assert!(world.service.list(agent)[0].attached);

    // Only the second is given what comes after.
    write(&second, "two\r");
    second.replay.clear();
    let live = read_until(&mut second, "got:two", PATIENCE).await;
    assert!(!live.contains("got:one"), "a replayed byte came again");
    let rest = async {
        while let Some(item) = first.output.recv().await {
            let Output::Bytes(bytes) = item else {
                panic!("the terminal has not ended");
            };
            assert!(!String::from_utf8_lossy(&bytes).contains("got:two"));
        }
    };
    timeout(PATIENCE, rest).await.unwrap();
}

/// What the socket before a takeover still sends reaches the shell no more: neither input
/// nor a size.
#[tokio::test(flavor = "multi_thread")]
async fn a_taken_over_attachment_can_neither_write_nor_resize() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut first = world.attach(agent, id).await;
    read_until(&mut first, "ready", PATIENCE).await;
    let mut second = world.attach(agent, id).await;

    let late = first.input.try_write("late\r".into());
    assert_eq!(late, Err(TerminalError::TakenOver));
    first.input.resize(TerminalSize {
        cols: 100,
        rows: 30,
    });
    assert_eq!(world.service.list(agent)[0].size, common::SIZE);
    write(&second, "now\r");
    second.replay.clear();
    let live = read_until(&mut second, "got:now", PATIENCE).await;
    assert!(!live.contains("got:late"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_socket_never_holds_close_or_a_new_attach() {
    let world = World::new(FLOOD);
    let agent = AgentId::new();
    let within = Duration::from_secs(3);
    // Long enough for everything between the shell and the reader to be full.
    let stalls = || sleep(Duration::from_millis(500));

    let id = world.open(agent);
    let _unread = world.attach(agent, id).await;
    stalls().await;
    let mut second = world.attach(agent, id).await;
    let live = timeout(Duration::from_secs(2), second.output.recv()).await;
    assert!(matches!(live, Ok(Some(Output::Bytes(_)))));
    stalls().await;
    let closing = world.service.close(agent, id);
    timeout(within, closing).await.unwrap().unwrap();

    let id = world.open(agent);
    let _unread = world.attach(agent, id).await;
    stalls().await;
    timeout(within, world.service.shutdown()).await.unwrap();
    assert!(world.service.list(agent).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_socket_still_gets_its_ended() {
    let world = World::new(FLOOD);
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut attached = world.attach(agent, id).await;
    sleep(Duration::from_millis(500)).await;
    let service = world.service.clone();
    let closing = tokio::spawn(async move { service.close(agent, id).await });
    sleep(Duration::from_millis(200)).await;
    assert_eq!(ended(&mut attached, PATIENCE).await, None);
    timeout(PATIENCE, closing).await.unwrap().unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reattaching_loses_and_repeats_nothing() {
    let world = World::new(
        "i=0; while [ $i -lt 20000 ]; do i=$((i+1)); printf '%d\\n' \"$i\"; done; sleep 300",
    );
    let agent = AgentId::new();
    let id = world.open(agent);
    for _ in 0..20 {
        let mut attached = world.attach(agent, id).await;
        for _ in 0..2 {
            let _ = timeout(Duration::from_millis(20), attached.output.recv()).await;
        }
    }
    let mut last = world.attach(agent, id).await;
    assert!(!last.cut);
    let text = read_until(&mut last, "\n20000\r\n", PATIENCE).await;
    let printed = text.replace('\r', "");
    let wrong = printed
        .lines()
        .zip(1..=20000)
        .find(|(line, number)| line.parse() != Ok(*number));
    assert_eq!(wrong, None);
    assert_eq!(printed.lines().count(), 20000);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_goes_quietly_detaches_its_terminal() {
    let detached_for = Duration::from_secs(1);
    let world = World::with(
        IGNORE,
        TerminalLimits {
            detached_for,
            ..TerminalLimits::default()
        },
    );
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut attached = world.attach(agent, id).await;
    read_until(&mut attached, "ready", PATIENCE).await;
    // An attached one is kept for as long as it is.
    sleep(detached_for * 2).await;
    assert!(world.service.list(agent)[0].attached);

    let gone = Instant::now();
    drop(attached);
    eventually("the terminal says it is detached", detached_for, || {
        world
            .service
            .list(agent)
            .first()
            .is_some_and(|one| !one.attached)
    })
    .await;
    eventually("the terminal leaves the list", PATIENCE, || {
        world.service.list(agent).is_empty()
    })
    .await;
    assert!(gone.elapsed() >= detached_for);
}
