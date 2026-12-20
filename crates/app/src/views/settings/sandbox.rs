//! The Sandbox part of the Agent defaults section, under the Isolation
//! group: the radio of the default sandbox and the container note, then a
//! block per tool with its line and Check, its warnings, its install page
//! and what it records. Strands Box's block adds its policy and tools,
//! Docker Sandboxes' its note. The secrets list ([`SandboxRoutes`]) comes
//! last. Every choice saves the whole record through
//! [`DefaultsCoordinator`]; Check asks the daemon through the link's program
//! commands, whose answer comes back as `Action::ProgramsLoaded`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, Context, Div, ElementId, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sandbox::{BoxPolicy, SandboxKind};
use helmsmith_protocol::sign_ins::SignInsOverview;

use super::isolation::DefaultsReads;
use super::kit::{failure_text, log_program_end, DefaultsControl, DefaultsCoordinator};
use super::radio_group::{
    caption, mark_color, next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint,
};
use super::sandbox_routes::SandboxRoutes;
use crate::isolation_vm::CHECK_LABEL;
use crate::link::programs::ProgramCommandsOf;
use crate::registry::Read;
use crate::sandbox_vm::{
    install_url, policy_help, policy_label, records_text, sandbox_group, toggled_tools,
    with_sandbox_change, SandboxChange, SandboxGroupVm, ToolLineVm, CONTAINER_NOTE, DOCKER_NOTE,
    INSTALL_PAGE_LABEL, NO_SANDBOX_LABEL, POLICY_CAPTION, SANDBOX_CAPTION, SANDBOX_HELP,
    TOOLS_CAPTION,
};
use crate::shell_state::{AppearanceState, ConnectionEvent, ConnectionState, ShellServices};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// Element id of the part, which holds everything it draws.
pub const SANDBOX_PART_ID: &str = "sandbox-part";
/// Element id of the radio of the default sandbox.
pub const SANDBOX_GROUP_ID: &str = "sandbox-group";
/// Element id of the help line above the radio.
pub const SANDBOX_HELP_ID: &str = "sandbox-help";
/// Element id of the line under the radio that says why a change failed.
pub const SANDBOX_ERROR_ID: &str = "sandbox-error";
/// Element id of the note shown when a sandbox and a container are both
/// defaults.
pub const SANDBOX_CONTAINER_NOTE_ID: &str = "sandbox-container-note";
/// Element id of Strands Box's policy radio.
pub const BOX_POLICY_ID: &str = "box-policy";
/// Element id of the chosen policy's help line.
pub const BOX_POLICY_HELP_ID: &str = "box-policy-help";
/// Element id of the line under the policy radio that says why a change
/// failed.
pub const BOX_POLICY_ERROR_ID: &str = "box-policy-error";
/// Element id of Strands Box's tool checkboxes.
pub const BOX_TOOLS_ID: &str = "box-tools";
/// Element id of the line under the tool checkboxes that says why a change
/// failed.
pub const BOX_TOOLS_ERROR_ID: &str = "box-tools-error";
/// Element id of Docker Sandboxes' note.
pub const DOCKER_NOTE_ID: &str = "docker-sandboxes-note";

/// Element id of the radio option for `choice`: `sandbox-none`, or
/// `sandbox-<word>` for a tool.
pub fn sandbox_option_id(choice: Option<SandboxKind>) -> ElementId {
    ElementId::Name(match choice {
        None => "sandbox-none".into(),
        Some(kind) => format!("sandbox-{}", kind.word()).into(),
    })
}

/// `sandbox-tool-<word>`, the stem of every id of `kind`'s block.
fn tool_stem(kind: SandboxKind) -> String {
    format!("sandbox-tool-{}", kind.word())
}

/// Element id of `kind`'s line: `sandbox-tool-<word>`.
pub fn tool_line_id(kind: SandboxKind) -> ElementId {
    ElementId::Name(tool_stem(kind).into())
}

/// Element id of `kind`'s Check button: `sandbox-tool-<word>-check`.
pub fn tool_check_id(kind: SandboxKind) -> ElementId {
    ElementId::Name(format!("{}-check", tool_stem(kind)).into())
}

/// Element id of the line under `kind`'s line that says why a Check failed:
/// `sandbox-tool-<word>-error`.
pub fn tool_error_id(kind: SandboxKind) -> ElementId {
    ElementId::Name(format!("{}-error", tool_stem(kind)).into())
}

