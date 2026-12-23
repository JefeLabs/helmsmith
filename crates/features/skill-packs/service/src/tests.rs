use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::skill_packs::{AddressRule, FetchAnswer, SkillPackState};
use tempfile::TempDir;

use crate::rows::tests::{choice, set_row};
use crate::rows::SkillPackRows;
use crate::{PackFolder, SkillPacksConfig, SkillPacksError, SkillPacksService};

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
