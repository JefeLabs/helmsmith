//! Headless checks of the Intents pane's detail screen: the header (state,
//! slug, kind, title) and its two edits, the Markdown body, the polishing and
//! polish-failed states, the other repositories the intent works in, and
//! what happens to a command still in flight when the user leaves its
//! screen. Commands go to `FakeIntents`, so no daemon runs; the model
//! changes only when the test dispatches the daemon's copy.
//!
//! The body is a `TextView`, whose text a test cannot read: the view draws
//! it, but no observed element carries it as a label (checked: neither
//! "What happens" nor "## What happens" is found by label). So the tests
//! check that the body takes room and read the Markdown the pane hands the
//! view ([`IntentsPane::body_source`]).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::hosts::git_repo;
use common::intents::{boxes, drawn, fixed_clock, intent, model_with, FakeIntents, IntentCall};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Role, TestAppContext, WindowHandle,
};
use helmsmith_desktop_app::app::intent_vm::{polish_failed_text, SectionKind, KIND_CHOICES};
use helmsmith_desktop_app::app::model::{Action, ShellModel};
use helmsmith_desktop_app::app::secrets_vm::OPEN_SECRETS_LABEL;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{RightView, ShellState};
use helmsmith_desktop_app::app::view_models::{SettingsSection, DAEMON_SILENT_TEXT};
use helmsmith_desktop_app::app::views::intents::{
    also_works_in_item_id, detail_reference_line_id, detail_reference_remove_id, intent_card_id,
    kind_item_id, section_header_id, Busy, IntentsPane, Screen, ALSO_WORKS_IN_ID, DETAIL_BACK_ID,
    DETAIL_BODY_ID, DETAIL_KIND_ID, DETAIL_REFERENCES_ID, DETAIL_REPO_ID, DETAIL_SCROLL_ID,
    DETAIL_SLUG_ID, DETAIL_STATE_ID, DETAIL_TITLE_ID, DETAIL_TITLE_INPUT_ID, INTENT_ERROR_ID,
    INTENT_LIST_ID, POLISHING_ID, POLISH_FAILED_ID, POLISH_SECRETS_ID, RETRY_ID, SEND_ID,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::working_copies_vm::ALSO_WORKS_IN;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Isolation, Repo};
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::{
    AgentDefaults, Intent, IntentKind, IntentState, IsolationSettings, Patch, Phase,
};

/// The shell with the Intents pane on screen.
struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    pane: Entity<IntentsPane>,
    fake: Rc<FakeIntents>,
}

/// Opens the shell, connected, with these intents and the given command
/// timeout (the shell's default without one), and shows the Intents list.
fn open_list(
    cx: &mut TestAppContext,
    intents: Vec<Intent>,
    command_timeout: Option<Duration>,
) -> Opened {
    open_model(cx, model_with(intents, vec![], vec![]), command_timeout)
}

/// Opens the shell on `model` with the given command timeout (the shell's
/// default without one), and shows the Intents list.
fn open_model(
    cx: &mut TestAppContext,
    model: ShellModel,
    command_timeout: Option<Duration>,
) -> Opened {
    let fake = Rc::new(FakeIntents::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(fake.clone()),
            clock: Some(fixed_clock("2026-11-26T10:15:00-08:00")),
            command_timeout,
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    click(cx, window, RailEntry::Intents.element_id());
    let pane = intents_pane(cx, &shell);
    Opened {
        window,
        shell,
        state,
        pane,
        fake,
    }
}

/// Opens the shell with `intent` alone and shows its detail.
fn open_detail(cx: &mut TestAppContext, intent: &Intent) -> Opened {
    open_detail_with(cx, intent, None)
}

fn open_detail_with(
    cx: &mut TestAppContext,
    intent: &Intent,
    command_timeout: Option<Duration>,
) -> Opened {
    let opened = open_list(cx, vec![intent.clone()], command_timeout);
    click(cx, opened.window, intent_card_id(intent.id));
    assert_eq!(screen(cx, &opened), Screen::Detail(intent.id));
    opened
}

/// The Intents pane, found among the right dock's panels.
fn intents_pane(cx: &mut TestAppContext, shell: &Entity<Shell>) -> Entity<IntentsPane> {
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    dock.read_with(cx, |dock, _| {
        dock.layout(DockPlacement::Right)
            .expect("a right dock")
            .panels()
            .find_map(|id| dock.panel(id)?.view().downcast::<IntentsPane>().ok())
            .expect("the Intents pane is in the right dock")
    })
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

/// Runs `f` on the window after a fresh frame.
fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap();
    out.unwrap()
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Types `text` into the focused control.
fn type_text(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| window.input(text, cx));
    frame(cx, window);
}

/// What an element reads to assistive technology: a `Label`'s text (its
/// value), else its name.
fn text(element: &ElementSnapshot) -> Option<String> {
    element.value().or(element.label()).map(str::to_owned)
}

/// What the element `id` reads, or `None` when it is not drawn.
fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).as_ref().and_then(text)
    })
}

fn role_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<Role> {
    let id = id.into();
    with_window(cx, window, |window, _| window.find(id).role())
}

fn is_drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

fn screen(cx: &mut TestAppContext, opened: &Opened) -> Screen {
    opened.pane.read_with(cx, |pane, _| *pane.screen())
}

fn busy(cx: &mut TestAppContext, opened: &Opened) -> Option<Busy> {
    opened.pane.read_with(cx, |pane, _| pane.busy())
}

fn body_source(cx: &mut TestAppContext, opened: &Opened) -> Option<String> {
    opened.pane.read_with(cx, |pane, cx| pane.body_source(cx))
}

/// The daemon's copy of a change reaches the model.
fn upsert(cx: &mut TestAppContext, opened: &Opened, intent: &Intent) {
    let action = Action::IntentUpserted(intent.clone());
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

/// `intent` after a change made a minute later.
fn changed(intent: &Intent, change: impl FnOnce(&mut Intent)) -> Intent {
    let mut next = intent.clone();
    change(&mut next);
    next.updated_at = intent.updated_at + chrono::Duration::minutes(1);
    next
}

fn calls(opened: &Opened) -> Vec<IntentCall> {
    opened.fake.calls.borrow().clone()
}

fn error_line(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    with_window(cx, window, |window, _| {
        window.try_find(INTENT_ERROR_ID).map(|line| {
            assert_eq!(line.role(), Some(Role::Status));
            line.label().unwrap().to_owned()
        })
    })
}

/// Whether `id` is drawn as a button that is not disabled.
fn enabled_button(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> bool {
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|el| el.role() == Some(Role::Button) && el.disabled() != Some(true))
    })
}

