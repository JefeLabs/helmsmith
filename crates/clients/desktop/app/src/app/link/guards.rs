//! A guard over the features' link files, beside them: each reaches the
//! daemon through the link's public runner only.

/// The features' commands reach the daemon through the link's public
/// runner only, never its private parts, so that each feature's file
/// can leave the link's crate with its feature.
#[test]
fn the_features_commands_use_only_the_link_s_runner() {
    let files: [(&str, &str); 17] = [
        (
            "agent_tools",
            include_str!("../../../../../../features/agents/desktop/src/link/agent_tools.rs"),
        ),
        (
            "agents",
            include_str!("../../../../../../features/agents/desktop/src/link/agents.rs"),
        ),
        (
            "chat",
            include_str!("../../../../../../features/agents/desktop/src/link/chat.rs"),
        ),
        (
            "feedback",
            include_str!("../../../../../../features/feedback/desktop/src/link/feedback.rs"),
        ),
        (
            "flows",
            include_str!("../../../../../../features/flows/desktop/src/link/flows.rs"),
        ),
        (
            "hosts",
            include_str!("../../../../../../features/repositories/desktop/src/link/hosts.rs"),
        ),
        (
            "intents",
            include_str!("../../../../../../features/intents/desktop/src/link/intents.rs"),
        ),
        (
            "monitors",
            include_str!("../../../../../../features/monitors/desktop/src/link/monitors.rs"),
        ),
        (
            "operations",
            include_str!("../../../../../../features/operations/desktop/src/link/operations.rs"),
        ),
        (
            "programs",
            include_str!("../../../../../../features/programs/desktop/src/link/programs.rs"),
        ),
        (
            "routines",
            include_str!("../../../../../../features/routines/desktop/src/link/routines.rs"),
        ),
        (
            "sandboxes",
            include_str!("../../../../../../features/isolation/desktop/src/link/sandboxes.rs"),
        ),
        (
            "secrets",
            include_str!("../../../../../../features/secrets/desktop/src/link/secrets.rs"),
        ),
        (
            "sign_ins",
            include_str!("../../../../../../features/sign-ins/desktop/src/link/sign_ins.rs"),
        ),
        (
            "skill_packs",
            include_str!("../../../../../../features/skill-packs/desktop/src/link/skill_packs.rs"),
        ),
        (
            "tools",
            include_str!("../../../../../../features/plugins/desktop/src/link/tools.rs"),
        ),
        (
            "vocabulary",
            include_str!("../../../../../../features/plugins/desktop/src/link/vocabulary.rs"),
        ),
    ];
    // Every feature's link file, found by listing, is one of those read
    // above, so a new one cannot go unread.
    let mut named: Vec<String> = files.iter().map(|(name, _)| (*name).to_owned()).collect();
    named.sort();
    assert_eq!(
        listed_link_files(),
        named,
        "the features' link files and those read here"
    );
    let private = ["self.cmd", "Commander", "Live", "Shared", "lock(&"];
    let mut found = Vec::new();
    for (name, text) in files {
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            for word in private {
                let named = code.match_indices(word).any(|(at, _)| {
                    let before = code[..at].chars().next_back();
                    let after = code[at + word.len()..].chars().next();
                    let edge =
                        |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    edge(before) && (word.ends_with('&') || edge(after))
                });
                if named {
                    found.push(format!("link/{name}.rs:{}: {word}", n + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// The name of every file in a feature's `desktop/src/link` folder, found by
/// listing `crates/features`, in name order.
fn listed_link_files() -> Vec<String> {
    let features = helmsmith_test_support::repo_root().join("crates/features");
    let mut listed = Vec::new();
    for feature in std::fs::read_dir(&features).unwrap_or_else(|e| panic!("crates/features: {e}")) {
        let link = feature
            .unwrap_or_else(|e| panic!("an entry of crates/features: {e}"))
            .path()
            .join("desktop/src/link");
        let Ok(entries) = std::fs::read_dir(&link) else {
            continue;
        };
        for entry in entries {
            let path = entry
                .unwrap_or_else(|e| panic!("an entry of a link folder: {e}"))
                .path();
            if let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) {
                listed.push(name.to_owned());
            }
        }
    }
    listed.sort();
    listed
}
