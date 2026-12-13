//! The texts, marks and choices of the Sandbox part in Settings, derived
//! without GPUI so they can be unit-tested.
//!
//! The part is drawn from [`sandbox_group`]; a choice becomes the record the
//! daemon stores through [`with_sandbox_change`], which changes the one
//! member and keeps the rest. Each tool's line is the engine line's model
//! ([`crate::isolation_vm::engine_line`]): a tool is checked only once it is
//! wanted. A sentence the daemon wrote is shown as it came.
//!
//! The secrets list says each variable's way into a sandboxed agent
//! ([`secret_ways`]) and what each tool cannot place of them
//! ([`unplaced_lines`]); a route's editor holds a [`RouteForm`], whose route
//! ([`route_of`]) is saved as [`SandboxChange::Route`].

use smithagents_core::agent::{Agent, AgentProgram, Isolation};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sandbox::{
    unplaced_reason, unplaced_sentences, BoxPolicy, RouteHeader, RouteKind, SandboxKind,
    SandboxState, SecretRoute, UnplacedRoute,
};
use smithagents_core::secrets::{assigns_sign_in, AgentVariable, SignInRules, CLAUDE_CODE_SIGN_IN};
use smithagents_core::sign_ins::SignInsOverview;

use crate::isolation_vm::EngineMark;

/// The caption of the part.
pub const SANDBOX_CAPTION: &str = "Sandbox";
/// The radio's first choice: no sandbox.
pub const NO_SANDBOX_LABEL: &str = "None";
/// The help line under the radio.
pub const SANDBOX_HELP: &str = "A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.";
/// The note under the radio when a sandbox and a container are both defaults.
pub const CONTAINER_NOTE: &str = "This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.";
/// The note in Docker Sandboxes' block.
pub const DOCKER_NOTE: &str =
    "The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.";
/// The caption of Strands Box's policy.
pub const POLICY_CAPTION: &str = "Policy";
/// The caption of Strands Box's tools.
pub const TOOLS_CAPTION: &str = "Tools";
/// The link to a tool's install page.
pub const INSTALL_PAGE_LABEL: &str = "Install page";
/// The tools Strands Box's checkboxes offer, in order.
pub const BOX_TOOLS: [&str; 3] = ["git", "cargo", "npm"];

/// A Strands Box policy as the radio says it.
pub fn policy_label(policy: BoxPolicy) -> &'static str {
    match policy {
        BoxPolicy::Open => "Open",
        BoxPolicy::Scoped => "Scoped",
        BoxPolicy::Locked => "Locked",
    }
}

/// The help line under the chosen Strands Box policy.
pub fn policy_help(policy: BoxPolicy) -> &'static str {
    match policy {
        BoxPolicy::Open => "Runs any command and reaches any host on the internet.",
        BoxPolicy::Scoped => "Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.",
        BoxPolicy::Locked => "Reads the project and changes nothing; runs no command, not even git. For agents that review or report.",
    }
}

/// What the tool records of an agent's turn.
pub fn records_text(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "Strands Box recorded the commands the agent ran, the files those commands touched, the hosts it reached and its MCP tool calls. It does not record the agent's own file reads and edits. Its record is a plain file on this computer, not tamper-proof.",
        SandboxKind::DockerSandboxes => "Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.",
    }
}

/// The tool's install page: the `install_url` of its embedded manifest.
pub fn install_url(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "https://github.com/strands-agents/box",
        SandboxKind::DockerSandboxes => "https://docs.docker.com/ai/sandboxes/install/",
    }
}

/// The tool's label as a possessive: `Strands Box's`, `Docker Sandboxes'`.
fn possessive(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "Strands Box's",
        SandboxKind::DockerSandboxes => "Docker Sandboxes'",
    }
}

/// Whether anything wants the tool: it is the default sandbox, or an agent
/// runs in it.
pub fn sandbox_wanted<'a>(
    kind: SandboxKind,
    defaults: &AgentDefaults,
    agents: impl IntoIterator<Item = &'a Agent>,
) -> bool {
    defaults.isolation.sandbox.default == Some(kind)
        || agents.into_iter().any(|agent| {
            agent
                .sandbox
                .is_some_and(|sandbox| sandbox.provider == kind)
        })
}