/// The kind menu's entries, top to bottom: what each reads and whether it is
/// checked.
fn kind_menu(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool)> {
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        KIND_CHOICES
            .iter()
            .map(|choice| {
                let entry = menu.find(kind_item_id(choice.kind));
                // The entry's own node sits inside the menu's item, which
                // carries the check state.
                let checked = items
                    .iter()
                    .find(|item| entry.path().starts_with(item.path()))
                    .expect("the entry is inside a menu item")
                    .checked()
                    == Some(true);
                (text(&entry).unwrap(), checked)
            })
            .collect()
    })
}

fn choose_kind(cx: &mut TestAppContext, window: WindowHandle<Root>, kind: IntentKind) {
    click(cx, window, DETAIL_KIND_ID);
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(kind_item_id(kind), cx)
    });
    frame(cx, window);
}

/// The title as the header draws it: its text when fixed; when it can be
/// edited, the button's name ("Edit title: <title>").
fn title(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    label_of(cx, window, DETAIL_TITLE_ID)
}

fn title_input(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<(String, bool)> {
    with_window(cx, window, |window, _| {
        window.try_find(DETAIL_TITLE_INPUT_ID).map(|input| {
            (
                input.value().unwrap_or_default().to_owned(),
                input.focused() == Some(true),
            )
        })
    })
}

/// Clicks the title, selects what the input holds and types `text`.
fn retitle(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    click(cx, window, DETAIL_TITLE_ID);
    press(cx, window, "cmd-a");
    type_text(cx, window, text);
}

fn kind_patch(kind: IntentKind) -> Patch {
    Patch {
        kind: Some(kind),
        ..Default::default()
    }
}

fn title_patch(title: &str) -> Patch {
    Patch {
        title: Some(title.to_owned()),
        ..Default::default()
    }
}

// ---- Body --------------------------------------------------------------------

#[gpui_kit::test]
fn the_body_is_drawn_from_the_markdown(cx: &mut TestAppContext) {
    let markdown = "## What happens\n\nThe page is **wrong**.\n";
    let mut draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    draft.content.current_behavior = markdown.into();
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    cx.run_until_parked();

    assert_eq!(body_source(cx, &opened).as_deref(), Some(markdown));
    with_window(cx, window, |window, _| {
        let body = window.find(DETAIL_BODY_ID).bounds();
        assert!(body.size.height > px(0.), "the body takes room: {body:?}");
        let scroll = window.find(DETAIL_SCROLL_ID).bounds();
        assert!(
            body.origin.y >= scroll.origin.y,
            "the body is in the scrolling column"
        );
    });
}

#[gpui_kit::test]
fn an_empty_body_shows_the_seed(cx: &mut TestAppContext) {
    // Review Focus 4: a blank body shows what the user wrote.
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    assert_eq!(
        body_source(cx, &opened).as_deref(),
        Some("Seed of fix-zoom")
    );
    with_window(cx, opened.window, |window, _| {
        assert!(window.find(DETAIL_BODY_ID).bounds().size.height > px(0.));
    });

    let blank = changed(&draft, |i| i.content.current_behavior = " \r\n\t\n".into());
    upsert(cx, &opened, &blank);
    assert_eq!(
        body_source(cx, &opened).as_deref(),
        Some("Seed of fix-zoom")
    );
}

#[gpui_kit::test]
fn bodies_nobody_designed_for_draw(cx: &mut TestAppContext) {
    // Review Focus 4: each is drawn without a panic and takes room.
    let draft = intent("odd-bodies", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let bodies = [
        "Just a sentence with no heading at all.",
        "```\nfn main() {}\n```",
        "```rust\nlet unclosed = true;\n",
        "## Windows lines\r\n\r\nOne line.\r\nTwo lines.\r\n",
        "## Überblick 日本語\n\nDie Seite ist falsch — 🙂 ½ café.\n",
        "#\n\n- \n\n> \n\n|a|b|\n|-|-|\n|1|",
    ];
    let mut current = draft;
    for body in bodies {
        current = changed(&current, |i| i.content.current_behavior = body.into());
        upsert(cx, &opened, &current);
        frame(cx, opened.window);
        assert_eq!(body_source(cx, &opened).as_deref(), Some(body));
        with_window(cx, opened.window, |window, _| {
            let height = window.find(DETAIL_BODY_ID).bounds().size.height;
            assert!(height > px(0.), "{body:?} takes room");
        });
    }
}

#[gpui_kit::test]
fn the_body_fetches_no_remote_images(cx: &mut TestAppContext) {
    // The body is model output: neither Markdown's image syntax nor an HTML
    // `<img>` in it may make the app fetch anything.
    use gpui_kit::http_client::{FakeHttpClient, Response};
    use std::sync::{Arc, Mutex};
    let requested = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = requested.clone();
    let client = FakeHttpClient::create(move |request| {
        seen.lock().unwrap().push(request.uri().to_string());
        async move { Ok(Response::builder().status(404).body(Default::default())?) }
    });
    cx.update(|cx| cx.set_http_client(client));

    let markdown = "## Look\n\n![chart](https://example.com/chart.png)\n\n\
                    Inline ![dot](http://example.com/dot.png) image.\n\n\
                    <img src=\"https://example.com/pixel.gif\" alt=\"pixel\">\n";
    let mut draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    draft.content.current_behavior = markdown.into();
    let opened = open_detail(cx, &draft);
    for _ in 0..3 {
        frame(cx, opened.window);
    }
    assert_eq!(body_source(cx, &opened).as_deref(), Some(markdown));
    assert_eq!(*requested.lock().unwrap(), Vec::<String>::new());
}

#[gpui_kit::test]
fn body_links_open_only_over_http(cx: &mut TestAppContext) {
    // The body is model output: a click on a link to a file or to another
    // app (Markdown, or an HTML block's `<a>`) opens nothing. Each body is
    // just its link, so a click near the body's top-left corner lands on it;
    // the last, which opens, shows that the clicks do. (Before the fix the
    // first two opened.)
    let mut draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    draft.content.current_behavior =
        "<p><a href=\"helmsmith://x\">Open the app page</a></p>".into();
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    let click_link = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, cx| {
            window.click_at(DETAIL_BODY_ID, point(px(4.), px(8.)), cx)
        });
        frame(cx, window);
    };

    click_link(cx);
    assert_eq!(
        cx.opened_url(),
        None,
        "an HTML link to an app opens nothing"
    );

    let file = changed(&draft, |i| {
        i.content.current_behavior = "[Open the file](file:///etc/passwd)".into()
    });
    upsert(cx, &opened, &file);
    click_link(cx);
    assert_eq!(cx.opened_url(), None, "a Markdown file link opens nothing");

    let web = changed(&file, |i| {
        i.content.current_behavior = "[Open the docs](https://example.com/x)".into()
    });
    upsert(cx, &opened, &web);
    click_link(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/x"));
}

#[gpui_kit::test]
fn a_very_long_body_scrolls(cx: &mut TestAppContext) {
    // Review Focus 4: one 10,000-character line wraps inside the pane, and
    // the column scrolls instead of growing the pane.
    let line: String = "word".repeat(2_500);
    let mut draft = intent("long-line", IntentState::Draft, Phase::Review);
    draft.content.current_behavior = line.clone();
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    cx.run_until_parked();
    frame(cx, window);
    assert_eq!(body_source(cx, &opened).map(|s| s.len()), Some(10_000));

    let dock = opened.shell.read_with(cx, |shell, _| shell.dock().clone());
    let dock_width = dock
        .read_with(cx, |dock, _| dock.dock_size(DockPlacement::Right))
        .expect("the right dock is open");
    with_window(cx, window, |window, _| {
        let pane = window
            .find(helmsmith_desktop_app::app::shell::INTENTS_PANEL)
            .bounds();
        assert!(
            pane.size.width <= dock_width,
            "the pane ({:?}) is no wider than the dock ({dock_width:?})",
            pane.size.width
        );
        let body = window.find(DETAIL_BODY_ID).bounds();
        assert!(
            body.right() <= pane.right(),
            "the body ({body:?}) stays inside the pane ({pane:?})"
        );
        let scroll = window.find(DETAIL_SCROLL_ID).bounds();
        assert!(
            scroll.bottom() <= pane.bottom(),
            "the scrolling column ends inside the pane"
        );
        assert!(
            body.size.height > scroll.size.height,
            "the line wraps into more than the column shows, so it scrolls"
        );
    });
}

// ---- Header ------------------------------------------------------------------

#[gpui_kit::test]
fn the_header_shows_state_slug_kind_and_title(cx: &mut TestAppContext) {
    let mut sent = intent("browser-pane-zoom-bounds", IntentState::Sent, Phase::Review);
    sent.content.kind = IntentKind::Bug;
    sent.content.title = "Fix Browser page drawn too big".into();
    let opened = open_detail(cx, &sent);
    let window = opened.window;

    assert_eq!(
        label_of(cx, window, DETAIL_STATE_ID).as_deref(),
        Some("Sent")
    );
    assert_eq!(
        label_of(cx, window, DETAIL_SLUG_ID).as_deref(),
        Some("browser-pane-zoom-bounds")
    );
    assert_eq!(label_of(cx, window, DETAIL_KIND_ID).as_deref(), Some("Bug"));
    assert_eq!(
        title(cx, window).as_deref(),
        Some("Fix Browser page drawn too big")
    );
    assert_ne!(role_of(cx, window, DETAIL_KIND_ID), Some(Role::Button));
    assert_ne!(role_of(cx, window, DETAIL_TITLE_ID), Some(Role::Button));

    // The fixed title and kind do nothing when clicked.
    click(cx, window, DETAIL_TITLE_ID);
    assert!(title_input(cx, window).is_none());
    click(cx, window, DETAIL_KIND_ID);
    assert!(!is_drawn(cx, window, "popup-menu"));

    with_window(cx, window, |window, _| {
        let back = window.find(DETAIL_BACK_ID);
        let state = window.find(DETAIL_STATE_ID);
        let slug = window.find(DETAIL_SLUG_ID);
        let title = window.find(DETAIL_TITLE_ID);
        let body = window.find(DETAIL_BODY_ID);
        assert!(
            back.bounds().origin.x < state.bounds().origin.x,
            "back, then state"
        );
        assert!(back.bounds().bottom() <= slug.bounds().origin.y + px(1.));
        assert!(slug.bounds().bottom() <= title.bounds().origin.y + px(1.));
        assert!(title.bounds().bottom() <= body.bounds().origin.y + px(1.));
    });
}

#[gpui_kit::test]
fn an_old_task_kind_reads_task(cx: &mut TestAppContext) {
    let mut sent = intent("old-one", IntentState::Sent, Phase::Review);
    sent.content.kind = IntentKind::Task;
    let opened = open_detail(cx, &sent);
    assert_eq!(
        label_of(cx, opened.window, DETAIL_KIND_ID).as_deref(),
        Some("Task")
    );

    // In review its menu offers the five kinds and checks none.
    let review = changed(&sent, |i| {
        i.state = IntentState::Draft;
        i.phase = Phase::Review;
    });
    upsert(cx, &opened, &review);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, DETAIL_KIND_ID).as_deref(),
        Some("Task")
    );
    click(cx, window, DETAIL_KIND_ID);
    let entries = kind_menu(cx, window);
    assert_eq!(entries.len(), 7);
    assert!(entries.iter().all(|(_, checked)| !checked), "{entries:?}");
}

