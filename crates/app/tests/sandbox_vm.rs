//! Settings' Sandbox part's texts, marks and choices, as pure functions.

mod common;

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use common::sandboxes::{
    inject, plain_route, sandbox_default, tool_status, with_agy_rule, with_tools,
};
use common::secrets::{env, variable};
use common::sign_ins::claude_row;
use common::ui::agent;
use smithagents_app::isolation_vm::EngineMark;
use smithagents_app::sandbox_vm::*;
use smithagents_core::agent::{Agent, AgentProgram, Isolation};
use smithagents_core::sandbox::{
    not_installed, AgentSandbox, BoxPolicy, RouteHeader, RouteKind, SandboxKind, SandboxState,
    SecretRoute, NOT_SIGNED_IN,
};
use smithagents_core::secrets::AgentVariable;
use smithagents_core::sign_ins::{SignIn, SignInChoice, SignInsOverview};

#[test]
fn a_tool_not_wanted_is_not_checked_and_offers_no_check() {
    let status = with_tools(vec![tool_status(
        SandboxKind::StrandsBox,
        SandboxState::Ready,
        Some("0.3.3"),
        None,
        &["A warning of the test's."],
    )]);
    let line = tool_line(SandboxKind::StrandsBox, Some(&status), false);
    assert_eq!(
        line.text,
        "Strands Box is checked only once it is chosen or an agent runs in it."
    );
    assert_eq!((line.mark, line.check), (EngineMark::Unknown, false));
    assert!(
        line.warnings.is_empty(),
        "a tool not in use shows no stale warning"
    );
}

#[test]
fn each_state_of_a_wanted_tool() {
    let kind = SandboxKind::DockerSandboxes;
    let line = |state, version: Option<&str>, sentence: Option<&str>| {
        tool_line(
            kind,
            Some(&with_tools(vec![tool_status(
                kind,
                state,
                version,
                sentence,
                &["A warning of the test's."],
            )])),
            true,
        )
    };
    let unknown = line(SandboxState::Unknown, None, None);
    assert_eq!(
        (unknown.text.as_str(), unknown.mark, unknown.check),
        (
            "Docker Sandboxes has not been checked yet. Press Check.",
            EngineMark::Unknown,
            true
        )
    );
    assert!(
        unknown.warnings.is_empty(),
        "a tool not checked yet shows no warning"
    );
    let ready = line(SandboxState::Ready, Some("0.55.0"), None);
    assert_eq!(
        (ready.text.as_str(), ready.mark, ready.install),
        (
            "Docker Sandboxes 0.55.0 is ready.",
            EngineMark::Ready,
            false
        )
    );
    assert_eq!(
        ready.warnings,
        ["A warning of the test's."],
        "a tool that runs still shows what it warned of"
    );
    assert_eq!(
        line(SandboxState::Ready, None, None).text,
        "Docker Sandboxes is ready."
    );
    let missing = line(SandboxState::NotInstalled, None, Some(not_installed(kind)));
    assert_eq!(
        (
            missing.text.as_str(),
            missing.mark,
            missing.check,
            missing.install
        ),
        (not_installed(kind), EngineMark::Warning, true, true)
    );
    assert_eq!(missing.warnings, ["A warning of the test's."]);
    let signed_out = line(SandboxState::NotSignedIn, None, Some(NOT_SIGNED_IN));
    assert_eq!(
        (signed_out.text.as_str(), signed_out.install),
        (NOT_SIGNED_IN, false)
    );
    assert!(
        line(
            SandboxState::TooOld,
            Some("0.50.0"),
            Some("A test's too old sentence.")
        )
        .install
    );
    assert_eq!(
        line(SandboxState::NeedsPolicy, None, None).text,
        "Docker Sandboxes' state could not be read from this runtime.",
        "a state without its sentence"
    );
    let unread = tool_line(kind, None, true);
    assert_eq!(
        unread.text,
        "Docker Sandboxes' state could not be read from this runtime."
    );
    assert!(unread.warnings.is_empty());
    assert_eq!(
        tool_line(SandboxKind::StrandsBox, None, true).text,
        "Strands Box's state could not be read from this runtime."
    );
    let shown = format!("{missing:?}");
    assert!(!shown.contains("A warning"));
    assert!(
        !shown.contains("is not installed"),
        "the daemon's sentence is not printed"
    );
}

