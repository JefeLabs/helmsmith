//! Headless checks of the active agent's tools: their group on the rail, bright in the
//! agent's colour or muted with the sentence that says why, their panels' frames in the
//! right dock, and the Files panel's tree. No daemon runs: the model is loaded, tabs open
//! through a fake connection, and a fake answers the reads of the agent's folder.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use common::agent_tools::{FakeAgentTools, ToolCall};
use common::intents::{intent, model_with};
use common::panes::intents_pane;
use common::tab_groups::TabsShell;
use common::tools::github_status;
use common::ui::{
    agent, applied_selected_tile, dark_native, fake_connection, open_shell_options, painted_at,
    painted_at_centre_of,
};
use gpui_kit::base::{test_support, Placement, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    px, size, transparent_black, App, AppContext as _, Background, Bounds, Context, ElementId,
    Entity, Hsla, IntoElement, Pixels, Point, Render, Role, ScaledPixels, TestAppContext, Window,
    WindowBounds, WindowHandle, WindowOptions,
};
use helmsmith_desktop_app::accessors::AgentsOf;
use helmsmith_desktop_app::accessors::IntentsOf;
use helmsmith_desktop_app::app::agent_tools_vm::{
    AgentTool, ToolLight, CHANGES_CUT, COPY_FOLDER, COPY_GONE, COPY_TIMED_OUT, COPY_UNREADABLE,
    FOLDER_CUT, NO_AGENT, NO_CHANGES, NO_INTENT, NO_SOURCE_CONTROL, OPEN_IN_INTENTS, READ_FAILED,
    REFRESH, UNAVAILABLE,
};
use helmsmith_desktop_app::app::app_state::{AppState, AppStateStore};
use helmsmith_desktop_app::app::intent_vm::{intent_state_label, kind_label};
use helmsmith_desktop_app::app::layout_store::MIN_WINDOW_SIZE;
use helmsmith_desktop_app::app::link::AgentToolCommandsOf;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection};
use helmsmith_desktop_app::app::plugins_elements::tool_button_id;
use helmsmith_desktop_app::app::plugins_model::PluginsAction;
use helmsmith_desktop_app::app::shell::{
    Shell, AGENT_INTENT_PANEL, CHANGED_FILES_PANEL, FILES_PANEL,
};
use helmsmith_desktop_app::app::shell_state::{ShellServices, ShellState};
use helmsmith_desktop_app::app::theme_adapter::{agent_accent, srgb_to_hsla};
use helmsmith_desktop_app::app::views::agent_tools::{
    tool_shown, ChangedFilesPanel, FilesPanel, IntentToolPanel, AGENT_INTENT_BAR_ID,
    AGENT_INTENT_BODY_ID, AGENT_INTENT_OPEN_ID, AGENT_INTENT_SENTENCE_ID, CHANGED_FILES_BAR_ID,
    CHANGED_FILES_COPY_ID, CHANGED_FILES_COPY_NOTE_ID, CHANGED_FILES_REFRESH_ID,
    CHANGED_FILES_SENTENCE_ID, CHANGED_FILES_TITLE_ID, FILES_BAR_ID, FILES_REFRESH_ID,
    FILES_SENTENCE_ID, FILES_TITLE_ID,
};
use helmsmith_desktop_app::app::views::chat_panel::chat_content_id;
use helmsmith_desktop_app::app::views::intents::{
    Screen, DETAIL_KIND_ID, DETAIL_TITLE_ID, DETAIL_TITLE_INPUT_ID,
};
use helmsmith_desktop_app::app::views::rail::{
    rail, AgentToolButton, RailEntries, RailEntry, RAIL_TOOLS_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, AgentCopy, AgentState, Isolation, Repo, SourceControl};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, CopyChanges, CopyState, DocumentRef, EntryKind,
    FolderEntry, FolderListing,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::{Intent, IntentKind, IntentState, Phase};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::terminal::TerminalKind;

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

/// The shell in a test window, with three agents and no tab open.
struct World {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    /// On a Git repository, working on an intent the app knows.
    mercury: Agent,
    /// In a plain folder, working on no intent.
    mars: Agent,
    /// On the Git repository too, working on no intent.
    venus: Agent,
    /// Mercury's intent, the one the model's intent list holds.
    login: Intent,
    /// Answers the reads of the agent's folder.
    tools: Rc<FakeAgentTools>,
    /// The sequence number of the next event sent.
    seq: Cell<u64>,
}

/// Each of the agent's tools' buttons, in the rail's order.
fn buttons() -> [ElementId; 4] {
    AgentTool::ALL.map(|tool| RailEntry::Agent(tool).element_id())
}

impl World {
    fn open(cx: &mut TestAppContext) -> World {
        World::open_in(cx, (1200., 800.))
    }

    /// The world in a window of `size`.
    fn open_in(cx: &mut TestAppContext, size: (f32, f32)) -> World {
        World::open_with(cx, size, None, |_| vec![])
    }

    /// The world started with what `app_state` remembers, as at the app's next start.
    fn open_remembering(cx: &mut TestAppContext, app_state: AppStateStore) -> World {
        World::open_with(cx, (1200., 800.), Some(app_state), |_| vec![])
    }

    /// The world with Earth too, whose set is four working copies, all of the Git
    /// repository's agent branch against `main`; and Earth.
    fn open_with_set(cx: &mut TestAppContext) -> (World, Agent) {
        let mut built = None;
        let w = World::open_with(cx, (1200., 800.), None, |git| {
            let earth = Agent {
                has_set: true,
                working_copies: ["shop-web", "shop-api", "shop-meta", "shop-docs"]
                    .map(set_copy)
                    .into(),
                ..agent_in("Earth", 120., git)
            };
            built = Some(earth.clone());
            vec![earth]
        });
        (w, built.unwrap_or_else(|| panic!("Earth is built")))
    }

    /// The world in a window of `size`, remembering in `app_state` when it is given, with the
    /// agents `more` makes of the Git repository after Venus.
    fn open_with(
        cx: &mut TestAppContext,
        size: (f32, f32),
        app_state: Option<AppStateStore>,
        more: impl FnOnce(&Repo) -> Vec<Agent>,
    ) -> World {
        let login = intent("fix-login", IntentState::Sent, Phase::Review);
        let (git, plain) = (repo(true), repo(false));
        let mercury = Agent {
            intent_id: Some(login.id),
            ..agent_in("Mercury", 200., &git)
        };
        let mars = Agent {
            isolation: Isolation::Folder,
            branch: None,
            ..agent_in("Mars", 20., &plain)
        };
        let venus = agent_in("Venus", 300., &git);
        let mut agents = vec![mercury.clone(), mars.clone(), venus.clone()];
        agents.extend(more(&git));
        let model = model_with(vec![login.clone()], agents, vec![git, plain]);
        let tools = Rc::new(FakeAgentTools::default());
        let options = ShellOptions {
            model,
            connection_info: Some(fake_connection()),
            agent_tool_commands: Some(tools.clone()),
            app_state,
            ..Default::default()
        };
        let (window, shell) = open_shell_options(cx, options, size);
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let world = World {
            window,
            shell,
            state,
            mercury,
            mars,
            venus,
            login,
            tools,
            // The model's snapshot is at 1.
            seq: Cell::new(2),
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

    /// Several actions in one batch, as the link's pump sends what queued meanwhile: the
    /// state's entities are told once, after the last.
    fn dispatch_batch(&self, cx: &mut TestAppContext, actions: Vec<Action>) {
        self.state
            .update(cx, |state, cx| state.dispatch_all(actions, cx));
        self.frame(cx);
    }

    /// Checks that the world opens connected, so a `Connected` told now changes nothing:
    /// a test's return of the connection is a drop and then `Connected`.
    fn opens_connected(&self, cx: &mut TestAppContext) {
        let connection = self.services(cx).connection;
        let (now, connects) = connection.read_with(cx, |connection, _| {
            (connection.connection(), connection.connects())
        });
        assert_eq!(now, Connection::Connected, "the world opens connected");
        assert_eq!(connects, 0, "no return is counted yet");
    }

    /// The connection lost, then back, each told on its own.
    fn reconnect(&self, cx: &mut TestAppContext) {
        for action in self.lost_and_back() {
            self.dispatch(cx, action);
        }
    }

    /// The link's news that the connection was lost, then that it is back.
    fn lost_and_back(&self) -> Vec<Action> {
        vec![
            Action::ConnectionChanged(Connection::Reconnecting),
            Action::ConnectionChanged(Connection::Connected),
        ]
    }

    /// The daemon's whole list again, as the link sends it on connecting, with Mercury in
    /// `mercury` and the others as the app holds them.
    fn snapshot(&self, cx: &mut TestAppContext, mercury: AgentState) {
        let services = self.services(cx);
        let (agents, repos) = services.agents().read_with(cx, |agents, _| {
            let list: Vec<Agent> = agents
                .agents()
                .into_iter()
                .map(|agent| Agent {
                    state: if agent.id == self.mercury.id {
                        mercury
                    } else {
                        agent.state
                    },
                    ..agent.clone()
                })
                .collect();
            (list, agents.repos().to_vec())
        });
        let latest_seq = self.seq.replace(self.seq.get() + 1);
        self.dispatch(
            cx,
            Action::Snapshot {
                agents,
                repos,
                latest_seq,
            },
        );
    }

    /// Runs `change` and says how many times the Intent panel was told to draw again
    /// meanwhile (see [`World::reading_panels_told`]).
    fn intent_panel_told(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut TestAppContext),
    ) -> usize {
        let told = Rc::new(Cell::new(0));
        let panel = self.intent_panel(cx);
        let watch = cx.update(|cx| {
            let told = told.clone();
            cx.observe(&panel, move |_, _| told.set(told.get() + 1))
        });
        change(cx);
        cx.run_until_parked();
        drop(watch);
        told.get()
    }

    /// The panel of type `P`, as the right dock holds it.
    fn panel<P: 'static>(&self, cx: &mut TestAppContext) -> Entity<P> {
        let dock = self.shell.read_with(cx, |shell, _| shell.dock().clone());
        dock.read_with(cx, |dock, _| {
            dock.layout(DockPlacement::Right)
                .into_iter()
                .flat_map(|tree| tree.panels())
                .find_map(|id| dock.panel(id)?.view().downcast().ok())
        })
        .unwrap_or_else(|| panic!("the right dock holds no such panel"))
    }

    /// The Intent panel, as the right dock holds it.
    fn intent_panel(&self, cx: &mut TestAppContext) -> Entity<IntentToolPanel> {
        self.panel(cx)
    }