/// Element id of `kind`'s warning `n`, from 0:
/// `sandbox-tool-<word>-warning-<n>`.
pub fn tool_warning_id(kind: SandboxKind, n: usize) -> ElementId {
    ElementId::Name(format!("{}-warning-{n}", tool_stem(kind)).into())
}

/// Element id of the link to `kind`'s install page:
/// `sandbox-tool-<word>-install`.
pub fn tool_install_id(kind: SandboxKind) -> ElementId {
    ElementId::Name(format!("{}-install", tool_stem(kind)).into())
}

/// Element id of the line that says what `kind` records:
/// `sandbox-tool-<word>-records`.
pub fn tool_records_id(kind: SandboxKind) -> ElementId {
    ElementId::Name(format!("{}-records", tool_stem(kind)).into())
}

/// Element id of the policy radio's option for `policy`: `box-policy-open`,
/// `box-policy-scoped` or `box-policy-locked`.
pub fn box_policy_option_id(policy: BoxPolicy) -> ElementId {
    ElementId::Name(
        match policy {
            BoxPolicy::Open => "box-policy-open",
            BoxPolicy::Scoped => "box-policy-scoped",
            BoxPolicy::Locked => "box-policy-locked",
        }
        .into(),
    )
}

/// Element id of the checkbox of the tool `name`: `box-tool-<name>`.
pub fn box_tool_id(name: &str) -> ElementId {
    ElementId::Name(format!("box-tool-{name}").into())
}

/// The radio's choices, in the order it draws them: no sandbox, then each
/// tool.
fn choices() -> impl Iterator<Item = Option<SandboxKind>> {
    std::iter::once(None).chain(SandboxKind::ALL.map(Some))
}

/// What the radio says for `choice`.
fn choice_label(choice: Option<SandboxKind>) -> &'static str {
    choice.map_or(NO_SANDBOX_LABEL, SandboxKind::label)
}

/// Strands Box's policies, in the order the radio draws them.
const POLICIES: [BoxPolicy; 3] = [BoxPolicy::Open, BoxPolicy::Scoped, BoxPolicy::Locked];

/// The size of a tool line's mark.
const MARK_SIZE: f32 = 8.0;

/// Why a tool's last Check failed, and the programs status it failed against.
struct CheckFailure {
    kind: SandboxKind,
    text: String,
    /// The status shown when the Check failed: a new one says more than the
    /// failure, which then goes.
    status: Option<ProgramsStatus>,
}

/// The sentence is the daemon's and the status holds paths: only the tool
/// and whether a status is held are printed.
impl std::fmt::Debug for CheckFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckFailure")
            .field("kind", &self.kind)
            .field("has_status", &self.status.is_some())
            .finish_non_exhaustive()
    }
}

/// The Sandbox part.
pub struct SandboxGroup {
    appearance: Entity<AppearanceState>,
    reads: DefaultsReads,
    connection: Entity<ConnectionState>,
    coordinator: Entity<DefaultsCoordinator>,
    /// The Tab stops of the sandbox radio, one per choice.
    sandbox_handles: Vec<FocusHandle>,
    /// The Tab stops of the policy radio, one per policy.
    policy_handles: Vec<FocusHandle>,
    /// The Check in flight, by the tool it was pressed for.
    check: CommandSlot<SandboxKind>,
    /// Why the last Check failed, under the line of the tool it was pressed
    /// for while that line offers Check.
    check_error: Option<CheckFailure>,
    /// The secrets list, the part's last child.
    routes: Entity<SandboxRoutes>,
    _subscriptions: Vec<Subscription>,
}

impl SandboxGroup {
    /// The part, which reads the runtime's state through `reads`, and its
    /// sign-ins, for its secrets list, through `sign_ins`.
    pub fn new(
        services: &ShellServices,
        (reads, sign_ins): (DefaultsReads, Read<SignInsOverview>),
        coordinator: Entity<DefaultsCoordinator>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut sandbox_handles = Vec::new();
        sync_focus_handles(&mut sandbox_handles, choices().count(), cx);
        let mut policy_handles = Vec::new();
        sync_focus_handles(&mut policy_handles, POLICIES.len(), cx);
        let routes = cx.new(|cx| {
            SandboxRoutes::new(
                services,
                (reads.programs.clone(), reads.defaults.clone()),
                sign_ins,
                coordinator.clone(),
                window,
                cx,
            )
        });
        // A new programs status may outdate a failure.
        let on_status = |this: &mut Self, cx: &mut Context<Self>| {
            let programs = this.reads.programs.clone();
            this.forget_an_outdated_failure(programs.get(cx));
            cx.notify();
        };
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            reads.programs.observe(cx, on_status),
            reads.defaults.observe(cx, on_status),
            reads.agents.observe(cx, |_, cx| cx.notify()),
            cx.observe(&coordinator, |_, _, cx| cx.notify()),
            cx.observe(&routes, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) && this.check.give_up() {
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            appearance: services.appearance.clone(),
            reads,
            connection: services.connection.clone(),
            coordinator,
            sandbox_handles,
            policy_handles,
            check: CommandSlot::new(),
            check_error: None,
            routes,
            _subscriptions: subscriptions,
        }
    }

