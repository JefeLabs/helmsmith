//! The Skills view's rules: a pack's card, the listing, where a pack comes
//! from, which catalogue entry belongs to which pin, and a pack's page with
//! where it is used.

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::full_view_vm::CardStatus;
use helmsmith_desktop_model::words::NOT_CONNECTED_TEXT;
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Isolation};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::{
    Content, Intent, IntentKind, IntentState, Phase, Seed, SeedSource,
};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::skill_packs::{
    default_choices, PackSkill, PackSkills, RoleName, SkillCatalog, SkillPackChoice, SkillPackPin,
    SkillPackState, SkillPackStatus, SkillPacks, WorkRole,
};
use helmsmith_skill_packs_model::skill_packs_vm::OLDER_LINE;
use helmsmith_skill_packs_model::skills_vm::{
    added_line, built_in_line, cards_heading, every_agent_ready_line, every_agent_unfetched_line,
    fetch_failed_line, fetch_to_see_line, fetched_line, fetching_line, more_line, not_fetched_line,
    origin, pack_card, pack_page, pack_read, pack_uses, role_label, skill_count, skills_listing,
    state_line, without_front_matter, CatalogRead, ListRead, PackOrigin, PackRead, UseVm,
    AGENTS_NONE_TEXT, FETCHING_STATUS, FETCH_FAILED_STATUS, FLOWS_USE_TEXT, INTENTS_NONE_TEXT,
    LIST_FAILED_TEXT, LIST_READING_TEXT, NOT_FETCHED_STATUS, NOT_NOW_STATUS, NOT_READ_COUNT_TEXT,
    OFF_COUNT_TEXT, OFF_EVERY_AGENT_TEXT, OFF_STATE_TEXT, OFF_STATUS, OLDER_SKILLS_TEXT,
    PACK_EXPLAINER, READING_SKILLS_TEXT, READY_STATUS, READ_FAILED_TEXT, SKILLS_LABEL, USES_SHOWN,
};

const RUNTIME: &str = "this Mac";
const SHOP_COMMIT: &str = "5555555555555555555555555555555555555555";

fn status(choice: SkillPackChoice, state: SkillPackState) -> SkillPackStatus {
    SkillPackStatus {
        choice,
        state,
        sentence: None,
        fetched_at: None,
    }
}

fn shop_choice() -> SkillPackChoice {
    SkillPackChoice {
        pin: SkillPackPin {
            pack: "shop-pack".to_owned(),
            address: "https://git.example.com/shop/shop-pack.git".to_owned(),
            version: "1.0.0".to_owned(),
            commit: SHOP_COMMIT.to_owned(),
        },
        on: true,
    }
}

fn shop(state: SkillPackState) -> SkillPackStatus {
    status(shop_choice(), state)
}

fn superpowers(state: SkillPackState) -> SkillPackStatus {
    status(default_choices()[0].clone(), state)
}

fn off(mut status: SkillPackStatus) -> SkillPackStatus {
    status.choice.on = false;
    status
}

fn skill(name: &str, roles: &[WorkRole]) -> PackSkill {
    PackSkill {
        name: name.to_owned(),
        description: Some(format!("Use when doing {name}.")),
        roles: roles.to_vec(),
    }
}

fn entry(status: &SkillPackStatus, skills: Vec<PackSkill>) -> PackSkills {
    PackSkills {
        pack: status.choice.pin.pack.clone(),
        read: true,
        commit: Some(status.choice.pin.commit.clone()),
        description: Some(format!("Skills of {}.", status.choice.pin.pack)),
        skills,
    }
}

/// The shop pack's entry: `checkout` for builders, `refunds` for none.
fn shop_entry() -> PackSkills {
    entry(
        &shop(SkillPackState::Ready),
        vec![
            skill("checkout", &[WorkRole::Builder]),
            skill("refunds", &[]),
        ],
    )
}

fn catalog(packs: Vec<PackSkills>) -> CatalogRead {
    CatalogRead::Read(SkillCatalog { packs })
}

fn read_of<'a>(status: &SkillPackStatus, catalog: &'a CatalogRead) -> PackRead<'a> {
    pack_read(status, catalog)
}

fn at() -> DateTime<Utc> {
    "2026-12-01T09:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"))
}

fn agent(name: &str, role: Option<&str>, intent: Option<IntentId>) -> Agent {
    Agent {
        id: AgentId::new(),
        name: name.to_owned(),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: 100.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/tmp/wt".into(),
        branch: None,
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: at(),
        closed_at: None,
        intent_id: intent,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        in_cli: None,
        role: role.and_then(RoleName::new),
    }
}

