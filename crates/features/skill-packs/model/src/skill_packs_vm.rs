//! The fetch question ([`fetch_question`]) and the runtime info area's line
//! ([`runtime_info_part`]).

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::runtime_info::GivenLines;
use helmsmith_desktop_model::shell_model::ShellCore;
use helmsmith_desktop_model::times::LocalZone;
use helmsmith_protocol::skill_packs::{address_host, PackRef, SkillPackState, SkillPacks};

/// The question's title.
pub const FETCH_TITLE: &str = "Fetch skill packs";
/// The question's confirm button.
pub const FETCH_BUTTON: &str = "Fetch";
/// The question's cancel button, which declines.
pub const NOT_NOW_BUTTON: &str = "Not now";
/// The line for a daemon older than skill packs.
pub const OLDER_LINE: &str = "This runtime's daemon is older: upgrade it to use skill packs.";

/// What the fetch question says, and the pins it asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchQuestionVm {
    pub text: String,
    pub packs: Vec<PackRef>,
}

/// The question for `list` on runtime `runtime`: its packs that are on and
/// not asked about, in the list's order; `None` when there are none.
pub fn fetch_question(runtime: &str, list: &SkillPacks) -> Option<FetchQuestionVm> {
    let asked: Vec<_> = list
        .packs
        .iter()
        .filter(|status| status.choice.on && status.state == SkillPackState::NotAsked)
        .collect();
    if asked.is_empty() {
        return None;
    }
    let named: Vec<String> = asked
        .iter()
        .map(|status| format!("{} {}", status.choice.pin.pack, status.choice.pin.version))
        .collect();
    let mut hosts: Vec<String> = Vec::new();
    for status in &asked {
        let host = address_host(&status.choice.pin.address)
            .unwrap_or("this computer")
            .to_owned();
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    let count = match asked.len() {
        1 => "1 skill pack".to_owned(),
        n => format!("{n} skill packs"),
    };
    let text = format!(
        "Fetch {count} on {runtime}? {}, from {}. Packs give your Claude Code agents skills, \
         and can run hooks in their turns.",
        joined(&named),
        joined(&hosts)
    );
    let packs = asked
        .iter()
        .map(|status| PackRef {
            pack: status.choice.pin.pack.clone(),
            address: status.choice.pin.address.clone(),
            commit: status.choice.pin.commit.clone(),
        })
        .collect();
    Some(FetchQuestionVm { text, packs })
}

/// `items` joined as a sentence: "a", "a and b", "a, b and c".
pub fn joined(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// The runtime info area's line about the skill packs: the refusal the
/// daemon gave the list last pushed, else that the daemon is older, else
/// nothing.
pub fn runtime_info_part(
    core: &ShellCore,
    _now: DateTime<Utc>,
    _zone: &dyn LocalZone,
) -> GivenLines {
    let line = match (core.skill_packs_refused(), core.skill_packs_older()) {
        (Some(sentence), _) => Some(format!(
            "This runtime did not take the skill packs: {sentence}"
        )),
        (None, true) => Some(OLDER_LINE.to_owned()),
        (None, false) => None,
    };
    GivenLines {
        notes: line.into_iter().collect(),
        ..GivenLines::default()
    }
}
