use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_contracts::secret::Secret;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::http::ApiError;
use helmsmith_kernel::mask::Masker;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    AddressRule, FetchAnswer, PackSkills, SkillPackChoice, SkillPackState, WorkRole,
    MAX_DESCRIPTION_CHARS, SKILL_NAME_MAX,
};
use tempfile::TempDir;

use crate::routes::SkillPackRoutes;
use crate::rows::tests::{choice, set_row};
use crate::rows::SkillPackRows;
use crate::skills::tests::skill;
use crate::{
    PackFolder, SkillFileStart, SkillPacksConfig, SkillPacksError, SkillPacksService, SkillTextMask,
};

struct Fx {
    _tmp: TempDir,
    store: Store,
    paths: Paths,
    bus: EventBus,
}

impl Fx {
    async fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        Fx {
            _tmp: tmp,
            store: Store::open_in_memory().await.unwrap(),
            paths,
            bus: EventBus::new(16),
        }
    }

    /// The service over the fixture's store, read again from it.
    async fn open(&self) -> SkillPacksService {
        SkillPacksService::open(SkillPacksConfig {
            store: self.store.clone(),
            paths: self.paths.clone(),
            bus: self.bus.clone(),
            tasks: TaskScope::new(),
            catalogue: vec![choice("a", '1'), choice("b", '2')],
            rule: AddressRule::AlsoFile,
            fetch_within: helmsmith_kernel::git::FETCH_WITHIN,
            max_bytes: crate::MAX_PACK_BYTES,
        })
        .await
        .unwrap()
    }

    /// Makes the folder of `pack` at its commit, as a fetch leaves it.
    fn make_folder(&self, pack: &str, commit_digit: char) -> std::path::PathBuf {
        let folder = self
            .paths
            .skill_packs_dir()
            .join(pack)
            .join(commit_digit.to_string().repeat(40));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }
}

#[tokio::test]
async fn with_no_list_the_catalogue_answers_not_asked() {
    let fx = Fx::new().await;
    let service = fx.open().await;
    let list = service.list().await;
    let packs: Vec<_> = list.packs.iter().map(|s| s.choice.clone()).collect();
    assert_eq!(packs, [choice("a", '1'), choice("b", '2')]);
    assert!(list
        .packs
        .iter()
        .all(|s| s.state == SkillPackState::NotAsked && s.sentence.is_none()));
    assert!(service.turn_packs().is_empty());
}

#[tokio::test]
async fn an_empty_list_chosen_is_not_the_catalogue() {
    let fx = Fx::new().await;
    let service = fx.open().await;
    assert!(service.put(Vec::new()).await.unwrap().packs.is_empty());
    assert!(fx.open().await.list().await.packs.is_empty());
}

#[tokio::test]
async fn a_refused_list_changes_nothing() {
    let fx = Fx::new().await;
    let service = fx.open().await;
    service.put(vec![choice("c", '3')]).await.unwrap();
    let before = service.list().await;
    let mut events = fx.bus.subscribe(None).unwrap();
    let refused = service.put(vec![choice("..", '4')]).await;
    assert!(
        matches!(&refused, Err(SkillPacksError::Invalid(s))
            if s == "Pack 1 is not a pack name: lower-case letters, digits and hyphens."),
        "{refused:?}"
    );
    assert_eq!(service.list().await, before);
    assert!(events.live.try_recv().is_err());
}

#[tokio::test]
async fn a_link_at_any_part_of_a_pack_s_path_keeps_it_from_turns() {
    let fx = Fx::new().await;
    fx.store
        .replace_skill_packs(&[choice("a", '1')])
        .await
        .unwrap();
    set_row(&fx.store, "a", Some(FetchAnswer::Fetch), true, None).await;
    fx.make_folder("a", '1');
    let service = fx.open().await;
    assert_eq!(service.turn_packs().len(), 1, "the control");
    // `skill-packs` itself moved away and linked back: every folder under it is real.
    let dir = fx.paths.skill_packs_dir();
    let moved = dir.with_file_name("moved-skill-packs");
    std::fs::rename(&dir, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &dir).unwrap();
    assert!(fx.make_folder("a", '1').is_dir());
    assert!(service.turn_packs().is_empty());
    assert_eq!(service.list().await.packs[0].state, SkillPackState::Failed);
}