fn intent(slug: &str, role: Option<&str>, skills: &[&str]) -> Intent {
    Intent {
        id: IntentId::new(),
        repo_id: RepoId::new(),
        more_repo_ids: Vec::new(),
        slug: slug.to_owned(),
        state: IntentState::Sent,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: String::new(),
            kind: None,
        },
        content: Content {
            title: slug.to_owned(),
            kind: IntentKind::Enhancement,
            current_behavior: String::new(),
            questions: Vec::new(),
            preconditions: Vec::new(),
            criteria: Vec::new(),
            stories: Vec::new(),
            depends_on: Vec::new(),
        },
        agent_id: None,
        created_at: at(),
        updated_at: at(),
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin: None,
        program: None,
        flow_run_id: None,
        parent_intent_id: None,
        group_id: None,
        role: role.and_then(RoleName::new),
        references: Vec::new(),
        skills: skills.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn chip(text: &str, token: &'static str) -> Option<CardStatus> {
    Some(CardStatus {
        text: text.to_owned(),
        token,
    })
}

fn texts(uses: &[UseVm]) -> Vec<&str> {
    uses.iter().map(|use_| use_.text.as_str()).collect()
}

#[test]
fn a_ready_pack_s_card_says_its_description_count_and_origin() {
    let pack = superpowers(SkillPackState::Ready);
    let skills = (0..14).map(|n| skill(&format!("s{n}"), &[])).collect();
    let held = catalog(vec![entry(&pack, skills)]);
    let card = pack_card(&pack, read_of(&pack, &held));
    assert_eq!(card.id, "superpowers");
    assert_eq!(card.name, "superpowers");
    assert_eq!(
        card.lines,
        vec![
            "Skills of superpowers.".to_owned(),
            "14 skills".to_owned(),
            "Built-in · 7.0.2".to_owned(),
        ]
    );
    assert_eq!(card.status, chip(READY_STATUS, "status-ok"));
    assert!(card.opens);
    assert!(!card.muted);
    assert!(!card.pinned);
}

#[test]
fn one_skill_is_said_in_the_singular() {
    assert_eq!(skill_count(1), "1 skill");
    assert_eq!(skill_count(2), "2 skills");
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![entry(&pack, vec![skill("checkout", &[])])]);
    let card = pack_card(&pack, read_of(&pack, &held));
    assert_eq!(card.lines.get(1).map(String::as_str), Some("1 skill"));
}

#[test]
fn each_state_has_its_chip_and_off_is_muted() {
    let cases = [
        (SkillPackState::Ready, READY_STATUS, "status-ok"),
        (SkillPackState::Fetching, FETCHING_STATUS, "status-info"),
        (SkillPackState::NotAsked, NOT_FETCHED_STATUS, "status-warn"),
        (SkillPackState::NotNow, NOT_NOW_STATUS, "status-info"),
        (SkillPackState::Failed, FETCH_FAILED_STATUS, "status-error"),
    ];
    for (state, text, token) in cases {
        let card = pack_card(&shop(state), PackRead::NotRead);
        assert_eq!(card.status, chip(text, token), "{state:?}");
        assert!(!card.muted, "{state:?}");
        assert!(card.opens, "{state:?}");
    }
    let card = pack_card(&off(shop(SkillPackState::Ready)), PackRead::NotRead);
    assert_eq!(card.status, chip(OFF_STATUS, "status-info"));
    assert!(card.muted);
    assert!(card.opens);
}

#[test]
fn a_pack_not_read_says_so_on_its_card() {
    let card = pack_card(&shop(SkillPackState::NotAsked), PackRead::NotRead);
    assert_eq!(
        card.lines,
        vec![
            NOT_READ_COUNT_TEXT.to_owned(),
            added_line("git.example.com", "1.0.0"),
        ]
    );
}

#[test]
fn a_card_says_reading_while_the_catalogue_reads_and_off_says_so() {
    let pack = shop(SkillPackState::Ready);
    let card = pack_card(&pack, read_of(&pack, &CatalogRead::Reading));
    assert_eq!(
        card.lines.first().map(String::as_str),
        Some(READING_SKILLS_TEXT)
    );
    let card = pack_card(&off(pack), PackRead::NotRead);
    assert_eq!(card.lines.first().map(String::as_str), Some(OFF_COUNT_TEXT));
}