    /// Sends the stored record with `change` made in it, if there is one.
    fn save(
        &mut self,
        control: DefaultsControl,
        change: &SandboxChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.coordinator.update(cx, |coordinator, cx| {
            let Some(stored) = coordinator.stored_defaults(cx) else {
                return;
            };
            let defaults = with_sandbox_change(&stored, change);
            coordinator.set_defaults(control, defaults, window, cx);
        });
    }

    /// Whether the part's controls wait: while a change of the record runs,
    /// and before the defaults load.
    fn locked(&self, cx: &App) -> bool {
        self.coordinator.read(cx).busy().is_some() || self.reads.defaults.get(cx).is_none()
    }

    fn choose_sandbox(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = choices().nth(ix) else {
            return;
        };
        let Some(stored) = self
            .reads
            .defaults
            .get(cx)
            .map(|d| d.isolation.sandbox.default)
        else {
            return;
        };
        if stored == choice {
            return;
        }
        tracing::debug!(choice = ?choice, "sandbox chosen");
        self.save(
            DefaultsControl::new("Sandbox", SANDBOX_ERROR_ID),
            &SandboxChange::Default(choice),
            window,
            cx,
        );
    }

    fn step_sandbox(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let locked = self.locked(cx);
        let Some(next) = next_handle_index(&self.sandbox_handles, locked, forward, window) else {
            return;
        };
        tracing::debug!(next, "radio group arrow key");
        self.sandbox_handles[next].focus(window, cx);
        self.choose_sandbox(next, window, cx);
    }

    fn choose_policy(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(policy) = POLICIES.get(ix).copied() else {
            return;
        };
        let Some(stored) = self
            .reads
            .defaults
            .get(cx)
            .map(|d| d.isolation.sandbox.strands_box.policy)
        else {
            return;
        };
        if stored == policy {
            return;
        }
        tracing::debug!(?policy, "box policy chosen");
        self.save(
            DefaultsControl::new("BoxPolicy", BOX_POLICY_ERROR_ID),
            &SandboxChange::Policy(policy),
            window,
            cx,
        );
    }

    fn step_policy(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let locked = self.locked(cx);
        let Some(next) = next_handle_index(&self.policy_handles, locked, forward, window) else {
            return;
        };
        tracing::debug!(next, "radio group arrow key");
        self.policy_handles[next].focus(window, cx);
        self.choose_policy(next, window, cx);
    }

