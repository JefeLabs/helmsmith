//! The fetch question's text and pins, and the runtime info area's line.

use chrono::{FixedOffset, Utc};
use helmsmith_desktop_model::shell_model::ShellCore;
use helmsmith_protocol::skill_packs::{
    PackRef, SkillPackChoice, SkillPackPin, SkillPackState, SkillPackStatus, SkillPacks,
};
use helmsmith_skill_packs_model::skill_packs_vm::{
    fetch_question, joined, runtime_info_part, OLDER_LINE,
};

fn status(pack: &str, version: &str, host: &str, state: SkillPackState) -> SkillPackStatus {
    SkillPackStatus {
        choice: SkillPackChoice {
            pin: SkillPackPin {
                pack: pack.to_owned(),
                address: format!("https://{host}/shop/{pack}.git"),
                version: version.to_owned(),
                commit: "a".repeat(40),
            },
            on: true,
        },
        state,
        sentence: None,
        fetched_at: None,
    }
}

fn list(packs: Vec<SkillPackStatus>) -> SkillPacks {
    SkillPacks { packs }
}

#[test]
fn two_packs_on_one_host_read_as_the_design_s_sentence() {
    let asked = list(vec![
        status(
            "superpowers",
            "7.0.2",
            "github.com",
            SkillPackState::NotAsked,
        ),
        status(
            "mattpocock-skills",
            "1.4.0",
            "github.com",
            SkillPackState::NotAsked,
        ),
    ]);
    let question = fetch_question("Laptop", &asked).unwrap();
    assert_eq!(
        question.text,
        "Fetch 2 skill packs on Laptop? superpowers 7.0.2 and mattpocock-skills 1.4.0, from \
         github.com. Packs give your Claude Code agents skills, and can run hooks in their turns."
    );
    assert_eq!(
        question.packs,
        [
            PackRef {
                pack: "superpowers".into(),
                address: "https://github.com/shop/superpowers.git".into(),
                commit: "a".repeat(40),
            },
            PackRef {
                pack: "mattpocock-skills".into(),
                address: "https://github.com/shop/mattpocock-skills.git".into(),
                commit: "a".repeat(40),
            },
        ]
    );
}

#[test]
fn one_pack_reads_in_the_singular() {
    let asked = list(vec![status(
        "superpowers",
        "7.0.2",
        "github.com",
        SkillPackState::NotAsked,
    )]);
    assert_eq!(
        fetch_question("Laptop", &asked).unwrap().text,
        "Fetch 1 skill pack on Laptop? superpowers 7.0.2, from github.com. Packs give your \
         Claude Code agents skills, and can run hooks in their turns."
    );
}

#[test]
fn three_hosts_are_joined_with_commas_and_and() {
    let mut local = status("shop-docs", "1.0.0", "x", SkillPackState::NotAsked);
    local.choice.pin.address = "file:///path/to/shop-docs".into();
    let asked = list(vec![
        status("shop-pack", "1.0.0", "github.com", SkillPackState::NotAsked),
        status(
            "shop-skills",
            "2.0.0",
            "gitlab.com",
            SkillPackState::NotAsked,
        ),
        status("shop-web", "3.0.0", "github.com", SkillPackState::NotAsked),
        local,
    ]);
    let text = fetch_question("Laptop", &asked).unwrap().text;
    assert!(
        text.contains(
            "shop-pack 1.0.0, shop-skills 2.0.0, shop-web 3.0.0 and shop-docs 1.0.0, from \
             github.com, gitlab.com and this computer."
        ),
        "{text}"
    );
    assert_eq!(joined(&[]), "");
    assert_eq!(joined(&["a".into()]), "a");
    assert_eq!(joined(&["a".into(), "b".into()]), "a and b");
}

#[test]
fn packs_that_are_off_ready_not_now_or_failed_are_not_asked() {
    let mut off = status("shop-pack", "1.0.0", "github.com", SkillPackState::NotAsked);
    off.choice.on = false;
    let asked = list(vec![
        off,
        status("shop-web", "1.0.0", "github.com", SkillPackState::Ready),
        status("shop-api", "1.0.0", "github.com", SkillPackState::NotNow),
        status("shop-docs", "1.0.0", "github.com", SkillPackState::Failed),
        status("shop-meta", "1.0.0", "github.com", SkillPackState::Fetching),
        status(
            "shop-skills",
            "2.0.0",
            "github.com",
            SkillPackState::NotAsked,
        ),
    ]);
    let question = fetch_question("Laptop", &asked).unwrap();
    let packs: Vec<&str> = question.packs.iter().map(|p| p.pack.as_str()).collect();
    assert_eq!(packs, ["shop-skills"]);
}

#[test]
fn nothing_to_ask_is_no_question() {
    assert_eq!(fetch_question("Laptop", &list(Vec::new())), None);
    let ready = list(vec![status(
        "shop-pack",
        "1.0.0",
        "github.com",
        SkillPackState::Ready,
    )]);
    assert_eq!(fetch_question("Laptop", &ready), None);
}

#[test]
fn each_runtime_info_line_is_exact() {
    let zone = FixedOffset::east_opt(0).unwrap();
    let notes = |core: &ShellCore| runtime_info_part(core, Utc::now(), &zone).notes;
    let mut core = ShellCore::default();
    assert!(notes(&core).is_empty());
    assert!(core.skill_packs_are_older());
    assert_eq!(notes(&core), [OLDER_LINE]);
    assert!(core.refuse_skill_packs("Two packs are named superpowers."));
    assert_eq!(
        notes(&core),
        ["This runtime did not take the skill packs: Two packs are named superpowers."]
    );
    // A read keeps the refusal; a pushed answer clears it.
    core.load_skill_packs(list(Vec::new()));
    assert_eq!(notes(&core).len(), 1);
    core.take_pushed_skill_packs(list(Vec::new()));
    assert!(notes(&core).is_empty());
    // At most 200 characters of a refusal are kept.
    core.refuse_skill_packs(&"x".repeat(500));
    assert_eq!(core.skill_packs_refused().map(str::len), Some(200));
}
