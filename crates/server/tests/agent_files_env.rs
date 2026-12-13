//! The agent's folder listed while the daemon's own environment holds a setting of git's. It
//! changes this test process's environment, so it is a test binary of its own: no other test
//! runs beside it, and neither its git nor the daemon's sees the change by chance.
mod common;

use common::agent_files::{files, names, write, World};

/// Removes a variable of the test process's when dropped, also when an assertion fails first.
struct Unset(&'static str);

impl Drop for Unset {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[tokio::test]
async fn a_pathspec_setting_the_daemon_inherits_does_not_stop_a_listing() {
    let w = World::new().await;
    let dir = w.folder("work");
    write(&dir, ".gitignore", "*.log\n");
    write(&dir, "keep.rs", "");
    write(&dir, "a.log", "");
    w.commit_all(&dir);
    let agent = w.agent(&dir, true).await;

    // Each one alone makes `check-ignore` refuse to run.
    for name in [
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
    ] {
        std::env::set_var(name, "1");
        let _unset = Unset(name);
        let (status, root) = w.get(&files(agent.id, "")).await;
        assert_eq!(status, 200, "{name}: {root}");
        assert_eq!(names(&root), [".gitignore", "keep.rs"], "{name}");
    }
}
