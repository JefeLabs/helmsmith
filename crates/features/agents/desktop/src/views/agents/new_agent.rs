//! The New agent button and its flow. One click makes an agent at once in
//! New agent's repository with the runtime's defaults, sending no program,
//! isolation or sandbox. The menu beside it (its caret) is the chooser of the
//! program, the repository, and the isolation or sandbox offered; a
//! repository chosen there is remembered as New agent's. Its last line says
//! when new agents get a working copy of every repository. While New agent
//! cannot make an agent (not connected, or no repository), the expanded
//! pane's button is disabled and the line under the header says why
//! (without a repository it opens Settings on Source repositories), while the
//! compact strip's button stays enabled and its click says why. While a
//! create makes working copies of two or more repositories, the line (the
//! compact strip's tooltip) says so. Then the create in flight, and selecting
//! the created agent.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::{
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window,
};
use helmsmith_protocol::agent::{Agent, AgentProgram, Isolation};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::SandboxChoice;

use super::{
    new_agent_program_item_id, notify, notify_link_error_in_one_line, notify_unreachable,
    program_repo_choice_id, AgentsPane, AwaitedAgent, Paint, NEW_AGENT_ID, NEW_AGENT_LABEL,
    NEW_AGENT_PROGRAM_ID, NEW_AGENT_SET_NOTE_ID,
};
use crate::agent_rows_vm::{
    isolation_offer, new_agent_click, sandbox_offer, NewAgentClick, NewAgentEntryVm,
};
use crate::link::agents::AgentCommandsOf;
use crate::model::{Action, Connection};
use crate::programs_vm::{
    new_agent_item_text, program_choices, ProgramChoiceVm, NEW_AGENT_PROGRAM_LABEL,
};
use crate::shell_state::agents::AgentsOf;
use crate::sign_ins_vm::where_of;
use crate::view_models::{
    create_wait_placed, new_set_copies, SettingsSection, StatusMessage, DAEMON_SILENT_TEXT,
    MAKING_COPIES_TEXT, NEED_REPO_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::CommandOutcome;
use crate::views::input_form::menu_entry_with_line;
use crate::working_copies_vm::{gets_a_set, new_agents_get_a_set, NEW_AGENTS_GET_A_SET};

impl AgentsPane {
    /// What a click on New agent's label does now, from the connection, the
    /// repositories and the one last chosen in its menu on this runtime.
    pub(super) fn new_agent_click(&self, cx: &App) -> NewAgentClick {
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        let agents_state = self.services.agents().read(cx);
        new_agent_click(
            connected,
            agents_state.repos(),
            agents_state.last_agent_repo_id(),
        )
    }

    /// New agent's click, or a chooser's item that names a program alone:
    /// makes an agent at once in New agent's repository, under `program`
    /// (`None`: the runtime's default). Only the compact strip's click
    /// reaches the two arms that say why: the expanded pane's button is
    /// disabled then.
    fn on_new_agent_with(
        &mut self,
        program: Option<AgentProgram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creating() {
            return;
        }
        let click = self.new_agent_click(cx);
        tracing::debug!(?click, ?program, "new agent");
        match click {
            NewAgentClick::Create(repo) => self.start_create(repo, None, None, program, window, cx),
            // The notice `start_create` gives without a link.
            NewAgentClick::NotConnected => {
                notify_unreachable("Could not create the agent", NOT_CONNECTED_TEXT, window, cx);
            }
            NewAgentClick::NeedRepo => {
                self.open_source_repositories(cx);
                notify(NotificationType::Info, None, NEED_REPO_TEXT, window, cx);
            }
        }
    }

    /// Settings opens on Source repositories with its path field focused.
    pub(super) fn open_source_repositories(&mut self, cx: &mut Context<Self>) {
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.request_settings_focus(SettingsSection::Repositories, cx)
        });
    }

    /// The isolation New agent offers beside the runtime's default, from the
    /// defaults and the container engine's state as the app holds them now.
    pub(super) fn isolation_offered(&self, cx: &App) -> Option<Isolation> {
        let agents = self.services.agents().read(cx);
        let container_agent_open = agents
            .agents()
            .into_iter()
            .any(|agent| agent.isolation == Isolation::Container);
        isolation_offer(
            agents.agent_defaults(),
            self.reads
                .programs
                .get(cx)
                .map(|status| &status.container_engine),
            container_agent_open,
        )
    }

    /// The sandboxes New agent offers beside the runtime's default, from the defaults and
    /// the tools' statuses as the app holds them now.
    pub(super) fn sandboxes_offered(&self, cx: &App) -> Vec<SandboxChoice> {
        sandbox_offer(
            self.services.agents().read(cx).agent_defaults(),
            self.reads
                .programs
                .get(cx)
                .map_or(&[], |status| status.sandboxes.as_slice()),
        )
    }

    /// A chooser's entry chosen: its repository remembered as New agent's on
    /// this runtime (and as the one the New intent screen, feedback and a
    /// record start from), then created in with the entry's isolation and
    /// sandbox, under `program` (`None`: the runtime's default).
    fn pick_repo(
        &mut self,
        repo: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.services.agents().update(cx, |agents, _| {
            agents.set_last_agent_repo_id(repo);
            agents.set_last_repo_id(repo);
        });
        self.start_create(repo, isolation, sandbox, program, window, cx);
    }

    /// Sends the create, under `program` (`None`: the runtime's default), and
    /// waits for it as [`create_wait_placed`] says: as long as a container's
    /// clone may take when the agent will be in a container; when it gets a
    /// set ([`gets_a_set`]), or may get one before the defaults load, whose
    /// working copies of every repository are made one after another before
    /// the answer, as long as each copy's checkout may take; as long as
    /// Docker Sandboxes' create may take when it will be in Docker
    /// Sandboxes; else the shell's command timeout. Cancelling or giving up
    /// drops the wait. It notes whether the create makes working copies of
    /// two or more repositories, known only once the defaults load, which the
    /// line under the header (the compact strip's tooltip) reads while the
    /// create runs.
    fn start_create(
        &mut self,
        repo: RepoId,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
        program: Option<AgentProgram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creating() {
            tracing::debug!("a create is already in flight");
            return;
        }
        let (has_source_control, copies) = {
            let repos = self.services.agents().read(cx).repos();
            (
                repos
                    .iter()
                    .any(|r| r.id == repo && r.source_control.is_some()),
                new_set_copies(repos),
            )
        };
        let defaults = self.services.agents().read(cx).agent_defaults();
        let making_copies = gets_a_set(isolation, has_source_control, defaults) && copies >= 2;
        let (create, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.agent_commands()
                    .map(|commands| commands.create_agent(repo, isolation, sandbox, program)),
                create_wait_placed(
                    isolation,
                    sandbox,
                    has_source_control,
                    copies,
                    defaults,
                    conn.command_timeout(),
                ),
            )
        };
        let selected_before = self.services.tabs.read(cx).selected();
        let Some(create) = create else {
            notify_unreachable("Could not create the agent", NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(%repo, ?program, making_copies, "creating an agent");
        // The person asked for an agent: a full view open over the center
        // leaves, and the agent's tab opens when it arrives.
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.leave_full_view(cx));
        // Read only while the create runs: a finished or given-up one needs no reset.
        self.making_copies = making_copies;
        self.create_slot.spawn_in(
            |this| &mut this.create_slot,
            (),
            timeout,
            create,
            window,
            cx,
            move |this, _, outcome, window, cx| {
                this.finish_create(outcome, selected_before, window, cx);
            },
        );
    }

    fn finish_create(
        &mut self,
        outcome: CommandOutcome<Agent>,
        selected_before: Option<AgentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a create in time");
                notify_unreachable("Could not create the agent", DAEMON_SILENT_TEXT, window, cx);
            }
            CommandOutcome::Answered(agent) => {
                tracing::debug!(agent = %agent.id, "agent created");
                let text = format!("Agent {} created", agent.name);
                self.services.chrome.update(cx, |chrome, cx| {
                    chrome.set_status(StatusMessage::info(text), false, cx);
                });
                self.awaiting = Some(AwaitedAgent {
                    id: agent.id,
                    selected_before,
                });
                self.open_awaited(cx);
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(error = %e.logged(), "cannot create an agent");
                notify_link_error_in_one_line(
                    &self.services.chrome,
                    "Could not create the agent",
                    &e,
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Opens the created agent's tab once the model has the agent, unless the
    /// user selected another agent since the create started.
    pub(super) fn open_awaited(&mut self, cx: &mut Context<Self>) {
        let Some(awaited) = self.awaiting else {
            return;
        };
        let untouched = {
            let agents_state = self.services.agents().read(cx);
            if !agents_state.has_agent(awaited.id) {
                return;
            }
            self.services.tabs.read(cx).selected() == awaited.selected_before
        };
        self.awaiting = None;
        if untouched {
            self.dispatch(Action::OpenTab(awaited.id), cx);
        }
    }

    /// New agent: its click makes an agent at once ([`Self::on_new_agent_with`]).
    /// Disabled while a create runs, and in the expanded pane while one click
    /// cannot make an agent (`click`), its text and icon then muted and its
    /// tooltip the reason. Compact, its tooltip is its name, or, while its
    /// create makes working copies of two or more repositories,
    /// [`MAKING_COPIES_TEXT`].
    pub(super) fn new_agent_button(
        &self,
        compact: bool,
        click: NewAgentClick,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let unable = click.button_disabled(compact);
        // Muted while one click cannot make an agent; while a create runs it
        // keeps its look.
        let tone = if unable {
            paint.muted_foreground
        } else {
            paint.foreground
        };
        let tooltip = if compact {
            Some(if self.creating() && self.making_copies {
                MAKING_COPIES_TEXT
            } else {
                NEW_AGENT_LABEL
            })
        } else {
            // Some only while the expanded button is disabled.
            click.why_not()
        };
        Button::new(NEW_AGENT_ID)
            .icon(Icon::new(IconName::Plus).text_color(tone))
            .ghost()
            .small()
            .track_focus(&self.new_agent_focus)
            .text_color(tone)
            .accessibility_label(NEW_AGENT_LABEL)
            .when(!compact, |button| button.label(NEW_AGENT_LABEL))
            .when_some(tooltip, |button, tooltip| button.tooltip(tooltip))
            .loading(self.creating())
            .disabled(self.creating() || unable)
            .on_click(cx.listener(|this, _, window, cx| this.on_new_agent_with(None, window, cx)))
            .into_any_element()
    }

    /// The menu button beside New agent, its chooser ([`program_menu`]);
    /// `picker`: the chooser's repository entries, where there is a choice.
    /// The chooser ends with [`NEW_AGENTS_GET_A_SET`] while new agents get a
    /// set by the runtime's defaults and a repository has source control.
    /// Disabled while a create is in flight, while one click cannot make an
    /// agent (`enabled` is false: nothing could be made), and while the
    /// programs status is unknown: no status, no choice.
    pub(super) fn new_agent_program_button(
        &self,
        picker: Option<Vec<NewAgentEntryVm>>,
        enabled: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (choices, default, set_note) = {
            let agents = self.services.agents().read(cx);
            let place = where_of(self.services.meta.read(cx).shown_runtime());
            (
                program_choices(self.reads.programs.get(cx), &place),
                agents.default_program(),
                new_agents_get_a_set(agents.agent_defaults())
                    && agents.repos().iter().any(|r| !r.is_plain()),
            )
        };
        // The choices are empty only while the status is unknown.
        let disabled = self.creating() || !enabled || choices.is_empty();
        // The kit draws the caller's colours over its disabled style: a
        // disabled caret is muted here.
        let tone = if disabled {
            paint.muted_foreground
        } else {
            paint.foreground
        };
        let button = Button::new(NEW_AGENT_PROGRAM_ID)
            .icon(Icon::new(IconName::ChevronDown).text_color(tone))
            .ghost()
            .small()
            .text_color(tone)
            .accessibility_label(NEW_AGENT_PROGRAM_LABEL)
            .disabled(disabled);
        let pane = cx.entity().downgrade();
        crate::views::overlay::dropdown_menu(button, move |menu, _, cx| {
            program_menu(
                menu,
                &choices,
                default,
                picker.as_deref(),
                set_note,
                &pane,
                cx,
            )
        })
        .into_any_element()
    }
}

/// New agent's chooser: an entry per program of `choices`, each reading
/// [`new_agent_item_text`]. A program that can run agents makes its agent
/// under it: one item, making it in New agent's repository, or, where there
/// is a choice (`picker`), a heading followed by the entries (one per
/// repository, New agent's first, a second after each repository with source
/// control when the other isolation is offered, then one for each sandbox
/// offered), none of them checked. One that cannot is one disabled item, with
/// its line, and is never sent. With `set_note`, the last line, after a
/// separator, says that new agents get a working copy of every repository.
fn program_menu(
    mut menu: PopupMenu,
    choices: &[ProgramChoiceVm],
    default: AgentProgram,
    picker: Option<&[NewAgentEntryVm]>,
    set_note: bool,
    pane: &WeakEntity<AgentsPane>,
    cx: &App,
) -> PopupMenu {
    let muted = menu_muted(cx);
    menu = menu.max_w(px(420.));
    for choice in choices {
        let program = choice.program;
        let text = new_agent_item_text(program, default);
        let id = new_agent_program_item_id(program);
        menu = match picker {
            _ if !choice.usable => {
                menu.item(menu_entry_with_line(id, text, choice.line.clone(), muted).disabled(true))
            }
            Some(entries) => {
                let mut listed = menu.label(text);
                for (ix, entry) in entries.iter().enumerate() {
                    let (repo, isolation, sandbox) = (entry.repo, entry.isolation, entry.sandbox);
                    let pane = pane.clone();
                    listed = listed.item(
                        repo_entry(program_repo_choice_id(program, ix), entry, muted).on_click(
                            move |_, window, cx| {
                                let _ = pane.update(cx, |pane, cx| {
                                    pane.pick_repo(
                                        repo,
                                        isolation,
                                        sandbox,
                                        Some(program),
                                        window,
                                        cx,
                                    )
                                });
                            },
                        ),
                    );
                }
                listed
            }
            None => {
                let pane = pane.clone();
                menu.item(menu_entry_with_line(id, text, None, muted).on_click(
                    move |_, window, cx| {
                        let _ = pane.update(cx, |pane, cx| {
                            pane.on_new_agent_with(Some(program), window, cx)
                        });
                    },
                ))
            }
        };
    }
    if set_note {
        menu = menu.separator().item(set_note_line(muted));
    }
    menu
}

/// The chooser's last line: what a new agent gets. A disabled item, never
/// chosen, whose sentence wraps in the menu's muted tone.
fn set_note_line(muted: Hsla) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .id(NEW_AGENT_SET_NOTE_ID)
            .role(Role::Label)
            .test_support()
            .aria_label(NEW_AGENTS_GET_A_SET)
            // GPUI wraps a text only at a width it is given, and sizes the
            // menu by its entries' widths: no width of its own, so the menu
            // takes the other entries' width, then all of its row's.
            .w_0()
            .flex_1()
            .whitespace_normal()
            .text_xs()
            .text_color(muted)
            .child(NEW_AGENTS_GET_A_SET)
    })
    .disabled(true)
}

/// The muted text of New agent's chooser: a menu is drawn as the theme's
/// popover, outside the pane's region.
fn menu_muted(cx: &App) -> Hsla {
    cx.theme().muted_foreground
}

/// A chooser's repository entry: the folder's name (and the isolation or
/// sandbox) over its full path; never checked.
fn repo_entry(id: ElementId, entry: &NewAgentEntryVm, muted: Hsla) -> PopupMenuItem {
    let (title, path) = (entry.title.clone(), entry.path.clone());
    // gpui-component gives an element item's menu-item node no name
    // (`PopupMenuItem::a11y_label` is `None` for it), so the entry carries
    // its own named node; its two lines are plain text, so a screen reader
    // does not read them a second time.
    PopupMenuItem::element(move |_, _| {
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .aria_label(format!("{title}, {path}"))
            .min_w_0()
            .py_0p5()
            .child(div().text_sm().child(title.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .truncate()
                    .child(path.clone()),
            )
    })
}
