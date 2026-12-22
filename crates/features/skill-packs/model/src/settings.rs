//! What Settings' Skill packs section shows: a row per pack of the
//! Workspace's list, the shown runtime's line under each, and the checks
//! of Add pack and Check for updates.

use helmsmith_protocol::skill_packs::{
    address_host, check_address, is_pack_name, AddressRule, PackTag, SkillPackChoice,
    SkillPackState, SkillPackStatus, SkillPacks, DEFAULT_PACKS,
};

/// The section's intro.
pub const INTRO: &str =
    "Skill packs give this Workspace's Claude Code agents skills. Each runtime \
                         fetches them; nothing is installed.";
/// The line under the intro.
pub const EVERY_RUNTIME: &str = "Every runtime of this Workspace takes this list; one the app \
                                 cannot reach now takes it when it next can.";
/// Add pack's refusal of a name that is not a pack name.
pub const NAME_REFUSED: &str = "A plugin name is lower-case letters, digits and hyphens.";
/// Check for updates, when there is none.
pub const ALL_NEWEST: &str = "Every pack is at its newest version.";

/// One pack's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackRowVm {
    /// "<pack> <version> · <host>".
    pub title: String,
    pub on: bool,
    /// What the shown runtime holds of it.
    pub runtime_line: String,
    /// Whether the runtime line offers Fetch.
    pub offers_fetch: bool,
    /// Only a pack the person added is removed; a default one is turned off.
    pub removable: bool,
    pub can_move_up: bool,
    pub can_move_down: bool,
}

/// The rows of `list`, with runtime `runtime`'s line from `status` (the
/// daemon's answer for the same pack and commit), or the older daemon's.
pub fn rows(
    list: &[SkillPackChoice],
    runtime: &str,
    status: Option<&SkillPacks>,
    older: bool,
) -> Vec<SkillPackRowVm> {
    let last = list.len().saturating_sub(1);
    list.iter()
        .enumerate()
        .map(|(at, choice)| {
            let pin = &choice.pin;
            let held = status.and_then(|status| {
                status.packs.iter().find(|held| {
                    held.choice.pin.pack == pin.pack && held.choice.pin.commit == pin.commit
                })
            });
            SkillPackRowVm {
                title: format!(
                    "{} {} · {}",
                    pin.pack,
                    pin.version,
                    address_host(&pin.address).unwrap_or("this computer")
                ),
                on: choice.on,
                runtime_line: runtime_line(runtime, held, older),
                offers_fetch: !older && offers_fetch(held),
                removable: !DEFAULT_PACKS.iter().any(|default| default.pack == pin.pack),
                can_move_up: at > 0,
                can_move_down: at < last,
            }
        })
        .collect()
}

/// Whether a pack in this state offers Fetch: not fetched, or failed.
fn offers_fetch(status: Option<&SkillPackStatus>) -> bool {
    match status.map(|status| status.state) {
        None | Some(SkillPackState::NotAsked | SkillPackState::NotNow | SkillPackState::Failed) => {
            true
        }
        Some(SkillPackState::Fetching | SkillPackState::Ready) => false,
    }
}

/// What runtime `runtime` holds of a pack, in one line.
pub fn runtime_line(runtime: &str, status: Option<&SkillPackStatus>, older: bool) -> String {
    if older {
        return format!("{runtime}'s daemon is older: upgrade it to use skill packs.");
    }
    match status {
        Some(status) => match status.state {
            SkillPackState::Ready => format!("Fetched on {runtime}."),
            SkillPackState::Fetching => format!("Fetching on {runtime}…"),
            SkillPackState::Failed => format!(
                "Could not fetch on {runtime}: {}",
                status.sentence.as_deref().unwrap_or("it failed.")
            ),
            SkillPackState::NotAsked | SkillPackState::NotNow => {
                format!("Not fetched on {runtime}.")
            }
        },
        None => format!("Not fetched on {runtime}."),
    }
}

/// Add pack's checks of `address` and `pack` against `list`.
///
/// # Errors
///
/// The sentence of the first that fails: the address, the name, or a name
/// already in the list.
pub fn check_new_pack(list: &[SkillPackChoice], address: &str, pack: &str) -> Result<(), String> {
    check_address(address, AddressRule::HttpsOnly).map_err(str::to_owned)?;
    if !is_pack_name(pack) {
        return Err(NAME_REFUSED.to_owned());
    }
    if list.iter().any(|choice| choice.pin.pack == pack) {
        return Err(format!("This Workspace already has a pack named {pack}."));
    }
    Ok(())
}

/// Add pack's sentence when an address has no tags a pin can take.
pub fn no_versions(address: &str) -> String {
    format!(
        "No versions found at {}.",
        address_host(address).unwrap_or("this address")
    )
}

/// The tags of `tags` whose versions are above `current`, newest first; a
/// tag that is not a version is left out.
pub fn newer_tags(current: &str, tags: &[PackTag]) -> Vec<PackTag> {
    let Some(current) = version_of(current) else {
        return Vec::new();
    };
    let mut newer: Vec<(Vec<u64>, PackTag)> = tags
        .iter()
        .filter_map(|tag| version_of(&tag.tag).map(|version| (version, tag.clone())))
        .filter(|(version, _)| *version > current)
        .collect();
    newer.sort_by(|a, b| b.0.cmp(&a.0));
    newer.into_iter().map(|(_, tag)| tag).collect()
}

/// The sentence Check for updates says of a newer tag.
pub fn update_line(pack: &str, tag: &PackTag) -> String {
    format!("{pack} {} is out.", shown_version(&tag.tag))
}

/// A tag as a pin's version: without a leading `v`.
pub fn shown_version(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// A release's numbers (a leading `v` ignored); `None` for a pre-release or
/// anything that is not a version.
fn version_of(text: &str) -> Option<Vec<u64>> {
    shown_version(text)
        .split('.')
        .map(|part| {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        })
        .collect()
}

/// One line per runtime not shown whose last side push did not end in
/// `Sent`: why it does not hold the list yet.
pub fn elsewhere_lines(
    outcomes: &[(String, helmsmith_desktop_model::link_types::SideOutcome)],
) -> Vec<String> {
    use helmsmith_desktop_model::link_types::SideOutcome;
    outcomes
        .iter()
        .filter_map(|(runtime, outcome)| match outcome {
            SideOutcome::Sent => None,
            SideOutcome::NotRunning => Some(format!(
                "{runtime} is not running; it takes this list when the app next reaches it."
            )),
            SideOutcome::NotReached => Some(format!(
                "The app cannot reach {runtime} now; it takes this list when it next can."
            )),
            SideOutcome::Older => Some(format!(
                "{runtime}'s daemon is older: upgrade it to use skill packs."
            )),
            SideOutcome::Refused(sentence) => Some(format!(
                "{runtime} did not take the skill packs: {sentence}"
            )),
        })
        .collect()
}

/// The line for a runtime another Workspace may share.
pub fn shared_runtime_line(runtime: &str, other_workspace: &str) -> String {
    format!("{runtime} is also in {other_workspace}; it uses the skill packs sent to it last.")
}