#[gpui_kit::test]
fn the_kind_menu_patches_the_kind(cx: &mut TestAppContext) {
    let mut draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    draft.content.kind = IntentKind::Bug;
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    assert_eq!(role_of(cx, window, DETAIL_KIND_ID), Some(Role::Button));
    assert_eq!(label_of(cx, window, DETAIL_KIND_ID).as_deref(), Some("Bug"));

    click(cx, window, DETAIL_KIND_ID);
    assert_eq!(
        kind_menu(cx, window),
        [
            ("New feature".to_owned(), false),
            ("Enhancement".to_owned(), false),
            ("Bug".to_owned(), true),
            ("Refactor".to_owned(), false),
            ("Maintenance".to_owned(), false),
            ("Design".to_owned(), false),
            ("Plan".to_owned(), false),
        ]
    );
    press(cx, window, "escape");

    choose_kind(cx, window, IntentKind::Refactor);
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(
            draft.id,
            kind_patch(IntentKind::Refactor)
        )]
    );
    assert_eq!(busy(cx, &opened), Some(Busy::Kind));
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(DETAIL_KIND_ID).disabled(), Some(true));
    });

    let refactor = changed(&draft, |i| i.content.kind = IntentKind::Refactor);
    opened.fake.answer(Ok(refactor.clone()));
    frame(cx, window);
    assert_eq!(busy(cx, &opened), None);
    assert_eq!(
        label_of(cx, window, DETAIL_KIND_ID).as_deref(),
        Some("Bug"),
        "nothing changes before the daemon's copy reaches the model"
    );
    upsert(cx, &opened, &refactor);
    assert_eq!(
        label_of(cx, window, DETAIL_KIND_ID).as_deref(),
        Some("Refactor")
    );

    // Choosing the kind it has sends nothing.
    choose_kind(cx, window, IntentKind::Refactor);
    assert_eq!(calls(&opened).len(), 1);
}