/// A tool's line: its sentence, its mark, whether Check is offered, what the
/// tool warned of, and whether its install page is linked.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolLineVm {
    /// The tool.
    pub kind: SandboxKind,
    /// The sentence.
    pub text: String,
    /// The mark.
    pub mark: EngineMark,
    /// Whether the line has a Check button.
    pub check: bool,
    /// What the tool said that is worth showing, each its own line.
    pub warnings: Vec<String>,
    /// Whether the line links the tool's install page.
    pub install: bool,
}

/// The sentence and the warnings are what the daemon and the tool wrote: only
/// how many warnings there are is printed.
impl std::fmt::Debug for ToolLineVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolLineVm")
            .field("kind", &self.kind)
            .field("mark", &self.mark)
            .field("check", &self.check)
            .field("install", &self.install)
            .field("warnings", &self.warnings.len())
            .finish_non_exhaustive()
    }
}

/// The line of `kind` for the status the app holds (`None`: it could not be
/// read) and whether the tool is wanted. A status held while nothing wants
/// the tool is stale whatever state it holds, so the line says the tool is
/// not in use and offers no Check. A status without the tool (a daemon that
/// provides none) reads as not checked.
pub fn tool_line(kind: SandboxKind, status: Option<&ProgramsStatus>, wanted: bool) -> ToolLineVm {
    let label = kind.label();
    let unread = || {
        format!(
            "{} state could not be read from this runtime.",
            possessive(kind)
        )
    };
    let line = |text: String, mark, check| ToolLineVm {
        kind,
        text,
        mark,
        check,
        warnings: Vec::new(),
        install: false,
    };
    let Some(status) = status else {
        return line(unread(), EngineMark::Unknown, true);
    };
    if !wanted {
        let text = format!("{label} is checked only once it is chosen or an agent runs in it.");
        return line(text, EngineMark::Unknown, false);
    }
    let not_checked = || format!("{label} has not been checked yet. Press Check.");
    let Some(tool) = status.sandboxes.iter().find(|tool| tool.provider == kind) else {
        return line(not_checked(), EngineMark::Unknown, true);
    };
    let (text, mark) = match tool.state {
        SandboxState::Unknown => return line(not_checked(), EngineMark::Unknown, true),
        SandboxState::Ready => match &tool.version {
            Some(version) => (format!("{label} {version} is ready."), EngineMark::Ready),
            // The daemon sends the version with `ready` once a check read it;
            // the line must still say so without one.
            None => (format!("{label} is ready."), EngineMark::Ready),
        },
        _ => (
            tool.sentence.clone().unwrap_or_else(unread),
            EngineMark::Warning,
        ),
    };
    ToolLineVm {
        warnings: tool.warnings.clone(),
        install: matches!(
            tool.state,
            SandboxState::NotInstalled | SandboxState::TooOld
        ),
        ..line(text, mark, true)
    }
}

/// One of Strands Box's tool checkboxes.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolBoxVm {
    /// The tool's name.
    pub name: String,
    /// Whether the stored settings name it.
    pub checked: bool,
    /// Whether it cannot be changed: the only checked one.
    pub disabled: bool,
}

/// A name off the offered list is the owner's own value: it is not printed.
impl std::fmt::Debug for ToolBoxVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolBoxVm")
            .field("checked", &self.checked)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