#[test]
fn a_status_without_the_tool_reads_as_not_checked() {
    let status = with_tools(vec![]);
    assert_eq!(
        tool_line(SandboxKind::StrandsBox, Some(&status), true).text,
        "Strands Box has not been checked yet. Press Check."
    );
}

#[test]
fn a_tool_is_wanted_when_it_is_the_default_or_an_open_agent_is_in_it() {
    let none = sandbox_default(None);
    let boxed = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        }),
        ..agent("Mercury")
    };
    assert!(!sandbox_wanted(
        SandboxKind::StrandsBox,
        &none,
        [&agent("Venus")]
    ));
    assert!(sandbox_wanted(SandboxKind::StrandsBox, &none, [&boxed]));
    assert!(!sandbox_wanted(
        SandboxKind::DockerSandboxes,
        &none,
        [&boxed]
    ));
    assert!(sandbox_wanted(
        SandboxKind::DockerSandboxes,
        &sandbox_default(Some(SandboxKind::DockerSandboxes)),
        []
    ));
}

#[test]
fn the_container_note_shows_when_a_sandbox_and_a_container_are_both_defaults() {
    let mut defaults = sandbox_default(Some(SandboxKind::StrandsBox));
    assert!(!sandbox_group(&defaults, None, std::iter::empty()).container_note);
    defaults.isolation.default = Isolation::Container;
    assert!(sandbox_group(&defaults, None, std::iter::empty()).container_note);
    defaults.isolation.sandbox.default = None;
    assert!(!sandbox_group(&defaults, None, std::iter::empty()).container_note);
}

#[test]
fn the_group_holds_the_stored_choices_and_a_line_per_tool() {
    let mut defaults = sandbox_default(None);
    defaults.isolation.sandbox.strands_box.policy = BoxPolicy::Locked;
    defaults.isolation.sandbox.strands_box.tools = vec!["git".into(), "octo-make".into()];
    let boxed = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        }),
        ..agent("Mercury")
    };
    let status = with_tools(vec![]);
    let group = sandbox_group(&defaults, Some(&status), [&boxed]);
    assert_eq!((group.selected, group.policy), (None, BoxPolicy::Locked));
    let boxes: Vec<(&str, bool, bool)> = group
        .boxes
        .iter()
        .map(|b| (b.name.as_str(), b.checked, b.disabled))
        .collect();
    assert_eq!(
        boxes,
        [
            ("git", true, false),
            ("cargo", false, false),
            ("npm", false, false),
            ("octo-make", true, false)
        ]
    );
    let lines: Vec<(SandboxKind, &str, bool)> = group
        .tools
        .iter()
        .map(|line| (line.kind, line.text.as_str(), line.check))
        .collect();
    assert_eq!(
        lines,
        [
            (
                SandboxKind::StrandsBox,
                "Strands Box has not been checked yet. Press Check.",
                true
            ),
            (
                SandboxKind::DockerSandboxes,
                "Docker Sandboxes is checked only once it is chosen or an agent runs in it.",
                false
            )
        ],
        "an agent in Strands Box wants it alone"
    );
    let chosen = sandbox_group(
        &sandbox_default(Some(SandboxKind::DockerSandboxes)),
        Some(&status),
        std::iter::empty(),
    );
    assert_eq!(chosen.selected, Some(SandboxKind::DockerSandboxes));
    let checks: Vec<bool> = chosen.tools.iter().map(|line| line.check).collect();
    assert_eq!(checks, [false, true], "the default alone is wanted");
    let shown = format!("{group:?} {:?}", group.boxes);
    assert!(
        !shown.contains("octo-make") && !shown.contains("has not been checked"),
        "a tool's name or a line's sentence is printed"
    );
}

#[test]
fn the_tools_offered_and_the_last_one_kept() {
    let seen = |stored: &[&str]| -> Vec<(String, bool, bool)> {
        let stored: Vec<String> = stored.iter().map(|name| (*name).to_owned()).collect();
        tool_boxes(&stored)
            .into_iter()
            .map(|b| (b.name, b.checked, b.disabled))
            .collect()
    };
    let row = |name: &str, checked, disabled| (name.to_owned(), checked, disabled);
    assert_eq!(
        seen(&["git", "make"]),
        [
            row("git", true, false),
            row("cargo", false, false),
            row("npm", false, false),
            row("make", true, false)
        ]
    );
    assert_eq!(
        seen(&["git"])[0],
        row("git", true, true),
        "the last checked box is kept"
    );
    let owned =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
    assert_eq!(toggled_tools(&owned(&["git"]), "cargo"), ["git", "cargo"]);
    assert_eq!(
        toggled_tools(&owned(&["npm"]), "git"),
        ["git", "npm"],
        "in the offered order"
    );
    assert_eq!(toggled_tools(&owned(&["git", "cargo"]), "git"), ["cargo"]);
    assert_eq!(toggled_tools(&owned(&["git"]), "git"), ["git"]);
}

