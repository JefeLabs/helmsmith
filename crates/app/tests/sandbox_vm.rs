//! Settings' Sandbox part's texts, marks and choices, as pure functions.

mod common;

use common::sandboxes::{plain_route, sandbox_default, tool_status, with_tools};
use common::ui::agent;
use smithagents_app::isolation_vm::EngineMark;
use smithagents_app::sandbox_vm::*;
use smithagents_core::agent::{Agent, Isolation};
use smithagents_core::sandbox::{
    not_installed, AgentSandbox, BoxPolicy, SandboxKind, SandboxState, NOT_SIGNED_IN,
};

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
