//! How each variable of an agent's environment reaches a sandboxed agent:
//! as its sign-in, through an inject route, as it is, or not at all. Names
//! only: a value never passes through here.

use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::sandbox::{
    unplaced_reason, RouteHeader, RouteKind, SandboxKind, SecretRoute, UnplacedRoute,
};
pub use helmsmith_protocol::sandbox::{BOX_ENV_ALLOWLIST, SBX_ENV_ALLOWLIST, SBX_LINUX_ENV};
use helmsmith_protocol::secrets::SignInRules;

/// Whether `name` is one box sets itself; see [`SandboxKind::sets_itself`].
pub fn box_sets_itself(name: &str) -> bool {
    SandboxKind::StrandsBox.sets_itself(name)
}

/// Whether `name` is one sbx's client needs or sets itself; see
/// [`SandboxKind::sets_itself`].
pub fn sbx_sets_itself(name: &str) -> bool {
    SandboxKind::DockerSandboxes.sets_itself(name)
}

/// The sign-in variables of the program that the tool `kind` carries into a
/// sandbox; see [`SandboxKind::carried_sign_in`].
pub fn carried_sign_in(kind: SandboxKind) -> &'static [&'static str] {
    kind.carried_sign_in()
}

/// Each variable of an agent's environment and the way it reaches the sandbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteTable {
    /// The program's own sign-in variables the environment holds and the tool
    /// carries ([`carried_sign_in`]): the tool's model route. When the key is
    /// there it is the only one.
    pub sign_in: Vec<String>,
    /// The program's own sign-in variables the environment holds and the tool
    /// does not carry. Sorted by name; never passed, never held back.
    pub uncarried: Vec<String>,
    /// Variables a proxy adds to requests to named hosts.
    pub inject: Vec<InjectRoute>,
    /// Variables that reach the sandbox as they are.
    pub plain: Vec<String>,
    /// Not given, and shown so the person can give each a route. Sorted by name.
    pub held_back: Vec<String>,
    /// Names the tool cannot place, with a route or with none, each with its
    /// reason: given to nothing, and not held back (a route on such a name
    /// would be unplaced too, so asking for one would be untrue). Sorted by
    /// name.
    pub unplaced: Vec<UnplacedRoute>,
}

/// One inject route of an agent's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectRoute {
    pub variable: String,
    pub hosts: Vec<String>,
    pub header: RouteHeader,
}

/// How each of `names` (an agent's resolved environment, `AgentEnv::names`) reaches an agent of
/// `program` sandboxed by `kind`.
///
/// For each name: one of `program`'s sign-in variables is `sign_in` when the
/// tool carries it ([`carried_sign_in`]) and `uncarried` when it does not; a
/// sign-in variable or folder of another program, and `program`'s own
/// folder, are left out (they never reach this program, and no route could
/// pass them); for Strands Box, a name that box sets itself, or an inject
/// route whose header box cannot write (`token`, `basic_auth`), is
/// `unplaced`, and any other inject route is `inject`; for Docker Sandboxes,
/// a name that sbx's client needs ([`sbx_sets_itself`]), or an inject route
/// with the `basic_auth` header, is `unplaced`, and any other inject route is
/// `inject`. A name the tool sets itself is `unplaced` with a route or with
/// none, never `held_back`: a route on it would be unplaced too, so asking for
/// one would be untrue. A name with a plain route is `plain`; any other is
/// `held_back`. A route whose variable is not in `names` is passed over.
pub fn route_table<'a>(
    kind: SandboxKind,
    program: AgentProgram,
    names: impl IntoIterator<Item = &'a str>,
    rules: &SignInRules,
    routes: &[SecretRoute],
) -> RouteTable {
    let own_variables = rules.rule(program).map(|rule| rule.variables.as_slice());
    let mut table = RouteTable::default();
    for name in names {
        match rules.program_of(name) {
            Some(owner) if owner == program => {
                if own_variables.is_some_and(|own| own.iter().any(|variable| variable == name)) {
                    carry_or_not(kind, name, &mut table);
                }
            }
            Some(_) => {}
            None => place(kind, name, routes, &mut table),
        }
    }
    // The key is the sign-in when both are there.
    if table.sign_in.iter().any(|name| name == "ANTHROPIC_API_KEY") {
        table.sign_in = vec!["ANTHROPIC_API_KEY".to_owned()];
    }
    table.uncarried.sort();
    table.uncarried.dedup();
    table.held_back.sort();
    table.held_back.dedup();
    table.unplaced.sort_by(|a, b| a.variable.cmp(&b.variable));
    table.unplaced.dedup_by(|a, b| a.variable == b.variable);
    table
}