#[test]
fn an_entry_of_another_commit_reads_as_reading() {
    let pack = shop(SkillPackState::Ready);
    let mut stale = shop_entry();
    stale.commit = Some("6".repeat(40));
    let held = catalog(vec![stale]);
    assert!(matches!(read_of(&pack, &held), PackRead::Reading));
    let held = catalog(vec![shop_entry()]);
    assert!(matches!(read_of(&pack, &held), PackRead::Read(_)));
    let not_read = PackSkills {
        pack: "shop-pack".to_owned(),
        read: false,
        commit: None,
        description: None,
        skills: Vec::new(),
    };
    let held = catalog(vec![not_read]);
    let fetching = shop(SkillPackState::Fetching);
    assert!(matches!(read_of(&fetching, &held), PackRead::NotRead));
    assert!(matches!(
        read_of(&pack, &CatalogRead::Failed),
        PackRead::NotRead
    ));
    assert!(matches!(
        read_of(&pack, &CatalogRead::Older),
        PackRead::NotRead
    ));
}

#[test]
fn an_added_pack_names_its_host() {
    let pack = shop(SkillPackState::Ready);
    assert_eq!(
        origin(&pack.choice.pin),
        PackOrigin::Added {
            host: "git.example.com".to_owned()
        }
    );
    let card = pack_card(&pack, PackRead::NotRead);
    assert_eq!(
        card.lines.last(),
        Some(&added_line("git.example.com", "1.0.0"))
    );
    assert_eq!(
        added_line("git.example.com", "1.0.0"),
        "Added from git.example.com · 1.0.0"
    );
    let mut local = shop_choice().pin;
    local.address = "file:///tmp/shop-pack".to_owned();
    assert_eq!(
        origin(&local),
        PackOrigin::Added {
            host: "this computer".to_owned()
        }
    );
    let mut elsewhere = default_choices()[0].pin.clone();
    elsewhere.address = "https://git.example.com/superpowers.git".to_owned();
    assert_ne!(origin(&elsewhere), PackOrigin::BuiltIn);
    assert_eq!(origin(&default_choices()[0].pin), PackOrigin::BuiltIn);
    assert_eq!(built_in_line("7.0.2"), "Built-in · 7.0.2");
}

#[test]
fn the_listing_says_reading_older_not_connected_and_a_failed_read() {
    let list = SkillPacks {
        packs: vec![shop(SkillPackState::Ready)],
    };
    let held = catalog(vec![shop_entry()]);

    let listing = skills_listing(ListRead::Read(&list), &held, false, false);
    assert_eq!(listing.notes, vec![NOT_CONNECTED_TEXT.to_owned()]);
    assert!(!listing.read && !listing.failed);

    let listing = skills_listing(ListRead::Reading, &held, true, true);
    assert_eq!(listing.notes, vec![OLDER_LINE.to_owned()]);
    assert!(!listing.read && !listing.failed);

    let listing = skills_listing(ListRead::Reading, &held, true, false);
    assert_eq!(listing.notes, vec![LIST_READING_TEXT.to_owned()]);
    assert!(!listing.read && !listing.failed && listing.items.is_empty());

    let listing = skills_listing(ListRead::Failed, &held, true, false);
    assert_eq!(listing.notes, vec![LIST_FAILED_TEXT.to_owned()]);
    assert!(!listing.read && listing.failed);

    let listing = skills_listing(ListRead::Read(&list), &held, true, false);
    assert!(listing.notes.is_empty());
    assert!(listing.read && !listing.failed);
    assert_eq!(listing.items.len(), 1);

    let listing = skills_listing(ListRead::Read(&list), &CatalogRead::Reading, true, false);
    assert!(listing.notes.is_empty() && listing.read && !listing.failed);

    let listing = skills_listing(ListRead::Read(&list), &CatalogRead::Failed, true, false);
    assert_eq!(listing.notes, vec![READ_FAILED_TEXT.to_owned()]);
    assert!(listing.read && listing.failed);
    assert_eq!(listing.items.len(), 1);

    let listing = skills_listing(ListRead::Read(&list), &CatalogRead::Older, true, false);
    assert_eq!(listing.notes, vec![OLDER_SKILLS_TEXT.to_owned()]);
    assert!(listing.read && !listing.failed);
    let first = listing.items.first().and_then(|card| card.lines.first());
    assert_eq!(first.map(String::as_str), Some(NOT_READ_COUNT_TEXT));
}

