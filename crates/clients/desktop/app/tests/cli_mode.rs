//! CLI mode in the app: the chat's Chat | CLI toggle opens the agent's CLI in the chat's place,
//! another window sees it taken, and every end flips the chat back. Headless
//! (`#[gpui_kit::test]`): offline shells with fake connections and fake terminal commands, no
//! daemon, no program, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use chrono::Utc;
use common::steps::{click, disabled, frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::terminals::FakeTerminals;
use common::ui::agent;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::views::chat::{
    CHAT_ACTIONS_ID, CHAT_CLI_HINT_ID, CHAT_CLI_ID, CHAT_CLI_LOCK_ID, CHAT_CLI_TOGGLE_CHAT_ID,
    CHAT_CLI_TOGGLE_CLI_ID, CHAT_SIDEKICK_ID, COMPOSER_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, AgentState};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::TerminalId;
use helmsmith_protocol::terminal::TerminalKind;

/// Mercury, with a session: CLI may open.
fn mercury() -> Agent {
    Agent {
        harness_session_id: Some("0b6c-session".into()),
        ..agent("Mercury")
    }
}

/// A shell of one window holding `agent` with its chat open, its terminal commands `fake`.
fn shell_with(cx: &mut TestAppContext, agent: &Agent, fake: &Rc<FakeTerminals>) -> TabsShell {
    let options = ShellOptions {
        terminal_commands: Some(fake.clone()),
        ..Default::default()
    };
    let shell = open_tabs_shell_with(cx, options, (1200., 800.), &[agent], &[]);
    shell.dispatch(cx, Action::OpenTab(agent.id));
    frame(cx, shell.window);
    shell
}

/// `agent` as the daemon tells it.
fn told(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent, seq: u64) {
    shell.dispatch(
        cx,
        Action::Event(Event {
            seq,
            at: Utc::now(),
            kind: EventKind::AgentUpdated(agent.clone()),
        }),
    );
    frame(cx, shell.window);
}

/// Whether element `id` was drawn in the last frame.
fn drawn(cx: &mut TestAppContext, shell: &TabsShell, id: &'static str) -> bool {
    with_window(cx, shell.window, |window, _| window.try_find(id).is_some())
}

#[gpui_kit::test]
fn the_toggle_opens_cli_and_swaps_the_body(cx: &mut TestAppContext) {
    let mercury = mercury();
    let fake = Rc::new(FakeTerminals::default());
    let shell = shell_with(cx, &mercury, &fake);
    assert!(drawn(cx, &shell, COMPOSER_ID), "the chat's composer");
    assert!(!disabled(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID));
    click(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID);
    frame(cx, shell.window);
    assert_eq!(fake.open_kinds(), [TerminalKind::Cli]);
    let opens = fake.opens();
    assert!(
        opens[0].1.cols >= 2 && opens[0].1.rows >= 1,
        "a measured size"
    );
    assert!(
        drawn(cx, &shell, CHAT_CLI_ID),
        "the CLI in the chat's place"
    );
    assert!(
        !drawn(cx, &shell, COMPOSER_ID),
        "no composer while CLI is open"
    );
    assert!(
        drawn(cx, &shell, CHAT_CLI_HINT_ID),
        "the hint that Claude Code may ask in the terminal"
    );
}

#[gpui_kit::test]
fn the_toggle_sits_beside_the_sidekick_button_in_the_header_s_actions(cx: &mut TestAppContext) {
    let mercury = mercury();
    let fake = Rc::new(FakeTerminals::default());
    let shell = shell_with(cx, &mercury, &fake);
    let actions = shell.bounds(cx, CHAT_ACTIONS_ID);
    let sidekick = shell.bounds(cx, CHAT_SIDEKICK_ID);
    let chat = shell.bounds(cx, CHAT_CLI_TOGGLE_CHAT_ID);
    let cli = shell.bounds(cx, CHAT_CLI_TOGGLE_CLI_ID);
    for side in [chat, cli] {
        assert!(
            side.left() >= actions.left() && side.right() <= actions.right(),
            "a side of the toggle outside the actions box"
        );
    }
    assert!(
        chat.left() >= sidekick.right(),
        "the toggle after the Sidekick button"
    );
    assert!(cli.left() >= chat.right());
}

#[gpui_kit::test]
fn the_toggle_is_off_while_the_agent_works_and_while_its_start_has_no_session(
    cx: &mut TestAppContext,
) {
    let fake = Rc::new(FakeTerminals::default());
    let working = Agent {
        state: AgentState::Working,
        ..mercury()
    };
    let shell = shell_with(cx, &working, &fake);
    assert!(
        disabled(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID),
        "while it works"
    );
    let fresh = Agent {
        harness_session_id: None,
        ..working.clone()
    };
    let fresh = Agent {
        state: AgentState::Idle,
        ..fresh
    };
    // An agent with no intent opens CLI on a new session.
    told(cx, &shell, &fresh, 2);
    assert!(
        !disabled(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID),
        "an agent with no session and no intent"
    );
    // An intent's agent with no session yet: its start sends the first message.
    let starting = Agent {
        intent_id: Some(helmsmith_protocol::ids::IntentId::new()),
        ..fresh
    };
    told(cx, &shell, &starting, 3);
    assert!(
        disabled(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID),
        "an intent's agent with no session"
    );
    assert!(fake.open_kinds().is_empty());
}

#[gpui_kit::test]
fn a_refusal_stays_on_the_toggle(cx: &mut TestAppContext) {
    let mercury = mercury();
    let fake = Rc::new(FakeTerminals::default());
    fake.refuse_open(409, "cli_unavailable");
    let shell = shell_with(cx, &mercury, &fake);
    click(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID);
    frame(cx, shell.window);
    assert_eq!(fake.open_kinds(), [TerminalKind::Cli]);
    assert!(!drawn(cx, &shell, CHAT_CLI_ID), "the chat stays");
    assert!(drawn(cx, &shell, COMPOSER_ID));
}

#[gpui_kit::test]
fn a_second_window_sees_cli_as_taken(cx: &mut TestAppContext) {
    let mercury = mercury();
    let (first_fake, second_fake) = (
        Rc::new(FakeTerminals::default()),
        Rc::new(FakeTerminals::default()),
    );
    let first = shell_with(cx, &mercury, &first_fake);
    let second = shell_with(cx, &mercury, &second_fake);
    click(cx, first.window, CHAT_CLI_TOGGLE_CLI_ID);
    frame(cx, first.window);
    let in_cli = Agent {
        in_cli: Some(TerminalId::new()),
        ..mercury.clone()
    };
    told(cx, &first, &in_cli, 2);
    told(cx, &second, &in_cli, 2);
    assert!(drawn(cx, &second, CHAT_CLI_LOCK_ID), "the lock line");
    assert!(!drawn(cx, &second, COMPOSER_ID));
    assert!(disabled(cx, second.window, CHAT_CLI_TOGGLE_CHAT_ID));
    assert!(disabled(cx, second.window, CHAT_CLI_TOGGLE_CLI_ID));
    assert!(
        second_fake.attaches().is_empty(),
        "it never attaches by itself"
    );
    assert!(second_fake.open_kinds().is_empty());
    assert!(
        drawn(cx, &first, CHAT_CLI_ID),
        "the first window keeps its CLI"
    );
    // Both flip back when the CLI ends.
    told(cx, &first, &mercury, 3);
    told(cx, &second, &mercury, 3);
    assert!(!drawn(cx, &first, CHAT_CLI_ID));
    assert!(drawn(cx, &first, COMPOSER_ID));
    assert!(drawn(cx, &second, COMPOSER_ID));
}

#[gpui_kit::test]
fn chat_ends_cli_and_the_chat_comes_back(cx: &mut TestAppContext) {
    let mercury = mercury();
    let fake = Rc::new(FakeTerminals::default());
    let shell = shell_with(cx, &mercury, &fake);
    click(cx, shell.window, CHAT_CLI_TOGGLE_CLI_ID);
    frame(cx, shell.window);
    let terminal = fake.attaches().first().map(|(_, id)| *id);
    let terminal = terminal.unwrap_or_else(|| panic!("the CLI was attached"));
    let in_cli = Agent {
        in_cli: Some(terminal),
        ..mercury.clone()
    };
    told(cx, &shell, &in_cli, 2);
    click(cx, shell.window, CHAT_CLI_TOGGLE_CHAT_ID);
    frame(cx, shell.window);
    assert_eq!(fake.closes(), [(mercury.id, terminal)]);
    assert!(
        drawn(cx, &shell, CHAT_CLI_ID),
        "the last screen stays while its work comes in"
    );
    told(cx, &shell, &mercury, 3);
    assert!(!drawn(cx, &shell, CHAT_CLI_ID));
    assert!(drawn(cx, &shell, COMPOSER_ID));
}