/// Puts one of the program's own sign-in variables where the tool's carrying
/// says: the sign-in, or the variables it does not carry. The carried list is
/// Claude Code's, the only program a sandbox runs today; another program's
/// sign-in variables would all land in `uncarried` until the list is made per
/// program.
fn carry_or_not(kind: SandboxKind, name: &str, table: &mut RouteTable) {
    if carried_sign_in(kind).contains(&name) {
        table.sign_in.push(name.to_owned());
    } else {
        table.uncarried.push(name.to_owned());
    }
}

/// Puts `name`, which no program's sign-in owns, where its route says. A name
/// the tool cannot place ([`unplaced_reason`]) is `unplaced`, routed or not.
fn place(kind: SandboxKind, name: &str, routes: &[SecretRoute], table: &mut RouteTable) {
    let route = routes.iter().find(|route| route.variable == name);
    if let Some(reason) = unplaced_reason(kind, name, route) {
        table.unplaced.push(UnplacedRoute {
            variable: name.to_owned(),
            reason,
        });
        return;
    }
    match route {
        Some(SecretRoute {
            kind: RouteKind::Inject,
            hosts,
            header: Some(header),
            ..
        }) => table.inject.push(InjectRoute {
            variable: name.to_owned(),
            hosts: hosts.clone(),
            header: header.clone(),
        }),
        Some(SecretRoute {
            kind: RouteKind::Plain,
            ..
        }) => table.plain.push(name.to_owned()),
        _ => table.held_back.push(name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_protocol::sandbox::Unplaced;
    use helmsmith_protocol::secrets::{ProgramSignIn, CLAUDE_CODE_SIGN_IN};

    fn rules() -> SignInRules {
        SignInRules::new(vec![
            ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN),
            ProgramSignIn {
                program: AgentProgram::Codex,
                variables: vec!["OPENAI_API_KEY".into()],
                folder: None,
            },
        ])
        .unwrap_or_else(|name| panic!("two rules share {name}"))
    }

    fn routes() -> Vec<SecretRoute> {
        vec![
            SecretRoute {
                variable: "GH_TOKEN".into(),
                kind: RouteKind::Inject,
                hosts: vec!["api.github.com".into()],
                header: Some(RouteHeader::Bearer),
            },
            SecretRoute {
                variable: "TOKEN_ROUTED".into(),
                kind: RouteKind::Inject,
                hosts: vec!["git.example.com".into()],
                header: Some(RouteHeader::Token),
            },
            SecretRoute {
                variable: "LOG_LEVEL".into(),
                kind: RouteKind::Plain,
                hosts: vec![],
                header: None,
            },
            SecretRoute {
                variable: "ABSENT".into(),
                kind: RouteKind::Plain,
                hosts: vec![],
                header: None,
            },
        ]
    }

    const NAMES: [&str; 7] = [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "GH_TOKEN",
        "LOG_LEVEL",
        "NPM_TOKEN",
        "OPENAI_API_KEY",
        "TOKEN_ROUTED",
    ];

    #[test]
    fn the_four_outcomes_for_strands_box() {
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            NAMES,
            &rules(),
            &routes(),
        );
        assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
        assert_eq!(
            t.inject,
            [InjectRoute {
                variable: "GH_TOKEN".into(),
                hosts: vec!["api.github.com".into()],
                header: RouteHeader::Bearer
            }]
        );
        assert_eq!(t.plain, ["LOG_LEVEL"]);
        assert_eq!(t.held_back, ["NPM_TOKEN"]); // OPENAI_API_KEY is Codex's, CLAUDE_CONFIG_DIR the folder: not listed
        assert_eq!(
            t.unplaced,
            [UnplacedRoute {
                variable: "TOKEN_ROUTED".into(),
                reason: Unplaced::Header
            }]
        );
    }

    #[test]
    fn docker_sandboxes_injects_bearer_token_and_named_routes_and_leaves_basic_auth_unplaced() {
        let mut routes = routes();
        routes.push(SecretRoute {
            variable: "BASIC_ROUTED".into(),
            kind: RouteKind::Inject,
            hosts: vec!["git.example.com".into()],
            header: Some(RouteHeader::BasicAuth),
        });
        routes.push(SecretRoute {
            variable: "NAMED_ROUTED".into(),
            kind: RouteKind::Inject,
            hosts: vec!["api.example.com".into()],
            header: Some(RouteHeader::Name("X-Api-Key".into())),
        });
        let names = [
            "GH_TOKEN",
            "TOKEN_ROUTED",
            "BASIC_ROUTED",
            "NAMED_ROUTED",
            "NPM_TOKEN",
        ];
        let t = route_table(
            SandboxKind::DockerSandboxes,
            AgentProgram::ClaudeCode,
            names,
            &rules(),
            &routes,
        );
        let injected: Vec<_> = t.inject.iter().map(|r| r.variable.as_str()).collect();
        assert_eq!(injected, ["GH_TOKEN", "TOKEN_ROUTED", "NAMED_ROUTED"]);
        assert_eq!(
            t.unplaced,
            [UnplacedRoute {
                variable: "BASIC_ROUTED".into(),
                reason: Unplaced::Header
            }]
        );
        assert!(!t.held_back.contains(&"GH_TOKEN".to_owned()));
        assert_eq!(t.held_back, ["NPM_TOKEN"]);
    }

    #[test]
    fn a_route_on_a_name_sbx_needs_is_unplaced() {
        for name in [
            "HOME",
            "PATH",
            "SSH_AUTH_SOCK",
            "SBX_NO_TELEMETRY",
            "DOCKER_HOST",
            "XDG_RUNTIME_DIR",
        ] {
            assert!(sbx_sets_itself(name), "{name}");
            let routes = [SecretRoute {
                variable: name.into(),
                kind: RouteKind::Plain,
                hosts: vec![],
                header: None,
            }];
            let t = route_table(
                SandboxKind::DockerSandboxes,
                AgentProgram::ClaudeCode,
                [name],
                &rules(),
                &routes,
            );
            assert_eq!(
                t.unplaced,
                [UnplacedRoute {
                    variable: name.to_owned(),
                    reason: Unplaced::ToolsOwnName
                }],
                "{name}"
            );
            assert!(t.plain.is_empty());
        }
        assert!(!sbx_sets_itself("BOX_TELEMETRY"));
    }

    #[test]
    fn a_sandbox_carries_only_its_tool_s_sign_in_and_the_key_first() {
        let names = [
            "ANTHROPIC_API_KEY",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
        ];
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            names,
            &rules(),
            &[],
        );
        assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
        assert_eq!(t.uncarried, ["ANTHROPIC_BASE_URL"]);
        assert!(t.held_back.is_empty());
        let token = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["CLAUDE_CODE_OAUTH_TOKEN"],
            &rules(),
            &[],
        );
        assert_eq!(token.sign_in, ["CLAUDE_CODE_OAUTH_TOKEN"]);
        let docker = route_table(
            SandboxKind::DockerSandboxes,
            AgentProgram::ClaudeCode,
            ["CLAUDE_CODE_OAUTH_TOKEN"],
            &rules(),
            &[],
        );
        assert!(docker.sign_in.is_empty());
        assert_eq!(docker.uncarried, ["CLAUDE_CODE_OAUTH_TOKEN"]);
    }

    #[test]
    fn a_route_on_a_name_box_sets_itself_is_unplaced() {
        let own = vec![
            SecretRoute {
                variable: "BOX_TELEMETRY".into(),
                kind: RouteKind::Plain,
                hosts: vec![],
                header: None,
            },
            SecretRoute {
                variable: "CARGO_HOME".into(),
                kind: RouteKind::Inject,
                hosts: vec!["api.example.com".into()],
                header: Some(RouteHeader::Bearer),
            },
        ];
        let names = ["ANTHROPIC_API_KEY", "BOX_TELEMETRY", "CARGO_HOME"];
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            names,
            &rules(),
            &own,
        );
        assert!(
            t.plain.is_empty() && t.inject.is_empty() && t.held_back.is_empty(),
            "{t:?}"
        );
        assert_eq!(
            t.unplaced,
            [
                UnplacedRoute {
                    variable: "BOX_TELEMETRY".into(),
                    reason: Unplaced::ToolsOwnName
                },
                UnplacedRoute {
                    variable: "CARGO_HOME".into(),
                    reason: Unplaced::ToolsOwnName
                }
            ]
        );
        for name in [
            "BOX_HOME",
            "BOX_ANYTHING",
            "HOME",
            "PATH",
            "USER",
            "LOGNAME",
            "TMPDIR",
            "LANG",
            "HOMEBREW_PREFIX",
            "DO_NOT_TRACK",
            "NO_COLOR",
            "RUSTUP_HOME",
            "CARGO_HOME",
        ] {
            assert!(box_sets_itself(name), "{name}");
        }
        assert!(
            !box_sets_itself("LOG_LEVEL")
                && !box_sets_itself("BOXED")
                && !box_sets_itself("GH_TOKEN")
        );
        // Docker Sandboxes' arm is unchanged: its plain route passes.
        let docker = route_table(
            SandboxKind::DockerSandboxes,
            AgentProgram::ClaudeCode,
            names,
            &rules(),
            &own,
        );
        assert_eq!(docker.plain, ["BOX_TELEMETRY"]);
        assert!(docker.unplaced.is_empty());
    }

    #[test]
    fn a_route_on_a_name_box_sets_itself_is_its_own_name_before_its_header() {
        // The name is checked before the header: a `token` route on one of
        // box's names says so, not that the header cannot be written.
        let own = vec![SecretRoute {
            variable: "BOX_HOME".into(),
            kind: RouteKind::Inject,
            hosts: vec!["api.example.com".into()],
            header: Some(RouteHeader::Token),
        }];
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["BOX_HOME"],
            &rules(),
            &own,
        );
        assert_eq!(
            t.unplaced,
            [UnplacedRoute {
                variable: "BOX_HOME".into(),
                reason: Unplaced::ToolsOwnName
            }]
        );
    }

    #[test]
    fn no_sign_in_variable_leaves_sign_in_empty() {
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["CLAUDE_CONFIG_DIR"],
            &rules(),
            &[],
        );
        assert!(t.sign_in.is_empty());
        assert!(
            t.held_back.is_empty(),
            "the folder is never listed: no route could pass it"
        );
    }

    #[test]
    fn the_held_back_names_are_sorted_and_a_route_is_not_a_sign_in() {
        // A route on a sign-in variable never passes it: the sign-in wins.
        let on_sign_in = vec![SecretRoute {
            variable: "ANTHROPIC_API_KEY".into(),
            kind: RouteKind::Plain,
            hosts: vec![],
            header: None,
        }];
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["ZED", "ANTHROPIC_API_KEY", "ALPHA"],
            &rules(),
            &on_sign_in,
        );
        assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
        assert!(t.plain.is_empty());
        assert_eq!(t.held_back, ["ALPHA", "ZED"]);
    }

    #[test]
    fn a_name_the_tool_sets_itself_is_unplaced_with_or_without_a_route() {
        let routes = [SecretRoute {
            variable: "CARGO_HOME".into(),
            kind: RouteKind::Plain,
            hosts: vec![],
            header: None,
        }];
        let table = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["BOX_HOME", "CARGO_HOME", "NPM_TOKEN"],
            &rules(),
            &routes,
        );
        assert_eq!(table.held_back, ["NPM_TOKEN"]);
        assert_eq!(
            table.unplaced,
            [
                UnplacedRoute {
                    variable: "BOX_HOME".into(),
                    reason: Unplaced::ToolsOwnName
                },
                UnplacedRoute {
                    variable: "CARGO_HOME".into(),
                    reason: Unplaced::ToolsOwnName
                },
            ]
        );
        let table = route_table(
            SandboxKind::DockerSandboxes,
            AgentProgram::ClaudeCode,
            ["DOCKER_HOST"],
            &rules(),
            &[],
        );
        assert!(table.held_back.is_empty());
        assert_eq!(table.unplaced[0].reason, Unplaced::ToolsOwnName);
    }
}