#[test]
fn agents_and_intents_using_a_pack_are_named_with_their_skills() {
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let mercury = agent("Mercury", Some("builder"), None);
    let fix = intent("fix-login", None, &["shop-pack:refunds"]);
    let review = intent("review-cart", Some("builder"), &[]);
    let mut gone = intent("old-work", None, &["shop-pack:checkout"]);
    gone.state = IntentState::Resolved;
    let mut closed = agent("Venus", Some("builder"), None);
    closed.closed_at = Some(at());
    let uses = pack_uses(
        &pack,
        read_of(&pack, &held),
        RUNTIME,
        &[&mercury, &closed],
        &[&fix, &review, &gone],
    );
    assert_eq!(texts(&uses.agents), vec!["Mercury, Builder: checkout"]);
    assert_eq!(
        texts(&uses.intents),
        vec!["fix-login: refunds", "review-cart: checkout"]
    );
    assert_eq!(uses.agents_none, None);
    assert_eq!(uses.intents_none, None);
    assert_eq!(uses.intents_more, None);
}

#[test]
fn an_agent_with_a_custom_role_or_none_is_worded_so() {
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let named = intent("fix-login", Some("shopkeeper"), &["shop-pack:checkout"]);
    let keeper = agent("Venus", Some("shopkeeper"), Some(named.id));
    let plain_intent = intent("tidy", None, &["shop-pack:checkout"]);
    let mercury = agent("Mercury", None, Some(plain_intent.id));
    let uses = pack_uses(
        &pack,
        read_of(&pack, &held),
        RUNTIME,
        &[&keeper, &mercury],
        &[&named, &plain_intent],
    );
    assert_eq!(
        texts(&uses.agents),
        vec!["Venus, shopkeeper: checkout", "Mercury: checkout"]
    );
    assert_eq!(role_label(WorkRole::ChiefOfStaff), "Chief of staff");
    assert_eq!(role_label(WorkRole::Researcher), "Researcher");
}

#[test]
fn an_intent_s_named_skills_win_over_its_role() {
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let other = intent("fix-login", Some("builder"), &["other:x"]);
    let uses = pack_uses(&pack, read_of(&pack, &held), RUNTIME, &[], &[&other]);
    assert!(uses.intents.is_empty());
    assert_eq!(uses.intents_none.as_deref(), Some(INTENTS_NONE_TEXT));
}

#[test]
fn an_agent_s_intent_s_named_skills_win_over_its_role() {
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let other = intent("fix-login", Some("builder"), &["other:x"]);
    let mercury = agent("Mercury", Some("builder"), Some(other.id));
    let uses = pack_uses(
        &pack,
        read_of(&pack, &held),
        RUNTIME,
        &[&mercury],
        &[&other],
    );
    assert!(uses.agents.is_empty());
    assert_eq!(uses.agents_none.as_deref(), Some(AGENTS_NONE_TEXT));

    let own = intent("fix-login", Some("builder"), &[]);
    let mercury = agent("Mercury", Some("builder"), Some(own.id));
    let uses = pack_uses(&pack, read_of(&pack, &held), RUNTIME, &[&mercury], &[&own]);
    assert_eq!(texts(&uses.agents), vec!["Mercury, Builder: checkout"]);

    let mut resolved = intent("fix-login", Some("builder"), &["other:x"]);
    resolved.state = IntentState::Resolved;
    let mercury = agent("Mercury", Some("builder"), Some(resolved.id));
    let uses = pack_uses(
        &pack,
        read_of(&pack, &held),
        RUNTIME,
        &[&mercury],
        &[&resolved],
    );
    assert!(uses.agents.is_empty());
}

#[test]
fn a_pack_not_read_still_lists_the_intents_naming_it() {
    let pack = shop(SkillPackState::NotAsked);
    let fix = intent("fix-login", None, &["shop-pack:refunds"]);
    let by_role = intent("build", Some("builder"), &[]);
    let mercury = agent("Mercury", Some("builder"), None);
    let uses = pack_uses(
        &pack,
        PackRead::NotRead,
        RUNTIME,
        &[&mercury],
        &[&fix, &by_role],
    );
    assert_eq!(texts(&uses.intents), vec!["fix-login: refunds"]);
    assert!(uses.agents.is_empty());
}