#[gpui_kit::test]
fn a_refused_kind_change_says_why(cx: &mut TestAppContext) {
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    opened.fake.queue(Err(FakeIntents::api_error(
        409,
        "polishing",
        "intent is being polished",
    )));
    choose_kind(cx, window, IntentKind::Maintenance);
    assert_eq!(
        error_line(cx, window).as_deref(),
        Some("The intent is still being polished.")
    );
    assert_eq!(
        label_of(cx, window, DETAIL_KIND_ID).as_deref(),
        Some("Enhancement")
    );
    assert!(
        enabled_button(cx, window, DETAIL_KIND_ID),
        "free to try again"
    );
}

#[gpui_kit::test]
fn enter_saves_the_title_and_escape_cancels(cx: &mut TestAppContext) {
    let mut draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    draft.content.title = "Old title".into();
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    assert_eq!(role_of(cx, window, DETAIL_TITLE_ID), Some(Role::Button));
    assert_eq!(title(cx, window).as_deref(), Some("Edit title: Old title"));

    click(cx, window, DETAIL_TITLE_ID);
    assert_eq!(
        title_input(cx, window),
        Some(("Old title".to_owned(), true)),
        "the input holds the title and has the focus"
    );
    assert!(
        !is_drawn(cx, window, DETAIL_TITLE_ID),
        "the input replaces it"
    );
    press(cx, window, "cmd-a");
    type_text(cx, window, "New title");
    press(cx, window, "enter");
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(draft.id, title_patch("New title"))]
    );
    assert_eq!(busy(cx, &opened), Some(Busy::Title));
    assert!(
        title_input(cx, window).is_some(),
        "the input stays until the answer"
    );
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(DETAIL_KIND_ID).disabled(),
            Some(true),
            "one command at a time"
        );
    });
    press(cx, window, "enter");
    assert_eq!(calls(&opened).len(), 1, "a second Enter sends nothing");

    let renamed = changed(&draft, |i| i.content.title = "New title".into());
    opened.fake.answer(Ok(renamed.clone()));
    frame(cx, window);
    assert!(title_input(cx, window).is_none(), "the answer closes it");
    assert_eq!(
        title(cx, window).as_deref(),
        Some("Edit title: Old title"),
        "the model has not changed yet"
    );
    upsert(cx, &opened, &renamed);
    assert_eq!(title(cx, window).as_deref(), Some("Edit title: New title"));

    // Escape closes it unchanged, and the focus is back on the title, where
    // Enter opens it again.
    retitle(cx, window, "Something else");
    press(cx, window, "escape");
    assert!(title_input(cx, window).is_none());
    assert_eq!(title(cx, window).as_deref(), Some("Edit title: New title"));
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(DETAIL_TITLE_ID).focused(), Some(true));
    });
    press(cx, window, "enter");
    assert_eq!(
        title_input(cx, window),
        Some(("New title".to_owned(), true)),
        "Enter on the title opens the input"
    );

    // Only spaces, or the same title (spaces around it trimmed): Enter just
    // closes it.
    press(cx, window, "cmd-a");
    type_text(cx, window, "   ");
    press(cx, window, "enter");
    assert!(title_input(cx, window).is_none());
    retitle(cx, window, "  New title ");
    press(cx, window, "enter");
    assert!(title_input(cx, window).is_none());
    assert_eq!(calls(&opened).len(), 1, "no call for blank or same text");
}

#[gpui_kit::test]
fn a_refused_title_keeps_the_input(cx: &mut TestAppContext) {
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    opened.fake.queue(Err(FakeIntents::api_error(
        400,
        "invalid",
        "title must not be empty",
    )));
    retitle(cx, window, "A better title");
    press(cx, window, "enter");
    assert_eq!(
        error_line(cx, window).as_deref(),
        Some("Title must not be empty")
    );
    assert_eq!(
        title_input(cx, window).map(|(text, _)| text).as_deref(),
        Some("A better title"),
        "the text stays to try again"
    );
}

#[gpui_kit::test]
fn the_title_does_not_open_while_a_command_is_in_flight(cx: &mut TestAppContext) {
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    choose_kind(cx, window, IntentKind::Maintenance);
    assert_eq!(busy(cx, &opened), Some(Busy::Kind));

    click(cx, window, DETAIL_TITLE_ID);
    assert!(title_input(cx, window).is_none(), "one command at a time");

    let maintenance = changed(&draft, |i| i.content.kind = IntentKind::Maintenance);
    opened.fake.answer(Ok(maintenance));
    frame(cx, window);
    click(cx, window, DETAIL_TITLE_ID);
    assert_eq!(
        title_input(cx, window),
        Some(("Fix zoom".to_owned(), true)),
        "free again once the daemon answered"
    );
}

#[gpui_kit::test]
fn a_long_unbroken_title_stays_inside_the_pane(cx: &mut TestAppContext) {
    // A fixed title (sent) and an editable one (in review), 300 characters
    // with no space to break at.
    let long = "W".repeat(300);
    let mut sent = intent("long-title", IntentState::Sent, Phase::Review);
    sent.content.title = long.clone();
    let opened = open_detail(cx, &sent);
    let window = opened.window;
    let dock = opened.shell.read_with(cx, |shell, _| shell.dock().clone());
    let dock_width = dock
        .read_with(cx, |dock, _| dock.dock_size(DockPlacement::Right))
        .expect("the right dock is open");
    let review = changed(&sent, |i| i.state = IntentState::Draft);
    let short = |intent: &Intent| changed(intent, |i| i.content.title = "Short".into());
    let title_height = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, _| {
            window.find(DETAIL_TITLE_ID).bounds().size.height
        })
    };
    for (current, editable) in [(sent, false), (review, true)] {
        // One line high, as a short title is.
        let one_line = short(&current);
        upsert(cx, &opened, &one_line);
        let one_line_height = title_height(cx);
        let current = changed(&one_line, |i| i.content.title = long.clone());
        upsert(cx, &opened, &current);
        assert_eq!(
            role_of(cx, window, DETAIL_TITLE_ID) == Some(Role::Button),
            editable
        );
        assert_eq!(
            title_height(cx),
            one_line_height,
            "the title is cut to one line (editable: {editable})"
        );
        with_window(cx, window, |window, _| {
            let pane = window
                .find(helmsmith_desktop_app::app::shell::INTENTS_PANEL)
                .bounds();
            assert!(
                pane.size.width <= dock_width,
                "the pane ({:?}) is no wider than the dock ({dock_width:?})",
                pane.size.width
            );
            for id in [DETAIL_TITLE_ID, DETAIL_SLUG_ID, DETAIL_STATE_ID] {
                let bounds = window.find(id).bounds();
                assert!(
                    bounds.left() >= pane.left() && bounds.right() <= pane.right(),
                    "{id} {bounds:?} is inside the pane {pane:?} (editable: {editable})"
                );
            }
        });
    }
}

