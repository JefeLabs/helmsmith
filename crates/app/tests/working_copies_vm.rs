//! What the app says and sends of an agent's working copies of several repositories: whether a
//! new agent gets a working copy of each repository, read as the daemon reads it, and the line
//! New agent's chooser ends with.

use smithagents_app::working_copies_vm::{gets_a_set, new_agents_get_a_set, NEW_AGENTS_GET_A_SET};
use smithagents_core::agent::Isolation;
use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::sandbox::{SandboxChoice, SandboxKind, SandboxSettings};

/// Defaults whose isolation is `isolation` and whose sandbox is `sandbox`.
fn defaults(isolation: Isolation, sandbox: Option<SandboxKind>) -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: isolation,
            sandbox: SandboxSettings {
                default: sandbox,
                ..SandboxSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

#[test]
fn gets_a_set_follows_the_isolation_and_the_sandbox_chosen_else_the_defaults() {
    let worktree = defaults(Isolation::Worktree, None);
    let folder = defaults(Isolation::Folder, None);
    let container = defaults(Isolation::Container, None);
    let boxed = defaults(Isolation::Worktree, Some(SandboxKind::StrandsBox));
    let docker = defaults(Isolation::Worktree, Some(SandboxKind::DockerSandboxes));
    assert!(gets_a_set(None, None, true, Some(&worktree)));
    assert!(
        gets_a_set(None, None, true, Some(&folder)),
        "a stored folder reads as a worktree"
    );
    assert!(!gets_a_set(None, None, true, Some(&container)));
    assert!(
        gets_a_set(Some(Isolation::Worktree), None, true, Some(&container)),
        "the worktree entry"
    );
    assert!(
        !gets_a_set(Some(Isolation::Folder), None, true, Some(&worktree)),
        "a folder chosen: the daemon refuses it"
    );
    assert!(!gets_a_set(None, None, true, Some(&boxed)));
    assert!(!gets_a_set(None, None, true, Some(&docker)));
    assert!(gets_a_set(
        None,
        Some(SandboxChoice::None),
        true,
        Some(&docker)
    ));
    assert!(!gets_a_set(
        None,
        Some(SandboxChoice::StrandsBox),
        true,
        Some(&worktree)
    ));
    assert!(
        !gets_a_set(None, None, false, Some(&worktree)),
        "a plain repository"
    );
    assert!(
        !gets_a_set(
            Some(Isolation::Worktree),
            Some(SandboxChoice::None),
            true,
            None
        ),
        "no defaults loaded"
    );
}

#[test]
fn new_agents_get_a_set_under_a_worktree_default_with_no_sandbox() {
    assert!(new_agents_get_a_set(Some(&defaults(
        Isolation::Worktree,
        None
    ))));
    assert!(new_agents_get_a_set(Some(&defaults(
        Isolation::Folder,
        None
    ))));
    assert!(!new_agents_get_a_set(Some(&defaults(
        Isolation::Container,
        None
    ))));
    assert!(!new_agents_get_a_set(Some(&defaults(
        Isolation::Worktree,
        Some(SandboxKind::DockerSandboxes)
    ))));
    assert!(!new_agents_get_a_set(None));
    assert_eq!(
        NEW_AGENTS_GET_A_SET,
        "New agents get a working copy of every repository with source control on this runtime."
    );
}
