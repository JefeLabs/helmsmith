//! The secrets list of the Sandbox part: each variable of `[agent_env]` with
//! its way into a sandboxed agent, each tool's unplaced routes, and a route's
//! editor under its row. A route is saved with the whole record through
//! [`DefaultsCoordinator`]; the editor closes once the daemon stores it, and
//! a refusal keeps it open with what was typed. Rows are named by their
//! position, never by a variable's name.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sandbox::SecretRoute;
use helmsmith_protocol::sign_ins::SignInsOverview;

use super::kit::{DefaultsControl, DefaultsCoordinator};
use super::radio_group::{
    caption, next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint,
};
use crate::registry::Read;
use crate::sandbox_vm::{
    header_label, route_form, route_of, rules_overlap, secret_ways, unplaced_lines, way_label,
    with_sandbox_change, HeaderChoice, RouteForm, SandboxChange, SecretWayVm, SignInNames,
    WayChoice, EDIT_ROUTE_LABEL, HEADER_CAPTION, HEADER_CHOICES, HEADER_NAME_CAPTION,
    HOSTS_CAPTION, HOSTS_HELP, PLAIN_NOTE, SECRETS_CAPTION, WAY_IN_CAPTION,
};
use crate::secrets_vm::{CANCEL_LABEL, SAVE_LABEL};
use crate::shell_state::secrets::SecretsOf;
use crate::shell_state::{AppearanceState, SecretsState, ShellServices};

/// Element id of the secrets list.
pub const SECRETS_LIST_ID: &str = "sandbox-secrets";
/// Element id of the route editor.
pub const ROUTE_EDITOR_ID: &str = "route-editor";
/// Element id of the hosts field.
pub const ROUTE_HOSTS_ID: &str = "route-hosts";
/// Element id of the hosts field's help line.
pub const ROUTE_HOSTS_HELP_ID: &str = "route-hosts-help";
/// Element id of a stored `basic_auth` header, shown as text.
pub const ROUTE_HEADER_STORED_ID: &str = "route-header-stored";
/// Element id of the header name field.
pub const ROUTE_HEADER_NAME_ID: &str = "route-header-name";
/// Element id of the plain route's note.
pub const ROUTE_PLAIN_NOTE_ID: &str = "route-plain-note";
/// Element id of the editor's Save.
pub const ROUTE_SAVE_ID: &str = "route-save";
/// Element id of the editor's Cancel.
pub const ROUTE_CANCEL_ID: &str = "route-cancel";
/// Element id of the line under the editor that says why its save failed.
pub const ROUTE_ERROR_ID: &str = "route-error";

/// Element id of row `n`'s way in: `sandbox-secret-<n>-way`.
pub fn secret_way_id(n: usize) -> ElementId {
    ElementId::Name(format!("sandbox-secret-{n}-way").into())
}

/// Element id of row `n`'s note: `sandbox-secret-<n>-note`.
pub fn secret_note_id(n: usize) -> ElementId {
    ElementId::Name(format!("sandbox-secret-{n}-note").into())
}

/// Element id of row `n`'s `Edit route`: `sandbox-secret-<n>-edit`.
pub fn edit_route_id(n: usize) -> ElementId {
    ElementId::Name(format!("sandbox-secret-{n}-edit").into())
}

/// Element id of the unplaced line `n`, from 0: `sandbox-unplaced-<n>`.
pub fn unplaced_line_id(n: usize) -> ElementId {
    ElementId::Name(format!("sandbox-unplaced-{n}").into())
}

/// Element id of the way-in radio's option for `way`: `route-way-held-back`,
/// `route-way-sent` or `route-way-given`.
pub fn way_option_id(way: WayChoice) -> ElementId {
    ElementId::Name(
        match way {
            WayChoice::HeldBack => "route-way-held-back",
            WayChoice::Sent => "route-way-sent",
            WayChoice::Given => "route-way-given",
        }
        .into(),
    )
}

/// Element id of the header radio's option for `header`:
/// `route-header-bearer`, `route-header-token` or `route-header-named`
/// (`route-header-basic-auth`, which the radio never offers).
pub fn header_option_id(header: HeaderChoice) -> ElementId {
    ElementId::Name(
        match header {
            HeaderChoice::Bearer => "route-header-bearer",
            HeaderChoice::Token => "route-header-token",
            HeaderChoice::BasicAuth => "route-header-basic-auth",
            HeaderChoice::Named => "route-header-named",
        }
        .into(),
    )
}