    /// Runs `change` and says how many times the Files and the Changed files panels were
    /// each told to draw again meanwhile. A test frame draws every view again whether it was
    /// told or not, so only this shows that a panel follows what `change` touched.
    fn reading_panels_told(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut TestAppContext),
    ) -> (usize, usize) {
        let (files, changed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let files_panel = self.panel::<FilesPanel>(cx);
        let changed_panel = self.panel::<ChangedFilesPanel>(cx);
        let watches = cx.update(|cx| {
            let (f, c) = (files.clone(), changed.clone());
            [
                cx.observe(&files_panel, move |_, _| f.set(f.get() + 1)),
                cx.observe(&changed_panel, move |_, _| c.set(c.get() + 1)),
            ]
        });
        change(cx);
        cx.run_until_parked();
        drop(watches);
        (files.get(), changed.get())
    }

    /// The services the shell's views read.
    fn services(&self, cx: &mut TestAppContext) -> ShellServices {
        self.shell
            .read_with(cx, |shell, _| shell.services().clone())
    }

    /// Dispatches `action` and says how many times the shell, which draws the rail, and the
    /// Intent panel were each told to draw again meanwhile. A test frame draws every view
    /// again whether it was told or not, so only this shows that they are.
    fn dispatch_counting(&self, cx: &mut TestAppContext, action: Action) -> (usize, usize) {
        let (shell, panel) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let intent_panel = self.intent_panel(cx);
        let watches = cx.update(|cx| {
            let (s, p) = (shell.clone(), panel.clone());
            [
                cx.observe(&self.shell, move |_, _| s.set(s.get() + 1)),
                cx.observe(&intent_panel, move |_, _| p.set(p.get() + 1)),
            ]
        });
        self.dispatch(cx, action);
        drop(watches);
        (shell.get(), panel.get())
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.dispatch(cx, Action::OpenTab(id));
    }

    /// The shell's tabs, as the tab groups' tests drive them.
    fn tabs(&self) -> TabsShell {
        TabsShell {
            window: self.window,
            shell: self.shell.clone(),
            state: self.state.clone(),
        }
    }

    /// `first` and `second` open, each in a group of its own (`second`'s on the right), and
    /// `first` made the active agent by a press in its chat.
    fn two_groups(&self, cx: &mut TestAppContext, first: &Agent, second: &Agent) {
        self.open_tab(cx, first.id);
        self.open_tab(cx, second.id);
        self.tabs().split(cx, second, 0, Placement::Right);
        self.click(cx, chat_content_id(first.id));
        assert_eq!(
            self.active_agent(cx).as_deref(),
            Some(first.name.as_str()),
            "a press in the first agent's chat"
        );
    }

    /// Clicks `id` and says how many times the shell, which draws the rail, the Files panel
    /// and the Changed files panel were each told to draw again meanwhile (see
    /// [`World::reading_panels_told`]).
    fn click_counting(&self, cx: &mut TestAppContext, id: ElementId) -> (usize, usize, usize) {
        let shell = Rc::new(Cell::new(0));
        let watch = cx.update(|cx| {
            let told = shell.clone();
            cx.observe(&self.shell, move |_, _| told.set(told.get() + 1))
        });
        let (files, changed) = self.reading_panels_told(cx, |cx| self.click(cx, id));
        drop(watch);
        (shell.get(), files, changed)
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
            let active = shell.services().tabs.read(cx).active_agent()?;
            let agents = shell.services().agents().read(cx);
            agents.agent(active).map(|agent| agent.name.clone())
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

    /// Of the texts drawn in the Intent panel, top to bottom, those among `wanted`.
    fn intent_texts(&self, cx: &mut TestAppContext, wanted: &[&str]) -> Vec<String> {
        let panel = ElementId::from(AGENT_INTENT_PANEL);
        self.with_window(cx, |window, _| {
            texts_within(window, &panel)
                .into_iter()
                .filter(|text| wanted.contains(&text.as_str()))
                .collect()
        })
    }

    /// The Intent panel shown on Mercury's tab.
    fn show_intent(&self, cx: &mut TestAppContext) {
        self.open_tab(cx, self.mercury.id);
        self.click(cx, RailEntry::Agent(AgentTool::Intent).element_id());
    }

    /// `agent` in `state`, as the daemon tells it.
    fn set_state(&self, cx: &mut TestAppContext, agent: &Agent, state: AgentState) {
        let event = self.state_event(agent, state);
        self.dispatch(cx, event);
    }

    /// The daemon's event that `agent` is in `state`, the next in sequence.
    fn state_event(&self, agent: &Agent, state: AgentState) -> Action {
        let seq = self.seq.replace(self.seq.get() + 1);
        let kind = EventKind::AgentUpdated(Agent {
            state,
            ..agent.clone()
        });
        Action::Event(Event {
            seq,
            at: Utc::now(),
            kind,
        })
    }

    /// The folder reads made so far, in order.
    fn files_calls(&self) -> Vec<ToolCall> {
        self.tools
            .calls()
            .into_iter()
            .filter(|call| matches!(call, ToolCall::Files(..)))
            .collect()
    }

    /// `agent`'s tab shown, its root answered with `root`, then the Files panel shown.
    fn show_files(&self, cx: &mut TestAppContext, agent: &Agent, root: FolderListing) {
        self.tools.answer_files(agent.id, "", Ok(root));
        self.open_tab(cx, agent.id);
        self.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    }

    /// The Files panel's lines, top to bottom: each one's first text.
    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.with_window(cx, |window, _| {
            (0..)
                .map(row)
                .map_while(|id| {
                    window.try_find(id.clone())?;
                    Some(
                        texts_within(window, &id)
                            .into_iter()
                            .next()
                            .unwrap_or_default(),
                    )
                })
                .collect()
        })
    }

    /// The bounds of the first `text` drawn in the Files panel.
    fn text_bounds(&self, cx: &mut TestAppContext, text: &str) -> Option<Bounds<Pixels>> {
        self.text_bounds_in(cx, FILES_PANEL, text)
    }

    /// The bounds of the first `text` drawn in the panel `panel`.
    fn text_bounds_in(
        &self,
        cx: &mut TestAppContext,
        panel: &'static str,
        text: &str,
    ) -> Option<Bounds<Pixels>> {
        self.with_window(cx, |window, _| {
            test_support::texts(window)
                .into_iter()
                .find(|drawn| {
                    drawn.text() == text && drawn.path().contains(&ElementId::from(panel))
                })
                .map(|drawn| drawn.bounds())
        })
    }

    /// Whether the Changed files panel draws `text`.
    fn changed_draws(&self, cx: &mut TestAppContext, text: &str) -> bool {
        self.text_bounds_in(cx, CHANGED_FILES_PANEL, text).is_some()
    }

    /// `agent`'s tab shown, its changes answered with `answer`, then Changed files shown.
    fn show_changed(&self, cx: &mut TestAppContext, agent: &Agent, answer: AgentChanges) {
        self.tools.answer_changes(agent.id, Ok(answer));
        self.open_tab(cx, agent.id);
        self.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    }

    /// The accessible name of Changed files' heading of copy `ix`; `None` when it is not drawn.
    fn copy_heading_of(&self, cx: &mut TestAppContext, ix: usize) -> Option<String> {
        self.label_of(cx, ElementId::from((CHANGED_FILES_COPY_ID, ix)))
    }

    /// The accessible name of the one line under copy `ix`'s heading; `None` when it is not
    /// drawn.
    fn copy_note_of(&self, cx: &mut TestAppContext, ix: usize) -> Option<String> {
        self.label_of(cx, ElementId::from((CHANGED_FILES_COPY_NOTE_ID, ix)))
    }

    /// The accessible name of `id`; `None` when it is not drawn.
    fn label_of(&self, cx: &mut TestAppContext, id: ElementId) -> Option<String> {
        self.with_window(cx, |window, _| {
            window
                .try_find(id)
                .and_then(|element| element.label().map(str::to_owned))
        })
    }

    /// The Changed files panel's rows, top to bottom: the texts each draws.
    fn changed_rows(&self, cx: &mut TestAppContext) -> Vec<Vec<String>> {
        self.with_window(cx, |window, _| {
            (0..)
                .map(changed_row)
                .map_while(|id| {
                    window.try_find(id.clone())?;
                    Some(texts_within(window, &id))
                })
                .collect()
        })
    }

    /// The changes reads made so far, in order.
    fn changes_calls(&self) -> Vec<ToolCall> {
        self.tools
            .calls()
            .into_iter()
            .filter(|call| matches!(call, ToolCall::Changes(_)))
            .collect()
    }

    /// Whether the Files panel draws `text`.
    fn files_draws(&self, cx: &mut TestAppContext, text: &str) -> bool {
        self.text_bounds(cx, text).is_some()
    }

    /// The text of the Files panel's note line `ix` (a cut or a failed folder); `None` when
    /// it is not drawn.
    fn note(&self, cx: &mut TestAppContext, ix: usize) -> Option<String> {
        let id = ElementId::from(("files-note", ix));
        self.with_window(cx, |window, _| {
            window.try_find(id.clone())?;
            texts_within(window, &id).into_iter().next()
        })
    }

    /// Row `ix`'s selected and expanded flags.
    fn row_flags(&self, cx: &mut TestAppContext, ix: usize) -> (Option<bool>, Option<bool>) {
        self.with_window(cx, |window, _| {
            let row = window.find(row(ix));
            (row.selected(), row.expanded())
        })
    }
}

/// Element id of the Files panel's line `ix`.
fn row(ix: usize) -> ElementId {
    ElementId::from(("files-row", ix))
}

/// A folder read with `entries`, each a name and its kind.
fn listing(entries: &[(&str, EntryKind)], truncated: bool) -> FolderListing {
    FolderListing {
        entries: entries
            .iter()
            .map(|&(name, kind)| FolderEntry {
                name: name.into(),
                kind,
                size: (kind == EntryKind::File).then_some(12),
            })
            .collect(),
        truncated,
    }
}

/// The root of the folder the Files tests read: `src`, then `Cargo.toml`.
fn root() -> FolderListing {
    listing(
        &[("src", EntryKind::Folder), ("Cargo.toml", EntryKind::File)],
        false,
    )
}

/// The `src` folder: `api`, then `login.rs`.
fn src() -> FolderListing {
    listing(
        &[("api", EntryKind::Folder), ("login.rs", EntryKind::File)],
        false,
    )
}

fn files_of(agent: &Agent, path: &str) -> ToolCall {
    ToolCall::Files(agent.id, path.into())
}

/// Element id of the Changed files panel's row `ix`.
fn changed_row(ix: usize) -> ElementId {
    ElementId::from(("changed-files-row", ix))
}

/// A changed file at `path`, `status`, with its lines added and removed, if counted.
fn changed(
    path: &str,
    status: ChangeStatus,
    counts: Option<(u64, u64)>,
    binary: bool,
) -> ChangedFile {
    ChangedFile {
        path: path.into(),
        status,
        from: None,
        added: counts.map(|(added, _)| added),
        removed: counts.map(|(_, removed)| removed),
        binary,
    }
}

/// The changes of an agent with no set: its one working copy, `repo`, read against `main`
/// with `files`, not cut.
fn changes(files: Vec<ChangedFile>) -> AgentChanges {
    one_copy(set_changes("repo", CopyState::Read, files))
}

/// The answer of an agent's changes with `copy` alone.
fn one_copy(copy: CopyChanges) -> AgentChanges {
    AgentChanges { copies: vec![copy] }
}

/// The working copy `name`, of a repository under Git, against `main`, in `state`, with
/// `files`, not cut.
fn set_changes(name: &str, state: CopyState, files: Vec<ChangedFile>) -> CopyChanges {
    CopyChanges {
        name: name.into(),
        repo_id: RepoId::new(),
        git: true,
        base: Some("main".into()),
        files,
        truncated: false,
        state,
        note: None,
    }
}

/// Earth's working copy `name`, on its agent branch against `main`.
fn set_copy(name: &str) -> AgentCopy {
    AgentCopy {
        repo_id: RepoId::new(),
        name: name.into(),
        branch: Some("agent/earth-0a1b2c3d".into()),
        base: Some("main".into()),
    }
}