    /// Saves the stored tools with the box `name` pressed.
    fn toggle_tool(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tools) = self
            .reads
            .defaults
            .get(cx)
            .map(|d| toggled_tools(&d.isolation.sandbox.strands_box.tools, name))
        else {
            return;
        };
        // The names may be the owner's own: only how many is logged.
        tracing::debug!(tools = tools.len(), "box tools changed");
        self.save(
            DefaultsControl::new("BoxTools", BOX_TOOLS_ERROR_ID),
            &SandboxChange::Tools(tools),
            window,
            cx,
        );
    }

    /// Asks the daemon to check the wanted programs and tools for `kind`'s
    /// Check; the answer reaches the view as `ProgramsLoaded`, so only a
    /// failure is kept here.
    fn run_check(&mut self, kind: SandboxKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.check.is_busy() {
            tracing::debug!(control = ?kind, "a program command is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            let command = conn
                .program_commands()
                .map(|commands| commands.check_programs());
            (command, conn.command_timeout())
        };
        let Some(command) = command else {
            self.keep_failure(kind, NOT_CONNECTED_TEXT.to_owned(), cx);
            cx.notify();
            return;
        };
        self.check_error = None;
        self.check.spawn_in(
            |this| &mut this.check,
            kind,
            timeout,
            command,
            window,
            cx,
            |this, kind, outcome, _, cx| {
                this.check_ended(kind, outcome, cx);
                cx.notify();
            },
        );
    }

    /// Keeps what a Check's end says: only a failure is kept.
    fn check_ended<T>(&mut self, kind: SandboxKind, outcome: CommandOutcome<T>, cx: &App) {
        log_program_end(kind, &outcome);
        if let Some(text) = failure_text(&outcome) {
            self.keep_failure(kind, text, cx);
        }
    }

    /// Keeps `text` as why `kind`'s Check failed, against the programs status
    /// shown now.
    fn keep_failure(&mut self, kind: SandboxKind, text: String, cx: &App) {
        let status = self.reads.programs.get(cx).cloned();
        self.check_error = Some(CheckFailure { kind, text, status });
    }

    /// Drops the last Check's failure once a programs status other than the
    /// one it failed against arrives. A status that is gone (the connection
    /// dropped, say) says nothing new: the failure stays.
    fn forget_an_outdated_failure(&mut self, programs: Option<&ProgramsStatus>) {
        let outdated = self.check_error.as_ref().is_some_and(|failure| {
            programs.is_some_and(|status| failure.status.as_ref() != Some(status))
        });
        if outdated {
            self.check_error = None;
        }
    }

    /// The line under `line` that says why its tool's Check failed, if it is
    /// the one that failed and the line still offers Check.
    fn check_error_line(&self, line: &ToolLineVm, paint: &Paint) -> Option<impl IntoElement> {
        let failure = self
            .check_error
            .as_ref()
            .filter(|failure| line.check && failure.kind == line.kind)?;
        Some(
            div()
                .id(tool_error_id(line.kind))
                .role(Role::Status)
                .test_support()
                .aria_label(failure.text.clone())
                .text_xs()
                .text_color(paint.destructive())
                .child(failure.text.clone()),
        )
    }
}

impl Render for SandboxGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.appearance.read(cx).native_theme();
        let paint = Paint::new(native, cx);
        let defaults = self.reads.defaults.get(cx).cloned();
        let available = defaults.is_some();
        let vm = sandbox_group(
            &defaults.unwrap_or_default(),
            self.reads.programs.get(cx),
            self.reads.agents.get(cx).unwrap_or_default(),
        );
        let locked = self.locked(cx);
        let sandbox_error = self
            .coordinator
            .read(cx)
            .error_line(DefaultsControl::new("Sandbox", SANDBOX_ERROR_ID), &paint);
        let running = self.check.key().copied();
        let blocks: Vec<Div> = vm
            .tools
            .iter()
            .map(|line| {
                let mark = mark_color(line.mark, native, &paint, cx);
                let block = self.tool_block(line, mark, running, &paint, cx);
                match line.kind {
                    SandboxKind::StrandsBox => {
                        block.child(self.box_settings(&vm, available, locked, &paint, cx))
                    }
                    SandboxKind::DockerSandboxes => block.child(
                        Label::new(DOCKER_NOTE)
                            .id(DOCKER_NOTE_ID)
                            .text_xs()
                            .text_color(paint.muted_foreground()),
                    ),
                }
            })
            .collect();
        v_flex()
            .id(SANDBOX_PART_ID)
            .test_support()
            .w_full()
            .gap_1p5()
            .mt_2()
            .child(caption(SANDBOX_CAPTION, &paint))
            .child(
                Label::new(SANDBOX_HELP)
                    .id(SANDBOX_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .child(self.radio(&vm, available, locked, &paint, cx))
            .children(sandbox_error)
            .when(vm.container_note, |this| {
                this.child(
                    Label::new(CONTAINER_NOTE)
                        .id(SANDBOX_CONTAINER_NOTE_ID)
                        .text_xs()
                        .text_color(paint.muted_foreground()),
                )
            })
            .children(blocks)
            .child(self.routes.clone())
    }
}

impl SandboxGroup {
    fn radio(
        &self,
        vm: &SandboxGroupVm,
        available: bool,
        locked: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let options = choices()
            .map(|choice| {
                OptionVm::new(
                    choice_label(choice).to_owned(),
                    available && vm.selected == choice,
                    Some(sandbox_option_id(choice)),
                )
            })
            .collect();
        radio_group(
            SANDBOX_GROUP_ID,
            SANDBOX_CAPTION,
            options,
            &self.sandbox_handles,
            locked,
            paint,
            Self::choose_sandbox,
            Self::step_sandbox,
            cx,
        )
    }