#[test]
fn a_change_replaces_one_member_and_keeps_the_rest() {
    let mut stored = sandbox_default(Some(SandboxKind::DockerSandboxes));
    stored.isolation.sandbox.routes = vec![plain_route("LOG_LEVEL")];
    let none = with_sandbox_change(&stored, &SandboxChange::Default(None));
    assert_eq!(none.isolation.sandbox.default, None);
    assert_eq!(
        serde_json::to_value(&none).unwrap()["isolation"]["sandbox"]["default"],
        serde_json::Value::Null
    );
    assert_eq!(
        none.isolation.sandbox.routes,
        stored.isolation.sandbox.routes
    );
    let locked = with_sandbox_change(&stored, &SandboxChange::Policy(BoxPolicy::Locked));
    assert_eq!(
        locked.isolation.sandbox.strands_box.policy,
        BoxPolicy::Locked
    );
    assert_eq!(
        locked.isolation.sandbox.default,
        Some(SandboxKind::DockerSandboxes)
    );
    let tools = with_sandbox_change(&stored, &SandboxChange::Tools(vec!["npm".into()]));
    assert_eq!(tools.isolation.sandbox.strands_box.tools, ["npm"]);
    assert!(!format!("{:?}", SandboxChange::Tools(vec!["npm".into()])).contains("npm"));
}

#[test]
fn the_install_pages_are_the_manifests() {
    let box_toml = include_str!("../../server/src/plugins/embedded/strands-box.toml");
    let sbx_toml = include_str!("../../server/src/plugins/embedded/docker-sandboxes.toml");
    assert!(box_toml.contains(&format!(
        "install_url = \"{}\"",
        install_url(SandboxKind::StrandsBox)
    )));
    assert!(sbx_toml.contains(&format!(
        "install_url = \"{}\"",
        install_url(SandboxKind::DockerSandboxes)
    )));
}

#[test]
fn the_texts() {
    assert_eq!(SANDBOX_HELP, "A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.");
    assert_eq!(CONTAINER_NOTE, "This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.");
    assert_eq!(DOCKER_NOTE, "The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.");
    assert_eq!(
        policy_help(BoxPolicy::Open),
        "Runs any command and reaches any host on the internet."
    );
    assert_eq!(policy_help(BoxPolicy::Scoped), "Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.");
    assert_eq!(policy_help(BoxPolicy::Locked), "Reads the project and changes nothing; runs no command, not even git. For agents that review or report.");
    assert_eq!(records_text(SandboxKind::StrandsBox), "Strands Box recorded the commands the agent ran, the files those commands touched, the hosts it reached and its MCP tool calls. It does not record the agent's own file reads and edits. Its record is a plain file on this computer, not tamper-proof.");
    assert_eq!(records_text(SandboxKind::DockerSandboxes), "Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.");
    assert_eq!(
        [
            SANDBOX_CAPTION,
            NO_SANDBOX_LABEL,
            POLICY_CAPTION,
            TOOLS_CAPTION,
            INSTALL_PAGE_LABEL
        ],
        ["Sandbox", "None", "Policy", "Tools", "Install page"]
    );
    assert_eq!(BOX_TOOLS, ["git", "cargo", "npm"]);
    assert_eq!(
        [BoxPolicy::Open, BoxPolicy::Scoped, BoxPolicy::Locked].map(policy_label),
        ["Open", "Scoped", "Locked"]
    );
}