/// A file added, one changed and a binary one changed, against `main`.
fn three_changes() -> AgentChanges {
    changes(vec![
        changed("src/new.rs", ChangeStatus::Added, Some((12, 0)), false),
        changed("src/lib.rs", ChangeStatus::Modified, Some((12, 3)), false),
        changed("img.png", ChangeStatus::Modified, None, true),
    ])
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
    w.dispatch(
        cx,
        Action::feature(PluginsAction::Loaded { plugins, tools }),
    );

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
    let [intent, files, changed, _] = buttons();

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
    assert_eq!(
        w.changes_calls(),
        [ToolCall::Changes(w.mercury.id)],
        "Mars's repository has no source control"
    );

    w.dispatch(cx, Action::CloseTab(CenterTab::Chat(w.mars.id)));
    w.dispatch(cx, Action::CloseTab(CenterTab::Chat(w.mercury.id)));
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
    w.dispatch(cx, Action::CloseTab(CenterTab::Chat(w.mars.id)));
    w.dispatch(cx, Action::CloseTab(CenterTab::Chat(w.mercury.id)));
    assert_eq!(w.rail_active(cx), Some(files), "the panel stays");
    assert_eq!(w.tooltip(cx, files.element_id()).as_deref(), Some(NO_AGENT));
    w.click(cx, files.element_id());
    assert!(!w.dock_open(cx), "its button closed the dock");
}

#[gpui_kit::test]
fn a_muted_tool_whose_panel_is_shown_keeps_its_tile(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let files = RailEntry::Agent(AgentTool::Files);
    w.open_tab(cx, w.mercury.id);
    w.click(cx, files.element_id());
    let tile = applied_selected_tile(cx, &w.shell);
    assert_eq!(
        painted_at_centre_of(cx, w.window, files.element_id()),
        tile,
        "bright and shown"
    );

    // Every tab closed: Files is muted, and its panel is still shown.
    w.dispatch(cx, Action::CloseTab(CenterTab::Chat(w.mercury.id)));
    assert_eq!(w.tooltip(cx, files.element_id()).as_deref(), Some(NO_AGENT));
    assert_eq!(w.rail_active(cx), Some(files), "the panel stays");
    assert_eq!(
        painted_at_centre_of(cx, w.window, files.element_id()),
        tile,
        "muted and shown"
    );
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

#[gpui_kit::test]
fn the_intent_tool_follows_the_intents_list_alone(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    let intent = RailEntry::Agent(AgentTool::Intent).element_id();
    let known =
        |known: bool| Action::IntentsLoaded(known.then(|| w.login.clone()).into_iter().collect());

    // On the rail, with no panel shown: only the intents list changes.
    let (rail, _) = w.dispatch_counting(cx, known(false));
    assert!(rail > 0, "the rail was not told");
    assert_eq!(
        w.disabled(cx, intent.clone()),
        Some(true),
        "the intent ended"
    );
    assert_eq!(w.tooltip(cx, intent.clone()).as_deref(), Some(NO_INTENT));
    let (rail, _) = w.dispatch_counting(cx, known(true));
    assert!(rail > 0, "the rail was not told");
    assert!(w.enabled(cx, intent.clone()), "the intent started");
    assert_eq!(w.tooltip(cx, intent.clone()).as_deref(), Some("Intent"));

    // Its panel shown: it says so, then not.
    w.click(cx, intent.clone());
    assert_eq!(w.text_of(cx, AGENT_INTENT_SENTENCE_ID), None);
    let (_, panel) = w.dispatch_counting(cx, known(false));
    assert!(panel > 0, "the panel was not told");
    assert_eq!(
        w.text_of(cx, AGENT_INTENT_SENTENCE_ID).as_deref(),
        Some(NO_INTENT)
    );
    assert_eq!(w.tooltip(cx, intent.clone()).as_deref(), Some(NO_INTENT));
    let (_, panel) = w.dispatch_counting(cx, known(true));
    assert!(panel > 0, "the panel was not told");
    assert_eq!(w.text_of(cx, AGENT_INTENT_SENTENCE_ID), None);
    assert_eq!(w.tooltip(cx, intent).as_deref(), Some("Intent"));
}

#[gpui_kit::test]
fn files_reads_the_root_when_shown_and_draws_its_entries(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.tools.hold_files();
    w.open_tab(cx, w.mercury.id);
    assert_eq!(w.tools.calls(), [], "nothing is read before Files is shown");

    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    assert_eq!(w.tools.calls(), [files_of(&w.mercury, "")]);
    assert_eq!(
        w.rows(cx),
        Vec::<String>::new(),
        "a first read draws nothing"
    );

    w.tools.release_files(w.mercury.id, "", Ok(root()));
    w.frame(cx);
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);
}

#[gpui_kit::test]
fn opening_a_folder_reads_it_and_draws_its_entries_beneath_it(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    w.tools.hold_files();

    w.click(cx, row(0));
    assert_eq!(w.tools.calls().last(), Some(&files_of(&w.mercury, "src")));
    w.tools.release_files(w.mercury.id, "src", Ok(src()));
    w.frame(cx);
    assert_eq!(w.rows(cx), ["src", "api", "login.rs", "Cargo.toml"]);
    assert_eq!(w.row_flags(cx, 0), (Some(false), Some(true)), "src is open");
    let (src_at, api_at) = (w.text_bounds(cx, "src"), w.text_bounds(cx, "api"));
    let (Some(src_at), Some(api_at)) = (src_at, api_at) else {
        panic!("src and api are not both drawn");
    };
    assert!(api_at.left() > src_at.left(), "api is drawn right of src");

    let calls = w.tools.calls().len();
    w.click(cx, row(0));
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"], "a click closes it");
    assert_eq!(w.row_flags(cx, 0), (Some(false), Some(false)));
    assert_eq!(w.tools.calls().len(), calls, "closing reads nothing");
}

#[gpui_kit::test]
fn clicking_a_file_selects_it_and_reads_no_folder(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    let calls = w.files_calls();

    w.click(cx, row(1));
    assert_eq!(w.row_flags(cx, 1).0, Some(true), "Cargo.toml is selected");
    assert_eq!(w.row_flags(cx, 0).0, Some(false));
    assert_eq!(w.files_calls(), calls, "no new folder read");
}

#[gpui_kit::test]
fn a_click_on_a_file_opens_its_tab(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());

    w.click(cx, row(1));
    assert_eq!(w.tabs().text(cx), "[Mercury,Cargo.toml*]");
    assert_eq!(
        w.tools.calls().last(),
        Some(&ToolCall::File(w.mercury.id, "Cargo.toml".into())),
        "the document reads its file"
    );
    assert_eq!(
        w.row_flags(cx, 1).0,
        Some(true),
        "Cargo.toml stays selected"
    );
}

#[gpui_kit::test]
fn a_click_on_a_folder_opens_no_tab(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());

    w.click(cx, row(0));
    assert_eq!(w.tabs().text(cx), "[Mercury*]");
    assert!(
        !w.tools
            .calls()
            .iter()
            .any(|call| matches!(call, ToolCall::File(..))),
        "no file is read"
    );
}

#[gpui_kit::test]
fn refresh_reads_the_root_and_every_open_folder_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    w.tools.answer_files(w.mercury.id, "src", Ok(src()));
    w.click(cx, row(0));
    // A managed tooltip paints no text the harness records: read it as the description.
    assert_eq!(
        w.tooltip(cx, FILES_REFRESH_ID.into()).as_deref(),
        Some(REFRESH)
    );
    let before = w.tools.calls().len();

    w.click(cx, FILES_REFRESH_ID.into());
    assert_eq!(
        w.tools.calls()[before..],
        [files_of(&w.mercury, ""), files_of(&w.mercury, "src")]
    );
}

#[gpui_kit::test]
fn a_folder_that_went_away_closes_on_refresh(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    w.tools.answer_files(w.mercury.id, "src", Ok(src()));
    w.click(cx, row(0));
    assert_eq!(w.rows(cx), ["src", "api", "login.rs", "Cargo.toml"]);

    w.tools.answer_files(w.mercury.id, "", Ok(root()));
    let gone = FakeAgentTools::api_error(400, "invalid_path", "the folder went away");
    w.tools.answer_files(w.mercury.id, "src", Err(gone));
    w.click(cx, FILES_REFRESH_ID.into());
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);
    assert_eq!(w.row_flags(cx, 0).1, Some(false), "src is drawn closed");
    assert!(!w.files_draws(cx, READ_FAILED));
}

#[gpui_kit::test]
fn a_cut_folder_says_so(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let cut = FolderListing {
        truncated: true,
        ..root()
    };
    w.show_files(cx, &w.mercury, cut);

    let (last, line) = (
        w.text_bounds(cx, "Cargo.toml"),
        w.text_bounds(cx, FOLDER_CUT),
    );
    let (Some(last), Some(line)) = (last, line) else {
        panic!("the last entry and the cut's line are not both drawn");
    };
    assert!(
        line.top() >= last.bottom(),
        "the cut's line is drawn after the entries"
    );
}

#[gpui_kit::test]
fn a_failed_read_says_so(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.tools.answer_files(
        w.mercury.id,
        "",
        Err(FakeAgentTools::api_error(
            504,
            "agent_files_timeout",
            "too slow",
        )),
    );
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    assert!(w.files_draws(cx, READ_FAILED), "{:?}", w.rows(cx));

    w.tools.answer_files(w.mercury.id, "", Ok(root()));
    w.click(cx, FILES_REFRESH_ID.into());
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"], "↻ tried again");
    assert!(!w.files_draws(cx, READ_FAILED));
}

#[gpui_kit::test]
fn a_turn_ending_reads_the_folder_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    let read = files_of(&w.mercury, "");
    assert_eq!(w.tools.calls(), std::slice::from_ref(&read));

    w.set_state(cx, &w.mercury, AgentState::Working);
    w.set_state(cx, &w.mercury, AgentState::Done);
    assert_eq!(
        w.tools.calls(),
        [read.clone(), read.clone()],
        "one more read"
    );

    w.set_state(cx, &w.mercury, AgentState::Working);
    w.set_state(cx, &w.mercury, AgentState::Quiet);
    assert_eq!(
        w.tools.calls(),
        [read.clone(), read],
        "a quiet turn has not ended"
    );
}

#[gpui_kit::test]
fn switching_agents_drops_the_previous_agent_s_answer(cx: &mut TestAppContext) {
    let only_new = ["new"];
    for mars_first in [false, true] {
        let w = World::open(cx);
        w.tools.hold_files();
        w.open_tab(cx, w.mercury.id);
        w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
        w.open_tab(cx, w.mars.id);
        assert_eq!(
            w.tools.calls(),
            [files_of(&w.mercury, ""), files_of(&w.mars, "")]
        );

        let old = listing(&[("old", EntryKind::File)], false);
        let new = listing(&[("new", EntryKind::File)], false);
        if mars_first {
            w.tools.release_files(w.mars.id, "", Ok(new));
            w.frame(cx);
            w.tools.release_files(w.mercury.id, "", Ok(old));
        } else {
            w.tools.release_files(w.mercury.id, "", Ok(old));
            w.frame(cx);
            assert_eq!(w.rows(cx), Vec::<String>::new(), "nothing of Mercury's");
            w.tools.release_files(w.mars.id, "", Ok(new));
        }
        w.frame(cx);
        assert_eq!(w.rows(cx), only_new, "Mars's answer first: {mars_first}");
    }
}

