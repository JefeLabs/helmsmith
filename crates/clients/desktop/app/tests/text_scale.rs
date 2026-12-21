//! Every region grows with the text scale: at the largest text size the
//! Settings pane offers (150%, through the real `set_appearance` path), each
//! piece of text lies inside the box drawn for it, nothing overlaps, and the
//! layout math the web engine relies on (the center rectangle, the status
//! bar's height) follows the same computed sizes.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use common::agent_tools::FakeAgentTools;
use common::hosts::git_repo;
use common::intents::{intent, model_with, FakeIntents};
use common::programs::{held, program_entry, status_of};
use common::ui::{
    agent, assert_wraps, fake_connection, open_shell_options, show_runtime, studio_of_two,
};
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, size, AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext,
    WindowHandle,
};
use helmsmith_center_host::PixelRect;
use helmsmith_desktop_app::app::agent_rows_vm::AgentMark;
use helmsmith_desktop_app::app::agent_tools_vm::{
    AgentTool, CHANGES_CUT, COPY_TIMED_OUT, NO_CHANGES,
};
use helmsmith_desktop_app::app::layout_store::{
    status_bar_height, title_bar_height, DEFAULT_RIGHT_DOCK_SIZE, MIN_DOCK_SIZE,
};
use helmsmith_desktop_app::app::link::{AgentCommands, LinkError};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::{CHANGED_FILES_PANEL, LEFT_PANE_ID, SETTINGS_PANEL};
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::update::{UpdateState, Updater};
use helmsmith_desktop_app::app::view_models::{
    center_rect, DotFill, LeftPaneMode, StatusMessage, MAKING_COPIES_TEXT, NEED_REPO_TEXT,
    NOT_CONNECTED_TEXT,
};
use helmsmith_desktop_app::app::views::agent_tools::{
    CHANGED_FILES_COPY_ID, CHANGED_FILES_COPY_NOTE_ID,
};
use helmsmith_desktop_app::app::views::agents::{
    agent_mark_id, agent_marker_id, agent_name_id, agent_program_id, agent_row_id, AGENT_CARD_ID,
    LEFT_PANE_CONTENT_ID, NEW_AGENT_ID, NEW_AGENT_NOTE_ID, ROW_DETAIL_ID, STATUS_DOT_ID, SWATCH_ID,
};
use helmsmith_desktop_app::app::views::chat_panel::chat_content_id;
use helmsmith_desktop_app::app::views::intents::{
    also_works_in_item_id, intent_card_id, CARD_META_ID, CREATE_SCREEN_ID, DETAIL_SCROLL_ID,
    INTENTS_NEW_ID, INTENT_LIST_ID,
};
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::settings::{
    picture_half_id, picture_part_id, repo_meta_copy_id, PicturePart, THEME_OPTIONS_ID,
};
use helmsmith_desktop_app::app::views::status_bar::{
    STATUS_BAR_ID, STATUS_TEXT_ID, STATUS_VERSION_ID,
};
use helmsmith_desktop_app::app::views::status_dot::dot_look_id;
use helmsmith_desktop_app::app::views::tab_strip::{tab_id, tab_title_id};
use helmsmith_desktop_app::app::views::title_bar::{TITLE_BAR_ID, TITLE_TEXT_ID, UPDATE_CHIP_ID};
use helmsmith_desktop_app::app::working_copies_vm::{meta_row_label, META_HOLDS_A_COPY};
use helmsmith_desktop_app::app::workspaces::RuntimeShape;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentCopy, AgentProgram, DeliverAnswer, Isolation, Repo,
};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState,
};
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, Intent, IntentState, Phase};
use helmsmith_protocol::program::{HoldReason, ProgramState};
use helmsmith_protocol::sandbox::{AgentSandbox, SandboxChoice, SandboxKind};
use helmsmith_theme::tokens::Appearance;

/// The largest text scale the design tokens allow.
const LARGEST: f64 = 1.5;
/// The smallest text scale the design tokens allow.
const SMALLEST: f64 = 0.85;

/// Always finds an update, so the chip shows.
struct UpdateAvailable;

impl Updater for UpdateAvailable {
    fn check(&self) -> LocalBoxFuture<'static, UpdateState> {
        async {
            UpdateState::Available {
                version: "9.9.9".into(),
            }
        }
        .boxed_local()
    }

    fn install(&self, _: String) -> LocalBoxFuture<'static, Result<(), String>> {
        futures::future::pending().boxed_local()
    }
}

/// A connected model with `agents`, each of them open in a tab.
fn connected_with_tabs(agents: &[Agent]) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// Opens the shell with an update available, the tabs' connection faked
/// and `agents` open in tabs, then sets the text scale to `scale` through
/// the Settings path.
fn open_at(
    cx: &mut TestAppContext,
    agents: &[Agent],
    scale: f64,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected_with_tabs(agents),
            updater: Some(Rc::new(UpdateAvailable)),
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        for agent in agents {
            state.dispatch(Action::OpenTab(agent.id), cx);
        }
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(
            window.rem_size(),
            px(16. * scale as f32),
            "the text scale reached the window"
        );
    })
    .unwrap();
    (window, state)
}

fn planets() -> Vec<Agent> {
    ["Mercury", "Venus", "Earth", "Mars"]
        .into_iter()
        .map(agent)
        .collect()
}

/// The text painted in the last frame inside the element `id`.
fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<(String, Bounds<Pixels>)> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| (text.text().to_owned(), text.bounds()))
        .collect()
}

/// `inner` lies inside `outer`, edges included, with a little slack for
/// sub-pixel rounding.
fn assert_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>, what: &str) {
    let slack = px(0.01);
    assert!(
        inner.top() >= outer.top() - slack
            && inner.bottom() <= outer.bottom() + slack
            && inner.left() >= outer.left() - slack
            && inner.right() <= outer.right() + slack,
        "{what}: {inner:?} is not inside {outer:?}"
    );
}