#[gpui_kit::test]
fn the_title_and_kind_are_fixed_while_polishing_and_after_send(cx: &mut TestAppContext) {
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    let cases = [
        (IntentState::Draft, Phase::Polishing { pass: 1 }, false),
        (IntentState::Draft, Phase::Questions, true),
        (IntentState::Draft, Phase::Polishing { pass: 2 }, false),
        (IntentState::Draft, Phase::Review, true),
        (
            IntentState::Draft,
            Phase::Failed {
                pass: 2,
                message: "no".into(),
            },
            true,
        ),
        (IntentState::Complete, Phase::Review, true),
        (IntentState::Queued, Phase::Review, false),
        (IntentState::Sent, Phase::Review, false),
        (IntentState::Resolved, Phase::Review, false),
    ];
    let mut current = draft;
    for (state, phase, editable) in cases {
        current = changed(&current, |i| {
            i.state = state;
            i.phase = phase.clone();
        });
        upsert(cx, &opened, &current);
        let buttons = (
            role_of(cx, window, DETAIL_KIND_ID) == Some(Role::Button),
            role_of(cx, window, DETAIL_TITLE_ID) == Some(Role::Button),
        );
        assert_eq!(buttons, (editable, editable), "{state:?} {phase:?}");
    }
}

#[gpui_kit::test]
fn an_open_title_input_closes_when_the_intent_stops_being_editable(cx: &mut TestAppContext) {
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    retitle(cx, window, "Half typed");
    let polishing = changed(&draft, |i| i.phase = Phase::Polishing { pass: 2 });
    upsert(cx, &opened, &polishing);
    assert!(title_input(cx, window).is_none());
    assert_eq!(title(cx, window).as_deref(), Some("Fix zoom"));

    // Editable again: the title, not a stale input.
    let review = changed(&polishing, |i| i.phase = Phase::Review);
    upsert(cx, &opened, &review);
    assert!(title_input(cx, window).is_none());
    assert_eq!(title(cx, window).as_deref(), Some("Edit title: Fix zoom"));
}

// ---- Polish states -----------------------------------------------------------

#[gpui_kit::test]
fn polishing_shows_the_pass_and_no_review_controls(cx: &mut TestAppContext) {
    let polishing = intent("fix-zoom", IntentState::Draft, Phase::Polishing { pass: 1 });
    let opened = open_detail(cx, &polishing);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, POLISHING_ID).as_deref(),
        Some("Polishing… (pass 1 of 2)")
    );
    assert_eq!(
        label_of(cx, window, DETAIL_STATE_ID).as_deref(),
        Some("Polishing")
    );
    assert!(!is_drawn(cx, window, POLISH_FAILED_ID));
    assert!(!is_drawn(cx, window, SEND_ID));
    for kind in SectionKind::ALL {
        assert!(!is_drawn(cx, window, section_header_id(kind)), "{kind:?}");
    }
    assert_eq!(
        body_source(cx, &opened).as_deref(),
        Some("Seed of fix-zoom"),
        "the blank body shows the seed"
    );

    let review = changed(&polishing, |i| i.phase = Phase::Review);
    upsert(cx, &opened, &review);
    assert!(!is_drawn(cx, window, POLISHING_ID));
    for kind in SectionKind::ALL {
        assert!(is_drawn(cx, window, section_header_id(kind)), "{kind:?}");
    }
}

#[gpui_kit::test]
fn a_failed_polish_offers_try_again(cx: &mut TestAppContext) {
    let failed = intent(
        "fix-zoom",
        IntentState::Draft,
        Phase::Failed {
            pass: 2,
            message: "the harness timed out".into(),
        },
    );
    let opened = open_detail(cx, &failed);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, POLISH_FAILED_ID).as_deref(),
        Some("Polish failed: the harness timed out")
    );
    assert_eq!(role_of(cx, window, POLISH_FAILED_ID), Some(Role::Status));
    assert_eq!(label_of(cx, window, RETRY_ID).as_deref(), Some("Try again"));
    assert!(enabled_button(cx, window, RETRY_ID));
    assert!(!is_drawn(cx, window, POLISHING_ID));

    click(cx, window, RETRY_ID);
    assert_eq!(calls(&opened), [IntentCall::Retry(failed.id)]);
    assert_eq!(busy(cx, &opened), Some(Busy::Retry));
    assert!(!enabled_button(cx, window, RETRY_ID), "busy");
    click(cx, window, RETRY_ID);
    assert_eq!(calls(&opened).len(), 1, "one retry per press");

    let retried = changed(&failed, |i| i.phase = Phase::Polishing { pass: 2 });
    opened.fake.answer(Ok(retried.clone()));
    upsert(cx, &opened, &retried);
    assert!(!is_drawn(cx, window, POLISH_FAILED_ID));
    assert_eq!(
        label_of(cx, window, POLISHING_ID).as_deref(),
        Some("Polishing… (pass 2 of 2)")
    );
}