#[gpui_kit::test]
fn a_press_in_another_group_s_chat_moves_files_to_its_agent(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.two_groups(cx, &w.mercury, &w.mars);
    // Mercury's read waits; Mars's root is answered as soon as it is read.
    w.tools.hold_files();
    let notes = listing(&[("notes.md", EntryKind::File)], false);
    w.tools.answer_files(w.mars.id, "", Ok(notes));
    let files = RailEntry::Agent(AgentTool::Files).element_id();
    w.click(cx, files.clone());
    assert_eq!(w.files_calls(), [files_of(&w.mercury, "")]);

    let (shell, panel, _) = w.click_counting(cx, chat_content_id(w.mars.id));
    assert_eq!(
        w.active_agent(cx).as_deref(),
        Some("Mars"),
        "a press in Mars's chat"
    );
    assert_eq!(
        w.files_calls(),
        [files_of(&w.mercury, ""), files_of(&w.mars, "")],
        "one read for Mars"
    );
    assert!(panel > 0, "Files was not told");
    assert!(shell > 0, "the rail was not told");
    let names = w.with_window(cx, |window, _| {
        texts_within(window, &ElementId::from(FILES_PANEL))
    });
    assert!(names.iter().any(|text| text == "Mars"), "{names:?}");
    assert!(!names.iter().any(|text| text == "Mercury"), "{names:?}");
    assert_eq!(
        w.frame_border(cx, files),
        (2., colour_of(&w.mars)),
        "Files' left border"
    );
    assert_eq!(w.rows(cx), ["notes.md"]);

    // Mercury's answer comes after the press: it is dropped.
    let late = listing(&[("late.rs", EntryKind::File)], false);
    w.tools.release_files(w.mercury.id, "", Ok(late));
    w.frame(cx);
    assert_eq!(w.rows(cx), ["notes.md"], "Mercury's late answer");
}

#[gpui_kit::test]
fn a_press_in_the_chat_of_an_agent_in_a_container_mutes_the_shown_tool(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let boxed = Agent {
        isolation: Isolation::Container,
        ..w.venus.clone()
    };
    let moved = w.state_event(&boxed, boxed.state);
    w.dispatch(cx, moved);
    w.two_groups(cx, &w.mercury, &w.venus);
    w.tools.answer_changes(w.mercury.id, Ok(three_changes()));
    let changed = RailEntry::Agent(AgentTool::ChangedFiles).element_id();
    w.click(cx, changed.clone());
    assert_eq!(w.changed_rows(cx).len(), 3);
    let read = [ToolCall::Changes(w.mercury.id)];
    assert_eq!(w.changes_calls(), read);

    let (shell, _, panel) = w.click_counting(cx, chat_content_id(w.venus.id));
    assert_eq!(
        w.active_agent(cx).as_deref(),
        Some("Venus"),
        "a press in Venus's chat"
    );
    assert!(panel > 0, "Changed files was not told");
    assert!(shell > 0, "the rail was not told");
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_SENTENCE_ID).as_deref(),
        Some(UNAVAILABLE)
    );
    assert_eq!(w.tooltip(cx, changed).as_deref(), Some(UNAVAILABLE));
    assert_eq!(w.changes_calls(), read, "nothing is read for Venus");
    assert!(w.changed_rows(cx).is_empty(), "Mercury's changes are drawn");
}

#[gpui_kit::test]
fn the_tree_is_drawn_only_while_files_applies_to_its_agent(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);

    w.dispatch(cx, Action::CloseTab(CenterTab::Chat(w.mercury.id)));
    assert_eq!(w.rows(cx), Vec::<String>::new(), "no agent, no tree");

    // Shown on the same agent again: read again, the tree held drawn until the answer.
    w.tools.hold_files();
    w.open_tab(cx, w.mercury.id);
    assert_eq!(w.tools.calls().last(), Some(&files_of(&w.mercury, "")));
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);
}

#[gpui_kit::test]
fn a_working_copy_s_folder_is_described_as_one(cx: &mut TestAppContext) {
    use EntryKind::{File, Folder};
    let (w, earth) = World::open_with_set(cx);
    let description = |cx: &mut TestAppContext, ix: usize| {
        w.with_window(cx, |window, _| {
            window
                .try_find(row(ix))
                .and_then(|row| row.description().map(str::to_owned))
        })
    };
    let root = listing(
        &[
            ("shop-web", Folder),
            ("shop-api", Folder),
            ("notes", Folder),
            ("README.md", File),
        ],
        false,
    );
    w.show_files(cx, &earth, root);
    assert_eq!(w.rows(cx), ["shop-web", "shop-api", "notes", "README.md"]);
    let described: Vec<Option<String>> = (0..4).map(|ix| description(cx, ix)).collect();
    let copy = Some(COPY_FOLDER.to_owned());
    assert_eq!(described, [copy.clone(), copy, None, None]);

    // An agent with no set holds one entry built from its row, named as its repository's
    // folder: a folder of that name in its own folder is an ordinary folder.
    let venus = Agent {
        working_copies: vec![AgentCopy {
            repo_id: w.venus.repo_id,
            name: "shop-web".into(),
            branch: w.venus.branch.clone(),
            base: Some("main".into()),
        }],
        ..w.venus.clone()
    };
    let told = w.state_event(&venus, venus.state);
    w.dispatch(cx, told);
    w.tools
        .answer_files(venus.id, "", Ok(listing(&[("shop-web", Folder)], false)));
    w.open_tab(cx, venus.id);
    assert_eq!(w.rows(cx), ["shop-web"]);
    assert_eq!(description(cx, 0), None, "Venus has no set");
}

/// A pin: only a folder at the root is a working copy's, whatever a folder inside a copy is named.
#[gpui_kit::test]
fn a_folder_inside_a_working_copy_named_as_another_copy_is_not_described_as_one(
    cx: &mut TestAppContext,
) {
    use EntryKind::{File, Folder};
    let (w, earth) = World::open_with_set(cx);
    let description = |cx: &mut TestAppContext, ix: usize| {
        w.with_window(cx, |window, _| {
            window
                .try_find(row(ix))
                .and_then(|row| row.description().map(str::to_owned))
        })
    };
    let root = listing(&[("shop-web", Folder), ("shop-api", Folder)], false);
    w.show_files(cx, &earth, root);
    w.tools.answer_files(
        earth.id,
        "shop-api",
        Ok(listing(&[("shop-web", Folder), ("lib.rs", File)], false)),
    );
    w.click(cx, row(1));
    assert_eq!(w.tools.calls().last(), Some(&files_of(&earth, "shop-api")));
    assert_eq!(w.rows(cx), ["shop-web", "shop-api", "shop-web", "lib.rs"]);
    let copy = Some(COPY_FOLDER.to_owned());
    assert_eq!(description(cx, 1), copy, "shop-api is a working copy");
    assert_eq!(
        description(cx, 2),
        None,
        "shop-api/shop-web is a folder of it"
    );
}

#[gpui_kit::test]
fn a_hidden_files_panel_reads_nothing(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Settings.element_id());
    w.set_state(cx, &w.mercury, AgentState::Working);
    w.set_state(cx, &w.mercury, AgentState::Done);
    assert_eq!(w.tools.calls(), [], "Settings is shown");

    let files = RailEntry::Agent(AgentTool::Files);
    w.click(cx, files.element_id());
    assert_eq!(w.tools.calls().len(), 1, "shown, Files reads");
    w.click(cx, files.element_id());
    assert!(!w.dock_open(cx));
    w.set_state(cx, &w.mercury, AgentState::Working);
    w.set_state(cx, &w.mercury, AgentState::Done);
    assert_eq!(w.tools.calls().len(), 1, "the dock is closed");
}

#[gpui_kit::test]
fn changed_files_reads_only_while_its_panel_is_shown(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    w.set_state(cx, &w.mercury, AgentState::Working);
    w.set_state(cx, &w.mercury, AgentState::Done);
    assert_eq!(w.changes_calls(), [], "Files is shown");

    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    assert_eq!(w.changes_calls(), [ToolCall::Changes(w.mercury.id)]);
}

#[gpui_kit::test]
fn the_title_counts_the_files_and_the_list_names_its_base(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.tools.hold_changes();
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files"),
        "while the first read is in flight"
    );
    assert_eq!(w.changed_rows(cx), Vec::<Vec<String>>::new());
    assert!(
        !w.changed_draws(cx, NO_CHANGES),
        "a first read draws nothing"
    );

    w.tools.release_changes(w.mercury.id, Ok(three_changes()));
    w.frame(cx);
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files 3")
    );
    assert!(w.changed_draws(cx, "Against main"));
    assert_eq!(
        w.changed_rows(cx),
        [
            ["A", "src/new.rs", "+12 \u{2212}0"],
            ["M", "src/lib.rs", "+12 \u{2212}3"],
            ["M", "img.png", "binary"],
        ]
    );
}