/// At `scale`, each agent row holds its name, its second line (Mercury's is
/// a title of 200 characters with no space) and its status dot; the second
/// line starts under the name; and no two rows overlap.
fn assert_agent_rows_hold_their_two_lines(cx: &mut TestAppContext, scale: f64) {
    let mut long = intent("long-title", IntentState::Sent, Phase::Review);
    long.content.title = "Wide".repeat(50);
    let mut agents = planets();
    agents[0].intent_id = Some(long.id);
    let (window, state) = open_at(cx, &agents, scale);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![long.clone()]), cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mut rows = Vec::new();
        for agent in &agents {
            let id = agent_row_id(agent.id);
            let row = window.find(id.clone()).bounds();
            let texts = texts_within(window, &id);
            assert_eq!(texts.len(), 2, "name and second line: {texts:?}");
            for (text, bounds) in &texts {
                assert_inside(*bounds, row, text);
            }
            let name = texts[0].1;
            let detail = window.within(id.clone()).find(ROW_DETAIL_ID).bounds();
            assert!(
                (f32::from(detail.left()) - f32::from(name.left())).abs() <= 1.,
                "the second line {detail:?} starts under the name {name:?}"
            );
            let dot = window.within(id).find(STATUS_DOT_ID).bounds();
            assert_inside(dot, row, "status dot");
            rows.push(row);
        }
        let mercury = texts_within(window, &agent_row_id(agents[0].id));
        assert_eq!(mercury[1].0, long.content.title, "the title is drawn");
        // Same creation time: the list orders them by id, so by position here.
        rows.sort_by(|a, b| {
            a.top()
                .partial_cmp(&b.top())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for pair in rows.windows(2) {
            assert!(
                pair[0].bottom() <= pair[1].top(),
                "rows overlap: {:?} then {:?}",
                pair[0],
                pair[1]
            );
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn agent_rows_hold_their_two_lines_and_never_overlap_at_the_largest_text(cx: &mut TestAppContext) {
    assert_agent_rows_hold_their_two_lines(cx, LARGEST);
}

#[gpui_kit::test]
fn agent_rows_hold_their_two_lines_at_the_smallest_text(cx: &mut TestAppContext) {
    assert_agent_rows_hold_their_two_lines(cx, SMALLEST);
}

/// How far a shape may reach from its dot's centre: 0.7 of the 8 px box.
const SHAPE_REACH: f32 = 0.7 * 8.;

/// At `scale`, with build box shown, each row's dot is build box's triangle,
/// and the square a shape may reach about the dot's centre lies inside the
/// row and left of the name.
fn assert_a_shape_lies_inside_its_row(cx: &mut TestAppContext, scale: f64) {
    let agents = planets();
    let (window, state) = open_at(cx, &agents, scale);
    let (list, studio, _, build_box) = studio_of_two();
    show_runtime(cx, &state, &list, &studio, &build_box);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for agent in &agents {
            let id = agent_row_id(agent.id);
            let look = dot_look_id(RuntimeShape::Triangle, DotFill::Ring);
            assert!(
                window
                    .within(id.clone())
                    .within(STATUS_DOT_ID)
                    .try_find(look.clone())
                    .is_some(),
                "{}: the dot holds {look:?}",
                agent.name
            );
            let row = window.find(id.clone()).bounds();
            let centre = window
                .within(id.clone())
                .find(STATUS_DOT_ID)
                .bounds()
                .center();
            let reach = px(SHAPE_REACH);
            let region = Bounds::from_corners(
                point(centre.x - reach, centre.y - reach),
                point(centre.x + reach, centre.y + reach),
            );
            assert_inside(region, row, "the shape's reach");
            let name = window.within(id).find(agent_name_id(agent.id)).bounds();
            assert!(
                region.right() < name.left(),
                "{}: the shape's reach {region:?} meets the name {name:?}",
                agent.name
            );
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// Six agents, one of each kind of line 1, named longer than 4 rem: plain;
/// in a container; in a container with agy held; in a container with Codex,
/// which cannot run; in Strands Box with agy held; in Docker Sandboxes with
/// agy held.
fn six_kinds_of_line_1() -> Vec<Agent> {
    let named = |n: usize, program: AgentProgram| Agent {
        program,
        ..agent(&format!("Andromeda-{n}"))
    };
    let contained = |n: usize, program: AgentProgram| Agent {
        isolation: Isolation::Container,
        ..named(n, program)
    };
    let sandboxed = |n: usize, provider: SandboxKind| Agent {
        sandbox: Some(AgentSandbox {
            provider,
            policy: None,
        }),
        ..named(n, AgentProgram::Agy)
    };
    vec![
        named(1, AgentProgram::ClaudeCode),
        contained(2, AgentProgram::ClaudeCode),
        contained(3, AgentProgram::Agy),
        contained(4, AgentProgram::Codex),
        sandboxed(5, SandboxKind::StrandsBox),
        sandboxed(6, SandboxKind::DockerSandboxes),
    ]
}

/// Each part of line 1 of `agent`'s row that is drawn (its dot, its name,
/// its program's words and its mark) and each text painted in the row lies
/// inside the row.
fn assert_line_1_inside(window: &mut gpui_kit::Window, agent: &Agent, what: &str) {
    let id = agent_row_id(agent.id);
    let row = window.find(id.clone()).bounds();
    let dot = window.within(id.clone()).find(STATUS_DOT_ID).bounds();
    assert_inside(dot, row, &format!("{what}: the dot"));
    let mut parts = vec![
        ("the name", agent_name_id(agent.id)),
        ("the program", agent_program_id(agent.id)),
    ];
    parts.extend(
        [
            AgentMark::Container,
            AgentMark::StrandsBox,
            AgentMark::DockerSandboxes,
        ]
        .map(|mark| (mark.label(), agent_mark_id(agent.id, mark))),
    );
    for (part, element) in parts {
        if let Some(drawn) = window.try_find(element) {
            assert_inside(drawn.bounds(), row, &format!("{what}: {part}"));
        }
    }
    for (text, bounds) in texts_within(window, &id) {
        assert_inside(bounds, row, &format!("{what}: {text}"));
    }
}

/// At `scale`, with Claude Code the runtime's default, agy held and Codex
/// unable to run, line 1 of each of the six kinds of row lies inside its
/// row with the pane at 240, 130 and 100 px, and with the pane drawn
/// narrower than its width in a window too narrow for it beside the center.
fn assert_line_1_stays_inside_its_row(cx: &mut TestAppContext, scale: f64) {
    let agents = six_kinds_of_line_1();
    let (window, state) = open_at(cx, &agents, scale);
    let programs = status_of(vec![
        program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
        held(
            program_entry(AgentProgram::Agy, ProgramState::Ok),
            HoldReason::Refused,
            None,
        ),
        program_entry(AgentProgram::Codex, ProgramState::Unsupported),
    ]);
    state.update(cx, |state, cx| {
        state.dispatch(Action::AgentDefaultsLoaded(AgentDefaults::default()), cx);
        state.dispatch(Action::ProgramsLoaded(programs), cx);
    });
    for width in [240., 130., 100.] {
        state.update(cx, |state, cx| state.set_left_expanded_width(px(width), cx));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let pane = window.find(LEFT_PANE_ID).bounds().size.width;
            assert_eq!(pane, px(width), "the pane is drawn as wide as asked");
            for agent in &agents {
                assert_line_1_inside(window, agent, &format!("{} at {width} px", agent.name));
            }
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
    }
    state.update(cx, |state, cx| state.set_left_expanded_width(px(240.), cx));
    cx.simulate_window_resize(window.into(), size(px(560.), px(800.)));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let pane = window.find(LEFT_PANE_ID).bounds().size.width;
        assert!(pane < px(240.), "the pane is drawn narrower: {pane:?}");
        for agent in &agents {
            assert_line_1_inside(window, agent, &format!("{} at {pane:?}", agent.name));
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    let kept = state.read_with(cx, |state, _| state.left_pane_layout().expanded_width);
    assert_eq!(kept, px(240.), "the pane keeps its width");
}

#[gpui_kit::test]
fn line_1_stays_inside_its_row_at_every_width(cx: &mut TestAppContext) {
    assert_line_1_stays_inside_its_row(cx, 1.0);
}

#[gpui_kit::test]
fn line_1_stays_inside_its_row_at_every_width_at_the_largest_text(cx: &mut TestAppContext) {
    assert_line_1_stays_inside_its_row(cx, LARGEST);
}

#[gpui_kit::test]
fn a_shape_lies_inside_its_row_at_the_smallest_text(cx: &mut TestAppContext) {
    assert_a_shape_lies_inside_its_row(cx, SMALLEST);
}

#[gpui_kit::test]
fn a_shape_lies_inside_its_row_at_the_largest_text(cx: &mut TestAppContext) {
    assert_a_shape_lies_inside_its_row(cx, LARGEST);
}

/// Opens the shell at `scale` with `queued` Queued and Claude Code, the
/// runtime's default, unable to run, shows the Intents pane and makes the
/// right dock `dock_size` wide.
fn open_a_blocked_card(
    cx: &mut TestAppContext,
    queued: &Intent,
    scale: f64,
    dock_size: Pixels,
) -> WindowHandle<Root> {
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected_with_tabs(&[]),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let cannot_run = program_entry(AgentProgram::ClaudeCode, ProgramState::Unsupported);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![queued.clone()]), cx);
        state.dispatch(Action::ProgramsLoaded(status_of(vec![cannot_run])), cx);
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(RailEntry::Intents.element_id(), cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        dock.update(cx, |dock, cx| {
            dock.set_dock_size(DockPlacement::Right, dock_size, window, cx)
        });
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    window
}

/// At `scale`, with the Intents pane at its narrowest (the right dock at its
/// least width) and Claude Code, the runtime's default, unable to run, the
/// card of a Queued intent with no program of its own begins its meta with
/// "Claude Code (cannot run)" and its state; the meta and each text painted
/// in the card lie inside the card, and the card inside the list.
fn assert_an_intent_card_holds_its_meta_in_the_narrowest_pane(cx: &mut TestAppContext, scale: f64) {
    let queued = intent("fix-the-zoom", IntentState::Queued, Phase::Review);
    let window = open_a_blocked_card(cx, &queued, scale, MIN_DOCK_SIZE);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.rem_size(), px(16. * scale as f32), "the text scale");
        let list = window.find(INTENT_LIST_ID).bounds();
        assert!(
            list.size.width <= MIN_DOCK_SIZE && list.size.width > px(80.),
            "the pane is at its narrowest: {list:?}"
        );
        let id = intent_card_id(queued.id);
        let card = window.find(id.clone()).bounds();
        assert_inside(card, list, "the card");
        let meta = window.within(id.clone()).find(CARD_META_ID);
        assert!(
            meta.value()
                .is_some_and(|text| text.starts_with("Claude Code (cannot run) | Queued | ")),
            "the meta begins with the default program, why, and the state: {:?}",
            meta.value()
        );
        assert_inside(meta.bounds(), card, "the meta");
        for (text, bounds) in texts_within(window, &id) {
            assert_inside(bounds, card, &text);
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn an_intent_card_holds_its_meta_in_the_narrowest_pane(cx: &mut TestAppContext) {
    assert_an_intent_card_holds_its_meta_in_the_narrowest_pane(cx, 1.0);
}

#[gpui_kit::test]
fn an_intent_card_holds_its_meta_in_the_narrowest_pane_at_the_largest_text(
    cx: &mut TestAppContext,
) {
    assert_an_intent_card_holds_its_meta_in_the_narrowest_pane(cx, LARGEST);
}

/// `text_xs`, in rems: the size of a card's meta.
const TEXT_XS: f32 = 0.75;

/// How wide `text` is in one run of the theme's font at `rems` of the
/// window's rem size: its width when nothing cuts it.
fn run_width(window: &gpui_kit::Window, cx: &gpui_kit::App, text: &str, rems: f32) -> Pixels {
    let mut style = window.text_style();
    style.font_family = cx.theme().font_family.clone();
    window
        .text_system()
        .shape_line(
            text.to_owned().into(),
            window.rem_size() * rems,
            &[style.to_run(text.len())],
            None,
        )
        .width
}

/// At the Intents pane's default width and 100% text, a blocked card shows
/// its program's warning and its state whole: the meta up to the end of the
/// later of the two, with the ellipsis a cut line ends with, is no wider than
/// the meta's box. Claude Code is the longest program's name, "(cannot run)"
/// the longer warning and "Queued" the longer state, so no blocked card
/// needs more.
#[gpui_kit::test]
fn a_blocked_card_shows_its_warning_and_state_whole_at_the_default_width(cx: &mut TestAppContext) {
    let queued = intent("fix-the-zoom", IntentState::Queued, Phase::Review);
    let window = open_a_blocked_card(cx, &queued, 1.0, DEFAULT_RIGHT_DOCK_SIZE);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.rem_size(), px(16.), "100% text");
        let list = window.find(INTENT_LIST_ID).bounds();
        assert!(
            list.size.width <= DEFAULT_RIGHT_DOCK_SIZE
                && list.size.width > DEFAULT_RIGHT_DOCK_SIZE - px(8.),
            "the pane is at its default width: {list:?}"
        );
        let meta = window.within(intent_card_id(queued.id)).find(CARD_META_ID);
        let text = meta
            .value()
            .unwrap_or_else(|| panic!("the meta is drawn"))
            .to_owned();
        let end_of = |words: &str| {
            text.find(words)
                .map(|at| at + words.len())
                .unwrap_or_else(|| panic!("the meta holds {words:?}: {text}"))
        };
        let lead = &text[..end_of("Claude Code (cannot run)").max(end_of("Queued"))];
        let needed = run_width(window, cx, &format!("{lead}…"), TEXT_XS);
        let room = meta.bounds().size.width;
        assert!(
            needed <= room,
            "{lead:?} and the ellipsis need {needed:?}; the meta has {room:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// At `scale`, the card of an agent on a branch of 200 characters, working
/// on an intent whose title is 200 characters with no space and whose
/// description is 5000 characters that begin with a word of 200, lies inside
/// the window and holds every text: the title two lines, the description
/// four, the branch's detail one.
fn assert_agent_card_holds_a_long_description(cx: &mut TestAppContext, scale: f64) {
    let mut long = intent("long-description", IntentState::Sent, Phase::Review);
    long.content.title = "Wide".repeat(50);
    let mut description = "Long".repeat(50);
    while description.len() < 5000 {
        description.push_str(" words");
    }
    description.truncate(5000);
    long.content.current_behavior = description;
    let mut agents = planets();
    agents[0].intent_id = Some(long.id);
    agents[0].branch = Some("Twig".repeat(50));
    let (window, state) = open_at(cx, &agents, scale);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![long.clone()]), cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.hover(agent_row_id(agents[0].id), cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let card = window
            .try_find(AGENT_CARD_ID)
            .unwrap_or_else(|| panic!("the card shows"))
            .bounds();
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        assert_inside(card, viewport, "the card");
        let texts = texts_within(window, &ElementId::from(AGENT_CARD_ID));
        for (text, bounds) in &texts {
            let start: String = text.chars().take(12).collect();
            assert_inside(*bounds, card, &start);
        }
        let find = |start: &str| {
            texts
                .iter()
                .find(|(text, _)| text.starts_with(start))
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("{start:?} is drawn in the card"))
        };
        // A detail's label is one line of the body's size; the description
        // fills four of them, then is cut.
        let line = find("Runtime").size.height;
        let body = find("LongLong");
        assert!(
            (f32::from(body.size.height) - f32::from(line) * 4.).abs() <= 0.5,
            "the description {body:?} is 4 lines of {line:?}"
        );
        // Every line of the card is as tall: the title fills two, then is cut.
        let title = find("WideWide");
        assert!(
            (f32::from(title.size.height) - f32::from(line) * 2.).abs() <= 0.5,
            "the title {title:?} is 2 lines of {line:?}"
        );
        // The branch's detail is cut to one line inside the card (checked
        // above with every text).
        let folder = find("Worktree · TwigTwig");
        assert!(
            (f32::from(folder.size.height) - f32::from(line)).abs() <= 0.5,
            "the folder {folder:?} is 1 line of {line:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn an_agent_card_holds_a_long_description_at_the_largest_text(cx: &mut TestAppContext) {
    assert_agent_card_holds_a_long_description(cx, LARGEST);
}

#[gpui_kit::test]
fn an_agent_card_holds_a_long_description_at_the_smallest_text(cx: &mut TestAppContext) {
    assert_agent_card_holds_a_long_description(cx, SMALLEST);
}

#[gpui_kit::test]
fn compact_markers_hold_their_initials_at_the_largest_text(cx: &mut TestAppContext) {
    let agents = planets();
    let (window, state) = open_at(cx, &agents, LARGEST);
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let mut markers = Vec::new();
        for agent in &agents {
            let id = agent_marker_id(agent.id);
            let marker = window.find(id.clone()).bounds();
            let swatch = window.within(id.clone()).find(SWATCH_ID).bounds();
            assert_inside(swatch, marker, "swatch");
            let texts = texts_within(window, &id);
            assert_eq!(texts.len(), 1, "the initial: {texts:?}");
            assert_inside(texts[0].1, swatch, &texts[0].0);
            markers.push(marker);
        }
        markers.sort_by(|a, b| a.top().partial_cmp(&b.top()).unwrap());
        for pair in markers.windows(2) {
            assert!(pair[0].bottom() <= pair[1].top(), "{pair:?}");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_status_bar_holds_its_text_at_the_largest_text(cx: &mut TestAppContext) {
    let (window, state) = open_at(cx, &[], LARGEST);
    state.update(cx, |state, cx| {
        state.set_status(StatusMessage::error("Something went wrong"), cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find(STATUS_BAR_ID).bounds();
        assert_eq!(bar.size.height, status_bar_height(window.rem_size()));
        assert!(bar.size.height > px(24.), "the bar grew: {bar:?}");
        assert_eq!(bar.bottom(), window.viewport_size().height);
        assert_inside(window.find(STATUS_TEXT_ID).bounds(), bar, "message");
        assert_inside(window.find(STATUS_VERSION_ID).bounds(), bar, "version");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_title_bar_and_its_update_chip_hold_their_text_at_the_largest_text(cx: &mut TestAppContext) {
    let (window, _) = open_at(cx, &[], LARGEST);
    cx.update_window(window.into(), |_, window, _| {
        let bar = window.find(TITLE_BAR_ID).bounds();
        assert_eq!(bar.size.height, title_bar_height(window.rem_size()));
        assert!(bar.size.height > px(34.), "the bar grew: {bar:?}");
        assert_inside(window.find(TITLE_TEXT_ID).bounds(), bar, "title");
        let chip = window.find(UPDATE_CHIP_ID).bounds();
        assert_inside(chip, bar, "chip");
        let label = texts_within(window, &ElementId::from(UPDATE_CHIP_ID));
        assert_eq!(label.len(), 1, "{label:?}");
        assert_inside(label[0].1, chip, &label[0].0);
    })
    .unwrap();
}

#[gpui_kit::test]
fn tab_titles_fit_their_tabs_at_the_largest_text(cx: &mut TestAppContext) {
    let agents = planets();
    let (window, _) = open_at(cx, &agents, LARGEST);
    cx.update_window(window.into(), |_, window, _| {
        for agent in &agents {
            let tab = window.find(tab_id(agent.id)).bounds();
            let title = window.find(tab_title_id(agent.id)).bounds();
            assert_inside(title, tab, &agent.name);
        }
    })
    .unwrap();
}

/// What the gallery's card `card` pictures the window with: System's two
/// halves, or each part of one window's picture.
fn picture_boxes(window: &mut gpui_kit::Window, card: &ElementId) -> Vec<Bounds<Pixels>> {
    let mut gallery = window.within(THEME_OPTIONS_ID);
    let card = gallery.within(card.clone());
    let halves: Vec<Bounds<Pixels>> = [Appearance::Light, Appearance::Dark]
        .into_iter()
        .filter_map(|half| card.try_find(picture_half_id(half)))
        .map(|half| half.bounds())
        .collect();
    if !halves.is_empty() {
        return halves;
    }
    PicturePart::ALL
        .into_iter()
        .filter_map(|part| card.try_find(picture_part_id(part)))
        .map(|part| part.bounds())
        .collect()
}

/// How far the test text system advances for each character, in ems: the
/// same in every font.
const TEST_ADVANCE_EM: f32 = 0.6;
/// The card names' size, in rems (`text_xs`).
const CARD_NAME_REM: f32 = 0.75;

/// Sets the text scale and the font through the Settings path, then draws.
fn choose_scale_and_font(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    (scale, font): (f64, &str),
) {
    state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        settings.font = font.to_owned();
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// Each card's name, the box the name is laid out in and the card's box, in
/// the gallery's order, after checking that each card holds its picture.
fn card_names(window: &mut gpui_kit::Window) -> Vec<(String, Bounds<Pixels>, Bounds<Pixels>)> {
    let gallery = ElementId::from(THEME_OPTIONS_ID);
    let mut names = Vec::new();
    for name in ["System", "Smith Light", "Smith Dark"] {
        let found = window.within(THEME_OPTIONS_ID).find_by_label(name);
        let Some(id) = found.path().last().cloned() else {
            panic!("the card {name} has an id");
        };
        let card = found.bounds();
        let picture = picture_boxes(window, &id);
        assert!(!picture.is_empty(), "{name}'s card holds a picture");
        for part in picture {
            assert_inside(part, card, &format!("{name}'s picture"));
        }
        let texts: Vec<(String, Bounds<Pixels>)> = test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&gallery) && text.path().contains(&id))
            .map(|text| (text.text().to_owned(), text.bounds()))
            .collect();
        let [(text, bounds)] = texts.as_slice() else {
            panic!("the card {name} shows its name once: {texts:?}");
        };
        assert_eq!(text, name);
        names.push((text.clone(), *bounds, card));
    }
    names
}

#[gpui_kit::test]
fn the_theme_cards_show_their_whole_names_in_both_fonts(cx: &mut TestAppContext) {
    let (window, state) = open_at(cx, &[], 1.0);
    for scale in [1.0, LARGEST] {
        for font in ["system", "mono"] {
            choose_scale_and_font(cx, window, &state, (scale, font));
            cx.update_window(window.into(), |_, window, _| {
                let what = format!("{font} at {scale}");
                let panel = window.find(SETTINGS_PANEL).bounds();
                let font_size = window.rem_size() * CARD_NAME_REM;
                let names = card_names(window);
                let run = |name: &str| font_size * (TEST_ADVANCE_EM * name.chars().count() as f32);
                // System's short name fits one line: the line's height.
                let (system, system_bounds, _) = &names[0];
                assert!(run(system) < system_bounds.size.width, "{what}: {system}");
                let line = system_bounds.size.height;
                for (name, bounds, card) in &names {
                    // A cut name keeps one line; a whole one takes as many
                    // lines as its run needs at the name's width, two at most.
                    let lines = ((run(name) - px(0.5)) / bounds.size.width).ceil().max(1.);
                    assert!(
                        bounds.size.height >= line * lines - px(0.5),
                        "{what}: {name} shows whole on {lines} lines: {bounds:?}"
                    );
                    assert!(
                        bounds.size.height <= line * 2. + px(0.5),
                        "{what}: {name} takes two lines at most: {bounds:?}"
                    );
                    assert_inside(*card, panel, &format!("{what}: {name}'s card"));
                }
                for (ix, (_, _, card)) in names.iter().enumerate() {
                    for (_, _, other) in &names[ix + 1..] {
                        assert!(
                            !card.intersects(other),
                            "{what}: {card:?} overlaps {other:?}"
                        );
                    }
                }
            })
            .unwrap_or_else(|e| panic!("the window: {e}"));
        }
    }
}

#[gpui_kit::test]
fn the_center_rect_is_the_content_area_at_the_largest_text(cx: &mut TestAppContext) {
    let agents = planets();
    let (window, state) = open_at(cx, &agents, LARGEST);
    let seen: Rc<RefCell<Vec<PixelRect>>> = Rc::default();
    state.update(cx, |state, cx| {
        let seen = seen.clone();
        state.set_center_bounds_listener(move |rect, _| seen.borrow_mut().push(rect), cx);
    });
    cx.run_until_parked();
    let mut expected = None;
    let shown = agents
        .last()
        .map_or_else(|| panic!("no agent"), |agent| agent.id);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let content = window.find(chat_content_id(shown)).bounds();
        let title = window.find(TITLE_BAR_ID).bounds();
        let bar = window.find(STATUS_BAR_ID).bounds();
        assert!(content.top() >= title.bottom());
        assert_eq!(
            content.bottom(),
            window.viewport_size().height - status_bar_height(window.rem_size()),
            "the content ends at the status bar's top"
        );
        assert_eq!(content.bottom(), bar.top());
        expected = Some(center_rect(
            content.origin.x.into(),
            content.origin.y.into(),
            content.size.width.into(),
            content.size.height.into(),
            window.scale_factor(),
        ));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(seen.borrow().last().copied(), expected);
}

/// Opens the shell on `agent`, working in `repo`, whose changes are answered with `answer`,
/// with its tab open and the text scale set to `scale` as [`open_at`] sets it, then shows
/// Changed files.
fn open_changes_at(
    cx: &mut TestAppContext,
    scale: f64,
    agent: &Agent,
    repo: Repo,
    answer: AgentChanges,
) -> WindowHandle<Root> {
    let tools = Rc::new(FakeAgentTools::default());
    tools.answer_changes(agent.id, Ok(answer));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: model_with(vec![], vec![agent.clone()], vec![repo]),
            connection_info: Some(fake_connection()),
            agent_tool_commands: Some(tools),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(agent.id), cx);
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.rem_size(),
            px(16. * scale as f32),
            "the text scale reached the window"
        );
        window.click(RailEntry::Agent(AgentTool::ChangedFiles).element_id(), cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    window
}

/// At the largest text, the heading of a working copy with a long name stays on one line
/// inside the Changed files panel.
#[gpui_kit::test]
fn a_long_copy_heading_stays_in_its_panel_at_the_largest_text(cx: &mut TestAppContext) {
    let repo = git_repo(RepoId::new(), "/path/to/alpha");
    let name = "shop-web-".repeat(12);
    let earth = Agent {
        repo_id: repo.id,
        has_set: true,
        working_copies: vec![AgentCopy {
            repo_id: repo.id,
            name: name.clone(),
            branch: Some("agent/earth-0a1b2c3d".into()),
            base: Some("main".into()),
        }],
        ..agent("Earth")
    };
    let answer = AgentChanges {
        copies: vec![CopyChanges {
            name,
            repo_id: repo.id,
            git: true,
            base: Some("main".into()),
            files: vec![],
            truncated: false,
            state: CopyState::Read,
            note: None,
        }],
    };
    let window = open_changes_at(cx, LARGEST, &earth, repo, answer);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let heading_id = ElementId::from((CHANGED_FILES_COPY_ID, 0_usize));
        let Some(heading) = window.try_find(heading_id.clone()).map(|h| h.bounds()) else {
            panic!("the copy's heading is not drawn");
        };
        let panel = window.find(CHANGED_FILES_PANEL).bounds();
        let texts = texts_within(window, &heading_id);
        assert!(!texts.is_empty(), "the heading paints no text");
        for (text, bounds) in texts {
            assert_inside(bounds, panel, &format!("the heading's text {text:?}"));
        }
        assert!(
            heading.size.height < window.rem_size() * 2.,
            "the heading is one line: {heading:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// The height of `text` drawn inside the element `id` on one line: its run is narrower than
/// its box.
fn one_line_of(window: &gpui_kit::Window, cx: &gpui_kit::App, id: ElementId, text: &str) -> Pixels {
    let texts = texts_within(window, &id);
    let Some((_, bounds)) = texts.iter().find(|(drawn, _)| drawn == text) else {
        panic!("{id:?} draws {text:?}: {texts:?}");
    };
    assert!(
        run_width(window, cx, text, TEXT_SM) < bounds.size.width,
        "{text:?} fits one line: {bounds:?}"
    );
    bounds.size.height
}

/// At the largest text, the line under a copy's heading (`Took too long to read. Press ↻ to
/// try again.`, the longest) and a copy's cut line wrap inside the Changed files panel, each
/// drawn once ([`assert_wraps`]). A line is measured on a text drawn the same way on one line:
/// a copy's `No changes yet.` for the copy's line, a row's path (a kit `Label`, as the cut line
/// is) for the cut line.
#[gpui_kit::test]
fn a_copy_s_lines_wrap_in_their_panel_at_the_largest_text(cx: &mut TestAppContext) {
    let repo = git_repo(RepoId::new(), "/path/to/shop-web");
    let copy =
        |name: &str, state: CopyState, files: Vec<ChangedFile>, truncated: bool| CopyChanges {
            name: name.into(),
            repo_id: repo.id,
            git: true,
            base: Some("main".into()),
            files,
            truncated,
            state,
            note: None,
        };
    let lib = ChangedFile {
        path: "src/lib.rs".into(),
        status: ChangeStatus::Modified,
        from: None,
        added: Some(1),
        removed: Some(0),
        binary: false,
    };
    let answer = AgentChanges {
        copies: vec![
            copy("shop-web", CopyState::Read, vec![lib], true),
            copy("shop-api", CopyState::TimedOut, vec![], false),
            copy("shop-meta", CopyState::Read, vec![], false),
        ],
    };
    let earth = Agent {
        repo_id: repo.id,
        has_set: true,
        working_copies: ["shop-web", "shop-api", "shop-meta"]
            .into_iter()
            .map(|name| AgentCopy {
                repo_id: repo.id,
                name: name.into(),
                branch: Some("agent/earth-0a1b2c3d".into()),
                base: Some("main".into()),
            })
            .collect(),
        ..agent("Earth")
    };
    let window = open_changes_at(cx, LARGEST, &earth, repo, answer);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let copy_line = one_line_of(
            window,
            cx,
            ElementId::from((CHANGED_FILES_COPY_NOTE_ID, 2_usize)),
            NO_CHANGES,
        );
        let label_line = one_line_of(
            window,
            cx,
            ElementId::from(("changed-files-row", 0_usize)),
            "src/lib.rs",
        );
        let panel = window.find(CHANGED_FILES_PANEL).bounds();
        for (text, line) in [(COPY_TIMED_OUT, copy_line), (CHANGES_CUT, label_line)] {
            let drawn: Vec<Bounds<Pixels>> = test_support::texts(window)
                .into_iter()
                .filter(|drawn| drawn.text() == text)
                .map(|drawn| drawn.bounds())
                .collect();
            let [painted] = drawn.as_slice() else {
                panic!("{text:?} is drawn once: {drawn:?}");
            };
            assert_inside(*painted, panel, &format!("{text:?}"));
            let needed = run_width(window, cx, text, TEXT_SM);
            assert_wraps(needed, *painted, line, &format!("line {text:?}"));
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// Agent commands whose create never answers, so New agent's create stays in flight. Nothing
/// else is sent here, and would wait as long.
struct HeldCreates;

impl AgentCommands for HeldCreates {
    fn create_agent(
        &self,
        _: RepoId,
        _: Option<Isolation>,
        _: Option<SandboxChoice>,
        _: Option<AgentProgram>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn close_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn close_agent_discarding(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn deliver_agent(
        &self,
        _: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn add_repo(
        &self,
        _: &std::path::Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn set_source_control(
        &self,
        _: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        futures::future::pending().boxed_local()
    }
}

/// Opens the shell on `model`, its agent commands answered by [`HeldCreates`], then sets the
/// text scale to `scale` through the Settings path.
fn open_held_at(cx: &mut TestAppContext, model: ShellModel, scale: f64) -> WindowHandle<Root> {
    open_options_at(
        cx,
        ShellOptions {
            model,
            commands: Some(Rc::new(HeldCreates)),
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
        scale,
    )
}

/// Opens the shell with `options`, then sets the text scale to `scale` through the Settings path.
fn open_options_at(
    cx: &mut TestAppContext,
    options: ShellOptions,
    scale: f64,
) -> WindowHandle<Root> {
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.rem_size(),
            px(16. * scale as f32),
            "the text scale reached the window"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    window
}

/// One drawn line of a `text_xs` label at the largest text: an agent row's second line, whose
/// run is narrower than its box, so its box holds one whole line.
fn one_text_xs_line_at_the_largest(cx: &mut TestAppContext) -> Pixels {
    let venus = agent("Venus");
    let (window, _) = open_at(cx, std::slice::from_ref(&venus), LARGEST);
    let mut line = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let detail = window.within(agent_row_id(venus.id)).find(ROW_DETAIL_ID);
        let text = detail
            .value()
            .unwrap_or_else(|| panic!("the row's second line is drawn"))
            .to_owned();
        let bounds = detail.bounds();
        assert!(
            run_width(window, cx, &text, TEXT_XS) < bounds.size.width,
            "{text:?} fits one line: {bounds:?}"
        );
        line = Some(bounds.size.height);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    line.unwrap_or_else(|| panic!("the row's second line was measured"))
}

/// New agent's line in `window` draws `sentence`, inside the agents pane and wrapped, not cut.
/// The harness records a text's whole string and its box, not the lines it is shaped into (so
/// no `…` of a cut shows there, and a sentence may end with its own): a text wider than its box
/// is cut unless the box is as many drawn lines tall as the text needs.
fn assert_new_agent_s_line_inside(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    sentence: &str,
) {
    let line = one_text_xs_line_at_the_largest(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let pane = window.find(LEFT_PANE_CONTENT_ID).bounds();
        let texts = texts_within(window, &ElementId::from(NEW_AGENT_NOTE_ID));
        assert!(!texts.is_empty(), "{sentence:?}: the line paints no text");
        for (text, bounds) in &texts {
            assert_inside(*bounds, pane, &format!("the line's text {text:?}"));
            let needed = run_width(window, cx, text, TEXT_XS);
            let lines = ((needed - px(0.5)) / bounds.size.width).ceil().max(1.);
            assert!(
                bounds.size.height >= line * lines - px(0.5),
                "{text:?} needs {lines} lines of {line:?} ({needed:?} in {bounds:?}): it is cut, \
                 not wrapped"
            );
        }
        let words: Vec<&str> = texts
            .iter()
            .flat_map(|(text, _)| text.split_whitespace())
            .collect();
        assert_eq!(words.join(" "), sentence, "the whole sentence is drawn");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn new_agent_s_line_stays_in_the_agents_pane_at_the_largest_text(cx: &mut TestAppContext) {
    // No repository: the expanded New agent is disabled, and its line says why.
    let (window, _) = open_at(cx, &[], LARGEST);
    assert_new_agent_s_line_inside(cx, window, NEED_REPO_TEXT);

    // Not connected yet: the line says so.
    let web = git_repo(RepoId::new(), "/path/to/shop-web");
    let mut connecting = ShellModel::new();
    connecting.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![web.clone()],
        latest_seq: 1,
    });
    let window = open_held_at(cx, connecting, LARGEST);
    assert_new_agent_s_line_inside(cx, window, NOT_CONNECTED_TEXT);

    // A held create that makes working copies of two repositories, the longest sentence.
    let mut making = model_with(
        vec![],
        vec![],
        vec![web, git_repo(RepoId::new(), "/path/to/shop-api")],
    );
    making.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
    let window = open_held_at(cx, making, LARGEST);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(NEW_AGENT_ID, cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.run_until_parked();
    assert_new_agent_s_line_inside(cx, window, MAKING_COPIES_TEXT);
}

/// At the largest text, the line under META's tag in Settings, Source repositories, needs two
/// lines or more at the Settings pane's width, and is drawn on as many: its box is a whole number
/// of drawn lines tall, and no fewer than its text needs.
#[gpui_kit::test]
fn settings_meta_line_wraps_in_the_settings_pane_at_the_largest_text(cx: &mut TestAppContext) {
    let line = one_text_xs_line_at_the_largest(cx);
    let web = git_repo(RepoId::new(), "/path/to/shop-web");
    let meta = git_repo(RepoId::new(), "/path/to/shop-meta");
    let mut model = model_with(vec![], vec![], vec![web, meta.clone()]);
    model.apply(Action::FeedbackSettingsLoaded(FeedbackSettings {
        meta_repo_id: Some(meta.id),
    }));
    // A worktree default with no sandbox: new agents get working copies, so the line shows.
    model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
    let window = open_held_at(cx, model, LARGEST);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let id = repo_meta_copy_id(meta.id);
        let Some(found) = window.try_find(id.clone()) else {
            panic!("META's line is not drawn");
        };
        assert_eq!(found.value(), Some(META_HOLDS_A_COPY));
        let bounds = found.bounds();
        let panel = window.find(SETTINGS_PANEL).bounds();
        let texts = texts_within(window, &id);
        assert!(!texts.is_empty(), "the line paints no text");
        for (text, painted) in &texts {
            assert!(
                painted.left() >= panel.left() - px(0.01)
                    && painted.right() <= panel.right() + px(0.01),
                "{text:?} ({painted:?}) is not inside the Settings pane's width ({panel:?})"
            );
        }
        let needed = run_width(window, cx, META_HOLDS_A_COPY, TEXT_XS);
        assert_wraps(needed, bounds, line, "line");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// `text_sm`, in rems: the size of a small checkbox's label.
const TEXT_SM: f32 = 0.875;

/// `shop-web`, `shop-api` and a META whose name, returned first, is 120 characters with no space.
fn a_long_meta() -> (String, Repo, Repo, Repo) {
    let name = "shop-meta-".repeat(12);
    let meta = git_repo(RepoId::new(), &format!("/path/to/{name}"));
    (
        name,
        git_repo(RepoId::new(), "/path/to/shop-web"),
        git_repo(RepoId::new(), "/path/to/shop-api"),
        meta,
    )
}

/// The shell at the largest text on `intents` and `repos`, with the feedback settings naming
/// `meta` and a worktree default with no sandbox (new agents get working copies, so META's row is
/// fixed), after a click on each of `clicks`.
fn open_intents_at_the_largest(
    cx: &mut TestAppContext,
    intents: Vec<Intent>,
    repos: Vec<Repo>,
    meta: RepoId,
    clicks: [ElementId; 2],
) -> WindowHandle<Root> {
    let mut model = model_with(intents, vec![], repos);
    model.apply(Action::FeedbackSettingsLoaded(FeedbackSettings {
        meta_repo_id: Some(meta),
    }));
    model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
    let window = open_options_at(
        cx,
        ShellOptions {
            model,
            updater: Some(Rc::new(UpdateAvailable)),
            connection_info: Some(fake_connection()),
            intent_commands: Some(Rc::new(FakeIntents::default())),
            ..Default::default()
        },
        LARGEST,
    );
    for id in clicks {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        cx.run_until_parked();
    }
    window
}

/// That META's fixed row in an `Also works in` list, for `meta` named `name`, wraps inside
/// `column`, the screen or column that holds it: each text it paints lies inside the column's
/// width, and it is drawn on no fewer lines than its text needs. One line is the height of
/// `one_line`'s row, a box of the same list whose name fits one line.
fn assert_meta_row_wraps(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    column: impl Into<ElementId>,
    meta: RepoId,
    name: &str,
    one_line: RepoId,
) {
    let column = column.into();
    let label = meta_row_label(name);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let column = window.find(column).bounds();
        let id = also_works_in_item_id(meta);
        let Some(row) = window.try_find(id.clone()) else {
            panic!("META's row is not drawn");
        };
        assert_eq!(row.label(), Some(label.as_str()), "META's fixed row");
        let texts = texts_within(window, &id);
        assert!(!texts.is_empty(), "the row paints no text");
        for (text, painted) in &texts {
            assert!(
                painted.left() >= column.left() - px(0.01)
                    && painted.right() <= column.right() + px(0.01),
                "{text:?} ({painted:?}) is not inside the column's width ({column:?})"
            );
        }
        let one = texts_within(window, &also_works_in_item_id(one_line));
        let [(one_text, one_box)] = one.as_slice() else {
            panic!("the one-line row paints one text: {one:?}");
        };
        assert!(
            run_width(window, cx, one_text, TEXT_SM) < one_box.size.width,
            "{one_text:?} fits one line: {one_box:?}"
        );
        let Some((_, painted)) = texts.iter().find(|(text, _)| *text == label) else {
            panic!("META's row paints its label: {texts:?}");
        };
        let needed = run_width(window, cx, &label, TEXT_SM);
        assert_wraps(needed, *painted, one_box.size.height, "row");
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// At the largest text, a long META's fixed row in an intent's `Also works in` wraps inside the
/// detail's scrolling column ([`assert_meta_row_wraps`]).
#[gpui_kit::test]
fn a_long_meta_row_stays_in_the_intents_pane_at_the_largest_text(cx: &mut TestAppContext) {
    let (name, web, api, meta) = a_long_meta();
    let draft = Intent {
        repo_id: web.id,
        ..intent("fix-login", IntentState::Draft, Phase::Review)
    };
    let window = open_intents_at_the_largest(
        cx,
        vec![draft.clone()],
        vec![web, api.clone(), meta.clone()],
        meta.id,
        [RailEntry::Intents.element_id(), intent_card_id(draft.id)],
    );
    assert_meta_row_wraps(cx, window, DETAIL_SCROLL_ID, meta.id, &name, api.id);
}

/// At the largest text, a long META's fixed row in the create screen's `Also works in` wraps
/// inside the create screen ([`assert_meta_row_wraps`]).
#[gpui_kit::test]
fn a_long_meta_row_stays_in_the_create_screen_at_the_largest_text(cx: &mut TestAppContext) {
    let (name, web, api, meta) = a_long_meta();
    let window = open_intents_at_the_largest(
        cx,
        vec![],
        vec![web, api.clone(), meta.clone()],
        meta.id,
        [RailEntry::Intents.element_id(), INTENTS_NEW_ID.into()],
    );
    assert_meta_row_wraps(cx, window, CREATE_SCREEN_ID, meta.id, &name, api.id);
}