#[gpui_kit::test]
fn a_pass_refused_for_the_agent_s_environment_opens_settings_secrets(cx: &mut TestAppContext) {
    // A pass that failed otherwise: no button, and a hidden character reads
    // as a space.
    let timed_out = intent(
        "fix-zoom",
        IntentState::Draft,
        Phase::Failed {
            pass: 1,
            message: "polish pass 1 timed out;\u{202e} retry".into(),
        },
    );
    let opened = open_detail(cx, &timed_out);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, POLISH_FAILED_ID).as_deref(),
        Some("Polish failed: polish pass 1 timed out; retry")
    );
    assert!(is_drawn(cx, window, RETRY_ID));
    assert!(!is_drawn(cx, window, POLISH_SECRETS_ID));

    // A pass refused because the agent's environment does not resolve.
    let message = "polish pass 1 could not start: the agent's environment could not be put \
                   together: GH_TOKEN (Fake Vault is not signed in). See Settings, Secrets.";
    let refused = changed(&timed_out, |i| {
        i.phase = Phase::Failed {
            pass: 1,
            message: message.into(),
        }
    });
    upsert(cx, &opened, &refused);
    assert_eq!(
        label_of(cx, window, POLISH_FAILED_ID),
        Some(polish_failed_text(message))
    );
    with_window(cx, window, |window, _| {
        let retry = window.find(RETRY_ID).bounds();
        let button = window.find(POLISH_SECRETS_ID);
        assert_eq!(button.role(), Some(Role::Button));
        assert_eq!(button.label(), Some(OPEN_SECRETS_LABEL));
        // After Try again, in its row, or under it where the pane is too
        // narrow for both, and inside the pane.
        let bounds = button.bounds();
        let beside = bounds.left() >= retry.right() && bounds.top() < retry.bottom();
        let under = bounds.left() == retry.left() && bounds.top() >= retry.bottom();
        assert!(beside || under, "{bounds:?} follows Try again {retry:?}");
        let column = window.find(DETAIL_SCROLL_ID).bounds();
        assert!(bounds.right() <= column.right(), "{bounds:?} in {column:?}");
    });
    assert!(enabled_button(cx, window, RETRY_ID), "Try again stays");

    click(cx, window, POLISH_SECRETS_ID);
    assert!(on_settings_secrets(cx, &opened));
    assert!(calls(&opened).is_empty(), "nothing is sent");
    assert_eq!(screen(cx, &opened), Screen::Detail(refused.id));

    // The keyboard reaches it.
    click(cx, window, RailEntry::Intents.element_id());
    assert!(!on_settings_secrets(cx, &opened));
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);
    tab_to(cx, window, POLISH_SECRETS_ID);
    press(cx, window, "space");
    assert!(on_settings_secrets(cx, &opened));
    assert!(calls(&opened).is_empty());
}

/// Whether the right dock shows Settings with the Secrets section expanded.
fn on_settings_secrets(cx: &mut TestAppContext, opened: &Opened) -> bool {
    opened.state.read_with(cx, |state, cx| {
        state.right_view(cx) == RightView::Entry(RailEntry::Settings)
            && state.right_dock_open()
            && state.settings_section_expanded(SettingsSection::Secrets)
    })
}

/// Tab until `id` has the keyboard focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) {
    for _ in 0..80 {
        let focused = with_window(cx, window, |window, _| {
            window.try_find(id).and_then(|element| element.focused())
        });
        if focused == Some(true) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id:?}");
}

// ---- Leaving -----------------------------------------------------------------

#[gpui_kit::test]
fn back_returns_to_the_list(cx: &mut TestAppContext) {
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail(cx, &draft);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, DETAIL_BACK_ID).as_deref(),
        Some("Intents")
    );
    click(cx, window, DETAIL_BACK_ID);
    assert_eq!(screen(cx, &opened), Screen::List);
    assert!(is_drawn(cx, window, INTENT_LIST_ID));
    assert!(!is_drawn(cx, window, DETAIL_BODY_ID));
}

#[gpui_kit::test]
fn a_command_finishing_after_its_screen_is_left_stays_off_the_new_screen(cx: &mut TestAppContext) {
    // A command still in flight when the user leaves its screen runs to its
    // end and frees the controls, but its failure is not shown elsewhere.
    let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
    let opened = open_detail_with(cx, &draft, Some(Duration::from_secs(5)));
    let window = opened.window;

    choose_kind(cx, window, IntentKind::Bug);
    assert_eq!(busy(cx, &opened), Some(Busy::Kind));
    click(cx, window, DETAIL_BACK_ID);
    assert_eq!(screen(cx, &opened), Screen::List);
    assert_eq!(busy(cx, &opened), Some(Busy::Kind), "still running");
    opened.fake.answer(Err(FakeIntents::api_error(
        409,
        "invalid_state",
        "intent is not editable",
    )));
    frame(cx, window);
    assert_eq!(busy(cx, &opened), None, "the controls are free");
    assert_eq!(error_line(cx, window), None, "not on the list");
    click(cx, window, intent_card_id(draft.id));
    assert_eq!(error_line(cx, window), None, "nor back on the detail");

    // The same for a command the daemon never answers.
    choose_kind(cx, window, IntentKind::Refactor);
    assert_eq!(busy(cx, &opened), Some(Busy::Kind));
    click(cx, window, DETAIL_BACK_ID);
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(busy(cx, &opened), None);
    assert_eq!(error_line(cx, window), None);

    // On the screen that sent it, the failure shows.
    click(cx, window, intent_card_id(draft.id));
    choose_kind(cx, window, IntentKind::Maintenance);
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(error_line(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(calls(&opened).len(), 3);
}

// ---- Also works in -----------------------------------------------------------

/// The daemon's sentence when it refuses an intent's other repositories.
const INVALID_REPOSITORIES_TEXT: &str = "The other repositories of an intent must be repositories \
    of this runtime with source control, other than its own, each named once, at most 30.";

/// `shop-web`, `shop-api`, `shop-docs` (a plain folder) and `shop-meta`, at
/// `/path/to/<name>`.
fn shop_repos() -> (Repo, Repo, Repo, Repo) {
    let docs = Repo {
        source_control: None,
        ..git_repo(RepoId::new(), "/path/to/shop-docs")
    };
    (
        git_repo(RepoId::new(), "/path/to/shop-web"),
        git_repo(RepoId::new(), "/path/to/shop-api"),
        docs,
        git_repo(RepoId::new(), "/path/to/shop-meta"),
    )
}

/// A worktree default with no sandbox: new agents get working copies.
fn worktree() -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Worktree,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

/// As [`open_detail`], with `repos` in the model and, when given, the
/// feedback settings naming `meta` and the agent defaults loaded.
fn open_detail_in(
    cx: &mut TestAppContext,
    intent: &Intent,
    repos: Vec<Repo>,
    meta: Option<RepoId>,
    defaults: Option<AgentDefaults>,
) -> Opened {
    let mut model = model_with(vec![intent.clone()], vec![], repos);
    if let Some(meta) = meta {
        model.apply(Action::FeedbackSettingsLoaded(FeedbackSettings {
            meta_repo_id: Some(meta),
        }));
    }
    if let Some(defaults) = defaults {
        model.apply(Action::AgentDefaultsLoaded(defaults));
    }
    let opened = open_model(cx, model, None);
    click(cx, opened.window, intent_card_id(intent.id));
    assert_eq!(screen(cx, &opened), Screen::Detail(intent.id));
    opened
}

/// Presses `id` as raw mouse events on a fresh frame, after `meanwhile` runs and before the next
/// frame: the press lands on what that frame drew. (The test's own `click` draws a frame first.)
fn press_on_the_drawn_frame(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    meanwhile: impl FnOnce(&mut gpui_kit::App),
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        let position = window.find(id).bounds().center();
        meanwhile(cx);
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        window.dispatch_event(up.to_platform_input(), cx);
    });
    frame(cx, window);
}