#[gpui_kit::test]
fn a_renamed_file_s_hover_is_its_old_path(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let renamed = ChangedFile {
        from: Some("src/old.rs".into()),
        ..changed("src/new.rs", ChangeStatus::Renamed, Some((1, 1)), false)
    };
    w.show_changed(cx, &w.mercury, changes(vec![renamed]));
    assert_eq!(w.changed_rows(cx), [["R", "src/new.rs", "+1 \u{2212}1"]]);
    let old_path_drawn = |cx: &mut TestAppContext| {
        w.with_window(cx, |window, _| {
            test_support::texts(window)
                .iter()
                .any(|text| text.text() == "src/old.rs")
        })
    };
    assert!(!old_path_drawn(cx), "nothing is hovered yet");

    cx.update_window(w.window.into(), |_, window, cx| {
        window.hover(changed_row(0), cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(old_path_drawn(cx), "the hover names the old path");
}

#[gpui_kit::test]
fn no_changes_says_so(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_changed(cx, &w.mercury, changes(Vec::new()));
    assert!(w.changed_draws(cx, NO_CHANGES));
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files")
    );
}

#[gpui_kit::test]
fn a_cut_list_says_so(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let mut cut = three_changes();
    cut.copies[0].truncated = true;
    w.show_changed(cx, &w.mercury, cut);

    let (last, line) = (
        w.text_bounds_in(cx, CHANGED_FILES_PANEL, "img.png"),
        w.text_bounds_in(cx, CHANGED_FILES_PANEL, CHANGES_CUT),
    );
    let (Some(last), Some(line)) = (last, line) else {
        panic!("the last file and the cut's line are not both drawn");
    };
    assert!(
        line.top() >= last.bottom(),
        "the cut's line is drawn after the files"
    );
}

#[gpui_kit::test]
fn a_failed_changes_read_says_so(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let timeout = FakeAgentTools::api_error(504, "agent_files_timeout", "too slow");
    w.tools.answer_changes(w.mercury.id, Err(timeout));
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    assert!(w.changed_draws(cx, READ_FAILED));
    assert_eq!(w.changed_rows(cx), Vec::<Vec<String>>::new());
}

#[gpui_kit::test]
fn refresh_reads_the_changes_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_changed(cx, &w.mercury, three_changes());
    let read = ToolCall::Changes(w.mercury.id);
    assert_eq!(w.changes_calls(), std::slice::from_ref(&read));

    w.click(cx, CHANGED_FILES_REFRESH_ID.into());
    assert_eq!(w.changes_calls(), [read.clone(), read]);
}

#[gpui_kit::test]
fn a_changes_answer_for_the_previous_agent_is_dropped(cx: &mut TestAppContext) {
    let only_new = [["A", "new.rs", "+2 \u{2212}0"]];
    for venus_first in [false, true] {
        let w = World::open(cx);
        w.tools.hold_changes();
        w.open_tab(cx, w.mercury.id);
        w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
        w.open_tab(cx, w.venus.id);
        let (mercury, venus) = (
            ToolCall::Changes(w.mercury.id),
            ToolCall::Changes(w.venus.id),
        );
        assert_eq!(w.changes_calls(), [mercury, venus]);

        let added = |path: &str, lines| changed(path, ChangeStatus::Added, Some((lines, 0)), false);
        let (old, new) = (
            changes(vec![added("old.rs", 1)]),
            changes(vec![added("new.rs", 2)]),
        );
        if venus_first {
            w.tools.release_changes(w.venus.id, Ok(new));
            w.frame(cx);
            w.tools.release_changes(w.mercury.id, Ok(old));
        } else {
            w.tools.release_changes(w.mercury.id, Ok(old));
            w.frame(cx);
            assert_eq!(
                w.changed_rows(cx),
                Vec::<Vec<String>>::new(),
                "nothing of Mercury's"
            );
            assert_eq!(
                w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
                Some("Changed files")
            );
            w.tools.release_changes(w.venus.id, Ok(new));
        }
        w.frame(cx);
        assert_eq!(
            w.changed_rows(cx),
            only_new,
            "Venus's answer first: {venus_first}"
        );
    }
}

#[gpui_kit::test]
fn a_click_selects_a_changed_file_and_reads_no_changes(cx: &mut TestAppContext) {
    let w = World::open(cx);
    // One path deleted and added again: two rows, each selected on its own.
    let twice = changes(vec![
        changed("src/a.rs", ChangeStatus::Deleted, Some((0, 4)), false),
        changed("src/a.rs", ChangeStatus::Added, Some((2, 0)), false),
    ]);
    w.show_changed(cx, &w.mercury, twice);
    let calls = w.changes_calls();
    let selected = |cx: &mut TestAppContext| -> Vec<Option<bool>> {
        w.with_window(cx, |window, _| {
            (0..2)
                .map(|ix| window.find(changed_row(ix)).selected())
                .collect()
        })
    };
    assert_eq!(selected(cx), [Some(false), Some(false)]);

    w.click(cx, changed_row(1));
    assert_eq!(selected(cx), [Some(false), Some(true)]);
    w.click(cx, changed_row(0));
    assert_eq!(selected(cx), [Some(true), Some(false)]);
    assert_eq!(w.changes_calls(), calls, "no new changes read");
}

#[gpui_kit::test]
fn a_click_on_a_changed_file_opens_its_diff(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let renamed = ChangedFile {
        from: Some("src/old.rs".into()),
        ..changed("src/new.rs", ChangeStatus::Renamed, Some((1, 1)), false)
    };
    w.show_changed(cx, &w.mercury, changes(vec![renamed]));

    w.click(cx, changed_row(0));
    assert_eq!(w.tabs().text(cx), "[Mercury,new.rs (diff)*]");
    let diff = DocumentRef::Diff {
        copy: "repo".into(),
        path: "src/new.rs".into(),
        from: Some("src/old.rs".into()),
    };
    assert_eq!(
        w.tools.calls().last(),
        Some(&ToolCall::Diff(w.mercury.id, diff)),
        "the document reads the diff, with the old path"
    );
}

#[gpui_kit::test]
fn an_answer_without_source_control_says_so(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let plain = CopyChanges {
        git: false,
        base: None,
        ..set_changes("repo", CopyState::Read, vec![])
    };
    w.show_changed(cx, &w.mercury, one_copy(plain));
    assert!(
        !w.is_drawn(cx, CHANGED_FILES_SENTENCE_ID),
        "the tool applies, as the app knows the repository"
    );
    assert!(w.changed_draws(cx, NO_SOURCE_CONTROL));
    assert!(!w.changed_draws(cx, NO_CHANGES));
}

#[gpui_kit::test]
fn an_agent_with_a_set_has_a_section_per_copy_in_the_set_s_order(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let answer = AgentChanges {
        copies: vec![
            set_changes(
                "shop-web",
                CopyState::Read,
                vec![changed(
                    "src/app.ts",
                    ChangeStatus::Modified,
                    Some((3, 1)),
                    false,
                )],
            ),
            set_changes("shop-api", CopyState::Read, vec![]),
            set_changes("shop-meta", CopyState::TimedOut, vec![]),
            CopyChanges {
                base: None,
                ..set_changes("shop-docs", CopyState::Gone, vec![])
            },
        ],
    };
    w.show_changed(cx, &earth, answer);
    let headings: Vec<_> = (0..4).map(|i| w.copy_heading_of(cx, i)).collect();
    assert_eq!(
        headings,
        [
            Some("shop-web \u{b7} Against main".into()),
            Some("shop-api \u{b7} Against main".into()),
            Some("shop-meta \u{b7} Against main".into()),
            Some("shop-docs".into())
        ]
    );
    assert_eq!(w.changed_rows(cx), [["M", "src/app.ts", "+3 \u{2212}1"]]);
    assert_eq!(w.copy_note_of(cx, 0), None);
    assert_eq!(w.copy_note_of(cx, 1).as_deref(), Some(NO_CHANGES));
    assert_eq!(w.copy_note_of(cx, 2).as_deref(), Some(COPY_TIMED_OUT));
    assert_eq!(w.copy_note_of(cx, 3).as_deref(), Some(COPY_GONE));
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files 1")
    );
    assert!(
        !w.changed_draws(cx, "Against main"),
        "no line of its own: the headings name the base"
    );
}

#[gpui_kit::test]
fn an_unreadable_copy_shows_the_daemon_s_note(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let note = "This repository's git settings include other settings by condition, so \
                Helmsmith does not read it in an agent's copy.";
    w.show_changed(
        cx,
        &earth,
        AgentChanges {
            copies: vec![
                set_changes("shop-web", CopyState::Read, vec![]),
                CopyChanges {
                    note: Some(note.to_owned()),
                    ..set_changes("shop-api", CopyState::Unreadable, vec![])
                },
            ],
        },
    );
    assert_eq!(w.copy_note_of(cx, 1).as_deref(), Some(note));
    assert_eq!(w.copy_note_of(cx, 0).as_deref(), Some(NO_CHANGES));
}

#[gpui_kit::test]
fn an_unreadable_copy_says_so_beside_a_read_one(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    w.show_changed(
        cx,
        &earth,
        AgentChanges {
            copies: vec![
                set_changes(
                    "shop-web",
                    CopyState::Read,
                    vec![changed(
                        "src/app.ts",
                        ChangeStatus::Modified,
                        Some((3, 1)),
                        false,
                    )],
                ),
                set_changes("shop-api", CopyState::Unreadable, vec![]),
            ],
        },
    );
    assert_eq!(
        w.copy_heading_of(cx, 1).as_deref(),
        Some("shop-api \u{b7} Against main")
    );
    assert_eq!(w.copy_note_of(cx, 1).as_deref(), Some(COPY_UNREADABLE));
    assert_eq!(w.copy_note_of(cx, 0), None);
    assert_eq!(
        w.changed_rows(cx),
        [["M", "src/app.ts", "+3 \u{2212}1"]],
        "the read copy draws its files"
    );
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files 1")
    );
}

#[gpui_kit::test]
fn each_copy_has_its_own_cut_line_and_the_title_sums_the_copies(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let file = |path: &str| changed(path, ChangeStatus::Modified, Some((1, 0)), false);
    let web = CopyChanges {
        truncated: true,
        ..set_changes(
            "shop-web",
            CopyState::Read,
            vec![file("a.ts"), file("b.ts")],
        )
    };
    let api = set_changes("shop-api", CopyState::Read, vec![file("c.rs")]);
    w.show_changed(
        cx,
        &earth,
        AgentChanges {
            copies: vec![web, api],
        },
    );
    let panel = ElementId::from(CHANGED_FILES_PANEL);
    let (cuts, api_heading) = w.with_window(cx, |window, _| {
        let cuts: Vec<Bounds<Pixels>> = test_support::texts(window)
            .into_iter()
            .filter(|text| text.text() == CHANGES_CUT && text.path().contains(&panel))
            .map(|text| text.bounds())
            .collect();
        let heading = window
            .try_find(ElementId::from((CHANGED_FILES_COPY_ID, 1_usize)))
            .map(|element| element.bounds());
        (cuts, heading)
    });
    let Some(api_heading) = api_heading else {
        panic!("shop-api's heading is not drawn");
    };
    assert_eq!(cuts.len(), 1, "shop-web's cut line alone");
    assert!(
        cuts[0].bottom() <= api_heading.top(),
        "shop-web's cut line is drawn above shop-api's heading"
    );
    assert_eq!(w.changed_rows(cx).len(), 3);
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files 3")
    );
}

#[gpui_kit::test]
fn a_path_changed_in_two_copies_is_selected_in_one(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let lib = || changed("src/lib.rs", ChangeStatus::Modified, Some((1, 0)), false);
    w.show_changed(
        cx,
        &earth,
        AgentChanges {
            copies: vec![
                set_changes("shop-web", CopyState::Read, vec![lib()]),
                set_changes("shop-api", CopyState::Read, vec![lib()]),
            ],
        },
    );
    w.click(cx, changed_row(1));
    let selected = |cx: &mut TestAppContext, ix| {
        w.with_window(cx, |window, _| window.find(changed_row(ix)).selected())
    };
    assert_eq!(selected(cx, 1), Some(true), "shop-api's src/lib.rs");
    assert_eq!(
        selected(cx, 0),
        Some(false),
        "shop-web's src/lib.rs is another file"
    );
}

#[gpui_kit::test]
fn a_copy_s_heading_and_its_line_reach_assistive_technology(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    w.show_changed(
        cx,
        &earth,
        one_copy(set_changes("shop-web", CopyState::Gone, vec![])),
    );
    let node = |cx: &mut TestAppContext, id: ElementId| {
        w.with_window(cx, |window, _| {
            window
                .try_find(id)
                .map(|node| (node.role(), node.label().map(str::to_owned)))
        })
    };
    assert_eq!(
        node(cx, ElementId::from((CHANGED_FILES_COPY_ID, 0_usize))),
        Some((
            Some(Role::Heading),
            Some("shop-web \u{b7} Against main".to_owned())
        ))
    );
    assert_eq!(
        node(cx, ElementId::from((CHANGED_FILES_COPY_NOTE_ID, 0_usize))),
        Some((Some(Role::Label), Some(COPY_GONE.to_owned()))),
        "the line under the heading is a label named by its text"
    );
}

/// A copy's heading and its line are each one node of assistive technology: the text inside
/// them is plain, so a screen reader does not read it a second time.
#[gpui_kit::test]
fn a_copy_s_heading_and_its_line_are_each_named_once(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    w.show_changed(
        cx,
        &earth,
        one_copy(set_changes("shop-web", CopyState::Gone, vec![])),
    );
    for id in [
        ElementId::from((CHANGED_FILES_COPY_ID, 0_usize)),
        ElementId::from((CHANGED_FILES_COPY_NOTE_ID, 0_usize)),
    ] {
        let (drawn, inside) = w.with_window(cx, |window, _| {
            (
                window.try_find(id.clone()).is_some(),
                window
                    .within(id.clone())
                    .find_all_by_role(Role::Label)
                    .len(),
            )
        });
        assert!(drawn, "{id:?} is drawn");
        assert_eq!(inside, 0, "{id:?} holds no node of its own text");
    }
}

