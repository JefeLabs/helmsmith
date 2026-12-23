//! What a link reads at connect, besides what the connect needs, against the
//! real `helmsmithd`: the limits status, the plugins and their tools, and
//! the secrets', sign-ins' and programs' overviews. Each is sent in its
//! place in the connect's order; one that fails sends its "unknown" action
//! in that place, the link still connects, and the read is made again on a
//! later tick once it can answer. A read is broken by carrying the link's
//! requests through a forwarder that turns its path into one the daemon does
//! not know. A shell gives the features' reads to a link whose config has
//! none.
//!
//! After the connect, a plugin's event reads that plugin's status (its
//! fields) with the real plugins' reader: one whose status did not come is
//! read again with the next event, or at the next limits tick, and one whose
//! status never comes is read at every tick.

mod common;

use std::future::Future;
use std::time::Duration;

use common::breaker::{config_through, Breaker};
use common::remote::local_daemon;
use common::ui::{allow_link_threads, open_shell_options};
use common::{daemon_bin, fake_claude, TestHome};
use gpui_kit::TestAppContext;
use helmsmith_client::{Client, SpawnOptions};
use helmsmith_desktop_app::app::link::ConnectReads;
use helmsmith_desktop_app::app::link::{DaemonLink, LinkConfig};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::{ShellOptions, FEATURES};
use tokio::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_millis(100);

/// This build's daemon with the stand-in Claude Code, no agy or Codex, the
/// limits read every 100 ms.
fn config(home: &TestHome) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    )
    .with_reads(helmsmith_desktop_app::connect_reads());
    // No key of the shell that runs the tests reaches the daemon.
    *config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon")) =
        common::without_shell_keys(&SpawnOptions {
            args: vec![
                "--claude-bin".into(),
                fake_claude().into(),
                "--idle-timeout-secs".into(),
                "120".into(),
            ],
            env: Vec::new(),
        });
    let spawn = config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon"));
    spawn.args.extend(common::no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config.limits_first = TICK;
    config.limits_interval = TICK;
    config
}

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// `action`'s short name: what it says, not what it holds.
fn name(action: &Action) -> String {
    let named = match action {
        Action::Snapshot { .. } => "snapshot",
        Action::IntentsLoaded(_) => "intents",
        Action::AgentDefaultsLoaded(_) => "defaults",
        Action::FeedbackSettingsLoaded(_) => "feedback",
        Action::LimitsLoaded(_) => "limits",
        Action::LimitsUnknown => "limits unknown",
        Action::SecretsLoaded(_) => "secrets",
        Action::SecretsUnknown => "secrets unknown",
        Action::SignInsLoaded(_) => "sign-ins",
        Action::SignInsUnknown => "sign-ins unknown",
        Action::ProgramsLoaded(_) => "programs",
        Action::ProgramsUnknown => "programs unknown",
        Action::SkillPacksLoaded(_) => "skill packs",
        Action::SkillPacksUnknown => "skill packs unknown",
        Action::SkillPacksOlder => "skill packs older",
        Action::QueueGroupsLoaded(_) => "queue groups",
        Action::QueueGroupsUnknown => "queue groups unknown",
        Action::QueueGroupsOlder => "queue groups older",
        Action::DaemonHostLoaded(_) => "host",
        Action::DataPathChanged(_) => "path",
        Action::ConnectionChanged(Connection::Connected) => "connected",
        Action::Feature(feature) => match feature.message::<PluginsAction>() {
            Some(PluginsAction::Loaded { .. }) => "plugins",
            Some(PluginsAction::Unknown) => "plugins unknown",
            Some(other) => return format!("plugins: {other:?}"),
            None => return format!("{action:?}"),
        },
        other => return format!("{other:?}"),
    };
    named.to_owned()
}

/// The connect's actions, by name, up to `Connected`.
async fn connect(rx: &mut Receiver<Action>) -> Vec<String> {
    within("connected", async {
        let mut names = Vec::new();
        loop {
            let action = rx
                .recv()
                .await
                .unwrap_or_else(|| panic!("the link closed before it connected"));
            let named = name(&action);
            let done = named == "connected";
            names.push(named);
            if done {
                return names;
            }
        }
    })
    .await
}

/// Receives until an action named `wanted` comes.
async fn until(rx: &mut Receiver<Action>, wanted: &str) {
    within(wanted, async {
        loop {
            let action = rx
                .recv()
                .await
                .unwrap_or_else(|| panic!("the link closed while waiting for {wanted}"));
            if name(&action) == wanted {
                return;
            }
        }
    })
    .await;
}

/// The connect's order with every read answered.
const ANSWERED: [&str; 14] = [
    "snapshot",
    "intents",
    "defaults",
    "feedback",
    "limits",
    "plugins",
    "secrets",
    "sign-ins",
    "programs",
    "skill packs",
    "queue groups",
    "host",
    "path",
    "connected",
];