#[tokio::test]
async fn turn_packs_holds_ready_packs_that_are_on_in_list_order() {
    let fx = Fx::new().await;
    let mut off = choice("b", '2');
    off.on = false;
    fx.store
        .replace_skill_packs(&[choice("a", '1'), off, choice("c", '3'), choice("d", '4')])
        .await
        .unwrap();
    for (pack, digit) in [("a", '1'), ("b", '2'), ("d", '4')] {
        set_row(&fx.store, pack, Some(FetchAnswer::Fetch), true, None).await;
        fx.make_folder(pack, digit);
    }
    let service = fx.open().await;
    let packs = service.turn_packs();
    assert_eq!(
        packs,
        [
            // No manifest in these folders: each counts as declaring a server.
            PackFolder {
                pack: "a".into(),
                folder: fx.make_folder("a", '1'),
                declares_servers: true,
            },
            PackFolder {
                pack: "d".into(),
                folder: fx.make_folder("d", '4'),
                declares_servers: true,
            },
        ]
    );
    let states: Vec<_> = service.list().await.packs.iter().map(|s| s.state).collect();
    assert_eq!(
        states,
        [
            SkillPackState::Ready,
            SkillPackState::Ready,
            SkillPackState::NotAsked,
            SkillPackState::Ready,
        ]
    );
}

#[tokio::test]
async fn a_pack_folder_prints_no_path() {
    let fx = Fx::new().await;
    let folder = PackFolder {
        pack: "a".into(),
        folder: fx.paths.skill_packs_dir().join("a"),
        declares_servers: false,
    };
    let shown = format!("{folder:?}");
    assert!(
        shown.contains("\"a\"") && !shown.contains("skill-packs"),
        "{shown}"
    );
}

#[tokio::test]
async fn a_ready_pack_whose_folder_is_gone_is_not_asked_again_but_not_ready() {
    let fx = Fx::new().await;
    fx.store
        .replace_skill_packs(&[choice("a", '1')])
        .await
        .unwrap();
    set_row(&fx.store, "a", Some(FetchAnswer::Fetch), true, None).await;
    let status = &fx.open().await.list().await.packs[0];
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("The fetched copy of a is missing. Fetch it again.")
    );
}

#[tokio::test]
async fn a_fetch_cut_off_by_a_restart_reads_as_failed_not_as_not_asked() {
    let fx = Fx::new().await;
    fx.store
        .replace_skill_packs(&[choice("a", '1')])
        .await
        .unwrap();
    set_row(&fx.store, "a", Some(FetchAnswer::Fetch), false, None).await;
    let status = &fx.open().await.list().await.packs[0];
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("Fetching a was cut off. Fetch it again.")
    );
}

#[tokio::test]
async fn a_failure_and_not_now_read_as_their_states() {
    let fx = Fx::new().await;
    fx.store
        .replace_skill_packs(&[choice("a", '1'), choice("b", '2')])
        .await
        .unwrap();
    set_row(
        &fx.store,
        "a",
        Some(FetchAnswer::Fetch),
        false,
        Some("It failed."),
    )
    .await;
    set_row(&fx.store, "b", Some(FetchAnswer::NotNow), false, None).await;
    let list = fx.open().await.list().await;
    assert_eq!(list.packs[0].state, SkillPackState::Failed);
    assert_eq!(list.packs[0].sentence.as_deref(), Some("It failed."));
    assert_eq!(list.packs[1].state, SkillPackState::NotNow);
    assert!(list.packs.iter().all(|s| s.fetched_at.is_none()));
}

#[tokio::test]
async fn put_publishes_skill_packs_updated() {
    let fx = Fx::new().await;
    let service = fx.open().await;
    let mut events = fx.bus.subscribe(None).unwrap();
    service.put(vec![choice("a", '1')]).await.unwrap();
    let event = events.live.try_recv().unwrap();
    assert_eq!(
        event.kind,
        helmsmith_protocol::event::EventKind::SkillPacksUpdated {}
    );
}

/// Two packs fetched at their pins, in the order given, with the skills
/// fixtures' contents.
async fn two_ready_packs(fx: &Fx, order: [&str; 2]) -> SkillPacksService {
    let commits = [('1', "shop-pack"), ('2', "shop-skills")];
    let mut choices = Vec::new();
    for pack in order {
        let digit = commits.iter().find(|(_, p)| *p == pack).unwrap().0;
        choices.push(choice(pack, digit));
    }
    fx.store.replace_skill_packs(&choices).await.unwrap();
    for (digit, pack) in commits {
        set_row(&fx.store, pack, Some(FetchAnswer::Fetch), true, None).await;
        let folder = fx.make_folder(pack, digit);
        if pack == "shop-pack" {
            crate::skills::tests::shop_pack(&folder);
        } else {
            crate::skills::tests::shop_skills(&folder);
        }
    }
    fx.open().await
}

fn shown(skills: &[crate::ResolvedSkill]) -> Vec<String> {
    skills
        .iter()
        .map(|s| format!("{}:{}", s.pack, s.name))
        .collect()
}