/// The checkboxes for the stored tools: [`BOX_TOOLS`], then each stored name
/// off that list, in its stored order. The only checked box cannot be
/// unchecked, since Strands Box needs at least one tool.
pub fn tool_boxes(stored: &[String]) -> Vec<ToolBoxVm> {
    let mut names: Vec<&str> = BOX_TOOLS.to_vec();
    for name in stored {
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    let checked = |name: &str| stored.iter().any(|tool| tool == name);
    let only_one = names.iter().filter(|name| checked(name)).count() == 1;
    names
        .into_iter()
        .map(|name| ToolBoxVm {
            name: name.to_owned(),
            checked: checked(name),
            disabled: only_one && checked(name),
        })
        .collect()
}

/// The stored tools once the box `name` is pressed: a checked one is removed
/// unless it is the last, an unchecked one is added. The names are given in
/// the order the boxes show them.
pub fn toggled_tools(stored: &[String], name: &str) -> Vec<String> {
    let mut boxes = tool_boxes(stored);
    if !boxes.iter().any(|tool| tool.name == name) {
        boxes.push(ToolBoxVm {
            name: name.to_owned(),
            checked: false,
            disabled: false,
        });
    }
    boxes
        .into_iter()
        .filter(|tool| {
            if tool.name == name {
                !tool.checked || tool.disabled
            } else {
                tool.checked
            }
        })
        .map(|tool| tool.name)
        .collect()
}

/// One choice made in the part.
#[derive(Clone, PartialEq)]
pub enum SandboxChange {
    /// The radio: `None` is no sandbox.
    Default(Option<SandboxKind>),
    /// Strands Box's policy.
    Policy(BoxPolicy),
    /// Strands Box's tools.
    Tools(Vec<String>),
    /// The route of `variable`: `None` holds it back.
    Route {
        /// The variable whose route changes.
        variable: String,
        /// Its new route, if it has one.
        route: Option<SecretRoute>,
    },
}

/// A tool's name may be the owner's own value: only how many there are is
/// printed. A route names a variable and its hosts: none of it is printed.
impl std::fmt::Debug for SandboxChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Default(kind) => f.debug_tuple("Default").field(kind).finish(),
            Self::Policy(policy) => f.debug_tuple("Policy").field(policy).finish(),
            Self::Tools(tools) => f.debug_tuple("Tools").field(&tools.len()).finish(),
            Self::Route { .. } => f.write_str("Route(..)"),
        }
    }
}

/// `stored` with the one member `change` names replaced.
pub fn with_sandbox_change(stored: &AgentDefaults, change: &SandboxChange) -> AgentDefaults {
    let mut changed = stored.clone();
    let sandbox = &mut changed.isolation.sandbox;
    match change {
        SandboxChange::Default(kind) => sandbox.default = *kind,
        SandboxChange::Policy(policy) => sandbox.strands_box.policy = *policy,
        SandboxChange::Tools(tools) => sandbox.strands_box.tools.clone_from(tools),
        SandboxChange::Route { variable, route } => {
            let routes = &mut sandbox.routes;
            match route {
                Some(route) => match routes
                    .iter_mut()
                    .find(|stored| stored.variable == *variable)
                {
                    Some(stored) => stored.clone_from(route),
                    None => routes.push(route.clone()),
                },
                None => routes.retain(|stored| stored.variable != *variable),
            }
        }
    }
    changed
}

/// Everything the part shows.
#[derive(Clone, PartialEq)]
pub struct SandboxGroupVm {
    /// The radio's choice: the stored default.
    pub selected: Option<SandboxKind>,
    /// Whether the container note shows.
    pub container_note: bool,
    /// Each tool's line, in [`SandboxKind::ALL`]'s order.
    pub tools: Vec<ToolLineVm>,
    /// Strands Box's stored policy.
    pub policy: BoxPolicy,
    /// Strands Box's tool checkboxes.
    pub boxes: Vec<ToolBoxVm>,
}

/// The tools' names are the owner's own values: only how many boxes there are
/// is printed.
impl std::fmt::Debug for SandboxGroupVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxGroupVm")
            .field("selected", &self.selected)
            .field("container_note", &self.container_note)
            .field("tools", &self.tools)
            .field("policy", &self.policy)
            .field("boxes", &self.boxes.len())
            .finish()
    }
}

/// The whole part for the stored defaults, the status the app holds and the
/// agents it lists.
pub fn sandbox_group<'a>(
    defaults: &AgentDefaults,
    status: Option<&ProgramsStatus>,
    agents: impl IntoIterator<Item = &'a Agent> + Clone,
) -> SandboxGroupVm {
    let sandbox = &defaults.isolation.sandbox;
    SandboxGroupVm {
        selected: sandbox.default,
        container_note: sandbox.default.is_some()
            && defaults.isolation.default == Isolation::Container,
        tools: SandboxKind::ALL
            .into_iter()
            .map(|kind| tool_line(kind, status, sandbox_wanted(kind, defaults, agents.clone())))
            .collect(),
        policy: sandbox.strands_box.policy,
        boxes: tool_boxes(&sandbox.strands_box.tools),
    }
}