    /// A tool's block: its label, its line with its mark and Check, why its
    /// last Check failed, its warnings, its install page and what it records.
    fn tool_block(
        &self,
        line: &ToolLineVm,
        mark: Hsla,
        running: Option<SandboxKind>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Div {
        let kind = line.kind;
        let warnings = line.warnings.iter().enumerate().map(|(n, warning)| {
            Label::new(warning.clone())
                .id(tool_warning_id(kind, n))
                .text_xs()
                .text_color(paint.foreground())
        });
        v_flex()
            .w_full()
            .gap_1()
            .mt_1()
            .child(caption(kind.label(), paint))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .size(px(MARK_SIZE))
                            .rounded_full()
                            .bg(mark),
                    )
                    .child(
                        Label::new(line.text.clone())
                            .id(tool_line_id(kind))
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(paint.foreground()),
                    )
                    .when(line.check, |this| {
                        this.child(
                            Button::new(tool_check_id(kind))
                                .label(CHECK_LABEL)
                                .outline()
                                .small()
                                .flex_none()
                                .loading(running == Some(kind))
                                .disabled(running.is_some())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_check(kind, window, cx)
                                })),
                        )
                    }),
            )
            .children(self.check_error_line(line, paint))
            .children(warnings)
            .when(line.install, |this| {
                this.child(
                    Button::new(tool_install_id(kind))
                        .label(INSTALL_PAGE_LABEL)
                        .link()
                        .small()
                        .on_click(move |_, _, cx| cx.open_url(install_url(kind))),
                )
            })
            .child(
                Label::new(records_text(kind))
                    .id(tool_records_id(kind))
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
    }

    /// Strands Box's policy and tools, each with the line that says why its
    /// last change failed.
    fn box_settings(
        &self,
        vm: &SandboxGroupVm,
        available: bool,
        locked: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let coordinator = self.coordinator.read(cx);
        let policy_error = coordinator.error_line(
            DefaultsControl::new("BoxPolicy", BOX_POLICY_ERROR_ID),
            paint,
        );
        let tools_error =
            coordinator.error_line(DefaultsControl::new("BoxTools", BOX_TOOLS_ERROR_ID), paint);
        let options = POLICIES
            .iter()
            .map(|policy| {
                OptionVm::new(
                    policy_label(*policy).to_owned(),
                    available && vm.policy == *policy,
                    Some(box_policy_option_id(*policy)),
                )
            })
            .collect();
        let boxes = vm.boxes.iter().map(|tool| {
            let name = tool.name.clone();
            Checkbox::new(box_tool_id(&tool.name))
                .label(tool.name.clone())
                .small()
                .checked(tool.checked)
                .disabled(locked || tool.disabled)
                .on_click(cx.listener(move |this, _: &bool, window, cx| {
                    this.toggle_tool(&name, window, cx)
                }))
        });
        v_flex()
            .w_full()
            .gap_1()
            .mt_1()
            .child(caption(POLICY_CAPTION, paint))
            .child(radio_group(
                BOX_POLICY_ID,
                POLICY_CAPTION,
                options,
                &self.policy_handles,
                locked,
                paint,
                Self::choose_policy,
                Self::step_policy,
                cx,
            ))
            .children(policy_error)
            .when(available, |this| {
                this.child(
                    Label::new(policy_help(vm.policy))
                        .id(BOX_POLICY_HELP_ID)
                        .text_xs()
                        .text_color(paint.muted_foreground()),
                )
            })
            .child(caption(TOOLS_CAPTION, paint))
            .child(
                h_flex()
                    .id(BOX_TOOLS_ID)
                    .role(Role::Group)
                    .test_support()
                    .aria_label(TOOLS_CAPTION)
                    .flex_wrap()
                    .gap_3()
                    .children(boxes),
            )
            .children(tools_error)
    }
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::sandbox::SandboxKind;

    use super::CheckFailure;

    #[test]
    fn a_failure_s_debug_says_its_tool_and_never_its_sentence() {
        let failure = CheckFailure {
            kind: SandboxKind::DockerSandboxes,
            text: "A refusal of the test's.".to_owned(),
            status: None,
        };
        let shown = format!("{failure:?}");
        assert!(!shown.contains("refusal"), "the Debug prints the sentence");
        assert_eq!(
            shown,
            "CheckFailure { kind: DockerSandboxes, has_status: false, .. }"
        );
    }
}