#[tokio::test]
async fn the_first_pack_in_the_list_wins_and_alternatives_are_tried_in_order() {
    use helmsmith_protocol::skill_packs::WorkRole;
    let fx = Fx::new().await;
    let service = two_ready_packs(&fx, ["shop-pack", "shop-skills"]).await;
    assert_eq!(
        shown(&service.skills_for(WorkRole::Builder)),
        ["shop-pack:test-driven-development"]
    );
    let fx = Fx::new().await;
    let service = two_ready_packs(&fx, ["shop-skills", "shop-pack"]).await;
    assert_eq!(
        shown(&service.skills_for(WorkRole::Builder)),
        ["shop-skills:tdd"]
    );
    assert_eq!(
        shown(&service.skills_for(WorkRole::ChiefOfStaff)),
        ["shop-pack:brainstorming", "shop-skills:grilling"]
    );
}

#[tokio::test]
async fn an_entry_no_pack_holds_is_skipped() {
    use helmsmith_protocol::skill_packs::WorkRole;
    let fx = Fx::new().await;
    let service = two_ready_packs(&fx, ["shop-pack", "shop-skills"]).await;
    assert!(service.skills_for(WorkRole::Merger).is_empty());
    assert_eq!(
        shown(&service.skills_for(WorkRole::Designer)),
        ["shop-pack:brainstorming"]
    );
    let text = crate::skill_text(&service.skills_for(WorkRole::Designer)).unwrap();
    assert!(text.contains("## shop-pack:brainstorming\n\n# Brainstorm\n\nAsk."));
}

/// `shop-pack` on or off and `shop-skills` on, both fetched at their pins.
async fn packs_with_shop_pack(fx: &Fx, shop_pack_on: bool) -> SkillPacksService {
    let mut first = choice("shop-pack", '1');
    first.on = shop_pack_on;
    fx.store
        .replace_skill_packs(&[first, choice("shop-skills", '2')])
        .await
        .unwrap();
    for (digit, pack) in [('1', "shop-pack"), ('2', "shop-skills")] {
        set_row(&fx.store, pack, Some(FetchAnswer::Fetch), true, None).await;
        let folder = fx.make_folder(pack, digit);
        if pack == "shop-pack" {
            crate::skills::tests::shop_pack(&folder);
        } else {
            crate::skills::tests::shop_skills(&folder);
        }
    }
    fx.open().await
}

#[tokio::test]
async fn a_named_skill_is_looked_up_in_its_own_pack_only() {
    let fx = Fx::new().await;
    let service = packs_with_shop_pack(&fx, true).await;
    let names: Vec<String> = [
        "shop-pack:brainstorming",
        "shop-skills:brainstorming",
        "shop-skills:grilling",
        "shop-docs:grilling",
    ]
    .map(String::from)
    .to_vec();
    let (found, missing) = service.named_skills(&names);
    assert_eq!(
        shown(&found),
        ["shop-pack:brainstorming", "shop-skills:grilling"]
    );
    assert_eq!(missing, ["shop-skills:brainstorming", "shop-docs:grilling"]);
}

#[tokio::test]
async fn a_pack_that_is_off_finds_nothing() {
    let fx = Fx::new().await;
    let service = packs_with_shop_pack(&fx, false).await;
    let names = vec![
        "shop-pack:brainstorming".to_owned(),
        "shop-skills:tdd".to_owned(),
    ];
    let (found, missing) = service.named_skills(&names);
    assert_eq!(shown(&found), ["shop-skills:tdd"]);
    assert_eq!(missing, ["shop-pack:brainstorming"]);
}

// ----------------------------------------------------------- the catalogue

/// A made-up value of the runtime's agent environment, 64 bytes, whose
/// first four bytes appear in no other test of this crate.
const V: &str = "Yk7#made-up-value-for-the-skill-catalogue-tests-0123456789abcdef";

/// A masker of an environment holding `TOKEN=V`.
fn masker_of_v() -> Masker {
    Masker::new(&AgentEnv::new(vec![("TOKEN".to_owned(), Secret::new(V))]))
}

/// A masker of an environment with no variables: it masks nothing.
fn masker_of_nothing() -> Masker {
    Masker::new(&AgentEnv::default())
}

/// The names of a catalogue entry's skills, in order.
fn skill_names(entry: &PackSkills) -> Vec<&str> {
    entry.skills.iter().map(|s| s.name.as_str()).collect()
}

/// Every pack of `list` stored, each in `fetched` marked fetched at its pin
/// with its folder made; the service opened over them.
async fn with_fetched(fx: &Fx, list: &[SkillPackChoice], fetched: &[&str]) -> SkillPacksService {
    fx.store
        .replace_skill_packs(list)
        .await
        .unwrap_or_else(|e| panic!("the list: {e}"));
    for choice in list {
        if fetched.contains(&choice.pin.pack.as_str()) {
            set_row(
                &fx.store,
                &choice.pin.pack,
                Some(FetchAnswer::Fetch),
                true,
                None,
            )
            .await;
            let digit = choice.pin.commit.chars().next().unwrap_or('0');
            fx.make_folder(&choice.pin.pack, digit);
        }
    }
    fx.open().await
}

