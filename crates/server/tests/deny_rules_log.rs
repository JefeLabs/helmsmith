//! Another working copy's Claude Code settings that cannot be read give no rules, the turn
//! still runs, the person is told in the chat, and the daemon's log holds codes and counts
//! alone. A file of its own, so the binary's one log subscriber sees only this test.

mod common;

use common::logs::logs;
use common::sets::{commit_file, ignore_local_settings, write_file, SetFx};
use smithagents_server::copy_settings::LOCAL_SETTINGS;

#[tokio::test]
async fn a_settings_file_that_cannot_be_read_gives_no_rules_and_the_turn_runs() {
    // The binary's log subscriber is installed before anything of the turn can log.
    let _logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let docs = fx.repo("shop-docs").await;
    let ops = fx.repo("shop-ops").await;
    // shop-docs's rules are read, but one is not well formed: it is left, and said.
    commit_file(
        &docs.path,
        ".claude/settings.json",
        r#"{"permissions":{"deny":["Bash((SECRET-CANARY-3","Bash(ls)"]}}"#,
    );
    commit_file(
        &api.path,
        ".claude/settings.json",
        "not json SECRET-CANARY-1",
    );
    ignore_local_settings(&api.path);
    write_file(
        &api.path.join(LOCAL_SETTINGS),
        br#"{"permissions":{"deny":["Bash(rm*)"]}}"#,
    );
    // shop-ops's local file is a link to a file holding a rule: it is never read.
    ignore_local_settings(&ops.path);
    let elsewhere = fx.tmp.path().join("elsewhere.json");
    write_file(
        &elsewhere,
        br#"{"permissions":{"deny":["Bash(SECRET-CANARY-2)"]}}"#,
    );
    std::fs::create_dir_all(ops.path.join(".claude")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, ops.path.join(LOCAL_SETTINGS)).unwrap();
    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let req = fx.first_turn(agent.id).await;

    assert_eq!(req.copies.deny, ["Bash(rm*)", "Bash(ls)"]);
    assert_eq!(fx.harness.requests().len(), 1);
    // The person is told, once per repository, in the set's order: one of shop-api's files could
    // not be read while its other was, one of shop-docs's rules could not, and shop-ops's only
    // file is a link, so none of its settings were read.
    let notices = fx.notices_of(agent.id).await;
    assert_eq!(
        notices,
        [
            "Some of shop-api's Claude Code deny rules could not be read, so they do not apply to this turn.",
            "Some of shop-docs's Claude Code deny rules could not be read, so they do not apply to this turn.",
            "Could not read shop-ops's Claude Code settings, so its deny rules do not apply to this turn.",
        ]
    );
    // They are the turn's first parts after the person's message, before anything of the program.
    assert_eq!(
        &fx.part_kinds_after_message(agent.id).await[..3],
        ["notice", "notice", "notice"]
    );
    let text = logs().text();
    assert!(
        text.contains("deny_rules_unreadable"),
        "the log holds no code"
    );
    assert!(text.contains("deny_rules_left"), "the log holds no code");
    for word in [
        "SECRET-CANARY",
        "shop-api",
        "shop-docs",
        "shop-ops",
        "Bash(rm",
        "Bash(ls",
        fx.tmp.path().to_str().unwrap(),
    ] {
        assert!(!text.contains(word), "the log holds {word}");
    }
}
