//! The `@` mention's query, items and pick.

use helmsmith_protocol::intent::{CrewAs, FlowType, FlowTypeName};
use helmsmith_routines_model::form_vm::{CREW_LATER_TEXT, FLEET_LATER_TEXT};
use helmsmith_routines_model::mention::{
    mention_at, mention_items, pick, MentionQuery, CHIEF_OF_STAFF,
};

fn query(text: &str) -> Option<MentionQuery> {
    mention_at(text, text.len())
}

#[test]
fn an_at_after_a_space_starts_a_query() {
    let q = query("Plan the day with @chi").unwrap_or_else(|| panic!("a query"));
    assert_eq!((q.start, q.typed.as_str()), (18, "chi"));
    assert_eq!(query("@").map(|q| q.start), Some(0), "at the text's start");
    assert_eq!(query("a@b"), None, "not inside a word");
    assert_eq!(query("ping @ops-team"), None, "letters and spaces only");
    assert_eq!(
        query("line\n@chief of").map(|q| q.typed),
        Some("chief of".to_owned())
    );
    assert_eq!(
        mention_at("@chief", 3).map(|q| q.typed),
        Some("ch".to_owned()),
        "up to the caret"
    );
}

#[test]
fn items_are_filtered_by_prefix() {
    let flows = vec!["nightly".to_owned(), "notes".to_owned()];
    let names = |typed: &str| -> Vec<String> {
        mention_items(&[FlowTypeName::Solo], &flows, typed)
            .into_iter()
            .map(|item| item.name)
            .collect()
    };
    assert_eq!(names(""), [CHIEF_OF_STAFF, "nightly", "notes"]);
    assert_eq!(names("CHIEF O"), [CHIEF_OF_STAFF], "case aside");
    assert_eq!(names("ni"), ["nightly"]);
    assert!(names("ops").is_empty());
}

#[test]
fn with_solo_only_every_item_is_greyed() {
    let items = mention_items(&[FlowTypeName::Solo], &["nightly".to_owned()], "");
    assert!(items.iter().all(|item| !item.enabled));
    assert_eq!(items[0].reason, Some(CREW_LATER_TEXT));
    assert_eq!(items[1].reason, Some(FLEET_LATER_TEXT));
    assert_eq!(
        items[1].sets,
        FlowType::Fleet {
            flow_id: "nightly".into()
        }
    );
}

#[test]
fn with_crew_accepted_chief_of_staff_sets_a_new_goal() {
    let items = mention_items(&[FlowTypeName::Solo, FlowTypeName::Crew], &[], "chief");
    assert_eq!(items.len(), 1);
    assert!(items[0].enabled);
    assert_eq!(items[0].reason, None);
    assert_eq!(items[0].sets, FlowType::Crew { r#as: CrewAs::Goal });
}

#[test]
fn picking_replaces_the_query_with_the_name() {
    let text = "Résumé café @chi then more";
    let caret = text.find(" then").unwrap_or_else(|| panic!("a caret"));
    let q = mention_at(text, caret).unwrap_or_else(|| panic!("a query"));
    let item = &mention_items(&[FlowTypeName::Crew], &[], &q.typed)[0];
    let (picked, at) = pick(text, &q, item);
    assert_eq!(picked, "Résumé café Chief of staff then more");
    assert_eq!(&picked[..at], "Résumé café Chief of staff");
}