/// The folder of `pack` fetched at the commit of `digit`.
fn folder_of(fx: &Fx, pack: &str, digit: char) -> std::path::PathBuf {
    fx.paths
        .skill_packs_dir()
        .join(pack)
        .join(digit.to_string().repeat(40))
}

/// Writes `text` to `file` under `folder`, making its folders.
fn put_file(folder: &std::path::Path, file: &str, text: &str) {
    let path = folder.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("a folder: {e}"));
    }
    std::fs::write(&path, text).unwrap_or_else(|e| panic!("a file: {e}"));
}

#[tokio::test]
async fn the_catalogue_lists_every_pack_in_order_and_reads_only_those_on_and_fetched() {
    let fx = Fx::new().await;
    let mut off = choice("off-pack", '3');
    off.on = false;
    let list = [choice("shop-pack", '1'), choice("other", '2'), off];
    let service = {
        let fx = &fx;
        fx.store
            .replace_skill_packs(&list)
            .await
            .unwrap_or_else(|e| panic!("the list: {e}"));
        for (pack, digit) in [("shop-pack", '1'), ("off-pack", '3')] {
            set_row(&fx.store, pack, Some(FetchAnswer::Fetch), true, None).await;
            let folder = fx.make_folder(pack, digit);
            skill(
                &folder.join("skills/checkout"),
                "---\nname: checkout\n---\n# Checkout\n",
            );
            skill(&folder.join("skills/refunds"), "# Refunds\n");
        }
        fx.open().await
    };
    let catalog = service.catalog(None).await;
    let packs: Vec<&str> = catalog.packs.iter().map(|p| p.pack.as_str()).collect();
    assert_eq!(packs, ["shop-pack", "other", "off-pack"]);
    let shop = &catalog.packs[0];
    assert!(shop.read);
    assert_eq!(shop.commit.as_deref(), Some("1".repeat(40).as_str()));
    assert_eq!(skill_names(shop), ["checkout", "refunds"]);
    for unread in &catalog.packs[1..] {
        assert_eq!(
            unread,
            &PackSkills {
                pack: unread.pack.clone(),
                read: false,
                commit: None,
                description: None,
                skills: Vec::new(),
            }
        );
    }
}

#[tokio::test]
async fn with_no_list_chosen_the_catalogue_answers_the_default_packs_unread() {
    let fx = Fx::new().await;
    let service = fx.open().await;
    let catalog = service.catalog(Some(&masker_of_nothing())).await;
    let packs: Vec<(&str, bool)> = catalog
        .packs
        .iter()
        .map(|p| (p.pack.as_str(), p.read))
        .collect();
    assert_eq!(packs, [("a", false), ("b", false)]);
}

#[tokio::test]
async fn a_skill_s_description_is_its_front_matter_s() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let folder = folder_of(&fx, "shop-pack", '1');
    skill(
        &folder.join("skills/checkout"),
        "---\nname: checkout\ndescription: Use when taking a payment.\n---\n# Checkout\n",
    );
    skill(
        &folder.join("skills/refunds"),
        "---\nname: refunds\ndescription: >\n  Use when a refund\n  is asked for.\n---\n# Refunds\n",
    );
    let long = "d".repeat(400);
    skill(
        &folder.join("skills/wordy"),
        &format!("---\nname: wordy\ndescription: {long}\n---\n# Wordy\n"),
    );
    skill(
        &folder.join("skills/plain"),
        "# Plain\n\nNo front matter.\n",
    );
    let catalog = service.catalog(Some(&masker_of_nothing())).await;
    let described: Vec<(&str, Option<&str>)> = catalog.packs[0]
        .skills
        .iter()
        .map(|s| (s.name.as_str(), s.description.as_deref()))
        .collect();
    let cut = format!("{}…", "d".repeat(MAX_DESCRIPTION_CHARS - 1));
    assert_eq!(
        described,
        [
            ("checkout", Some("Use when taking a payment.")),
            ("plain", None),
            ("refunds", Some("Use when a refund is asked for.")),
            ("wordy", Some(cut.as_str())),
        ]
    );
    assert_eq!(cut.chars().count(), MAX_DESCRIPTION_CHARS);
}