/// The pointer resting on a copy's heading shows the heading's whole text, so a long name's
/// base can be read.
#[gpui_kit::test]
fn a_copy_s_heading_s_hover_is_its_whole_text(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    w.show_changed(
        cx,
        &earth,
        one_copy(set_changes("shop-web", CopyState::Read, vec![])),
    );
    let heading = "shop-web \u{b7} Against main";
    let drawn = |cx: &mut TestAppContext| {
        w.with_window(cx, |window, _| {
            test_support::texts(window)
                .iter()
                .filter(|text| text.text() == heading)
                .count()
        })
    };
    let before = drawn(cx);
    cx.update_window(w.window.into(), |_, window, cx| {
        window.hover(ElementId::from((CHANGED_FILES_COPY_ID, 0_usize)), cx)
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        drawn(cx),
        before + 1,
        "the hover draws the heading once more"
    );
}

/// A copy whose section draws a line in place of its rows may still hold files: the rows
/// after it are numbered on from the rows before it, so each row of the others is drawn.
#[gpui_kit::test]
fn the_rows_after_a_copy_that_draws_a_line_follow_on(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let file = |path: &str| changed(path, ChangeStatus::Modified, Some((1, 0)), false);
    w.show_changed(
        cx,
        &earth,
        AgentChanges {
            copies: vec![
                set_changes("shop-web", CopyState::Read, vec![file("a.ts")]),
                set_changes("shop-api", CopyState::TimedOut, vec![file("b.rs")]),
                set_changes("shop-meta", CopyState::Read, vec![file("c.rs")]),
            ],
        },
    );
    assert_eq!(w.copy_note_of(cx, 1).as_deref(), Some(COPY_TIMED_OUT));
    assert_eq!(
        w.changed_rows(cx),
        [["M", "a.ts", "+1 \u{2212}0"], ["M", "c.rs", "+1 \u{2212}0"]]
    );
    assert_eq!(
        w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
        Some("Changed files 2")
    );
}

#[gpui_kit::test]
fn an_agent_without_a_set_whose_copy_was_not_read_says_so_as_before(cx: &mut TestAppContext) {
    for state in [CopyState::TimedOut, CopyState::Gone, CopyState::Unreadable] {
        let w = World::open(cx);
        w.show_changed(cx, &w.venus, one_copy(set_changes("repo", state, vec![])));
        assert!(w.changed_draws(cx, READ_FAILED), "{state:?}");
        assert_eq!(w.copy_heading_of(cx, 0), None, "no heading: {state:?}");
        assert_eq!(
            w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(),
            Some("Changed files"),
            "{state:?}"
        );
    }
}

#[gpui_kit::test]
fn a_turn_end_batched_with_another_change_still_reads_the_folder_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    let read = files_of(&w.mercury, "");

    // Working and Done queued together: the panel is told once, when Mercury is done.
    let working = w.state_event(&w.mercury, AgentState::Working);
    let done = w.state_event(&w.mercury, AgentState::Done);
    w.dispatch_batch(cx, vec![working, done]);
    assert_eq!(
        w.files_calls(),
        [read.clone(), read.clone()],
        "the turn that ended in the batch"
    );

    // Done and the next turn's Working queued together: told once, when Mercury works.
    w.set_state(cx, &w.mercury, AgentState::Working);
    let done = w.state_event(&w.mercury, AgentState::Done);
    let working = w.state_event(&w.mercury, AgentState::Working);
    w.dispatch_batch(cx, vec![done, working]);
    assert_eq!(
        w.files_calls(),
        [read.clone(), read.clone(), read],
        "the turn that ended before the next one began"
    );
}

#[gpui_kit::test]
fn a_turn_end_batched_with_another_change_still_reads_the_changes_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_changed(cx, &w.mercury, three_changes());
    let read = ToolCall::Changes(w.mercury.id);

    let working = w.state_event(&w.mercury, AgentState::Working);
    let done = w.state_event(&w.mercury, AgentState::Done);
    w.dispatch_batch(cx, vec![working, done]);
    assert_eq!(
        w.changes_calls(),
        [read.clone(), read.clone()],
        "the turn that ended in the batch"
    );

    w.set_state(cx, &w.mercury, AgentState::Working);
    let done = w.state_event(&w.mercury, AgentState::Done);
    let working = w.state_event(&w.mercury, AgentState::Working);
    w.dispatch_batch(cx, vec![done, working]);
    assert_eq!(
        w.changes_calls(),
        [read.clone(), read.clone(), read],
        "the turn that ended before the next one began"
    );
}

#[gpui_kit::test]
fn a_turn_that_ended_while_the_link_was_away_reads_the_folder_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    w.set_state(cx, &w.mercury, AgentState::Working);
    let read = files_of(&w.mercury, "");
    assert_eq!(w.files_calls(), std::slice::from_ref(&read));

    // The link comes back with a snapshot in which Mercury is done.
    w.snapshot(cx, AgentState::Done);
    assert_eq!(w.files_calls(), [read.clone(), read], "one more read");
}

/// How many times the Files and the Changed files panels are told to draw again when the
/// entity `pick` takes from the services notifies, and nothing else changes.
fn told_when<T: 'static>(
    w: &World,
    cx: &mut TestAppContext,
    pick: impl Fn(&ShellServices) -> Entity<T>,
) -> (usize, usize) {
    let entity = pick(&w.services(cx));
    w.reading_panels_told(cx, |cx| entity.update(cx, |_, cx| cx.notify()))
}

#[gpui_kit::test]
fn the_reading_panels_follow_the_agents(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = told_when(&w, cx, |services| services.agents().clone());
    assert!(files > 0, "Files was not told");
    assert!(changed > 0, "Changed files was not told");
}

#[gpui_kit::test]
fn the_reading_panels_follow_the_dock_and_the_right_view(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = told_when(&w, cx, |services| services.chrome.clone());
    assert!(files > 0, "Files was not told");
    assert!(changed > 0, "Changed files was not told");
}

#[gpui_kit::test]
fn the_reading_panels_follow_the_intents(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = told_when(&w, cx, |services| services.intents().clone());
    assert!(files > 0, "Files was not told");
    assert!(changed > 0, "Changed files was not told");
}

#[gpui_kit::test]
fn the_reading_panels_follow_the_theme(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = told_when(&w, cx, |services| services.appearance.clone());
    assert!(files > 0, "Files was not told");
    assert!(changed > 0, "Changed files was not told");
}

#[gpui_kit::test]
fn the_reading_panels_follow_the_connection(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = told_when(&w, cx, |services| services.connection.clone());
    assert!(files > 0, "Files was not told");
    assert!(changed > 0, "Changed files was not told");
}

#[gpui_kit::test]
fn the_folder_is_read_again_each_time_the_connection_returns(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.tools
        .answer_files(w.mercury.id, "", Err(LinkError::NotConnected));
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    assert!(w.files_draws(cx, READ_FAILED));
    let read = files_of(&w.mercury, "");
    let connection = w.services(cx).connection;

    // A notification of the connection that does not bring it back reads nothing.
    connection.update(cx, |_, cx| cx.notify());
    w.frame(cx);
    assert_eq!(
        w.files_calls(),
        std::slice::from_ref(&read),
        "still connected"
    );

    w.tools.answer_files(w.mercury.id, "", Ok(root()));
    w.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(w.files_calls(), std::slice::from_ref(&read), "not back yet");
    w.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(w.files_calls(), [read.clone(), read.clone()], "read again");
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);

    // Nothing failed now: each return still reads the tree, the open folder too.
    let lib = listing(&[("lib.rs", EntryKind::File)], false);
    w.tools.answer_files(w.mercury.id, "src", Ok(lib.clone()));
    w.click(cx, row(0));
    let src = files_of(&w.mercury, "src");
    w.tools.answer_files(w.mercury.id, "", Ok(root()));
    w.tools.answer_files(w.mercury.id, "src", Ok(lib));
    w.reconnect(cx);
    assert_eq!(
        w.files_calls()[2..],
        [src.clone(), read.clone(), src],
        "the tree and its open folder"
    );

    // A closed folder is not read.
    w.click(cx, row(0));
    w.reconnect(cx);
    assert_eq!(w.files_calls().len(), 6);
    assert_eq!(w.files_calls()[5], read, "the agent's folder alone");
}

#[gpui_kit::test]
fn the_changes_are_read_again_each_time_the_connection_returns(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.tools
        .answer_changes(w.mercury.id, Err(LinkError::NotConnected));
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    assert!(w.changed_draws(cx, READ_FAILED));
    let read = ToolCall::Changes(w.mercury.id);
    let connection = w.services(cx).connection;

    connection.update(cx, |_, cx| cx.notify());
    w.frame(cx);
    assert_eq!(
        w.changes_calls(),
        std::slice::from_ref(&read),
        "still connected"
    );

    w.tools.answer_changes(w.mercury.id, Ok(three_changes()));
    w.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(
        w.changes_calls(),
        std::slice::from_ref(&read),
        "not back yet"
    );
    w.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(
        w.changes_calls(),
        [read.clone(), read.clone()],
        "read again"
    );
    assert_eq!(w.changed_rows(cx).len(), 3);

    // Nothing failed now: each return still reads.
    w.reconnect(cx);
    assert_eq!(w.changes_calls().len(), 3, "read on the next return too");

    // Nothing is read while the panel is hidden; it reads when shown again.
    w.click(cx, RailEntry::Settings.element_id());
    w.reconnect(cx);
    assert_eq!(w.changes_calls().len(), 3, "Settings is shown");
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    assert_eq!(w.changes_calls().len(), 4, "shown again");
}

#[gpui_kit::test]
fn a_reconnect_told_in_one_batch_reads_the_folder_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.tools
        .answer_files(w.mercury.id, "", Err(LinkError::NotConnected));
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    assert!(w.files_draws(cx, READ_FAILED));

    w.tools.answer_files(w.mercury.id, "", Ok(root()));
    w.dispatch_batch(cx, w.lost_and_back());
    let read = files_of(&w.mercury, "");
    assert_eq!(
        w.files_calls(),
        [read.clone(), read],
        "lost and back at once"
    );
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);
    assert!(!w.files_draws(cx, READ_FAILED));
}

#[gpui_kit::test]
fn a_reconnect_told_in_one_batch_reads_the_changes_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.tools
        .answer_changes(w.mercury.id, Err(LinkError::NotConnected));
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    assert!(w.changed_draws(cx, READ_FAILED));

    w.tools.answer_changes(w.mercury.id, Ok(three_changes()));
    w.dispatch_batch(cx, w.lost_and_back());
    let read = ToolCall::Changes(w.mercury.id);
    assert_eq!(
        w.changes_calls(),
        [read.clone(), read],
        "lost and back at once"
    );
    assert_eq!(w.changed_rows(cx).len(), 3);
    assert!(!w.changed_draws(cx, READ_FAILED));
}