/// The caption of the secrets list.
pub const SECRETS_CAPTION: &str = "Secrets for sandboxed agents";
/// The way in of a sign-in both tools carry.
pub const WAY_SIGN_IN: &str = "Sign-in, through the tool";
/// The way in of a sign-in no sandbox is given.
pub const WAY_NOT_CARRIED: &str = "Not given to a sandboxed agent";
/// The way in of a variable with a plain route.
pub const WAY_GIVEN: &str = "Given as it is";
/// The way in of a variable with no route.
pub const WAY_HELD_BACK: &str = "Held back";
/// Beside a sign-in a tool carries.
pub const NOT_TRIED_KEY_TEXT: &str = "Not yet tried with a real key.";
/// Beside an inject route.
pub const NOT_TRIED_HOST_TEXT: &str = "Not yet tried with a real host in Docker Sandboxes.";
/// Beside a plain route.
pub const PLAIN_NOTE: &str = "The agent can read this value.";
/// Beside a sign-in a tool carries, other than the key, while the key is
/// listed too: a sandbox is then given the key alone.
pub const KEY_WINS_NOTE: &str = "ANTHROPIC_API_KEY is given instead.";
/// The button that opens a route's editor.
pub const EDIT_ROUTE_LABEL: &str = "Edit route";
/// The caption of the editor's way-in radio.
pub const WAY_IN_CAPTION: &str = "Way in";
/// The way-in radio's choice of an inject route.
pub const SENT_TO_HOSTS_LABEL: &str = "Sent to hosts";
/// The caption of the hosts field.
pub const HOSTS_CAPTION: &str = "Hosts";
/// The help line under the hosts field.
pub const HOSTS_HELP: &str = "Host names such as api.example.com, separated by commas.";
/// The caption of the header radio.
pub const HEADER_CAPTION: &str = "Header";
/// The caption of the header name field.
pub const HEADER_NAME_CAPTION: &str = "Header name";

/// How a variable reaches a sandboxed agent, as the editor's radio offers it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WayChoice {
    /// No route: the variable is not given.
    HeldBack,
    /// An inject route: the value is sent to hosts.
    Sent,
    /// A plain route: the variable is given as it is.
    Given,
}

/// The header an inject route's value goes in, as the editor holds it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeaderChoice {
    /// `Authorization: Bearer VALUE`.
    Bearer,
    /// `Authorization: token VALUE`.
    Token,
    /// `Authorization: Basic ...`, which only a stored route has.
    BasicAuth,
    /// A header of a name the person gives.
    Named,
}

/// The headers the editor offers: no tool places `BasicAuth`, which only a
/// stored route has.
pub const HEADER_CHOICES: [HeaderChoice; 3] = [
    HeaderChoice::Bearer,
    HeaderChoice::Token,
    HeaderChoice::Named,
];

/// A way in as the editor's radio says it.
pub fn way_label(way: WayChoice) -> &'static str {
    match way {
        WayChoice::HeldBack => WAY_HELD_BACK,
        WayChoice::Sent => SENT_TO_HOSTS_LABEL,
        WayChoice::Given => WAY_GIVEN,
    }
}

/// A header as the editor says it.
pub fn header_label(header: HeaderChoice) -> &'static str {
    match header {
        HeaderChoice::Bearer => "Bearer",
        HeaderChoice::Token => "Token",
        HeaderChoice::BasicAuth => "Basic auth",
        HeaderChoice::Named => "Named header",
    }
}

/// The names that are a program's sign-in variable or folder, which no
/// sandboxed agent is given: those the programs status's rules own
/// ([`SignInRules::from_programs`], the rules the daemon itself goes by), and
/// the sign-in variables the agents rows of programs other than Claude Code
/// name, which are all an older daemon's status tells.
#[derive(Default)]
pub struct SignInNames {
    rules: SignInRules,
    named: Vec<String>,
}

/// The names are the owner's: only how many programs have a rule and how
/// many names the agents rows give is printed.
impl std::fmt::Debug for SignInNames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rules = AgentProgram::ALL
            .into_iter()
            .filter(|program| self.rules.rule(*program).is_some())
            .count();
        f.debug_struct("SignInNames")
            .field("rules", &rules)
            .field("named", &self.named.len())
            .finish_non_exhaustive()
    }
}