#[tokio::test]
async fn a_long_skill_s_description_is_read_from_its_start() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let folder = folder_of(&fx, "shop-pack", '1');
    let body = "A line of a long skill.\n".repeat(1000);
    skill(
        &folder.join("skills/checkout"),
        &format!("---\nname: checkout\ndescription: Use when taking a payment.\n---\n{body}"),
    );
    // A front matter that does not end within the read gives none.
    skill(
        &folder.join("skills/unended"),
        &format!("---\nname: unended\ndescription: Never shown.\n{body}"),
    );
    let catalog = service.catalog(Some(&masker_of_nothing())).await;
    let described: Vec<(&str, Option<&str>)> = catalog.packs[0]
        .skills
        .iter()
        .map(|s| (s.name.as_str(), s.description.as_deref()))
        .collect();
    assert_eq!(
        described,
        [
            ("checkout", Some("Use when taking a payment.")),
            ("unended", None),
        ]
    );
}

#[tokio::test]
async fn the_pack_s_description_is_its_manifest_s() {
    let fx = Fx::new().await;
    let service = with_fetched(
        &fx,
        &[choice("shop-pack", '1'), choice("bare-pack", '2')],
        &["shop-pack", "bare-pack"],
    )
    .await;
    put_file(
        &folder_of(&fx, "shop-pack", '1'),
        ".claude-plugin/plugin.json",
        r#"{"name":"shop-pack","description":"  Skills for the shop.  "}"#,
    );
    put_file(
        &folder_of(&fx, "bare-pack", '2'),
        ".claude-plugin/plugin.json",
        r#"{"name":"bare-pack","description":7}"#,
    );
    let catalog = service.catalog(Some(&masker_of_nothing())).await;
    assert_eq!(
        catalog.packs[0].description.as_deref(),
        Some("Skills for the shop.")
    );
    assert_eq!(catalog.packs[1].description, None);
}

#[tokio::test]
async fn descriptions_are_masked_before_they_are_cut() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let folder = folder_of(&fx, "shop-pack", '1');
    put_file(
        &folder,
        ".claude-plugin/plugin.json",
        &format!(r#"{{"name":"shop-pack","description":"Shop {V}"}}"#),
    );
    skill(
        &folder.join("skills/checkout"),
        &format!("---\nname: checkout\ndescription: Use when paying with {V}.\n---\n"),
    );
    skill(
        &folder.join("skills/straddle"),
        &format!(
            "---\nname: straddle\ndescription: {}{V}\n---\n",
            "a".repeat(295)
        ),
    );
    let catalog = service.catalog(Some(&masker_of_v())).await;
    let entry = &catalog.packs[0];
    assert_eq!(entry.description.as_deref(), Some("Shop [TOKEN]"));
    assert_eq!(
        entry.skills[0].description.as_deref(),
        Some("Use when paying with [TOKEN].")
    );
    let straddle = entry.skills[1].description.clone().unwrap_or_default();
    assert!(straddle.starts_with(&"a".repeat(295)), "{straddle}");
    assert!(!straddle.contains(&V[..4]), "{straddle}");
    assert!(!serde_json::to_string(&catalog)
        .unwrap_or_else(|e| panic!("{e}"))
        .contains(&V[..4]));
}

#[tokio::test]
async fn without_a_masker_the_catalogue_answers_no_descriptions() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let folder = folder_of(&fx, "shop-pack", '1');
    put_file(
        &folder,
        ".claude-plugin/plugin.json",
        r#"{"name":"shop-pack","description":"Skills for the shop."}"#,
    );
    skill(
        &folder.join("skills/checkout"),
        "---\nname: checkout\ndescription: Use when taking a payment.\n---\n",
    );
    skill(
        &folder.join("skills/refunds"),
        "---\nname: refunds\ndescription: Use when refunding.\n---\n",
    );
    let catalog = service.catalog(None).await;
    let entry = &catalog.packs[0];
    assert_eq!(skill_names(entry), ["checkout", "refunds"]);
    assert_eq!(entry.description, None);
    assert!(entry.skills.iter().all(|s| s.description.is_none()));
    // The same pack with a masker: the descriptions were there to answer.
    let masked = service.catalog(Some(&masker_of_nothing())).await;
    assert!(masked.packs[0]
        .skills
        .iter()
        .all(|s| s.description.is_some()));
}