#[gpui_kit::test]
fn a_folder_read_that_fails_after_the_reconnect_never_stays(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.tools.hold_files();
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    let read = files_of(&w.mercury, "");

    w.reconnect(cx);
    assert_eq!(w.files_calls(), [read.clone(), read], "read on the return");
    // The first read fails only now, after the return: its failure is not drawn.
    w.tools
        .release_files(w.mercury.id, "", Err(LinkError::NotConnected));
    w.frame(cx);
    assert!(!w.files_draws(cx, READ_FAILED), "the earlier read failed");
    w.tools.release_files(w.mercury.id, "", Ok(root()));
    w.frame(cx);
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"]);
}

#[gpui_kit::test]
fn a_changes_read_that_fails_after_the_reconnect_never_stays(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.tools.hold_changes();
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    let read = ToolCall::Changes(w.mercury.id);

    w.reconnect(cx);
    assert_eq!(
        w.changes_calls(),
        [read.clone(), read],
        "read on the return"
    );
    w.tools
        .release_changes(w.mercury.id, Err(LinkError::NotConnected));
    w.frame(cx);
    assert!(!w.changed_draws(cx, READ_FAILED), "the earlier read failed");
    w.tools.release_changes(w.mercury.id, Ok(three_changes()));
    w.frame(cx);
    assert_eq!(w.changed_rows(cx).len(), 3);
}

#[gpui_kit::test]
fn a_turn_wholly_inside_an_outage_reads_the_folder_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.show_files(cx, &w.mercury, root());
    let read = files_of(&w.mercury, "");
    assert_eq!(w.files_calls(), std::slice::from_ref(&read));

    // Mercury works and ends a turn while the link is away: the snapshot taken on the
    // return shows it as it was.
    w.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    w.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    w.snapshot(cx, w.mercury.state);
    assert_eq!(
        w.files_calls(),
        [read.clone(), read],
        "read once on the return"
    );
}

#[gpui_kit::test]
fn a_repeated_connected_is_one_return_and_one_read(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.opens_connected(cx);
    w.show_files(cx, &w.mercury, root());
    let read = files_of(&w.mercury, "");
    let connection = w.services(cx).connection;
    let connects = |cx: &mut TestAppContext| connection.read_with(cx, |c, _| c.connects());

    w.tools.answer_files(w.mercury.id, "", Ok(root()));
    w.reconnect(cx);
    assert_eq!(connects(cx), 1, "the return is counted");
    assert_eq!(w.files_calls(), [read.clone(), read], "read on the return");

    // The link tells Connected again with no drop between: no return, nothing read.
    w.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(connects(cx), 1, "a second Connected is no return");
    assert_eq!(w.files_calls().len(), 2, "read again");
}

#[gpui_kit::test]
fn an_older_folder_read_never_lands_on_one_that_could_not_start(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    w.tools.hold_files();
    w.click(cx, row(0));
    w.click(cx, row(0));
    assert_eq!(w.files_calls().len(), 2, "src read once, then closed");

    // The link is gone: src opened again cannot be read.
    let connection = w.services(cx).connection;
    connection.update(cx, |connection, _| connection.drop_agent_tool_commands());
    w.click(cx, row(0));
    assert!(w.files_draws(cx, READ_FAILED));

    let old = listing(&[("old.rs", EntryKind::File)], false);
    w.tools.release_files(w.mercury.id, "src", Ok(old));
    w.frame(cx);
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"], "the older read landed");
    assert!(w.files_draws(cx, READ_FAILED));
}

#[gpui_kit::test]
fn closing_and_reopening_a_folder_keeps_only_its_latest_read(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    w.tools.hold_files();
    w.click(cx, row(0));
    w.click(cx, row(0));
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"], "opened, then closed");

    // Opened again: this read is answered at once, the first one later.
    let new = listing(&[("new.rs", EntryKind::File)], false);
    w.tools.answer_files(w.mercury.id, "src", Ok(new));
    w.click(cx, row(0));
    let src_read = files_of(&w.mercury, "src");
    assert_eq!(w.files_calls()[1..], [src_read.clone(), src_read]);
    assert_eq!(w.rows(cx), ["src", "new.rs", "Cargo.toml"]);

    let old = listing(&[("old.rs", EntryKind::File)], false);
    w.tools.release_files(w.mercury.id, "src", Ok(old));
    w.frame(cx);
    assert_eq!(
        w.rows(cx),
        ["src", "new.rs", "Cargo.toml"],
        "the first read's answer came last"
    );
}

#[gpui_kit::test]
fn closing_a_rail_entry_that_is_not_shown_opens_nothing(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mars.id);
    let (files, changed) = (
        RailEntry::Agent(AgentTool::Files),
        RailEntry::Agent(AgentTool::ChangedFiles),
    );
    let close = |cx: &mut TestAppContext, entry: RailEntry| {
        cx.update_window(w.window.into(), |_, window, cx| {
            w.shell
                .update(cx, |shell, cx| shell.close_rail_entry(entry, window, cx));
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        w.frame(cx);
    };

    // Another entry is shown: it stays.
    w.click(cx, files.element_id());
    close(cx, changed);
    assert_eq!(w.rail_active(cx), Some(files), "another entry was shown");
    assert!(w.dock_open(cx));

    close(cx, files);
    assert!(!w.dock_open(cx), "the entry shown closes its dock");

    // The dock is closed: it stays closed.
    close(cx, changed);
    assert!(!w.dock_open(cx), "the dock was opened");
}

#[gpui_kit::test]
fn a_note_line_is_not_a_row(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    let timeout = FakeAgentTools::api_error(504, "agent_files_timeout", "too slow");
    w.tools.answer_files(w.mercury.id, "src", Err(timeout));
    w.click(cx, row(0));

    assert_eq!(w.rows(cx), ["src", "Cargo.toml"], "the entries alone");
    assert_eq!(w.note(cx, 0).as_deref(), Some(READ_FAILED));
}

#[gpui_kit::test]
fn reopening_the_dock_on_files_reads_again(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    let (files, read) = (RailEntry::Agent(AgentTool::Files), files_of(&w.mercury, ""));

    w.click(cx, files.element_id());
    assert!(!w.dock_open(cx));
    w.click(cx, files.element_id());
    assert!(w.dock_open(cx));
    assert_eq!(w.files_calls(), [read.clone(), read], "shown again");
}

#[gpui_kit::test]
fn a_folder_read_the_dock_s_close_gave_up_is_never_drawn(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_files(cx, &w.mercury, root());
    let files = RailEntry::Agent(AgentTool::Files).element_id();
    w.tools.hold_files();
    w.click(cx, ElementId::from(FILES_REFRESH_ID));
    w.click(cx, files.clone());
    assert!(!w.dock_open(cx), "the dock closed while the root is read");

    // The read the close gave up is answered while the dock is closed.
    let late = listing(&[("late.rs", EntryKind::File)], false);
    w.tools.release_files(w.mercury.id, "", Ok(late));
    w.frame(cx);
    w.click(cx, files);
    assert_eq!(w.files_calls().len(), 3, "read again on the reopen");
    assert!(!w.files_draws(cx, "late.rs"), "the given-up read's answer");
    assert_eq!(w.rows(cx), ["src", "Cargo.toml"], "the rows drawn before");
}

#[gpui_kit::test]
fn a_changes_read_the_dock_s_close_gave_up_is_never_drawn(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_changed(cx, &w.mercury, three_changes());
    let tool = RailEntry::Agent(AgentTool::ChangedFiles).element_id();
    w.tools.hold_changes();
    w.click(cx, ElementId::from(CHANGED_FILES_REFRESH_ID));
    w.click(cx, tool.clone());
    assert!(
        !w.dock_open(cx),
        "the dock closed while the changes are read"
    );

    // The read the close gave up is answered while the dock is closed.
    let late = changes(vec![changed(
        "late.rs",
        ChangeStatus::Added,
        Some((1, 0)),
        false,
    )]);
    w.tools.release_changes(w.mercury.id, Ok(late));
    w.frame(cx);
    w.click(cx, tool);
    assert_eq!(w.changes_calls().len(), 3, "read again on the reopen");
    let rows = w.changed_rows(cx);
    assert!(
        !rows.iter().flatten().any(|text| text.contains("late.rs")),
        "the given-up read's answer: {rows:?}"
    );
    assert_eq!(rows.len(), 3, "the rows drawn before");
}

#[gpui_kit::test]
fn a_tool_remembered_from_the_last_run_waits_for_an_agent_then_reads(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let store = AppStateStore::new(home.path());
    let remembered = AppState {
        right_pane: Some(RailEntry::Agent(AgentTool::Files)),
        ..AppState::default()
    };
    store
        .save(&remembered)
        .unwrap_or_else(|e| panic!("not saved: {e}"));
    let w = World::open_remembering(cx, store);

    assert!(w.shown(cx, AgentTool::Files), "Files is shown at the start");
    assert_eq!(w.text_of(cx, FILES_SENTENCE_ID).as_deref(), Some(NO_AGENT));
    assert_eq!(w.files_calls(), [], "nothing is read without an agent");

    w.open_tab(cx, w.mercury.id);
    assert_eq!(
        w.files_calls(),
        [files_of(&w.mercury, "")],
        "one read of the agent's folder"
    );
    assert_eq!(w.text_of(cx, FILES_SENTENCE_ID), None);
}

#[gpui_kit::test]
fn an_older_folder_read_of_the_same_agent_never_lands_last(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.tools.hold_files();
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::Files).element_id());
    w.click(cx, FILES_REFRESH_ID.into());
    let read = files_of(&w.mercury, "");
    assert_eq!(w.files_calls(), [read.clone(), read]);

    let old = listing(&[("old", EntryKind::File)], false);
    w.tools.release_files(w.mercury.id, "", Ok(old));
    w.frame(cx);
    assert_eq!(
        w.rows(cx),
        Vec::<String>::new(),
        "nothing of the older read"
    );

    let new = listing(&[("new", EntryKind::File)], false);
    w.tools.release_files(w.mercury.id, "", Ok(new));
    w.frame(cx);
    assert_eq!(w.rows(cx), ["new"]);
}

#[gpui_kit::test]
fn an_older_changes_read_of_the_same_agent_never_lands_last(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.tools.hold_changes();
    w.open_tab(cx, w.mercury.id);
    w.click(cx, RailEntry::Agent(AgentTool::ChangedFiles).element_id());
    w.click(cx, CHANGED_FILES_REFRESH_ID.into());
    let read = ToolCall::Changes(w.mercury.id);
    assert_eq!(w.changes_calls(), [read.clone(), read]);

    let added = |path: &str, lines| changed(path, ChangeStatus::Added, Some((lines, 0)), false);
    w.tools
        .release_changes(w.mercury.id, Ok(changes(vec![added("old.rs", 1)])));
    w.frame(cx);
    assert_eq!(
        w.changed_rows(cx),
        Vec::<Vec<String>>::new(),
        "nothing of the older read"
    );

    w.tools
        .release_changes(w.mercury.id, Ok(changes(vec![added("new.rs", 2)])));
    w.frame(cx);
    assert_eq!(w.changed_rows(cx), [["A", "new.rs", "+2 \u{2212}0"]]);
}

#[gpui_kit::test]
fn the_rail_keeps_room_for_the_plugins_tools_at_the_smallest_window(cx: &mut TestAppContext) {
    let smallest = (
        f32::from(MIN_WINDOW_SIZE.width),
        f32::from(MIN_WINDOW_SIZE.height),
    );
    let w = World::open_in(cx, smallest);
    let plugins = vec![github_status()];
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    w.dispatch(
        cx,
        Action::feature(PluginsAction::Loaded { plugins, tools }),
    );

    let (group, button) = w.with_window(cx, |window, _| {
        (
            window.find(RAIL_TOOLS_ID).bounds(),
            window.find(tool_button_id("github:pulls")).bounds(),
        )
    });
    assert!(
        group.size.height >= button.size.height,
        "the plugins' group {group:?} is not one tool button {button:?} tall"
    );
}