impl SignInNames {
    /// From the programs status and the sign-ins overview the app holds. A
    /// status whose rows share a name, which no daemon sends, gives no rules;
    /// the log says so without the name.
    pub fn new(
        programs: Option<&ProgramsStatus>,
        overview: Option<&SignInsOverview>,
    ) -> SignInNames {
        let rules = match programs.map(|status| SignInRules::from_programs(&status.programs)) {
            Some(Ok(rules)) => rules,
            // The error is the shared name: it stays out of the log.
            Some(Err(_)) => {
                tracing::debug!(
                    "the programs status names a sign-in twice: its rules are not used"
                );
                SignInRules::default()
            }
            None => SignInRules::default(),
        };
        let named = overview
            .into_iter()
            .flat_map(|overview| &overview.sign_ins)
            .filter(|row| row.program != Some(AgentProgram::ClaudeCode))
            .filter_map(|row| row.agents.as_ref())
            .flat_map(|agents| agents.variables.iter().cloned())
            .collect();
        SignInNames { rules, named }
    }

    /// Whether `name` is a program's sign-in variable or folder.
    pub fn owns(&self, name: &str) -> bool {
        self.rules.program_of(name).is_some() || self.named.iter().any(|named| named == name)
    }
}

/// The key a tool gives in place of every other sign-in it carries.
const API_KEY: &str = "ANTHROPIC_API_KEY";

/// Whether `name` is one of Claude Code's sign-in variables (or its folder).
fn claude_sign_in(name: &str) -> bool {
    assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name)
}

/// One variable of `[agent_env]` and how it reaches a sandboxed agent.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretWayVm {
    /// The variable's name.
    pub name: String,
    /// Its way in.
    pub way: String,
    /// What is said beside it.
    pub note: Option<&'static str>,
    /// Whether its route can be edited.
    pub editable: bool,
}

/// The name and the hosts are the owner's: only whether the row can be
/// edited and has a note is printed.
impl std::fmt::Debug for SecretWayVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretWayVm")
            .field("editable", &self.editable)
            .field("note", &self.note.is_some())
            .finish_non_exhaustive()
    }
}

/// Each of `names`, in its order, with its way in under the stored `routes`.
///
/// A sign-in of Claude Code's is carried by the tools that carry it, the key
/// alone when it is listed (the daemon then gives a sandbox nothing else);
/// a sign-in no tool carries, or any other name `sign_ins` owns, is not
/// given. None of those has a route. Any other variable goes as its route
/// says.
pub fn secret_ways(
    names: &[AgentVariable],
    routes: &[SecretRoute],
    sign_ins: &SignInNames,
) -> Vec<SecretWayVm> {
    let key_listed = names.iter().any(|variable| variable.name == API_KEY);
    names
        .iter()
        .map(|variable| {
            let name = variable.name.as_str();
            let fixed = |way: String, note| SecretWayVm {
                name: name.to_owned(),
                way,
                note,
                editable: false,
            };
            if claude_sign_in(name) {
                let carriers: Vec<SandboxKind> = SandboxKind::ALL
                    .into_iter()
                    .filter(|kind| kind.carried_sign_in().contains(&name))
                    .collect();
                return match carriers.as_slice() {
                    [] => fixed(WAY_NOT_CARRIED.to_owned(), None),
                    _ if name != API_KEY && key_listed => {
                        fixed(WAY_NOT_CARRIED.to_owned(), Some(KEY_WINS_NOTE))
                    }
                    [only] => fixed(
                        format!("Sign-in, through {} only", only.label()),
                        Some(NOT_TRIED_KEY_TEXT),
                    ),
                    _ => fixed(WAY_SIGN_IN.to_owned(), Some(NOT_TRIED_KEY_TEXT)),
                };
            }
            if sign_ins.owns(name) {
                return fixed(WAY_NOT_CARRIED.to_owned(), None);
            }
            let (way, note) = match routes.iter().find(|route| route.variable == name) {
                Some(route) if route.kind == RouteKind::Inject => (
                    format!("Sent to {}", route.hosts.join(", ")),
                    Some(NOT_TRIED_HOST_TEXT),
                ),
                Some(_) => (WAY_GIVEN.to_owned(), Some(PLAIN_NOTE)),
                None => (WAY_HELD_BACK.to_owned(), None),
            };
            SecretWayVm {
                name: name.to_owned(),
                way,
                note,
                editable: true,
            }
        })
        .collect()
}

