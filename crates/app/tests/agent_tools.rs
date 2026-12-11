//! Headless checks of the active agent's tools: their group on the rail, bright in the
//! agent's colour or muted with the sentence that says why, and their panels' frames in the
//! right dock. No daemon runs: the model is loaded, and tabs open through a fake connection.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use chrono::Utc;
use common::intents::{intent, model_with};
use common::tools::github_status;
use common::ui::{agent, dark_native, fake_connection, open_shell_options, painted_at};
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    px, transparent_black, AppContext as _, Background, Bounds, ElementId, Entity, Hsla, Pixels,
    Role, ScaledPixels, TestAppContext, WindowHandle,
};
use smithagents_app::agent_tools_vm::{AgentTool, NO_AGENT, NO_INTENT, NO_SOURCE_CONTROL};
use smithagents_app::model::Action;
use smithagents_app::shell::{Shell, ShellOptions, FILES_PANEL};
use smithagents_app::shell_state::ShellState;
use smithagents_app::theme_adapter::{agent_accent, srgb_to_hsla};
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::views::agent_tools::{
    tool_shown, AGENT_INTENT_BAR_ID, CHANGED_FILES_BAR_ID, CHANGED_FILES_REFRESH_ID,
    CHANGED_FILES_SENTENCE_ID, FILES_BAR_ID, FILES_REFRESH_ID, FILES_TITLE_ID,
};
use smithagents_app::views::rail::RailEntry;
use smithagents_core::agent::{Agent, Isolation, Repo, SourceControl};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::palette::AgentColor;

/// A repository under Git on `main`, or a plain folder.
fn repo(git: bool) -> Repo {
    Repo {
        id: RepoId::new(),
        path: "/path/to/alpha".into(),
        source_control: git.then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    }
}

/// `name`, in the colour of `hue`, working in `repo`.
fn agent_in(name: &str, hue: f32, repo: &Repo) -> Agent {
    Agent {
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: hue,
        },
        repo_id: repo.id,
        ..agent(name)
    }
}

/// The shell in a test window, with two agents and no tab open.
struct World {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    /// On a Git repository, working on an intent the app knows.
    mercury: Agent,
    /// In a plain folder, working on no intent.
    mars: Agent,
}

/// Each of the agent's tools' buttons, in the rail's order.
fn buttons() -> [ElementId; 3] {
    AgentTool::ALL.map(|tool| RailEntry::Agent(tool).element_id())
}

impl World {
    fn open(cx: &mut TestAppContext) -> World {
        let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
        let (git, plain) = (repo(true), repo(false));
        let mercury = Agent {
            intent_id: Some(zoom.id),
            ..agent_in("Mercury", 200., &git)
        };
        let mars = Agent {
            isolation: Isolation::Folder,
            branch: None,
            ..agent_in("Mars", 20., &plain)
        };
        let model = model_with(
            vec![zoom],
            vec![mercury.clone(), mars.clone()],
            vec![git, plain],
        );
        let options = ShellOptions {
            model,
            connection_info: Some(fake_connection()),
            ..Default::default()
        };
        let (window, shell) = open_shell_options(cx, options, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let world = World {
            window,
            shell,
            state,
            mercury,
            mars,
        };
        world.frame(cx);
        world
    }

    fn frame(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap_or_else(|e| panic!("the window: {e}"));
    }

    /// Runs `f` on the window after a fresh frame.
    fn with_window<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
    ) -> R {
        let mut out = None;
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            out = Some(f(window, cx));
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        out.unwrap_or_else(|| panic!("the window ran nothing"))
    }

    fn dispatch(&self, cx: &mut TestAppContext, action: Action) {
        self.state
            .update(cx, |state, cx| state.dispatch(action, cx));
        self.frame(cx);
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.dispatch(cx, Action::OpenTab(id));
    }

    /// Clicks `id`, which must be drawn.
    fn click(&self, cx: &mut TestAppContext, id: ElementId) {
        self.with_window(cx, |window, cx| {
            assert!(window.try_find(id.clone()).is_some(), "{id:?} is not drawn");
            window.click(id, cx);
        });
        self.frame(cx);
    }

    fn rail_active(&self, cx: &mut TestAppContext) -> Option<RailEntry> {
        self.shell.read_with(cx, |shell, cx| shell.rail_active(cx))
    }