/// Element id of the way-in radio.
const WAY_GROUP_ID: &str = "route-way";
/// Element id of the header radio.
const HEADER_GROUP_ID: &str = "route-header";

/// The way-in radio's choices, in the order it draws them.
const WAYS: [WayChoice; 3] = [WayChoice::HeldBack, WayChoice::Sent, WayChoice::Given];

/// The open route editor: the variable it edits and the choices made in it.
/// The hosts and the header's name are in their fields.
struct RouteEditor {
    variable: String,
    way: WayChoice,
    header: HeaderChoice,
    /// Save was pressed here, so the coordinator's route error is this
    /// editor's and shows under it.
    sent: bool,
    /// A save sent from here waits for the daemon's answer.
    saving: bool,
}

/// The secrets list.
pub struct SandboxRoutes {
    appearance: Entity<AppearanceState>,
    programs: Read<ProgramsStatus>,
    defaults: Read<AgentDefaults>,
    secrets: Entity<SecretsState>,
    sign_ins: Read<SignInsOverview>,
    coordinator: Entity<DefaultsCoordinator>,
    hosts_input: Entity<InputState>,
    header_name_input: Entity<InputState>,
    /// The Tab stops of the way-in radio, one per way.
    way_handles: Vec<FocusHandle>,
    /// The Tab stops of the header radio, one per header it offers.
    header_handles: Vec<FocusHandle>,
    editor: Option<RouteEditor>,
    /// The programs status last looked at, so that one whose sign-in rules
    /// overlap is logged once, not at every draw of the list.
    programs_seen: Option<ProgramsStatus>,
    _subscriptions: Vec<Subscription>,
}

