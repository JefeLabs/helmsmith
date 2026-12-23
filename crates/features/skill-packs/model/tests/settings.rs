//! Settings' Skill packs section's rows, lines and checks.

use helmsmith_protocol::skill_packs::{
    default_choices, PackTag, SkillPackChoice, SkillPackPin, SkillPackState, SkillPackStatus,
    SkillPacks, ADDRESS_REFUSED, DEFAULT_PACKS,
};
use helmsmith_skill_packs_model::settings::{
    check_new_pack, newer_tags, rows, runtime_line, NAME_REFUSED,
};

fn status(
    choice: &SkillPackChoice,
    state: SkillPackState,
    sentence: Option<&str>,
) -> SkillPackStatus {
    SkillPackStatus {
        choice: choice.clone(),
        state,
        sentence: sentence.map(str::to_owned),
        fetched_at: None,
    }
}

fn added(pack: &str) -> SkillPackChoice {
    SkillPackChoice {
        pin: SkillPackPin {
            pack: pack.to_owned(),
            address: "https://git.example/shop/shop-pack.git".to_owned(),
            version: "1.0.0".to_owned(),
            commit: "a".repeat(40),
        },
        on: true,
    }
}

#[test]
fn rows_read_title_version_and_host_and_the_runtime_s_line() {
    let list = default_choices();
    let held = SkillPacks {
        packs: vec![status(&list[0], SkillPackState::Ready, None)],
    };
    let shown = rows(&list, "Laptop", Some(&held), false);
    assert_eq!(
        shown[0].title,
        format!("superpowers {} · github.com", DEFAULT_PACKS[0].version)
    );
    assert_eq!(
        shown[1].title,
        format!(
            "mattpocock-skills {} · github.com",
            DEFAULT_PACKS[1].version
        )
    );
    assert_eq!(shown[0].runtime_line, "Fetched on Laptop.");
    assert!(!shown[0].offers_fetch);
    assert_eq!(shown[1].runtime_line, "Not fetched on Laptop.");
    assert!(shown[1].offers_fetch);
}

#[test]
fn a_default_pack_is_not_removable_and_an_added_one_is() {
    let mut list = default_choices();
    list.push(added("shop-pack"));
    let shown = rows(&list, "Laptop", None, false);
    assert_eq!(
        shown.iter().map(|row| row.removable).collect::<Vec<_>>(),
        [false, false, true]
    );
}

#[test]
fn move_up_is_off_for_the_first_and_move_down_for_the_last() {
    let mut list = default_choices();
    list.push(added("shop-pack"));
    let shown = rows(&list, "Laptop", None, false);
    assert_eq!(
        shown
            .iter()
            .map(|row| (row.can_move_up, row.can_move_down))
            .collect::<Vec<_>>(),
        [(false, true), (true, true), (true, false)]
    );
}

#[test]
fn check_new_pack_refuses_a_bad_address_name_or_a_name_already_there() {
    let list = default_choices();
    assert_eq!(
        check_new_pack(&list, "ssh://git.example/shop", "shop-pack"),
        Err(ADDRESS_REFUSED.to_owned())
    );
    assert_eq!(
        check_new_pack(&list, "https://git.example/shop/a.git", "Shop Pack"),
        Err(NAME_REFUSED.to_owned())
    );
    assert_eq!(
        check_new_pack(&list, "https://git.example/shop/a.git", "superpowers"),
        Err("This Workspace already has a pack named superpowers.".to_owned())
    );
    assert_eq!(
        check_new_pack(&list, "https://git.example/shop/a.git", "shop-pack"),
        Ok(())
    );
}

#[test]
fn newer_tags_skip_the_current_and_older_and_non_versions() {
    let tag = |name: &str| PackTag {
        tag: name.to_owned(),
        commit: "b".repeat(40),
    };
    let tags = [tag("v7.1.0"), tag("7.0.2"), tag("v6.9.0"), tag("nightly")];
    assert_eq!(newer_tags("7.0.2", &tags), [tag("v7.1.0")]);
    assert!(newer_tags("7.1.0", &tags).is_empty());
}

#[test]
fn each_runtime_line_is_exact() {
    let choice = &default_choices()[0];
    let line =
        |state, sentence| runtime_line("Laptop", Some(&status(choice, state, sentence)), false);
    assert_eq!(line(SkillPackState::Ready, None), "Fetched on Laptop.");
    assert_eq!(
        line(SkillPackState::NotAsked, None),
        "Not fetched on Laptop."
    );
    assert_eq!(line(SkillPackState::Fetching, None), "Fetching on Laptop…");
    assert_eq!(
        line(
            SkillPackState::Failed,
            Some("Could not fetch superpowers from github.com (git exited with 128).")
        ),
        "Could not fetch on Laptop: Could not fetch superpowers from github.com (git exited with 128)."
    );
    assert_eq!(
        runtime_line("Laptop", None, true),
        "Laptop's daemon is older: upgrade it to use skill packs."
    );
}

#[test]
fn each_elsewhere_line_is_exact() {
    use helmsmith_desktop_model::link_types::SideOutcome;
    use helmsmith_skill_packs_model::settings::elsewhere_lines;
    let lines = elsewhere_lines(&[
        ("build box".into(), SideOutcome::NotRunning),
        ("gpu box".into(), SideOutcome::NotReached),
        ("old box".into(), SideOutcome::Older),
        (
            "shop box".into(),
            SideOutcome::Refused("Two packs are named superpowers.".into()),
        ),
    ]);
    assert_eq!(
        lines,
        [
            "build box is not running; it takes this list when the app next reaches it.",
            "The app cannot reach gpu box now; it takes this list when it next can.",
            "old box's daemon is older: upgrade it to use skill packs.",
            "shop box did not take the skill packs: Two packs are named superpowers.",
        ]
    );
}

#[test]
fn sent_runtimes_have_no_line() {
    use helmsmith_desktop_model::link_types::SideOutcome;
    use helmsmith_skill_packs_model::settings::elsewhere_lines;
    assert!(elsewhere_lines(&[("build box".into(), SideOutcome::Sent)]).is_empty());
}

#[test]
fn the_shared_runtime_line_is_exact() {
    use helmsmith_skill_packs_model::settings::shared_runtime_line;
    assert_eq!(
        shared_runtime_line("build box", "Studio"),
        "build box is also in Studio; it uses the skill packs sent to it last."
    );
}