#[tokio::test]
async fn only_bounded_unique_names_are_listed() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let folder = folder_of(&fx, "shop-pack", '1');
    put_file(
        &folder,
        ".claude-plugin/plugin.json",
        r#"{"name":"shop-pack","skills":["./skills/long","./skills/bell","./skills/checkout",
            "./skills/checkout","./skills/tdd-one","./skills/tdd-two","./skills/edge"]}"#,
    );
    let long = "n".repeat(5 * 1024);
    skill(
        &folder.join("skills/long"),
        &format!("---\nname: {long}\n---\n"),
    );
    skill(
        &folder.join("skills/bell"),
        "---\nname: bell\u{7}name\n---\n",
    );
    skill(
        &folder.join("skills/checkout"),
        "---\nname: checkout\n---\n",
    );
    skill(
        &folder.join("skills/tdd-one"),
        "---\nname: tdd\ndescription: The first.\n---\n",
    );
    skill(
        &folder.join("skills/tdd-two"),
        "---\nname: tdd\ndescription: The second.\n---\n",
    );
    let edge = "e".repeat(SKILL_NAME_MAX);
    skill(
        &folder.join("skills/edge"),
        &format!("---\nname: {edge}\n---\n"),
    );
    let catalog = service.catalog(Some(&masker_of_nothing())).await;
    let entry = &catalog.packs[0];
    assert_eq!(skill_names(entry), ["checkout", "tdd", edge.as_str()]);
    assert_eq!(entry.skills[1].description.as_deref(), Some("The first."));
}

#[tokio::test]
async fn roles_name_the_skills_they_resolve_to() {
    let roles_of =
        |catalog: &helmsmith_protocol::skill_packs::SkillCatalog, pack: &str, name: &str| {
            catalog
                .packs
                .iter()
                .find(|p| p.pack == pack)
                .and_then(|p| p.skills.iter().find(|s| s.name == name))
                .map(|s| s.roles.clone())
                .unwrap_or_else(|| panic!("{pack}:{name} is not listed"))
        };
    for (order, builder_pack) in [(["a", "b"], "a"), (["b", "a"], "b")] {
        let fx = Fx::new().await;
        let list: Vec<SkillPackChoice> = order
            .iter()
            .map(|pack| choice(pack, if *pack == "a" { '1' } else { '2' }))
            .collect();
        let service = with_fetched(&fx, &list, &["a", "b"]).await;
        skill(
            &folder_of(&fx, "a", '1').join("skills/test-driven-development"),
            "# TDD\n",
        );
        skill(
            &folder_of(&fx, "a", '1').join("skills/requesting-code-review"),
            "# Review\n",
        );
        skill(&folder_of(&fx, "b", '2').join("skills/tdd"), "# TDD\n");
        let catalog = service.catalog(None).await;
        let (a_roles, b_roles) = (
            roles_of(&catalog, "a", "test-driven-development"),
            roles_of(&catalog, "b", "tdd"),
        );
        if builder_pack == "a" {
            assert_eq!((a_roles, b_roles), (vec![WorkRole::Builder], vec![]));
        } else {
            assert_eq!((a_roles, b_roles), (vec![], vec![WorkRole::Builder]));
        }
        assert_eq!(
            roles_of(&catalog, "a", "requesting-code-review"),
            [
                WorkRole::ChiefOfStaff,
                WorkRole::Checker,
                WorkRole::Reviewer
            ]
        );
    }
}

#[tokio::test]
async fn the_catalogue_is_kept_per_pin() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    skill(
        &folder_of(&fx, "shop-pack", '1').join("skills/checkout"),
        "# Checkout\n",
    );
    assert_eq!(
        skill_names(&service.catalog(None).await.packs[0]),
        ["checkout"]
    );
    skill(
        &folder_of(&fx, "shop-pack", '1').join("skills/refunds"),
        "# Refunds\n",
    );
    assert_eq!(
        skill_names(&service.catalog(None).await.packs[0]),
        ["checkout"]
    );
    // A new commit of the same pack, fetched: read afresh.
    service
        .put(vec![choice("shop-pack", '2')])
        .await
        .unwrap_or_else(|e| panic!("the new pin: {e}"));
    set_row(&fx.store, "shop-pack", Some(FetchAnswer::Fetch), true, None).await;
    let folder = fx.make_folder("shop-pack", '2');
    skill(&folder.join("skills/checkout"), "# Checkout\n");
    skill(&folder.join("skills/refunds"), "# Refunds\n");
    service.read_rows_again().await;
    let entry = &service.catalog(None).await.packs[0];
    assert_eq!(entry.commit.as_deref(), Some("2".repeat(40).as_str()));
    assert_eq!(skill_names(entry), ["checkout", "refunds"]);
}

/// A mask whose masker never answers.
struct NeverMask;

#[async_trait::async_trait]
impl SkillTextMask for NeverMask {
    async fn masker(&self) -> Result<Masker, ApiError> {
        std::future::pending().await
    }

    fn text(&self, _read: &[u8], _whole: bool, _masker: &Masker) -> FileText {
        FileText::Binary { size: 0 }
    }
}