#[test]
fn the_secrets_list_s_texts() {
    assert_eq!(
        [SECRETS_CAPTION, EDIT_ROUTE_LABEL, WAY_IN_CAPTION],
        ["Secrets for sandboxed agents", "Edit route", "Way in"]
    );
    assert_eq!(
        [
            WAY_SIGN_IN,
            WAY_NOT_CARRIED,
            WAY_GIVEN,
            WAY_HELD_BACK,
            SENT_TO_HOSTS_LABEL
        ],
        [
            "Sign-in, through the tool",
            "Not given to a sandboxed agent",
            "Given as it is",
            "Held back",
            "Sent to hosts"
        ]
    );
    assert_eq!(
        [WayChoice::HeldBack, WayChoice::Sent, WayChoice::Given].map(way_label),
        ["Held back", "Sent to hosts", "Given as it is"]
    );
    assert_eq!(
        [HOSTS_CAPTION, HEADER_CAPTION, HEADER_NAME_CAPTION],
        ["Hosts", "Header", "Header name"]
    );
    assert_eq!(
        HOSTS_HELP,
        "Host names such as api.example.com, separated by commas."
    );
    assert_eq!(
        [
            HeaderChoice::Bearer,
            HeaderChoice::Token,
            HeaderChoice::BasicAuth,
            HeaderChoice::Named
        ]
        .map(header_label),
        ["Bearer", "Token", "Basic auth", "Named header"]
    );
    assert_eq!(NOT_TRIED_KEY_TEXT, "Not yet tried with a real key.");
    assert_eq!(
        NOT_TRIED_HOST_TEXT,
        "Not yet tried with a real host in Docker Sandboxes."
    );
    assert_eq!(PLAIN_NOTE, "The agent can read this value.");
    assert_eq!(KEY_WINS_NOTE, "ANTHROPIC_API_KEY is given instead.");
}

#[test]
fn each_variable_s_way_in() {
    let names: Vec<AgentVariable> = [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "GEMINI_API_KEY",
        "GH_TOKEN",
        "LOG_LEVEL",
        "NPM_TOKEN",
    ]
    .into_iter()
    .map(|name| variable(name, env(name)))
    .collect();
    let routes = [
        inject(
            "GH_TOKEN",
            &["api.github.com", "uploads.github.com"],
            RouteHeader::Bearer,
        ),
        plain_route("LOG_LEVEL"),
    ];
    let ways = secret_ways(&names, &routes, &agents_rows_naming(&["GEMINI_API_KEY"]));
    let seen: Vec<(&str, &str, Option<&str>, bool)> = ways
        .iter()
        .map(|w| (w.name.as_str(), w.way.as_str(), w.note, w.editable))
        .collect();
    assert_eq!(
        seen,
        [
            (
                "ANTHROPIC_API_KEY",
                "Sign-in, through the tool",
                Some(NOT_TRIED_KEY_TEXT),
                false
            ),
            (
                "CLAUDE_CODE_OAUTH_TOKEN",
                "Not given to a sandboxed agent",
                Some(KEY_WINS_NOTE),
                false
            ),
            (
                "ANTHROPIC_BASE_URL",
                "Not given to a sandboxed agent",
                None,
                false
            ),
            (
                "GEMINI_API_KEY",
                "Not given to a sandboxed agent",
                None,
                false
            ),
            (
                "GH_TOKEN",
                "Sent to api.github.com, uploads.github.com",
                Some(NOT_TRIED_HOST_TEXT),
                true
            ),
            ("LOG_LEVEL", "Given as it is", Some(PLAIN_NOTE), true),
            ("NPM_TOKEN", "Held back", None, true),
        ]
    );
    assert!(!format!("{:?}", ways[4]).contains("GH_TOKEN"));
    // Without the key, the token is Strands Box's sign-in.
    let token = [variable(
        "CLAUDE_CODE_OAUTH_TOKEN",
        env("CLAUDE_CODE_OAUTH_TOKEN"),
    )];
    let ways = secret_ways(&token, &[], &SignInNames::default());
    assert_eq!(
        (ways[0].way.as_str(), ways[0].note),
        (
            "Sign-in, through Strands Box only",
            Some(NOT_TRIED_KEY_TEXT)
        )
    );
    assert_eq!(KEY_WINS_NOTE, "ANTHROPIC_API_KEY is given instead.");
    assert_eq!(
        HEADER_CHOICES,
        [
            HeaderChoice::Bearer,
            HeaderChoice::Token,
            HeaderChoice::Named
        ]
    );
}

/// The sign-ins overview with Claude Code's agents row naming the key and
/// agy's naming `names`.
fn agents_rows(names: &[&str]) -> SignInsOverview {
    let agy = SignIn {
        id: "agents:agy".into(),
        program: Some(AgentProgram::Agy),
        name: "agy".into(),
        ..claude_row(SignInChoice::Secrets, names)
    };
    SignInsOverview {
        interval_mins: None,
        sign_ins: vec![
            claude_row(SignInChoice::Secrets, &["ANTHROPIC_API_KEY"]),
            agy,
        ],
    }
}