    fn shown(&self, cx: &mut TestAppContext, tool: AgentTool) -> bool {
        self.shell
            .read_with(cx, |shell, cx| tool_shown(tool, shell.services(), cx))
    }

    fn dock_open(&self, cx: &mut TestAppContext) -> bool {
        let dock = self.shell.read_with(cx, |shell, _| shell.dock().clone());
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    }

    fn active_agent(&self, cx: &mut TestAppContext) -> Option<String> {
        self.shell.read_with(cx, |shell, cx| {
            shell
                .services()
                .agents
                .read(cx)
                .active_agent()
                .map(|agent| agent.name.clone())
        })
    }

    /// Whether `id` is drawn disabled; `None` when it is not drawn.
    fn disabled(&self, cx: &mut TestAppContext, id: ElementId) -> Option<bool> {
        self.with_window(cx, |window, _| {
            window.try_find(id).and_then(|element| element.disabled())
        })
    }

    /// Whether `id` is drawn and answers clicks: an enabled element reports no disabled flag.
    fn enabled(&self, cx: &mut TestAppContext, id: ElementId) -> bool {
        self.with_window(cx, |window, _| {
            window
                .try_find(id)
                .is_some_and(|element| element.disabled() != Some(true))
        })
    }

    /// The tooltip of `id`'s button, which is also its accessible description (a managed
    /// tooltip paints no text the harness records); `None` when it is not drawn.
    fn tooltip(&self, cx: &mut TestAppContext, id: ElementId) -> Option<String> {
        self.with_window(cx, |window, _| {
            window
                .try_find(id)
                .and_then(|element| element.description().map(str::to_owned))
        })
    }

    /// The left border of the frame around `id`'s button, under the 2 px strip left of the
    /// button: its width in pixels and its colour; a width of 0 when no border is painted.
    /// GPUI paints a one-sided border as a quad of the frame's size masked to that edge, so
    /// the border is the topmost quad there whose mask starts at its left and is narrower.
    fn frame_border(&self, cx: &mut TestAppContext, id: ElementId) -> (f32, Hsla) {
        self.with_window(cx, |window, _| {
            let button = window.find(id).bounds();
            let scale = window.scale_factor();
            let x = f32::from(button.left() - px(1.5)) * scale;
            let y = f32::from(button.center().y) * scale;
            let within = |b: &Bounds<ScaledPixels>| {
                x >= b.origin.x.0
                    && x < b.origin.x.0 + b.size.width.0
                    && y >= b.origin.y.0
                    && y < b.origin.y.0 + b.size.height.0
            };
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| within(&quad.bounds) && within(&quad.content_mask.bounds))
                .filter(|quad| {
                    let mask = quad.content_mask.bounds;
                    mask.origin.x == quad.bounds.origin.x
                        && mask.size.width < quad.bounds.size.width
                })
                .max_by_key(|quad| quad.order)
                .map_or((0., transparent_black()), |quad| {
                    (
                        quad.content_mask.bounds.size.width.0 / scale,
                        quad.border_color,
                    )
                })
        })
    }

    /// The text of `id`: the first text drawn in it, else its accessible name; `None` when
    /// it is not drawn.
    fn text_of(&self, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        let id = ElementId::from(id);
        self.with_window(cx, |window, _| {
            texts_within(window, &id).into_iter().next().or_else(|| {
                window
                    .try_find(id.clone())
                    .and_then(|element| element.label().map(str::to_owned))
            })
        })
    }

    fn is_drawn(&self, cx: &mut TestAppContext, id: &'static str) -> bool {
        self.with_window(cx, |window, _| window.try_find(id).is_some())
    }
}

/// The texts painted in the last frame inside the element `id`, in order.
fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<String> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| text.text().to_owned())
        .collect()
}

/// `agent`'s colour in the dark theme the tests open the shell in.
fn colour_of(agent: &Agent) -> Hsla {
    srgb_to_hsla(agent_accent(&dark_native(), agent.color.h))
}

#[gpui_kit::test]
fn the_active_agent_is_the_shown_tab_s_agent(cx: &mut TestAppContext) {
    let w = World::open(cx);
    assert_eq!(w.active_agent(cx), None, "no tab is open");

    w.open_tab(cx, w.mars.id);
    assert_eq!(w.active_agent(cx).as_deref(), Some("Mars"));

    w.open_tab(cx, w.mercury.id);
    assert_eq!(w.active_agent(cx).as_deref(), Some("Mercury"));
}