#[gpui_kit::test]
fn the_intent_panel_shows_the_agent_s_intent_read_only(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_intent(cx);

    let wanted = [
        intent_state_label(&w.login),
        "fix-login",
        kind_label(IntentKind::Enhancement),
        "Fix login",
        "Seed of fix-login",
    ];
    assert_eq!(
        w.intent_texts(cx, &wanted),
        wanted,
        "the state, the slug, the kind, the title, then the body"
    );
    // A button's label is its accessible name, not a text the harness records.
    assert_eq!(
        w.text_of(cx, AGENT_INTENT_OPEN_ID).as_deref(),
        Some(OPEN_IN_INTENTS)
    );
    assert!(w.enabled(cx, ElementId::from(AGENT_INTENT_OPEN_ID)));
    let (body, open) = w.with_window(cx, |window, _| {
        (
            window.find(AGENT_INTENT_BODY_ID).bounds(),
            window.find(AGENT_INTENT_OPEN_ID).bounds(),
        )
    });
    assert!(body.size.height > px(0.), "the body takes no room");
    assert!(
        open.top() >= body.bottom(),
        "the button is not below the body"
    );
    assert_eq!(w.text_of(cx, AGENT_INTENT_SENTENCE_ID), None);

    // Nothing in it edits: no text input, none of the detail's controls, one button.
    let (buttons, inputs, detail_controls) = w.with_window(cx, |window, _| {
        let panel = window.within(AGENT_INTENT_PANEL);
        let buttons: Vec<String> = panel
            .find_all_by_role(Role::Button)
            .iter()
            .map(|button| button.label().unwrap_or_default().to_owned())
            .collect();
        let inputs = [Role::TextInput, Role::MultilineTextInput, Role::ComboBox]
            .into_iter()
            .map(|role| panel.find_all_by_role(role).len())
            .sum::<usize>();
        let detail_controls = [DETAIL_KIND_ID, DETAIL_TITLE_ID, DETAIL_TITLE_INPUT_ID]
            .into_iter()
            .filter(|id| panel.try_find(*id).is_some())
            .count();
        (buttons, inputs, detail_controls)
    });
    assert_eq!(buttons, [OPEN_IN_INTENTS], "its one button");
    assert_eq!(inputs, 0, "a text input or a menu");
    assert_eq!(detail_controls, 0, "the detail's kind or title control");
}

#[gpui_kit::test]
fn the_intent_panel_follows_the_agents(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let agents = w.services(cx).agents();
    let told = w.intent_panel_told(cx, |cx| agents.update(cx, |_, cx| cx.notify()));
    assert!(told > 0, "the Intent panel was not told");
}

#[gpui_kit::test]
fn the_intent_panel_follows_the_dock_and_the_right_view(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let chrome = w.services(cx).chrome;
    let told = w.intent_panel_told(cx, |cx| chrome.update(cx, |_, cx| cx.notify()));
    assert!(told > 0, "the Intent panel was not told");
}

#[gpui_kit::test]
fn the_intent_panel_shows_each_agent_s_own_intent(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let cache = intent("fix-cache", IntentState::Sent, Phase::Review);
    w.dispatch(
        cx,
        Action::IntentsLoaded(vec![w.login.clone(), cache.clone()]),
    );
    let venus = Agent {
        intent_id: Some(cache.id),
        ..w.venus.clone()
    };
    let venus_on_cache = w.state_event(&venus, venus.state);
    w.dispatch(cx, venus_on_cache);
    w.show_intent(cx);

    let all = [
        "Fix login",
        "Seed of fix-login",
        "Fix cache",
        "Seed of fix-cache",
    ];
    let (login, cache) = (&all[..2], &all[2..]);
    assert_eq!(w.intent_texts(cx, &all), login, "Mercury's");
    w.open_tab(cx, w.venus.id);
    assert_eq!(w.intent_texts(cx, &all), cache, "Venus's");
    w.open_tab(cx, w.mercury.id);
    assert_eq!(w.intent_texts(cx, &all), login, "Mercury's again");
}

/// The rail alone, its muted Files tool on screen, recording what each of its two callbacks
/// is given.
struct RailProbe {
    selected: Rc<RefCell<Vec<RailEntry>>>,
    closed: Rc<RefCell<Vec<RailEntry>>>,
}

impl Render for RailProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (selected, closed) = (self.selected.clone(), self.closed.clone());
        let files = RailEntry::Agent(AgentTool::Files);
        rail(
            RailEntries {
                entries: &[],
                shown: |_| false,
                on_open: |_, _: &mut Window, _: &mut App| {},
                own_buttons: Vec::new(),
            },
            Some(files),
            (
                move |entry, _: &mut Window, _: &mut App| selected.borrow_mut().push(entry),
                move |entry, _: &mut Window, _: &mut App| closed.borrow_mut().push(entry),
            ),
            vec![AgentToolButton {
                entry: files,
                light: ToolLight::Muted(NO_AGENT),
                accent: None,
            }],
            Vec::new(),
            |_, _, _| {},
            None,
            cx,
        )
    }
}

#[gpui_kit::test]
fn a_muted_tool_on_screen_only_closes_when_clicked(cx: &mut TestAppContext) {
    let (selected, closed) = (Rc::default(), Rc::default());
    let probe = RailProbe {
        selected: Rc::clone(&selected),
        closed: Rc::clone(&closed),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(200.), px(800.)),
        })),
        ..Default::default()
    };
    let opened = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| probe))
    });
    let (window, _) = opened.unwrap_or_else(|e| panic!("the rail's window: {e}"));
    let files = RailEntry::Agent(AgentTool::Files);
    cx.update_window(window, |_, window, cx| window.click(files.element_id(), cx))
        .unwrap_or_else(|e| panic!("the rail's window: {e}"));
    cx.run_until_parked();
    assert_eq!(*closed.borrow(), [files], "on_close was not given the tool");
    assert_eq!(*selected.borrow(), [], "on_select was called");
}

#[gpui_kit::test]
fn a_finished_intent_still_lights_the_tool_and_says_it_is_finished(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let resolved = Intent {
        state: IntentState::Resolved,
        resolved_at: w.login.sent_at,
        ..w.login.clone()
    };
    w.dispatch(cx, Action::IntentsLoaded(vec![resolved.clone()]));
    w.show_intent(cx);

    let tool = RailEntry::Agent(AgentTool::Intent).element_id();
    assert_ne!(w.disabled(cx, tool.clone()), Some(true), "the tool is lit");
    assert!(w.enabled(cx, tool));
    let label = intent_state_label(&resolved);
    assert_ne!(label, intent_state_label(&w.login));
    assert_eq!(
        w.intent_texts(cx, &[label]),
        [label],
        "it says it is finished"
    );
    assert_eq!(w.text_of(cx, AGENT_INTENT_SENTENCE_ID), None);
}

#[gpui_kit::test]
fn open_in_intents_shows_the_intents_pane_on_that_intent(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_intent(cx);

    w.click(cx, ElementId::from(AGENT_INTENT_OPEN_ID));
    assert_eq!(w.rail_active(cx), Some(RailEntry::Intents));
    let screen = w
        .shell
        .read_with(cx, |shell, cx| *intents_pane(shell).read(cx).screen());
    assert_eq!(screen, Screen::Detail(w.login.id));
}

#[gpui_kit::test]
fn the_intent_panel_follows_the_active_agent(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.show_intent(cx);
    assert_eq!(w.intent_texts(cx, &["Fix login"]), ["Fix login"]);

    w.open_tab(cx, w.mars.id);
    assert_eq!(
        w.text_of(cx, AGENT_INTENT_SENTENCE_ID).as_deref(),
        Some(NO_INTENT)
    );
    assert_eq!(w.intent_texts(cx, &["Fix login"]), Vec::<String>::new());
    assert!(!w.is_drawn(cx, AGENT_INTENT_BODY_ID));
    assert!(!w.is_drawn(cx, AGENT_INTENT_OPEN_ID));

    w.open_tab(cx, w.mercury.id);
    assert_eq!(w.intent_texts(cx, &["Fix login"]), ["Fix login"]);
    assert_eq!(w.text_of(cx, AGENT_INTENT_SENTENCE_ID), None);
}

#[gpui_kit::test]
fn the_reading_panels_follow_the_shell_s_tabs(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let (files, changed) = told_when(&w, cx, |services| services.tabs.clone());
    assert!(files > 0, "Files was not told");
    assert!(changed > 0, "Changed files was not told");
}

#[gpui_kit::test]
fn the_intent_panel_follows_the_shell_s_tabs(cx: &mut TestAppContext) {
    let w = World::open(cx);
    let tabs = w.services(cx).tabs;
    let told = w.intent_panel_told(cx, |cx| tabs.update(cx, |_, cx| cx.notify()));
    assert!(told > 0, "the Intent panel was not told");
}

#[gpui_kit::test]
fn the_terminal_tool_opens_the_agent_s_terminal_tab_and_never_the_dock(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    let (active, open) = (w.rail_active(cx), w.dock_open(cx));
    let terminal = RailEntry::Agent(AgentTool::Terminal).element_id();
    assert!(w.enabled(cx, terminal.clone()), "Terminal is bright");
    w.click(cx, terminal);
    assert_eq!(w.tabs().text(cx), "[Mercury,Terminal · Mercury*]");
    assert_eq!(
        (w.rail_active(cx), w.dock_open(cx)),
        (active, open),
        "the dock is left as it is"
    );
    assert_eq!(w.active_agent(cx).as_deref(), Some("Mercury"));
}

#[gpui_kit::test]
fn a_second_click_focuses_the_open_terminal(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    let terminal = RailEntry::Agent(AgentTool::Terminal).element_id();
    w.click(cx, terminal.clone());
    // The chat is active again; its agent's tools stay lit.
    w.open_tab(cx, w.mercury.id);
    assert_eq!(w.tabs().text(cx), "[Mercury*,Terminal · Mercury]");
    w.click(cx, terminal);
    assert_eq!(
        w.tabs().text(cx),
        "[Mercury,Terminal · Mercury*]",
        "the open terminal is shown, not a second one"
    );
}

#[gpui_kit::test]
fn the_rail_opens_a_shell_beside_a_sidekick(cx: &mut TestAppContext) {
    let w = World::open(cx);
    w.open_tab(cx, w.mercury.id);
    let sidekick = Action::OpenTerminal {
        agent: w.mercury.id,
        slot: 0,
        kind: TerminalKind::Sidekick,
    };
    w.dispatch(cx, sidekick);
    let terminal = RailEntry::Agent(AgentTool::Terminal).element_id();
    w.click(cx, terminal.clone());
    assert_eq!(
        w.tabs().text(cx),
        "[Mercury,Sidekick · Mercury,Terminal 2 · Mercury*]",
        "the rail opens a shell in the first free slot"
    );
    w.open_tab(cx, w.mercury.id);
    w.click(cx, terminal);
    assert_eq!(
        w.tabs().text(cx),
        "[Mercury,Sidekick · Mercury,Terminal 2 · Mercury*]",
        "then shows that shell"
    );
}