/// What the agents rows naming `names` say, with no programs status.
fn agents_rows_naming(names: &[&str]) -> SignInNames {
    SignInNames::new(None, Some(&agents_rows(names)))
}

/// An older daemon's status lists no rule: the agents rows of programs
/// other than Claude Code still say which names are a sign-in.
#[test]
fn with_an_older_status_the_other_programs_sign_ins_come_from_their_agents_rows() {
    let older = with_agy_rule(&[], None);
    let names = SignInNames::new(Some(&older), Some(&agents_rows(&["SA_OCTO_AGENT_KEY"])));
    assert!(names.owns("SA_OCTO_AGENT_KEY"));
    assert!(
        !names.owns("ANTHROPIC_API_KEY"),
        "Claude Code's row is not another's"
    );
    assert!(!names.owns("NPM_TOKEN"));
    let none = SignInNames::new(Some(&older), None);
    assert!(!none.owns("SA_OCTO_AGENT_KEY"));
    assert!(!SignInNames::default().owns("SA_OCTO_AGENT_KEY"));
}

/// The status's rules own a loaded program's variables and folder though no
/// agents row names them, and both the ways and the unplaced lines go by
/// them.
#[test]
fn a_loaded_program_s_declared_sign_ins_are_owned_by_the_status_s_rules() {
    let status = with_agy_rule(&["SA_OCTO_AGENT_KEY"], Some("SA_OCTO_AGENT_HOME"));
    let sign_ins = SignInNames::new(Some(&status), None);
    let names: Vec<AgentVariable> = ["SA_OCTO_AGENT_KEY", "SA_OCTO_AGENT_HOME", "NPM_TOKEN"]
        .into_iter()
        .map(|name| variable(name, env(name)))
        .collect();
    // Basic auth is a header neither tool can place: a route on a name the
    // rules own would be unplaced if the name were routed at all.
    let routes = [
        inject(
            "SA_OCTO_AGENT_KEY",
            &["octo.example.com"],
            RouteHeader::BasicAuth,
        ),
        inject(
            "SA_OCTO_AGENT_HOME",
            &["octo.example.com"],
            RouteHeader::BasicAuth,
        ),
    ];
    let ways = secret_ways(&names, &routes, &sign_ins);
    let ways: Vec<(&str, bool)> = ways
        .iter()
        .map(|way| (way.way.as_str(), way.editable))
        .collect();
    assert_eq!(
        ways,
        [
            (WAY_NOT_CARRIED, false),
            (WAY_NOT_CARRIED, false),
            (WAY_HELD_BACK, true)
        ]
    );
    assert!(unplaced_lines(&names, &routes, &sign_ins).is_empty());
    assert!(
        !unplaced_lines(&names, &routes, &SignInNames::default()).is_empty(),
        "the same routes on names no rule owns are unplaced"
    );
}

/// The names are the owner's: the `Debug` counts the programs with a rule
/// and the names the agents rows give, and prints none of them.
#[test]
fn the_sign_in_names_debug_counts_and_names_none() {
    let status = with_agy_rule(&["SA_OCTO_AGENT_KEY"], Some("SA_OCTO_AGENT_HOME"));
    let names = SignInNames::new(Some(&status), Some(&agents_rows(&["SA_OCTO_ROW_KEY"])));
    let shown = format!("{names:?}");
    for name in ["SA_OCTO_AGENT_KEY", "SA_OCTO_AGENT_HOME", "SA_OCTO_ROW_KEY"] {
        assert!(!shown.contains(name), "the Debug prints a name");
    }
    assert_eq!(shown, "SignInNames { rules: 1, named: 1, .. }");
}

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A status whose rows share a name, which no daemon sends, gives no rules,
/// and one line of the log says so without the name.
#[test]
fn a_status_whose_rules_share_a_name_gives_none_and_says_so_without_it() {
    let mut status = with_agy_rule(&["SA_OCTO_SHARED_KEY"], None);
    let mut twin = status.programs[0].clone();
    twin.program = AgentProgram::Codex;
    status.programs.push(twin);
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let names =
        tracing::subscriber::with_default(subscriber, || SignInNames::new(Some(&status), None));
    assert!(!names.owns("SA_OCTO_SHARED_KEY"), "no rule is kept");
    let log = captured.text();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1, "one line says the rules were left out");
    assert!(lines[0].contains("DEBUG"), "at debug");
    assert!(
        !log.contains("SA_OCTO_SHARED_KEY"),
        "the line names a variable"
    );
}