/// What each tool cannot place of `names` under the stored `routes`, as the
/// record says it: for each tool in turn, its sentences
/// ([`unplaced_sentences`]) for the names that are no program's sign-in
/// (Claude Code's, or one `sign_ins` owns).
pub fn unplaced_lines(
    names: &[AgentVariable],
    routes: &[SecretRoute],
    sign_ins: &SignInNames,
) -> Vec<String> {
    let routed: Vec<&str> = names
        .iter()
        .map(|variable| variable.name.as_str())
        .filter(|name| !claude_sign_in(name) && !sign_ins.owns(name))
        .collect();
    SandboxKind::ALL
        .into_iter()
        .flat_map(|kind| {
            let unplaced: Vec<UnplacedRoute> = routed
                .iter()
                .filter_map(|name| {
                    let route = routes.iter().find(|route| route.variable == *name);
                    unplaced_reason(kind, name, route).map(|reason| UnplacedRoute {
                        variable: (*name).to_owned(),
                        reason,
                    })
                })
                .collect();
            unplaced_sentences(kind, &unplaced)
        })
        .collect()
}

/// What the route editor holds.
#[derive(Clone, PartialEq, Eq)]
pub struct RouteForm {
    /// The way in.
    pub way: WayChoice,
    /// The hosts as typed, separated by commas.
    pub hosts: String,
    /// The header.
    pub header: HeaderChoice,
    /// The header's name as typed, for a named header.
    pub header_name: String,
}

/// The hosts and the header's name are what the person typed: only the
/// choices are printed.
impl std::fmt::Debug for RouteForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteForm")
            .field("way", &self.way)
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

/// The editor's form for a stored `route`: its hosts joined by `, `, and a
/// stored `basic_auth` header kept as it is until another is chosen. With no
/// route it is held back, with no hosts and the bearer header.
pub fn route_form(route: Option<&SecretRoute>) -> RouteForm {
    let held_back = RouteForm {
        way: WayChoice::HeldBack,
        hosts: String::new(),
        header: HeaderChoice::Bearer,
        header_name: String::new(),
    };
    let Some(route) = route else {
        return held_back;
    };
    if route.kind == RouteKind::Plain {
        return RouteForm {
            way: WayChoice::Given,
            ..held_back
        };
    }
    let (header, header_name) = match &route.header {
        Some(RouteHeader::Bearer) | None => (HeaderChoice::Bearer, String::new()),
        Some(RouteHeader::Token) => (HeaderChoice::Token, String::new()),
        Some(RouteHeader::BasicAuth) => (HeaderChoice::BasicAuth, String::new()),
        Some(RouteHeader::Name(name)) => (HeaderChoice::Named, name.clone()),
    };
    RouteForm {
        way: WayChoice::Sent,
        hosts: route.hosts.join(", "),
        header,
        header_name,
    }
}

/// The route of `variable` that `form` saves; `None` holds it back. The hosts
/// are split on commas, each trimmed, empty ones dropped; a named header
/// takes the trimmed name. Nothing here checks a host or a header: the
/// daemon's refusal says its rule.
pub fn route_of(variable: &str, form: &RouteForm) -> Option<SecretRoute> {
    let route = |kind, hosts, header| SecretRoute {
        variable: variable.to_owned(),
        kind,
        hosts,
        header,
    };
    match form.way {
        WayChoice::HeldBack => None,
        WayChoice::Given => Some(route(RouteKind::Plain, Vec::new(), None)),
        WayChoice::Sent => {
            let hosts = form
                .hosts
                .split(',')
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(str::to_owned)
                .collect();
            let header = match form.header {
                HeaderChoice::Bearer => RouteHeader::Bearer,
                HeaderChoice::Token => RouteHeader::Token,
                HeaderChoice::BasicAuth => RouteHeader::BasicAuth,
                HeaderChoice::Named => RouteHeader::Name(form.header_name.trim().to_owned()),
            };
            Some(route(RouteKind::Inject, hosts, Some(header)))
        }
    }
}