/// `GET uri` through the skill packs' routes over `service`, with a mask
/// that never answers and a limit of 50 ms; the status and the error's code.
/// Waits at most 5 s, so a route with no bound fails rather than hangs.
async fn get_past_the_limit(service: SkillPacksService, uri: &str) -> (StatusCode, String) {
    use tower::ServiceExt as _;
    let routes = crate::routes::routes(SkillPackRoutes {
        skill_packs: Some(service),
        tasks: TaskScope::new(),
        mask: Some(Arc::new(NeverMask)),
        limit: Duration::from_millis(50),
    });
    let request = axum::http::Request::get(uri)
        .body(axum::body::Body::empty())
        .unwrap_or_else(|e| panic!("a request: {e}"));
    let answer = tokio::time::timeout(Duration::from_secs(5), routes.oneshot(request))
        .await
        .unwrap_or_else(|_| panic!("{uri} was not answered within 5 s"))
        .unwrap_or_else(|e| panic!("{e}"));
    let status = answer.status();
    let body = axum::body::to_bytes(answer.into_body(), 64 * 1024)
        .await
        .unwrap_or_else(|e| panic!("a body: {e}"));
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    (
        status,
        value["error"].as_str().unwrap_or_default().to_owned(),
    )
}

#[tokio::test]
async fn a_route_past_its_limit_answers_504() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    skill(
        &folder_of(&fx, "shop-pack", '1').join("skills/checkout"),
        "# Checkout\n",
    );
    assert_eq!(
        get_past_the_limit(service, "/v1/skill-packs/skills").await,
        (
            StatusCode::GATEWAY_TIMEOUT,
            "skill_packs_timeout".to_owned()
        )
    );
}

// ----------------------------------------------------------- a skill's text

/// The text `start` holds, failing on anything else.
fn text_of_start(start: Option<SkillFileStart>) -> (Vec<u8>, bool) {
    match start {
        Some(SkillFileStart::Text { read, whole }) => (read, whole),
        Some(SkillFileStart::Binary { size }) => panic!("binary, {size} bytes"),
        None => panic!("not read"),
    }
}