#[test]
fn the_unplaced_lines_are_each_tool_s_sentences_for_what_is_stored() {
    // LANG, which both tools set: `[agent_env]` refuses PATH and HOME.
    let names: Vec<AgentVariable> = ["NPM_TOKEN", "LANG", "GH_TOKEN", "ANTHROPIC_API_KEY"]
        .into_iter()
        .map(|name| variable(name, env(name)))
        .collect();
    let routes = [
        inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::Token),
        plain_route("LANG"),
        inject("GH_TOKEN", &["api.github.com"], RouteHeader::Bearer),
    ];
    assert_eq!(unplaced_lines(&names, &routes, &SignInNames::default()), [
        "Strands Box cannot place the header of NPM_TOKEN: change each route's header to bearer or a named header.",
        "Strands Box sets LANG itself, so a route of that name is not given: rename the variable.",
        "Docker Sandboxes sets LANG itself, so a route of that name is not given: rename the variable.",
    ]);
}

#[test]
fn the_editor_s_form_and_the_route_it_saves() {
    let form = RouteForm {
        way: WayChoice::Sent,
        hosts: " api.example.com, ,uploads.example.com ".into(),
        header: HeaderChoice::Named,
        header_name: " X-Octo-Token ".into(),
    };
    assert_eq!(
        route_of("OCTO_TOKEN", &form),
        Some(SecretRoute {
            variable: "OCTO_TOKEN".into(),
            kind: RouteKind::Inject,
            hosts: vec!["api.example.com".into(), "uploads.example.com".into()],
            header: Some(RouteHeader::Name("X-Octo-Token".into())),
        })
    );
    assert_eq!(
        route_of(
            "OCTO_TOKEN",
            &RouteForm {
                way: WayChoice::Given,
                ..form.clone()
            }
        ),
        Some(plain_route("OCTO_TOKEN"))
    );
    assert_eq!(
        route_of(
            "OCTO_TOKEN",
            &RouteForm {
                way: WayChoice::HeldBack,
                ..form.clone()
            }
        ),
        None
    );
    let back = route_form(route_of("OCTO_TOKEN", &form).as_ref());
    assert_eq!(
        (
            back.way,
            back.header,
            back.hosts.as_str(),
            back.header_name.as_str()
        ),
        (
            WayChoice::Sent,
            HeaderChoice::Named,
            "api.example.com, uploads.example.com",
            "X-Octo-Token"
        )
    );
    let held = route_form(None);
    assert_eq!(
        (held.way, held.header, held.hosts.as_str()),
        (WayChoice::HeldBack, HeaderChoice::Bearer, "")
    );
    let shown = format!("{form:?}");
    assert!(
        !shown.contains("api.example.com") && !shown.contains("X-Octo"),
        "{shown}"
    );
}

#[test]
fn a_route_change_replaces_its_variable_s_route_only() {
    let mut stored = sandbox_default(Some(SandboxKind::StrandsBox));
    stored.isolation.sandbox.routes = vec![plain_route("LOG_LEVEL"), plain_route("NPM_TOKEN")];
    let npm = inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::Bearer);
    let replaced = with_sandbox_change(
        &stored,
        &SandboxChange::Route {
            variable: "NPM_TOKEN".into(),
            route: Some(npm.clone()),
        },
    );
    assert_eq!(
        replaced.isolation.sandbox.routes,
        [plain_route("LOG_LEVEL"), npm.clone()]
    );
    let added = with_sandbox_change(
        &stored,
        &SandboxChange::Route {
            variable: "GH_TOKEN".into(),
            route: Some(plain_route("GH_TOKEN")),
        },
    );
    assert_eq!(
        added.isolation.sandbox.routes,
        [
            plain_route("LOG_LEVEL"),
            plain_route("NPM_TOKEN"),
            plain_route("GH_TOKEN")
        ]
    );
    let removed = with_sandbox_change(
        &stored,
        &SandboxChange::Route {
            variable: "LOG_LEVEL".into(),
            route: None,
        },
    );
    assert_eq!(removed.isolation.sandbox.routes, [plain_route("NPM_TOKEN")]);
    assert_eq!(
        removed.isolation.sandbox.default,
        Some(SandboxKind::StrandsBox)
    );
    let shown = format!(
        "{:?}",
        SandboxChange::Route {
            variable: "NPM_TOKEN".into(),
            route: Some(npm)
        }
    );
    assert!(
        !shown.contains("NPM_TOKEN") && !shown.contains("registry"),
        "{shown}"
    );
}