fn more_repos_patch(list: Vec<RepoId>) -> Patch {
    Patch {
        more_repo_ids: Some(list),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn the_detail_lists_the_other_repositories_with_meta_ticked_and_fixed(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let opened = open_detail_in(
        cx,
        &draft,
        vec![web.clone(), api.clone(), docs.clone(), meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, DETAIL_REPO_ID).as_deref(),
        Some("In shop-web")
    );
    assert_eq!(
        label_of(cx, window, ALSO_WORKS_IN_ID).as_deref(),
        Some(ALSO_WORKS_IN)
    );
    assert_eq!(
        boxes(cx, window, &[api.id, meta.id]),
        [
            drawn("shop-api", false, false),
            drawn("shop-meta (META, always included)", true, true),
        ]
    );
    assert!(!is_drawn(cx, window, also_works_in_item_id(docs.id)));
    assert!(!is_drawn(cx, window, also_works_in_item_id(web.id)));
}

#[gpui_kit::test]
fn a_tick_sends_the_list_with_that_repository_and_moves_on_the_daemon_s_copy(
    cx: &mut TestAppContext,
) {
    let (web, api, docs, meta) = shop_repos();
    let gone = RepoId::new();
    let draft = Intent {
        repo_id: web.id,
        more_repo_ids: vec![meta.id, gone],
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let opened = open_detail_in(
        cx,
        &draft,
        vec![web, api.clone(), docs, meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    let window = opened.window;
    assert_eq!(
        boxes(cx, window, &[api.id, meta.id]),
        [
            drawn("shop-api", false, false),
            drawn("shop-meta", true, false)
        ],
        "a META the intent names is an ordinary ticked row"
    );
    click(cx, window, also_works_in_item_id(api.id));
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(
            draft.id,
            more_repos_patch(vec![meta.id, api.id])
        )]
    );
    assert_eq!(busy(cx, &opened), Some(Busy::Repos));
    assert_eq!(
        boxes(cx, window, &[api.id]),
        [drawn("shop-api", false, true)],
        "nothing moves before the daemon's copy, and no box changes while it is sent"
    );
    let next = changed(&draft, |i| i.more_repo_ids = vec![meta.id, api.id]);
    opened.fake.answer(Ok(next.clone()));
    upsert(cx, &opened, &next);
    assert_eq!(
        boxes(cx, window, &[api.id]),
        [drawn("shop-api", true, false)]
    );

    // Unticking the named META un-names it; the planner then adds it as it
    // does to every intent.
    click(cx, window, also_works_in_item_id(meta.id));
    assert_eq!(
        calls(&opened)[1],
        IntentCall::Update(draft.id, more_repos_patch(vec![api.id])),
        "the list without META"
    );
    let last = changed(&next, |i| i.more_repo_ids = vec![api.id]);
    opened.fake.answer(Ok(last.clone()));
    upsert(cx, &opened, &last);
    assert_eq!(
        boxes(cx, window, &[meta.id]),
        [drawn("shop-meta (META, always included)", true, true)],
        "fixed again"
    );
    click(cx, window, also_works_in_item_id(meta.id));
    assert_eq!(calls(&opened).len(), 2, "the fixed row's box sends nothing");
}

#[gpui_kit::test]
fn while_new_agents_get_no_set_meta_is_a_row_as_any_other(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let repos = vec![web, api, docs, meta.clone()];
    let container = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    let opened = open_detail_in(cx, &draft, repos.clone(), Some(meta.id), Some(container));
    assert_eq!(
        boxes(cx, opened.window, &[meta.id]),
        [drawn("shop-meta", false, false)]
    );
    click(cx, opened.window, also_works_in_item_id(meta.id));
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(
            draft.id,
            more_repos_patch(vec![meta.id])
        )],
        "its tick sends its id"
    );

    // With no defaults loaded yet, META's row is as any other too.
    let opened = open_detail_in(cx, &draft, repos, Some(meta.id), None);
    assert_eq!(
        boxes(cx, opened.window, &[meta.id]),
        [drawn("shop-meta", false, false)]
    );
}

#[gpui_kit::test]
fn the_list_cannot_be_changed_while_the_intent_cannot(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let sent = Intent {
        repo_id: web.id,
        more_repo_ids: vec![api.id],
        ..intent("fix-login", IntentState::Sent, Phase::Review)
    };
    let opened = open_detail_in(
        cx,
        &sent,
        vec![web, api.clone(), docs, meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    assert_eq!(
        boxes(cx, opened.window, &[api.id]),
        [drawn("shop-api", true, true)]
    );
    click(cx, opened.window, also_works_in_item_id(api.id));
    assert!(calls(&opened).is_empty(), "a disabled box sends nothing");
}

#[gpui_kit::test]
fn a_tick_drawn_before_the_intent_stopped_being_editable_sends_nothing(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let opened = open_detail_in(
        cx,
        &draft,
        vec![web, api.clone(), docs, meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    let window = opened.window;
    // The press reaches the box's handler: on a draft it sends the list.
    press_on_the_drawn_frame(cx, window, also_works_in_item_id(api.id), |_| {});
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(draft.id, more_repos_patch(vec![api.id]))]
    );
    let next = changed(&draft, |i| i.more_repo_ids = vec![api.id]);
    opened.fake.answer(Ok(next.clone()));
    upsert(cx, &opened, &next);
    assert_eq!(busy(cx, &opened), None);

    // The intent is sent after the last frame and before the next: the box drawn then is still
    // enabled, and the press reaches its handler.
    let sent = changed(&next, |i| i.state = IntentState::Sent);
    let state = opened.state.clone();
    press_on_the_drawn_frame(cx, window, also_works_in_item_id(api.id), move |cx| {
        state.update(cx, |state, cx| {
            state.dispatch(Action::IntentUpserted(sent), cx)
        });
    });
    assert_eq!(calls(&opened).len(), 1, "no patch of a sent intent");
    assert_eq!(
        boxes(cx, window, &[api.id]),
        [drawn("shop-api", true, true)]
    );
}

#[gpui_kit::test]
fn the_boxes_are_disabled_while_another_command_is_in_flight(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let opened = open_detail_in(
        cx,
        &draft,
        vec![web, api.clone(), docs, meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    let window = opened.window;
    choose_kind(cx, window, IntentKind::Maintenance);
    assert_eq!(busy(cx, &opened), Some(Busy::Kind));
    assert_eq!(
        boxes(cx, window, &[api.id, meta.id]),
        [
            drawn("shop-api", false, true),
            drawn("shop-meta (META, always included)", true, true),
        ]
    );
    click(cx, window, also_works_in_item_id(api.id));
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(
            draft.id,
            kind_patch(IntentKind::Maintenance)
        )],
        "a box clicked while the kind is sent sends nothing"
    );
    opened.fake.answer(Ok(draft.clone()));
    frame(cx, window);

    retitle(cx, window, "Fix the login");
    press(cx, window, "enter");
    assert_eq!(busy(cx, &opened), Some(Busy::Title));
    assert_eq!(
        boxes(cx, window, &[api.id]),
        [drawn("shop-api", false, true)]
    );
    click(cx, window, also_works_in_item_id(api.id));
    assert_eq!(calls(&opened).len(), 2, "nor while the title is");
}

#[gpui_kit::test]
fn a_refused_list_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let opened = open_detail_in(
        cx,
        &draft,
        vec![web, api.clone(), docs, meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    let window = opened.window;
    assert_eq!(
        boxes(cx, window, &[api.id]),
        [drawn("shop-api", false, false)]
    );
    click(cx, window, also_works_in_item_id(api.id));
    assert_eq!(calls(&opened).len(), 1);
    opened.fake.answer(Err(FakeIntents::api_error(
        400,
        "invalid_repositories",
        INVALID_REPOSITORIES_TEXT,
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, INTENT_ERROR_ID).as_deref(),
        Some(INVALID_REPOSITORIES_TEXT)
    );
    assert_eq!(
        boxes(cx, window, &[api.id]),
        [drawn("shop-api", false, false)]
    );
}

#[gpui_kit::test]
fn a_runtime_with_no_other_repository_shows_no_list(cx: &mut TestAppContext) {
    let (web, api, _, meta) = shop_repos();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let opened = open_detail_in(cx, &draft, vec![web.clone()], None, Some(worktree()));
    assert!(!is_drawn(cx, opened.window, DETAIL_REPO_ID));
    assert!(!is_drawn(cx, opened.window, ALSO_WORKS_IN_ID));

    // An intent whose repository this runtime does not hold.
    let elsewhere = intent("fix-login", IntentState::Draft, Phase::Review);
    let opened = open_detail_in(
        cx,
        &elsewhere,
        vec![web, api.clone(), meta.clone()],
        Some(meta.id),
        Some(worktree()),
    );
    assert!(!is_drawn(cx, opened.window, DETAIL_REPO_ID));
    assert!(!is_drawn(cx, opened.window, ALSO_WORKS_IN_ID));
    assert!(!is_drawn(cx, opened.window, also_works_in_item_id(api.id)));
}

// ---- References ----------------------------------------------------------

/// Two References of a repository the model does not hold.
fn two_references(repo: RepoId) -> Vec<helmsmith_protocol::references::Reference> {
    use helmsmith_protocol::references::{Reference, ReferenceAt, ReferenceKind};
    ["docs/design.md", "docs/plan.md"]
        .into_iter()
        .map(|path| Reference {
            kind: ReferenceKind::Design,
            at: ReferenceAt::Repo {
                repo_id: repo,
                path: path.into(),
                commit: None,
            },
            anchor: None,
            label: None,
        })
        .collect()
}

/// A Complete intent with one accepted criterion and two References.
fn referring(state: IntentState) -> Intent {
    let mut i = intent("check-the-page", state, Phase::Review);
    i.content.criteria = vec![common::intents::item(
        "It reads well",
        helmsmith_protocol::intent::ItemStatus::Accepted,
    )];
    i.references = two_references(i.repo_id);
    i
}

#[gpui_kit::test]
fn references_show_under_the_criteria(cx: &mut TestAppContext) {
    let complete = referring(IntentState::Complete);
    let opened = open_detail(cx, &complete);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, detail_reference_line_id(0)).as_deref(),
        Some("design.md · Design · a repository not here")
    );
    assert_eq!(
        label_of(cx, window, detail_reference_line_id(1)).as_deref(),
        Some("plan.md · Design · a repository not here")
    );
    with_window(cx, window, |window, _| {
        let criteria = window
            .find(section_header_id(SectionKind::Criteria))
            .bounds()
            .origin
            .y;
        let references = window.find(DETAIL_REFERENCES_ID).bounds().origin.y;
        assert!(criteria < references, "below the criteria");
    });
    // No References, no section.
    let plain = intent("plain", IntentState::Complete, Phase::Review);
    let opened = open_detail(cx, &plain);
    assert!(!is_drawn(cx, opened.window, DETAIL_REFERENCES_ID));
}

#[gpui_kit::test]
fn removing_a_reference_patches_the_rest(cx: &mut TestAppContext) {
    let complete = referring(IntentState::Complete);
    let opened = open_detail(cx, &complete);
    click(cx, opened.window, detail_reference_remove_id(0));
    assert_eq!(
        calls(&opened),
        [IntentCall::Update(
            complete.id,
            Patch {
                references: Some(vec![complete.references[1].clone()]),
                ..Patch::default()
            }
        )]
    );
}

#[gpui_kit::test]
fn a_sent_intent_s_references_have_no_remove(cx: &mut TestAppContext) {
    for state in [
        IntentState::Sent,
        IntentState::Queued,
        IntentState::Resolved,
    ] {
        let sent = referring(state);
        let opened = open_detail(cx, &sent);
        let window = opened.window;
        assert!(
            is_drawn(cx, window, detail_reference_line_id(0)),
            "{state:?}"
        );
        assert!(
            !is_drawn(cx, window, detail_reference_remove_id(0)),
            "{state:?}"
        );
    }
    let draft = changed(&referring(IntentState::Draft), |i| i.phase = Phase::Review);
    let opened = open_detail(cx, &draft);
    assert!(is_drawn(cx, opened.window, detail_reference_remove_id(0)));
}
