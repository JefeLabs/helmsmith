//! What the tests of working copies share: the daemon's git, kept from the system's and the
//! user's configuration for the whole test binary.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use smithagents_server::git;

/// Makes the daemon's git, for this whole test binary, a wrapper that keeps git from the
/// system's and the user's configuration. Called first, outside any `with_git_program`.
///
/// The wrapper is written once per binary in cargo's own scratch folder, with an empty home
/// of its own, and exports what `common::agent_files::World`'s stand-in exports before it
/// runs the real git: so neither configuration reaches a command the daemon runs, in any of
/// its tasks. The daemon's git is set once for the process; when something set it first,
/// every call panics.
pub fn daemon_git() {
    static WRAPPER: OnceLock<PathBuf> = OnceLock::new();
    let wrapper = WRAPPER.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("daemon-git-{}", env!("CARGO_CRATE_NAME")));
        std::fs::create_dir_all(dir.join("home/.config"))
            .unwrap_or_else(|e| panic!("could not make the daemon git's folder: {e}"));
        let real = git::programs_to_test()
            .into_iter()
            .next()
            .map(|(program, _)| program)
            .unwrap_or_else(|| panic!("no git to test with"));
        let home = dir.join("home");
        let body = format!(
            "export HOME='{home}' XDG_CONFIG_HOME='{home}/.config' GIT_CONFIG_NOSYSTEM=1 \
             GIT_CONFIG_GLOBAL=/dev/null\nexec '{real}' \"$@\"",
            home = home.display(),
            real = real.display(),
        );
        let wrapper = smithagents_test_support::shell_script(&dir.join("git"), &body);
        git::set_program(wrapper.clone());
        wrapper
    });
    assert!(
        git::program_file().as_deref() == Some(wrapper.as_path()),
        "the daemon's git is not the tests' wrapper: something set it first"
    );
}
