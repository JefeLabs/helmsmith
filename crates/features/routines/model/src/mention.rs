//! The `@` mention in a routine's prompt: typed after an `@`, it offers what
//! How it's done can be set to by name (`Chief of staff`, each flow by its
//! id), and picking one sets it and leaves the plain name as text. At run
//! time a mention is only text: nothing is read from the prompt.

use std::fmt;

use helmsmith_protocol::intent::{CrewAs, FlowType, FlowTypeName};

use crate::form_vm::{CREW_LATER_TEXT, FLEET_LATER_TEXT};

/// The chief of staff's name in the menu: it sets Crew, as a new goal.
pub const CHIEF_OF_STAFF: &str = "Chief of staff";

/// A query being typed: where its `@` is (a byte offset) and what follows.
#[derive(Clone, PartialEq, Eq)]
pub struct MentionQuery {
    pub start: usize,
    pub typed: String,
}

/// The query's offset and length only: what is typed is the prompt's text.
impl fmt::Debug for MentionQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MentionQuery")
            .field("start", &self.start)
            .field("typed_len", &self.typed.len())
            .finish()
    }
}

/// The query being typed at `caret` (a byte offset): an `@` at the text's
/// start or after white space, then letters and spaces up to the caret.
pub fn mention_at(text: &str, caret: usize) -> Option<MentionQuery> {
    let before = text.get(..caret)?;
    let at = before.rfind('@')?;
    let typed = &before[at + 1..];
    if !typed.chars().all(|c| c.is_alphabetic() || c == ' ') {
        return None;
    }
    let opens = before[..at]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    opens.then(|| MentionQuery {
        start: at,
        typed: typed.to_owned(),
    })
}

/// One item of the menu: its name, what it sets, and why it is greyed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionItem {
    pub name: String,
    pub sets: FlowType,
    pub enabled: bool,
    pub reason: Option<&'static str>,
}

/// The items whose names start with `typed` (case aside): `Chief of staff`,
/// then each flow by its id; each greyed, with How it's done's reason, while
/// the daemon does not accept its flow type.
pub fn mention_items(
    flow_types: &[FlowTypeName],
    flows: &[String],
    typed: &str,
) -> Vec<MentionItem> {
    let crew = flow_types.contains(&FlowTypeName::Crew);
    let fleet = flow_types.contains(&FlowTypeName::Fleet);
    let chief = MentionItem {
        name: CHIEF_OF_STAFF.to_owned(),
        sets: FlowType::Crew { r#as: CrewAs::Goal },
        enabled: crew,
        reason: (!crew).then_some(CREW_LATER_TEXT),
    };
    let typed = typed.to_lowercase();
    std::iter::once(chief)
        .chain(flows.iter().map(|flow| MentionItem {
            name: flow.clone(),
            sets: FlowType::Fleet {
                flow_id: flow.clone(),
            },
            enabled: fleet,
            reason: (!fleet).then_some(FLEET_LATER_TEXT),
        }))
        .filter(|item| item.name.to_lowercase().starts_with(&typed))
        .collect()
}

/// The text with the query replaced by the item's name, and the caret (a
/// byte offset) after it.
pub fn pick(text: &str, query: &MentionQuery, item: &MentionItem) -> (String, usize) {
    let end = query.start + 1 + query.typed.len();
    let mut out = String::with_capacity(text.len() + item.name.len());
    out.push_str(&text[..query.start]);
    out.push_str(&item.name);
    let caret = out.len();
    out.push_str(text.get(end..).unwrap_or_default());
    (out, caret)
}