#[test]
fn more_than_ten_intents_are_cut_with_and_n_more() {
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let many: Vec<Intent> = (0..12)
        .map(|n| intent(&format!("work-{n}"), None, &["shop-pack:refunds"]))
        .collect();
    let refs: Vec<&Intent> = many.iter().collect();
    let uses = pack_uses(&pack, read_of(&pack, &held), RUNTIME, &[], &refs);
    assert_eq!(uses.intents.len(), USES_SHOWN);
    assert_eq!(
        uses.intents.first().map(|use_| use_.text.as_str()),
        Some("work-0: refunds")
    );
    assert_eq!(uses.intents_more, Some(more_line(2)));
    assert_eq!(more_line(2), "and 2 more");
}

#[test]
fn nobody_using_it_says_so_and_flows_have_their_line() {
    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let uses = pack_uses(&pack, read_of(&pack, &held), RUNTIME, &[], &[]);
    assert_eq!(uses.agents_none.as_deref(), Some(AGENTS_NONE_TEXT));
    assert_eq!(uses.intents_none.as_deref(), Some(INTENTS_NONE_TEXT));
    assert_eq!(uses.flows, FLOWS_USE_TEXT);
}

#[test]
fn the_every_agent_line_follows_on_ready_and_off() {
    let line = |status: &SkillPackStatus| {
        pack_uses(status, PackRead::NotRead, RUNTIME, &[], &[]).every_agent
    };
    assert_eq!(
        line(&shop(SkillPackState::Ready)),
        every_agent_ready_line(RUNTIME)
    );
    assert!(every_agent_ready_line(RUNTIME).starts_with("Claude Code agents on this Mac get"));
    assert_eq!(
        line(&shop(SkillPackState::NotAsked)),
        every_agent_unfetched_line(RUNTIME)
    );
    assert!(every_agent_unfetched_line(RUNTIME).contains(RUNTIME));
    assert_eq!(
        line(&off(shop(SkillPackState::Ready))),
        OFF_EVERY_AGENT_TEXT
    );
}

#[test]
fn the_page_says_each_state_s_line() {
    let cases = [
        (shop(SkillPackState::Ready), fetched_line(RUNTIME)),
        (shop(SkillPackState::NotAsked), not_fetched_line(RUNTIME)),
        (shop(SkillPackState::NotNow), not_fetched_line(RUNTIME)),
        (shop(SkillPackState::Fetching), fetching_line(RUNTIME)),
        (off(shop(SkillPackState::Ready)), OFF_STATE_TEXT.to_owned()),
    ];
    for (status, line) in cases {
        assert_eq!(state_line(&status, RUNTIME), line, "{:?}", status.state);
    }
    for line in [
        fetched_line(RUNTIME),
        not_fetched_line(RUNTIME),
        fetching_line(RUNTIME),
    ] {
        assert!(line.contains(RUNTIME), "{line}");
    }
    let mut failed = shop(SkillPackState::Failed);
    failed.sentence = Some("The address did not answer.".to_owned());
    assert_eq!(
        state_line(&failed, RUNTIME),
        fetch_failed_line("The address did not answer.")
    );

    let pack = shop(SkillPackState::Ready);
    let held = catalog(vec![shop_entry()]);
    let page = pack_page(&pack, read_of(&pack, &held), RUNTIME, &[], &[]);
    assert_eq!(page.title, "shop-pack");
    assert_eq!(page.explainer, PACK_EXPLAINER);
    assert_eq!(page.state_line, fetched_line(RUNTIME));
    assert_eq!(
        page.skills
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        vec!["checkout", "refunds"]
    );
    assert_eq!(
        page.skills
            .first()
            .and_then(|row| row.description.as_deref()),
        Some("Use when doing checkout.")
    );
    assert_eq!(page.not_read, None);

    let page = pack_page(
        &shop(SkillPackState::NotAsked),
        PackRead::NotRead,
        RUNTIME,
        &[],
        &[],
    );
    assert!(page.skills.is_empty());
    assert_eq!(page.not_read, Some(fetch_to_see_line(RUNTIME)));
    assert!(fetch_to_see_line(RUNTIME).contains(RUNTIME));
}

#[test]
fn the_front_matter_is_left_out_of_the_shown_text() {
    assert_eq!(
        without_front_matter("---\nname: checkout\n---\n# Checkout\n"),
        "# Checkout\n"
    );
    assert_eq!(without_front_matter("# Checkout\n"), "# Checkout\n");
    assert_eq!(
        without_front_matter("---\nname: checkout\n"),
        "---\nname: checkout\n"
    );
}

#[test]
fn the_label_heads_the_cards() {
    assert_eq!(SKILLS_LABEL, "Skills & Tools");
    assert_eq!(cards_heading(RUNTIME), "Skills & Tools on this Mac");
}