#[gpui_kit::test]
fn the_agent_tools_sit_between_the_built_ins_and_the_plugins_tools(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let plugins = vec![github_status()];
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    w.dispatch(cx, Action::PluginsLoaded { plugins, tools });

    let order: Vec<ElementId> = [RailEntry::Intents.element_id()]
        .into_iter()
        .chain(buttons())
        .chain([tool_button_id("github:pulls")])
        .collect();
    let bounds: Vec<Option<Bounds<Pixels>>> = w.with_window(cx, |window, _| {
        order
            .iter()
            .map(|id| window.try_find(id.clone()).map(|element| element.bounds()))
            .collect()
    });
    for (pair, ids) in bounds.windows(2).zip(order.windows(2)) {
        let (Some(upper), Some(lower)) = (pair[0], pair[1]) else {
            panic!("{:?} and {:?} are not both drawn", ids[0], ids[1]);
        };
        assert!(
            lower.top() >= upper.bottom(),
            "{:?} {lower:?} sits below {:?} {upper:?}",
            ids[1],
            ids[0]
        );
    }
}

#[gpui_kit::test]
fn with_no_tab_open_every_agent_tool_is_muted_and_says_why(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (active, open) = (w.rail_active(cx), w.dock_open(cx));

    for id in buttons() {
        assert_eq!(w.disabled(cx, id.clone()), Some(true), "{id:?}");
        assert_eq!(
            w.tooltip(cx, id.clone()).as_deref(),
            Some(NO_AGENT),
            "{id:?}"
        );
        w.click(cx, id.clone());
        assert_eq!(
            (w.rail_active(cx), w.dock_open(cx)),
            (active, open),
            "{id:?}'s click changed the dock"
        );
    }
}

#[gpui_kit::test]
fn an_active_agent_brightens_its_tools_with_a_left_border_in_its_colour(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);

    for (id, tool) in buttons().into_iter().zip(AgentTool::ALL) {
        assert!(w.enabled(cx, id.clone()), "{id:?} is not drawn enabled");
        assert_eq!(w.tooltip(cx, id.clone()).as_deref(), Some(tool.label()));
        assert_eq!(
            w.frame_border(cx, id.clone()),
            (2., colour_of(&w.mercury)),
            "{id:?}'s left border"
        );
    }
}

#[gpui_kit::test]
fn a_tool_that_does_not_apply_is_muted_with_its_own_sentence(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mars.id);
    let [intent, files, changed] = buttons();

    assert!(w.enabled(cx, files.clone()), "Files is not drawn enabled");
    for (id, sentence) in [(changed, NO_SOURCE_CONTROL), (intent, NO_INTENT)] {
        assert_eq!(w.disabled(cx, id.clone()), Some(true), "{id:?}");
        assert_eq!(
            w.tooltip(cx, id.clone()).as_deref(),
            Some(sentence),
            "{id:?}"
        );
        let (width, colour) = w.frame_border(cx, id.clone());
        assert!(
            width == 0. || colour.is_transparent(),
            "{id:?} has a coloured border {colour:?}"
        );
    }
    // Files is bright in Mars's colour: the check above can see a border.
    assert_eq!(w.frame_border(cx, files), (2., colour_of(&w.mars)));
}

#[gpui_kit::test]
fn clicking_a_bright_tool_shows_its_panel_and_clicking_it_again_hides_the_dock(
    cx: &mut TestAppContext,
) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    let files = RailEntry::Agent(AgentTool::Files);

    w.click(cx, files.element_id());
    assert_eq!(w.rail_active(cx), Some(files));
    assert!(w.dock_open(cx), "the dock is open");
    assert_eq!(w.text_of(cx, FILES_TITLE_ID).as_deref(), Some("Files"));
    assert!(w.shown(cx, AgentTool::Files));
    assert!(!w.shown(cx, AgentTool::ChangedFiles));

    w.click(cx, files.element_id());
    assert!(!w.dock_open(cx), "the dock is closed");
    assert!(
        !w.shown(cx, AgentTool::Files),
        "a closed dock shows nothing"
    );
}