/// The connect's order with `broken` read failing: `ANSWERED` with what
/// that read sends in its place.
fn with_failed(failed: &str, sent: &str) -> Vec<String> {
    ANSWERED
        .iter()
        .map(|name| {
            if *name == failed {
                sent.to_owned()
            } else {
                (*name).to_owned()
            }
        })
        .collect()
}

/// Connects through a forwarder that breaks `broken`, checks the connect
/// sent `expected`, then lets the read through and waits for `again`, sent
/// by a later tick.
async fn broken_at_connect(broken: &str, expected: Vec<String>, again: &str) {
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let breaker = Breaker::start(info.port, &[broken]).await;
    let (_home, cfg) = config_through(&breaker, &info, &runs, config);
    let (_link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        connect(&mut rx).await,
        expected,
        "the connect with {broken} broken"
    );
    breaker.set(broken, false);
    until(&mut rx, again).await;
}

#[tokio::test]
async fn every_read_answered_is_sent_in_the_connect_s_order() {
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let breaker = Breaker::start(info.port, &[]).await;
    let (_home, cfg) = config_through(&breaker, &info, &runs, config);
    let (_link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(connect(&mut rx).await, ANSWERED);
}

#[tokio::test]
async fn a_failed_limits_read_sends_no_status_and_a_tick_reads_it() {
    broken_at_connect("limits", with_failed("limits", "limits unknown"), "limits").await;
}

#[tokio::test]
async fn a_failed_plugins_read_sends_them_unknown_and_a_tick_reads_them() {
    broken_at_connect(
        "plugins",
        with_failed("plugins", "plugins unknown"),
        "plugins",
    )
    .await;
}

/// Once a tick has read the plugins the connect could not, they are known
/// (the plugins' own "lists the plugins"), and the ticks read them no more.
#[tokio::test]
async fn once_a_tick_has_read_the_plugins_the_ticks_read_them_no_more() {
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let breaker = Breaker::start(info.port, &["plugins"]).await;
    let (_home, cfg) = config_through(&breaker, &info, &runs, config);
    let (_link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        connect(&mut rx).await,
        with_failed("plugins", "plugins unknown")
    );
    breaker.set("plugins", false);
    until(&mut rx, "plugins").await;
    tokio::time::sleep(TICK * 6).await;
    let mut later = Vec::new();
    while let Ok(action) = rx.try_recv() {
        later.push(name(&action));
    }
    assert!(
        later.iter().any(|named| named == "limits"),
        "the ticks went on: {later:?}"
    );
    assert!(
        !later.iter().any(|named| named == "plugins"),
        "a tick read the known plugins again: {later:?}"
    );
}

#[tokio::test]
async fn a_failed_tools_read_sends_the_plugins_unknown_and_a_tick_reads_them() {
    broken_at_connect(
        "tools",
        with_failed("plugins", "plugins unknown"),
        "plugins",
    )
    .await;
}

#[tokio::test]
async fn a_failed_secrets_read_sends_them_unknown_and_a_tick_reads_them() {
    broken_at_connect(
        "secrets",
        with_failed("secrets", "secrets unknown"),
        "secrets",
    )
    .await;
}

#[tokio::test]
async fn a_failed_sign_ins_read_sends_them_unknown_and_a_tick_reads_them() {
    broken_at_connect(
        "sign-ins",
        with_failed("sign-ins", "sign-ins unknown"),
        "sign-ins",
    )
    .await;
}

#[tokio::test]
async fn a_failed_programs_read_sends_them_unknown_and_a_tick_reads_them() {
    broken_at_connect(
        "programs",
        with_failed("programs", "programs unknown"),
        "programs",
    )
    .await;
}

#[tokio::test]
async fn the_queue_groups_are_among_the_connect_reads() {
    // Answered, they come after the skill packs (`every_read_answered_…` pins the order).
    assert!(ANSWERED.contains(&"queue groups"));
    // A daemon that does not know the route answers 404, as one older than the groups
    // would: the read says so in their place, and the link still connects.
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let breaker = Breaker::start(info.port, &["queue-groups"]).await;
    let (_home, cfg) = config_through(&breaker, &info, &runs, config);
    let (_link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        connect(&mut rx).await,
        with_failed("queue groups", "queue groups older")
    );
}

/// Whether the link of a shell opened with `features` on a config with no
/// reads (its daemon missing: it never connects) reads what the features
/// give.
fn shell_link_reads(
    cx: &mut TestAppContext,
    features: helmsmith_desktop_app::app::app_root::Features,
) -> bool {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let missing = home.path().join("bin").join("helmsmithd");
    let mut cfg = LinkConfig::new(
        home.path().join("home"),
        missing,
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    assert!(cfg.reads_nothing_more(), "the config is given no reads");
    cfg.backoff_min = Duration::from_secs(3600);
    cfg.backoff_max = Duration::from_secs(3600);
    let options = ShellOptions {
        link: Some(cfg),
        features: Some(features),
        ..Default::default()
    };
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.read_with(cx, |state, _| {
        let link = state
            .link()
            .unwrap_or_else(|| panic!("the shell started its link"));
        !link.reads_nothing_more()
    })
}

#[gpui_kit::test]
fn a_shell_gives_its_link_the_features_reads_when_its_config_has_none(cx: &mut TestAppContext) {
    allow_link_threads(cx);
    assert!(shell_link_reads(cx, FEATURES), "the app's features' reads");
    let no_reads = helmsmith_desktop_app::app::app_root::Features {
        connect_reads: ConnectReads::default,
        ..FEATURES
    };
    assert!(!shell_link_reads(cx, no_reads), "features that give none");
}

/// Whether `action` brings the Feedback plugin's fields (its status read
/// again).
fn feedback_fields(action: &Action) -> bool {
    match action {
        Action::Feature(feature) => matches!(
            feature.message::<PluginsAction>(),
            Some(PluginsAction::FieldsRead(statuses))
                if statuses.iter().any(|status| status.id == "feedback")
        ),
        _ => false,
    }
}

/// Waits until `breaker` has seen the Feedback plugin's status read `at
/// least` times.
async fn feedback_read(breaker: &Breaker, at_least: usize) {
    within("the Feedback plugin's status read", async {
        while breaker.seen("feedback") < at_least {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// Receives until the Feedback plugin's fields come; whether any did before
/// `deadline` passes is the answer.
async fn feedback_fields_within(rx: &mut Receiver<Action>, deadline: Duration) -> bool {
    tokio::time::timeout(deadline, async {
        while let Some(action) = rx.recv().await {
            if feedback_fields(&action) {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false)
}

/// A link through a forwarder that breaks the Feedback plugin's status, to
/// the daemon `runs` started, its limits read first after `first` and then
/// every `every`; connected, with a client of the same daemon.
async fn feedback_broken(
    runs: &TestHome,
    every: Duration,
) -> (Breaker, TestHome, DaemonLink, Receiver<Action>, Client) {
    let info = local_daemon(runs).await;
    let breaker = Breaker::start(info.port, &["feedback"]).await;
    let (home, cfg) = config_through(&breaker, &info, runs, |home| {
        let mut cfg = config(home);
        cfg.limits_interval = every;
        cfg
    });
    let (link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(connect(&mut rx).await, ANSWERED);
    (breaker, home, link, rx, Client::new(&info))
}

/// The plugin an event named, whose status did not come, is read with the
/// next event: the limits are read once an hour, so only an event wakes the
/// read. (The test daemon has one built-in plugin, so both events name it;
/// the link's own test carries an unread plugin into another's event.)
#[tokio::test]
async fn a_plugin_whose_status_did_not_come_is_read_with_the_next_event() {
    let runs = TestHome::new();
    let (breaker, _home, _link, mut rx, other) =
        feedback_broken(&runs, Duration::from_secs(3600)).await;
    other
        .set_plugin_enabled("feedback", false)
        .await
        .unwrap_or_else(|e| panic!("Feedback turned off: {e}"));
    feedback_read(&breaker, 1).await;
    assert!(
        !feedback_fields_within(&mut rx, TICK * 3).await,
        "the fields came though the status read failed"
    );
    breaker.set("feedback", false);
    other
        .set_plugin_enabled("feedback", true)
        .await
        .unwrap_or_else(|e| panic!("Feedback turned on: {e}"));
    assert!(
        feedback_fields_within(&mut rx, WAIT).await,
        "the next event read the plugin's status"
    );
}

/// The plugin an event named, whose status did not come, is read again at
/// the next limits tick with no other event, once: then it is known, and the
/// ticks read it no more.
#[tokio::test]
async fn a_plugin_whose_status_did_not_come_is_read_again_at_the_next_limits_tick() {
    let runs = TestHome::new();
    let (breaker, _home, _link, mut rx, other) = feedback_broken(&runs, TICK).await;
    other
        .set_plugin_enabled("feedback", false)
        .await
        .unwrap_or_else(|e| panic!("Feedback turned off: {e}"));
    feedback_read(&breaker, 1).await;
    breaker.set("feedback", false);
    assert!(
        feedback_fields_within(&mut rx, WAIT).await,
        "a tick read the plugin's status"
    );
    let read = breaker.seen("feedback");
    tokio::time::sleep(TICK * 6).await;
    assert_eq!(
        breaker.seen("feedback"),
        read,
        "a tick read the plugin's status again once it came"
    );
}

/// A plugin's status that never comes is read again at every limits tick.
#[tokio::test]
async fn a_status_that_never_comes_is_read_at_every_limits_tick() {
    let runs = TestHome::new();
    let (breaker, _home, _link, _rx, other) = feedback_broken(&runs, TICK).await;
    other
        .set_plugin_enabled("feedback", false)
        .await
        .unwrap_or_else(|e| panic!("Feedback turned off: {e}"));
    feedback_read(&breaker, 1).await;
    feedback_read(&breaker, 4).await;
}