impl SandboxRoutes {
    /// The list of the secrets of sandboxed agents, which reads the runtime's
    /// programs status and agent defaults through `reads`, and its sign-ins
    /// through `sign_ins`.
    pub(super) fn new(
        services: &ShellServices,
        reads: (Read<ProgramsStatus>, Read<AgentDefaults>),
        sign_ins: Read<SignInsOverview>,
        coordinator: Entity<DefaultsCoordinator>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (programs, defaults) = reads;
        let hosts_input = cx.new(|cx| InputState::new(window, cx));
        let header_name_input = cx.new(|cx| InputState::new(window, cx));
        let mut way_handles = Vec::new();
        sync_focus_handles(&mut way_handles, WAYS.len(), cx);
        let mut header_handles = Vec::new();
        sync_focus_handles(&mut header_handles, HEADER_CHOICES.len(), cx);
        // A new programs status is looked at; new defaults may have removed
        // the route the editor is open on.
        let on_status = |this: &mut Self, cx: &mut Context<Self>| {
            this.look_at_the_programs_status(cx);
            this.forget_a_gone_editor(cx);
            cx.notify();
        };
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            programs.observe(cx, on_status),
            defaults.observe(cx, on_status),
            cx.observe(&services.secrets(), |this, _, cx| {
                this.forget_a_gone_editor(cx);
                cx.notify();
            }),
            sign_ins.observe(cx, |this, cx| {
                this.forget_a_gone_editor(cx);
                cx.notify();
            }),
            cx.observe(&coordinator, |this, _, cx| {
                this.save_ended(cx);
                this.forget_a_gone_editor(cx);
                cx.notify();
            }),
        ];
        let mut routes = Self {
            appearance: services.appearance.clone(),
            programs,
            defaults,
            secrets: services.secrets().clone(),
            sign_ins,
            coordinator,
            hosts_input,
            header_name_input,
            way_handles,
            header_handles,
            editor: None,
            programs_seen: None,
            _subscriptions: subscriptions,
        };
        routes.look_at_the_programs_status(cx);
        routes
    }

    /// Logs that the programs status's sign-in rules overlap, once per
    /// status: such a status gives no rules ([`SignInNames::new`]).
    fn look_at_the_programs_status(&mut self, cx: &App) {
        let programs = self.programs.get(cx);
        if programs == self.programs_seen.as_ref() {
            return;
        }
        self.programs_seen = programs.cloned();
        if programs.is_some_and(rules_overlap) {
            // What overlaps is a variable's or a folder's name: it stays out
            // of the log.
            tracing::debug!("the programs status's sign-in rules overlap: they are not used");
        }
    }

    /// The stored route of `variable`, if it has one.
    fn stored_route(&self, variable: &str, cx: &App) -> Option<SecretRoute> {
        self.defaults
            .get(cx)?
            .isolation
            .sandbox
            .routes
            .iter()
            .find(|route| route.variable == variable)
            .cloned()
    }

    /// Whether the open editor's save waits for the daemon's answer: the
    /// editor and every row's `Edit route` wait with it, so its answer always
    /// has the editor that sent it to show under.
    fn saving(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| editor.saving)
    }

    /// Opens the editor of `variable` in place of any other, filled with its
    /// stored route. On the row whose editor is open it does nothing, so what
    /// was typed stays; nothing opens while a save waits.
    fn open_editor(&mut self, variable: &str, window: &mut Window, cx: &mut Context<Self>) {
        let open_here = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.variable == variable);
        if open_here || self.saving() {
            return;
        }
        let form = route_form(self.stored_route(variable, cx).as_ref());
        self.hosts_input
            .update(cx, |input, cx| input.set_value(form.hosts, window, cx));
        self.header_name_input.update(cx, |input, cx| {
            input.set_value(form.header_name, window, cx)
        });
        self.editor = Some(RouteEditor {
            variable: variable.to_owned(),
            way: form.way,
            header: form.header,
            sent: false,
            saving: false,
        });
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.saving() {
            return;
        }
        self.editor = None;
        cx.notify();
    }

    /// Sends the stored record with the editor's route in it. The editor
    /// waits for the answer only when this sent a change: one already in
    /// flight, or no record to change, leaves it as it was.
    fn save_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.coordinator.read(cx).busy().is_some() {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let form = RouteForm {
            way: editor.way,
            hosts: self.hosts_input.read(cx).value().to_string(),
            header: editor.header,
            header_name: self.header_name_input.read(cx).value().to_string(),
        };
        let change = SandboxChange::Route {
            variable: editor.variable.clone(),
            route: route_of(&editor.variable, &form),
        };
        self.coordinator.update(cx, |coordinator, cx| {
            let Some(stored) = coordinator.stored_defaults(cx) else {
                return;
            };
            let defaults = with_sandbox_change(&stored, &change);
            coordinator.set_defaults(DefaultsControl::Route, defaults, window, cx);
        });
        let saving = self.coordinator.read(cx).busy() == Some(DefaultsControl::Route);
        if saving {
            // The variable, the hosts and the header's name are the owner's:
            // only the choices are logged.
            tracing::debug!(way = ?form.way, header = ?form.header, "route saved");
        }
        if let Some(editor) = self.editor.as_mut() {
            editor.sent = true;
            editor.saving = saving;
        }
        cx.notify();
    }

    /// Once the coordinator is free, closes the editor whose save was
    /// stored; a refused one stays open, with what was typed.
    fn save_ended(&mut self, cx: &App) {
        let coordinator = self.coordinator.read(cx);
        if coordinator.busy().is_some() {
            return;
        }
        let refused = coordinator.error_of(DefaultsControl::Route).is_some();
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if !editor.saving {
            return;
        }
        if refused {
            editor.saving = false;
        } else {
            self.editor = None;
        }
    }

    /// Each variable's way in, and each tool's unplaced lines, as the list
    /// draws them from what the app holds now.
    fn ways_and_lines(&self, cx: &App) -> (Vec<SecretWayVm>, Vec<String>) {
        let sign_ins = SignInNames::new(self.programs.get(cx), self.sign_ins.get(cx));
        let routes = self
            .defaults
            .get(cx)
            .map_or(&[][..], |d| d.isolation.sandbox.routes.as_slice());
        let names = self
            .secrets
            .read(cx)
            .secrets()
            .map_or(&[][..], |overview| overview.agent_env.as_slice());
        (
            secret_ways(names, routes, &sign_ins),
            unplaced_lines(names, routes, &sign_ins),
        )
    }

    /// Drops an editor that is not saving once its row is gone or no longer
    /// offers a route, so it never comes back with a row of the same name.
    /// One that is saving stays for its answer, and goes when the answer
    /// arrives if its row is gone by then.
    fn forget_a_gone_editor(&mut self, cx: &App) {
        let Some(editor) = self.editor.as_ref().filter(|editor| !editor.saving) else {
            return;
        };
        let (ways, _) = self.ways_and_lines(cx);
        let here = ways
            .iter()
            .any(|way| way.editable && way.name == editor.variable);
        if !here {
            self.editor = None;
        }
    }

    /// The open editor, unless its save waits for the daemon's answer.
    fn editor_to_change(&mut self) -> Option<&mut RouteEditor> {
        self.editor.as_mut().filter(|editor| !editor.saving)
    }

    fn choose_way(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(way), Some(editor)) = (WAYS.get(ix).copied(), self.editor_to_change()) else {
            return;
        };
        editor.way = way;
        cx.notify();
    }

    fn step_way(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let saving = self.saving();
        let Some(next) = next_handle_index(&self.way_handles, saving, forward, window) else {
            return;
        };
        self.way_handles[next].focus(window, cx);
        self.choose_way(next, window, cx);
    }

    fn choose_header(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(header), Some(editor)) =
            (HEADER_CHOICES.get(ix).copied(), self.editor_to_change())
        else {
            return;
        };
        editor.header = header;
        cx.notify();
    }

    fn step_header(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let saving = self.saving();
        let Some(next) = next_handle_index(&self.header_handles, saving, forward, window) else {
            return;
        };
        self.header_handles[next].focus(window, cx);
        self.choose_header(next, window, cx);
    }
}