/// `shop-pack` on and fetched with `checkout`, `refunds` and the folder
/// `do-checkout` named `checkout2`; `off-pack` fetched but off, with its own
/// `checkout`; a `SKILL.md` at the pack's top and in `skills/`; and a
/// `SKILL.md` outside the packs holding `OUTSIDE`. The service, and the
/// outside folder.
async fn packs_to_read(fx: &Fx) -> (SkillPacksService, std::path::PathBuf) {
    let mut off = choice("off-pack", '2');
    off.on = false;
    let service = with_fetched(
        fx,
        &[choice("shop-pack", '1'), off],
        &["shop-pack", "off-pack"],
    )
    .await;
    let shop = folder_of(fx, "shop-pack", '1');
    skill(
        &shop.join("skills/checkout"),
        "---\nname: checkout\n---\n# Checkout\n",
    );
    skill(
        &shop.join("skills/refunds"),
        "---\nname: refunds\n---\n# Refunds\n",
    );
    skill(
        &shop.join("skills/do-checkout"),
        "---\nname: checkout2\n---\n# Two\n",
    );
    put_file(&shop, "SKILL.md", "---\nname: top\n---\nTOP\n");
    put_file(&shop, "skills/SKILL.md", "---\nname: skills\n---\nSKILLS\n");
    skill(
        &folder_of(fx, "off-pack", '2').join("skills/checkout"),
        "---\nname: checkout\n---\n# Off\n",
    );
    let outside = fx.paths.home.with_file_name("outside");
    skill(&outside, "---\nname: refunds\n---\nOUTSIDE\n");
    // A skill whose `SKILL.md` is a link from the start.
    std::fs::create_dir_all(shop.join("skills/linked")).unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink(
        outside.join("SKILL.md"),
        shop.join("skills/linked/SKILL.md"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    (service, outside)
}

#[tokio::test]
async fn only_a_listed_skill_s_text_is_read() {
    let fx = Fx::new().await;
    let (service, outside) = packs_to_read(&fx).await;
    let (read, whole) = text_of_start(service.skill_file_start("shop-pack", "checkout"));
    assert_eq!(
        (read.as_slice(), whole),
        (&b"---\nname: checkout\n---\n# Checkout\n"[..], true)
    );
    let commit = "1".repeat(40);
    let shop_commit = format!("shop-pack/{commit}");
    let refused = [
        ("shop-pack", ".."),
        ("shop-pack", "skills/checkout"),
        ("shop-pack", "checkout/../refunds"),
        ("shop-pack", "check out"),
        ("shop-pack", "SKILL.md"),
        ("shop-pack", "skills"),
        ("shop-pack", "top"),
        ("shop-pack", "do-checkout"),
        ("shop-pack", "linked"),
        ("..", "checkout"),
        ("../x", "checkout"),
        (shop_commit.as_str(), "checkout"),
        ("", "checkout"),
        ("off-pack", "checkout"),
        ("no-pack", "checkout"),
    ];
    for (pack, name) in refused {
        assert!(
            service.skill_file_start(pack, name).is_none(),
            "{pack} {name}"
        );
    }
    let (two, _) = text_of_start(service.skill_file_start("shop-pack", "checkout2"));
    assert!(two.ends_with(b"# Two\n"));
    // `refunds`' file replaced by a link after the catalogue was read.
    let shop = folder_of(&fx, "shop-pack", '1');
    std::fs::remove_file(shop.join("skills/refunds/SKILL.md")).unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink(
        outside.join("SKILL.md"),
        shop.join("skills/refunds/SKILL.md"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(service.skill_file_start("shop-pack", "refunds").is_none());
    // `checkout2`'s folder replaced by a link after the catalogue was read.
    std::fs::rename(shop.join("skills/do-checkout"), shop.join("moved"))
        .unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink(&outside, shop.join("skills/do-checkout"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(service.skill_file_start("shop-pack", "checkout2").is_none());
    // The control: `checkout` is still read.
    assert!(service.skill_file_start("shop-pack", "checkout").is_some());
}

#[tokio::test]
async fn a_long_skill_file_is_read_to_its_bound() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let max = usize::try_from(crate::skills::SKILL_FILE_MAX).unwrap_or(usize::MAX);
    let sized = |name: &str, size: usize| {
        let mut text = format!("---\nname: {name}\n---\n");
        text.push_str(&"x".repeat(size - text.len()));
        skill(
            &folder_of(&fx, "shop-pack", '1').join(format!("skills/{name}")),
            &text,
        );
    };
    sized("long", 300 * 1024);
    sized("exact", max);
    sized("over", max + 1);
    let short = "---\nname: short\n---\nShort.\n";
    skill(
        &folder_of(&fx, "shop-pack", '1').join("skills/short"),
        short,
    );
    for (name, len, whole) in [
        ("long", max, false),
        ("exact", max, true),
        ("over", max, false),
        ("short", short.len(), true),
    ] {
        let (read, read_whole) = text_of_start(service.skill_file_start("shop-pack", name));
        assert_eq!((read.len(), read_whole), (len, whole), "{name}");
    }
}

#[tokio::test]
async fn a_skill_file_with_a_nul_is_binary() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    let mut bytes = b"---\nname: blob\n---\n".to_vec();
    bytes.push(0);
    bytes.resize(4096, b'x');
    let folder = folder_of(&fx, "shop-pack", '1').join("skills/blob");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(folder.join("SKILL.md"), &bytes).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        service.skill_file_start("shop-pack", "blob"),
        Some(SkillFileStart::Binary { size: 4096 })
    ));
}

#[tokio::test]
async fn the_text_route_past_its_limit_answers_504() {
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    skill(
        &folder_of(&fx, "shop-pack", '1').join("skills/checkout"),
        "# Checkout\n",
    );
    assert_eq!(
        get_past_the_limit(
            service,
            "/v1/skill-packs/skill-text?pack=shop-pack&skill=checkout"
        )
        .await,
        (
            StatusCode::GATEWAY_TIMEOUT,
            "skill_packs_timeout".to_owned()
        )
    );
}

#[tokio::test]
async fn without_a_mask_the_text_route_is_503_and_the_catalogue_has_no_descriptions() {
    use tower::ServiceExt as _;
    let fx = Fx::new().await;
    let service = with_fetched(&fx, &[choice("shop-pack", '1')], &["shop-pack"]).await;
    skill(
        &folder_of(&fx, "shop-pack", '1').join("skills/checkout"),
        "---\nname: checkout\ndescription: Use when paying.\n---\n# Checkout\n",
    );
    let routes = crate::routes::routes(SkillPackRoutes {
        skill_packs: Some(service),
        tasks: TaskScope::new(),
        mask: None,
        limit: Duration::from_secs(5),
    });
    let mut answers = Vec::new();
    for uri in [
        "/v1/skill-packs/skill-text?pack=shop-pack&skill=checkout",
        "/v1/skill-packs/skills",
    ] {
        let request = axum::http::Request::get(uri)
            .body(axum::body::Body::empty())
            .unwrap_or_else(|e| panic!("a request: {e}"));
        let answer = routes
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let status = answer.status();
        let body = axum::body::to_bytes(answer.into_body(), 64 * 1024)
            .await
            .unwrap_or_else(|e| panic!("a body: {e}"));
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        answers.push((status, value));
    }
    assert_eq!(answers[0].0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(answers[0].1["error"], "skill_packs_unavailable");
    assert_eq!(answers[1].0, StatusCode::OK);
    assert_eq!(answers[1].1["packs"][0]["skills"][0]["name"], "checkout");
    assert!(answers[1].1["packs"][0]["skills"][0]["description"].is_null());
}