#[gpui_kit::test]
fn a_shown_tool_stays_and_says_why_when_the_agent_changes(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    let changed = RailEntry::Agent(AgentTool::ChangedFiles);
    w.click(cx, changed.element_id());
    assert_eq!(w.text_of(cx, CHANGED_FILES_SENTENCE_ID), None, "it applies");

    w.open_tab(cx, w.mars.id);
    assert_eq!(w.rail_active(cx), Some(changed), "the panel stays");
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_SENTENCE_ID).as_deref(),
        Some(NO_SOURCE_CONTROL)
    );

    w.dispatch(cx, Action::CloseTab(w.mars.id));
    w.dispatch(cx, Action::CloseTab(w.mercury.id));
    assert_eq!(w.rail_active(cx), Some(changed), "the panel stays");
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_SENTENCE_ID).as_deref(),
        Some(NO_AGENT)
    );
    assert!(
        !w.is_drawn(cx, CHANGED_FILES_BAR_ID),
        "no header without an agent"
    );
}

#[gpui_kit::test]
fn a_muted_tool_s_button_still_closes_its_own_shown_panel(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = (
        RailEntry::Agent(AgentTool::Files),
        RailEntry::Agent(AgentTool::ChangedFiles),
    );

    // Muted for the agent now shown.
    w.open_tab(cx, w.mercury.id);
    w.click(cx, changed.element_id());
    w.open_tab(cx, w.mars.id);
    assert_eq!(w.rail_active(cx), Some(changed), "the panel stays");
    assert_eq!(
        w.tooltip(cx, changed.element_id()).as_deref(),
        Some(NO_SOURCE_CONTROL)
    );
    w.click(cx, changed.element_id());
    assert!(!w.dock_open(cx), "its button closed the dock");

    // Muted with no agent at all.
    w.click(cx, files.element_id());
    w.dispatch(cx, Action::CloseTab(w.mars.id));
    w.dispatch(cx, Action::CloseTab(w.mercury.id));
    assert_eq!(w.rail_active(cx), Some(files), "the panel stays");
    assert_eq!(w.tooltip(cx, files.element_id()).as_deref(), Some(NO_AGENT));
    w.click(cx, files.element_id());
    assert!(!w.dock_open(cx), "its button closed the dock");
}

#[gpui_kit::test]
fn a_muted_tool_whose_panel_is_not_shown_ignores_a_click(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = (
        RailEntry::Agent(AgentTool::Files),
        RailEntry::Agent(AgentTool::ChangedFiles),
    );
    w.open_tab(cx, w.mars.id);

    // Another tool's panel is shown: it stays.
    w.click(cx, files.element_id());
    assert_eq!(w.disabled(cx, changed.element_id()), Some(true));
    w.click(cx, changed.element_id());
    assert_eq!(w.rail_active(cx), Some(files), "Files is still shown");
    assert!(w.dock_open(cx));

    // The dock is closed: it stays closed.
    w.click(cx, files.element_id());
    assert!(!w.dock_open(cx));
    w.click(cx, changed.element_id());
    assert!(!w.dock_open(cx), "a muted tool never opens");
    assert!(!w.shown(cx, AgentTool::ChangedFiles));
}

#[gpui_kit::test]
fn a_panel_s_header_carries_the_agent_s_colour_and_name(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);

    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    let (bar, names) = w.with_window(cx, |window, _| {
        let bar = window.try_find(FILES_BAR_ID).map(|bar| {
            let bounds = bar.bounds();
            assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
            painted_at(window, bounds.center())
        });
        (bar, texts_within(window, &ElementId::from(FILES_PANEL)))
    });
    assert_eq!(bar, Some(Background::from(colour_of(&w.mercury))));
    assert!(names.iter().any(|text| text == "Mercury"), "{names:?}");
    assert!(w.is_drawn(cx, FILES_REFRESH_ID), "Files has a refresh");

    w.click(cx, RailEntry::Agent(AgentTool::Intent).element_id());
    assert!(w.is_drawn(cx, AGENT_INTENT_BAR_ID), "Intent has a header");
    let refreshes = w.with_window(cx, |window, _| {
        window
            .find_all_by_role(Role::Button)
            .iter()
            .filter(|button| button.label() == Some("Refresh"))
            .count()
    });
    assert_eq!(refreshes, 0, "Intent has no refresh");
    assert!(!w.is_drawn(cx, CHANGED_FILES_REFRESH_ID));
}