impl Render for SandboxRoutes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let available = self.defaults.get(cx).is_some();
        let (ways, lines) = self.ways_and_lines(cx);
        let rows: Vec<Div> = ways
            .iter()
            .enumerate()
            .map(|(n, way)| self.row(n, way, available, &paint, cx))
            .collect();
        let lines = lines.into_iter().enumerate().map(|(n, line)| {
            Label::new(line)
                .id(unplaced_line_id(n))
                .text_xs()
                .text_color(paint.foreground)
        });
        v_flex()
            .id(SECRETS_LIST_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(SECRETS_CAPTION)
            .w_full()
            .gap_1p5()
            .mt_1()
            .child(caption(SECRETS_CAPTION, &paint))
            .children(rows)
            .children(lines)
    }
}

impl SandboxRoutes {
    /// Row `n`: the variable's name, its way in, `Edit route` when its route
    /// can be edited, its note, and the editor when it is open on it.
    fn row(
        &self,
        n: usize,
        way: &SecretWayVm,
        available: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Div {
        let editor = self
            .editor
            .as_ref()
            .filter(|editor| way.editable && editor.variable == way.name);
        let saving = self.saving();
        let variable = way.name.clone();
        v_flex()
            .w_full()
            .gap_0p5()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Label::new(way.name.clone())
                            .flex_none()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(paint.foreground),
                    )
                    .child(
                        Label::new(way.way.clone())
                            .id(secret_way_id(n))
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(paint.foreground),
                    )
                    .when(way.editable, |this| {
                        this.child(
                            Button::new(edit_route_id(n))
                                .label(EDIT_ROUTE_LABEL)
                                .outline()
                                .small()
                                .flex_none()
                                .disabled(saving)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_editor(&variable, window, cx)
                                })),
                        )
                    }),
            )
            .when_some(way.note, |this, note| {
                this.child(
                    Label::new(note)
                        .id(secret_note_id(n))
                        .text_xs()
                        .text_color(paint.muted_foreground),
                )
            })
            .when_some(editor, |this, editor| {
                this.child(self.editor(editor, available, paint, cx))
            })
    }

    /// The editor: the way-in radio, the fields of the way chosen, then Save
    /// and Cancel, and why its last save failed.
    fn editor(
        &self,
        editor: &RouteEditor,
        available: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let coordinator = self.coordinator.read(cx);
        let busy = coordinator.busy().is_some();
        let error = coordinator
            .error_line(DefaultsControl::Route, paint)
            .filter(|_| editor.sent);
        let options = WAYS
            .iter()
            .map(|way| OptionVm {
                label: way_label(*way).to_owned(),
                selected: editor.way == *way,
                id: Some(way_option_id(*way)),
            })
            .collect();
        v_flex()
            .id(ROUTE_EDITOR_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(EDIT_ROUTE_LABEL)
            .w_full()
            .gap_1()
            .mt_1()
            .p_2()
            .rounded(paint.radius)
            .border_1()
            .border_color(paint.border)
            .child(caption(WAY_IN_CAPTION, paint))
            .child(radio_group(
                WAY_GROUP_ID,
                WAY_IN_CAPTION,
                options,
                &self.way_handles,
                editor.saving,
                paint,
                Self::choose_way,
                Self::step_way,
                cx,
            ))
            .when(editor.way == WayChoice::Sent, |this| {
                this.child(self.sent_fields(editor, paint, cx))
            })
            .when(editor.way == WayChoice::Given, |this| {
                this.child(
                    Label::new(PLAIN_NOTE)
                        .id(ROUTE_PLAIN_NOTE_ID)
                        .text_xs()
                        .text_color(paint.muted_foreground),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(ROUTE_SAVE_ID)
                            .label(SAVE_LABEL)
                            .outline()
                            .small()
                            .loading(editor.saving)
                            .disabled(busy || !available)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_route(window, cx)),
                            ),
                    )
                    .child(
                        Button::new(ROUTE_CANCEL_ID)
                            .label(CANCEL_LABEL)
                            .ghost()
                            .small()
                            .disabled(editor.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    ),
            )
            .children(error)
    }

    /// The fields of a route sent to hosts: the hosts with their help, then
    /// the header radio (under a stored `basic_auth` header, said as text),
    /// and the header's name when a named header is chosen.
    fn sent_fields(
        &self,
        editor: &RouteEditor,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let options = HEADER_CHOICES
            .iter()
            .map(|header| OptionVm {
                label: header_label(*header).to_owned(),
                selected: editor.header == *header,
                id: Some(header_option_id(*header)),
            })
            .collect();
        v_flex()
            .w_full()
            .gap_1()
            .child(caption(HOSTS_CAPTION, paint))
            .child(
                Input::new(&self.hosts_input)
                    .id(ROUTE_HOSTS_ID)
                    .aria_label(HOSTS_CAPTION)
                    .small()
                    .disabled(editor.saving),
            )
            .child(
                Label::new(HOSTS_HELP)
                    .id(ROUTE_HOSTS_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .child(caption(HEADER_CAPTION, paint))
            .when(editor.header == HeaderChoice::BasicAuth, |this| {
                this.child(
                    Label::new(header_label(HeaderChoice::BasicAuth))
                        .id(ROUTE_HEADER_STORED_ID)
                        .text_xs()
                        .text_color(paint.foreground),
                )
            })
            .child(radio_group(
                HEADER_GROUP_ID,
                HEADER_CAPTION,
                options,
                &self.header_handles,
                editor.saving,
                paint,
                Self::choose_header,
                Self::step_header,
                cx,
            ))
            .when(editor.header == HeaderChoice::Named, |this| {
                this.child(caption(HEADER_NAME_CAPTION, paint)).child(
                    Input::new(&self.header_name_input)
                        .id(ROUTE_HEADER_NAME_ID)
                        .aria_label(HEADER_NAME_CAPTION)
                        .small()
                        .disabled(editor.saving),
                )
            })
    }
}

#[cfg(test)]
mod watch_tests {
    use gpui_kit::{AppContext as _, TestAppContext};
    use helmsmith_protocol::intent::AgentDefaults;

    use super::SandboxRoutes;
    use crate::registry::Read;
    use crate::shell_state::intents::IntentsOf;
    use crate::shell_state::sign_ins::SignInsOf;
    use crate::views::settings::test_support::{notifications, services};
    use crate::views::settings::DefaultsCoordinator;

    /// Agent defaults in a state of their own, so that a change of them is
    /// the only change.
    struct OwnDefaults(Option<AgentDefaults>);

    /// The routes' defaults half: new defaults may hold other routes, or have
    /// dropped the one the editor is open on, so the list is told.
    #[gpui_kit::test]
    fn the_routes_are_told_when_only_the_defaults_change(cx: &mut TestAppContext) {
        let (_state, services) = services(cx);
        let defaults = cx.update(|cx| cx.new(|_| OwnDefaults(None)));
        let cx = cx.add_empty_window();
        let routes = cx.update(|window, cx| {
            let programs = Read::new(&services.intents(), |intents| intents.programs(), cx);
            let own = Read::new(&defaults, |own| own.0.as_ref(), cx);
            let sign_ins = Read::new(&services.sign_ins(), |sign_ins| sign_ins.sign_ins(), cx);
            let connection = services.connection.clone();
            let coordinator = cx.new(|cx| DefaultsCoordinator::new(own.clone(), connection, cx));
            cx.new(|cx| {
                SandboxRoutes::new(
                    &services,
                    (programs, own),
                    sign_ins,
                    coordinator,
                    window,
                    cx,
                )
            })
        });
        let (told, _told) = notifications(cx, &routes);
        defaults.update(cx, |_, cx| cx.notify());
        assert!(told.get() > 0, "a change of the defaults was not told");
    }
}
