//! Skill packs: Claude Code plugins a runtime's daemon fetches at a pinned
//! commit and names on each turn that can take them.
//!
//! A pack's name, commit and version label each name a folder or reach a
//! command line, so each is checked here, by one rule for the daemon and the
//! app, before anything uses it.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The most packs one list may hold.
pub const MAX_PACKS: usize = 16;

/// The longest address taken, in bytes.
const MAX_ADDRESS_BYTES: usize = 512;

/// The longest pack name and the longest version label, in characters.
const MAX_NAME_CHARS: usize = 64;

/// Why an address is refused, whatever was wrong with it. The address itself
/// is never repeated.
pub const ADDRESS_REFUSED: &str = "Use an https:// address with no user name, query or fragment.";

/// Where a pack comes from and the commit it is pinned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SkillPackPin {
    /// The plugin's name, which is also its folder's.
    pub pack: String,
    /// The git address of the repository holding the plugin at its top.
    pub address: String,
    /// A label for the commit: its tag, or the plugin manifest's version.
    pub version: String,
    /// The full commit id, 40 lower-case hex digits.
    pub commit: String,
}

/// A pack in the list, and whether it is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SkillPackChoice {
    #[serde(flatten)]
    pub pin: SkillPackPin,
    pub on: bool,
}

/// The body of `PUT /v1/skill-packs`: the whole list, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PutSkillPacksRequest {
    pub packs: Vec<SkillPackChoice>,
}

/// Where a pack's pin stands on this runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SkillPackState {
    /// The person has not been asked about this pin.
    NotAsked,
    /// The person said "Not now" to this pin.
    NotNow,
    /// Its fetch is running.
    Fetching,
    /// Fetched and checked; a turn can take it.
    Ready,
    /// Its fetch failed, or its fetched copy is gone.
    Failed,
}

/// A pack in the list, with where it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SkillPackStatus {
    #[serde(flatten)]
    pub choice: SkillPackChoice,
    pub state: SkillPackState,
    /// Why it failed, in one sentence.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub sentence: Option<String>,
    /// When its pin was fetched.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// The answer of `GET` and `PUT /v1/skill-packs`, and of the fetch route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SkillPacks {
    pub packs: Vec<SkillPackStatus>,
}

/// The person's answer to the fetch question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FetchAnswer {
    Fetch,
    NotNow,
}

/// One pin the person answered for: a pack, the address the question named
/// and its commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PackRef {
    pub pack: String,
    pub address: String,
    pub commit: String,
}

/// The body of `POST /v1/skill-packs/fetch`: the answer, and the exact pins
/// the question showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FetchSkillPacksRequest {
    pub answer: FetchAnswer,
    pub packs: Vec<PackRef>,
}

/// The body of `POST /v1/skill-packs/tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PackTagsRequest {
    pub address: String,
}

/// One tag of a pack's repository and the commit it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PackTag {
    pub tag: String,
    pub commit: String,
}

/// A pack repository's tags, newest version first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PackTags {
    pub tags: Vec<PackTag>,
}

/// The part an agent plays in a piece of work, which names the skills it is
/// pointed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WorkRole {
    ChiefOfStaff,
    Designer,
    Checker,
    Planner,
    Builder,
    Reviewer,
    Merger,
    Researcher,
}

impl WorkRole {
    /// Its word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            Self::ChiefOfStaff => "chief_of_staff",
            Self::Designer => "designer",
            Self::Checker => "checker",
            Self::Planner => "planner",
            Self::Builder => "builder",
            Self::Reviewer => "reviewer",
            Self::Merger => "merger",
            Self::Researcher => "researcher",
        }
    }
}

/// Which addresses a pack may come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressRule {
    /// `https://` only: the daemon's rule.
    HttpsOnly,
    /// `https://`, and `file://` for a repository on this computer: tests only.
    AlsoFile,
}

/// Checks that `address` is a plain address git may fetch from: `https://`
/// (or `file://` under [`AddressRule::AlsoFile`]), at most 512 bytes, ASCII
/// with no whitespace, no user name, query or fragment, a host of letters,
/// digits, dots and hyphens with an optional port, and a path.
///
/// # Errors
///
/// [`ADDRESS_REFUSED`] for any address that fails one of those.
pub fn check_address(address: &str, rule: AddressRule) -> Result<(), &'static str> {
    let (rest, file) = if let Some(rest) = address.strip_prefix("https://") {
        (rest, false)
    } else if let (Some(rest), AddressRule::AlsoFile) = (address.strip_prefix("file://"), rule) {
        (rest, true)
    } else {
        return Err(ADDRESS_REFUSED);
    };
    if address.len() > MAX_ADDRESS_BYTES
        || !address.bytes().all(|b| b.is_ascii_graphic())
        || address.contains(['?', '#'])
    {
        return Err(ADDRESS_REFUSED);
    }
    let Some((authority, path)) = rest.split_once('/') else {
        return Err(ADDRESS_REFUSED);
    };
    let authority_ok = if file {
        authority.is_empty() || is_host(authority)
    } else {
        is_authority(authority)
    };
    if !authority_ok || path.is_empty() {
        return Err(ADDRESS_REFUSED);
    }
    Ok(())
}

/// A host of `[A-Za-z0-9.-]`, then an optional `:<port>` of digits.
fn is_authority(authority: &str) -> bool {
    match authority.split_once(':') {
        Some((host, port)) => {
            is_host(host) && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
        }
        None => is_host(authority),
    }
}

fn is_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// The host of an `https://` address that passes [`check_address`], without
/// its port, as the fetch question shows it. `None` for a `file://` address
/// and for any address that does not pass.
pub fn address_host(address: &str) -> Option<&str> {
    check_address(address, AddressRule::HttpsOnly).ok()?;
    let authority = address.strip_prefix("https://")?.split('/').next()?;
    authority.split(':').next()
}

/// Whether `name` can name a pack and its folder: 1 to 64 lower-case letters,
/// digits and hyphens, starting and ending with a letter or digit.
pub fn is_pack_name(name: &str) -> bool {
    let lower_or_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let bytes = name.as_bytes();
    match (bytes.first(), bytes.last()) {
        (Some(&first), Some(&last)) => {
            bytes.len() <= MAX_NAME_CHARS
                && lower_or_digit(first)
                && lower_or_digit(last)
                && bytes.iter().all(|&b| lower_or_digit(b) || b == b'-')
        }
        _ => false,
    }
}

/// Whether `commit` is a full commit id: exactly 40 lower-case hex digits.
pub fn is_commit(commit: &str) -> bool {
    commit.len() == 40
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `label` can be a pin's version: 1 to 64 of letters, digits, `.`,
/// `_`, `+` and `-`, not starting with `-` or `.`.
pub fn is_version_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    match bytes.first() {
        Some(&first) => {
            bytes.len() <= MAX_NAME_CHARS
                && first != b'-'
                && first != b'.'
                && bytes
                    .iter()
                    .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
        }
        None => false,
    }
}

/// Checks a whole list of packs, in order, and answers its first problem.
///
/// # Errors
///
/// One sentence for the first problem found: too many packs, a name that is
/// not a pack name, a name used twice, a refused address, a commit that is
/// not a full commit id or a version that is not a version label. No sentence
/// repeats a refused text other than a pack name already checked.
pub fn check_list(packs: &[SkillPackChoice], rule: AddressRule) -> Result<(), String> {
    if packs.len() > MAX_PACKS {
        return Err(format!("At most {MAX_PACKS} skill packs can be chosen."));
    }
    for (index, choice) in packs.iter().enumerate() {
        let pin = &choice.pin;
        if !is_pack_name(&pin.pack) {
            return Err(format!(
                "Pack {} is not a pack name: lower-case letters, digits and hyphens.",
                index + 1
            ));
        }
        if packs[..index]
            .iter()
            .any(|earlier| earlier.pin.pack == pin.pack)
        {
            return Err(format!("Two packs are named {}.", pin.pack));
        }
        check_address(&pin.address, rule).map_err(str::to_owned)?;
        if !is_commit(&pin.commit) {
            return Err(format!(
                "The commit of {} is not a full commit id.",
                pin.pack
            ));
        }
        if !is_version_label(&pin.version) {
            return Err(format!("The version of {} is not a version.", pin.pack));
        }
    }
    Ok(())
}

/// A pack the catalogue offers before the person chooses any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillPackDefault {
    pub pack: &'static str,
    pub address: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
}

/// The default packs, in their order: each the official marketplace's address,
/// pinned to its release tag's commit, with that tag's version.
pub const DEFAULT_PACKS: [SkillPackDefault; 2] = [
    SkillPackDefault {
        pack: "superpowers",
        address: "https://github.com/obra/superpowers.git",
        version: "7.0.2",
        commit: "22f0b463e7a5e579904dd6211a520321035526f7",
    },
    SkillPackDefault {
        pack: "mattpocock-skills",
        address: "https://github.com/mattpocock/skills.git",
        version: "1.3.1",
        commit: "24fe0ef7737efae15c87225755e9f6f5965e4888",
    },
];

/// [`DEFAULT_PACKS`] as a list, in order, each on.
pub fn default_choices() -> Vec<SkillPackChoice> {
    DEFAULT_PACKS
        .iter()
        .map(|default| SkillPackChoice {
            pin: SkillPackPin {
                pack: default.pack.to_owned(),
                address: default.address.to_owned(),
                version: default.version.to_owned(),
                commit: default.commit.to_owned(),
            },
            on: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(name: &str) -> SkillPackChoice {
        SkillPackChoice {
            pin: SkillPackPin {
                pack: name.to_owned(),
                address: format!("https://git.example/shop/{name}.git"),
                version: "1.0.0".to_owned(),
                commit: "0".repeat(40),
            },
            on: true,
        }
    }

    #[test]
    fn an_address_is_plain_https_with_no_user_query_or_fragment() {
        for good in [
            "https://github.com/shop/shop-pack.git",
            "https://git.example/a/b",
        ] {
            assert_eq!(
                check_address(good, AddressRule::HttpsOnly),
                Ok(()),
                "{good}"
            );
        }
        for bad in [
            "-uhttps://x",
            "http://github.com/a",
            "ssh://git@github.com/a",
            "git://h/a",
            "https://user@github.com/a",
            "https://github.com/a?x=1",
            "https://github.com/a#b",
            "https://github.com/a b",
            "https://",
            "file:///tmp/shop-pack",
            "https://git\\hub.com/a",
            "https://h%2e.com/a",
            "https://h_1.com/a",
        ] {
            assert_eq!(
                check_address(bad, AddressRule::HttpsOnly),
                Err(ADDRESS_REFUSED),
                "{bad}"
            );
        }
        assert_eq!(
            check_address("file:///tmp/shop-pack", AddressRule::AlsoFile),
            Ok(())
        );
        assert!(check_address(
            &format!("https://h/{}", "a".repeat(600)),
            AddressRule::HttpsOnly
        )
        .is_err());
    }

    #[test]
    fn names_commits_and_versions_are_never_paths() {
        assert!(
            is_pack_name("superpowers")
                && is_pack_name("mattpocock-skills")
                && is_pack_name("shop-pack")
        );
        let long = "a".repeat(65);
        for bad in ["", "..", "a/b", "Shop", "-a", "a-", "a_b", long.as_str()] {
            assert!(!is_pack_name(bad), "{bad}");
        }
        assert!(is_commit(&"a".repeat(40)));
        for bad in ["A".repeat(40), "a".repeat(39), "g".repeat(40)] {
            assert!(!is_commit(&bad));
        }
        assert!(is_version_label("7.0.2") && is_version_label("v1.4.0-rc.1"));
        for bad in ["", "-x", ".x", "a/b", "1 2"] {
            assert!(!is_version_label(bad), "{bad}");
        }
    }

    #[test]
    fn a_list_is_refused_whole_with_its_first_problem() {
        let mut list = default_choices();
        assert_eq!(check_list(&list, AddressRule::HttpsOnly), Ok(()));
        list.push(list[0].clone());
        assert_eq!(
            check_list(&list, AddressRule::HttpsOnly),
            Err("Two packs are named superpowers.".to_owned())
        );
        let many: Vec<_> = (0..17).map(|i| choice(&format!("p{i}"))).collect();
        assert_eq!(
            check_list(&many, AddressRule::HttpsOnly),
            Err("At most 16 skill packs can be chosen.".to_owned())
        );
    }

    #[test]
    fn each_refusal_of_a_list_says_its_own_sentence() {
        let mut bad_name = vec![choice("shop-pack"), choice("..")];
        assert_eq!(
            check_list(&bad_name, AddressRule::HttpsOnly),
            Err("Pack 2 is not a pack name: lower-case letters, digits and hyphens.".to_owned())
        );
        bad_name.truncate(1);
        bad_name[0].pin.address = "ssh://git.example/shop".to_owned();
        assert_eq!(
            check_list(&bad_name, AddressRule::HttpsOnly),
            Err(ADDRESS_REFUSED.to_owned())
        );
        let mut bad_commit = choice("shop-pack");
        bad_commit.pin.commit = "A".repeat(40);
        assert_eq!(
            check_list(&[bad_commit], AddressRule::HttpsOnly),
            Err("The commit of shop-pack is not a full commit id.".to_owned())
        );
        let mut bad_version = choice("shop-pack");
        bad_version.pin.version = "../x".to_owned();
        assert_eq!(
            check_list(&[bad_version], AddressRule::HttpsOnly),
            Err("The version of shop-pack is not a version.".to_owned())
        );
        assert_eq!(check_list(&[], AddressRule::HttpsOnly), Ok(()));
    }

    #[test]
    fn the_defaults_are_superpowers_then_mattpocock_skills_both_on_and_well_formed() {
        let d = default_choices();
        assert_eq!(
            d.iter().map(|c| c.pin.pack.as_str()).collect::<Vec<_>>(),
            ["superpowers", "mattpocock-skills"]
        );
        assert!(d.iter().all(|c| c.on));
        assert_eq!(check_list(&d, AddressRule::HttpsOnly), Ok(()));
        assert!(d
            .iter()
            .all(|c| address_host(&c.pin.address) == Some("github.com")));
    }

    #[test]
    fn the_host_is_the_one_git_contacts_and_a_file_address_has_none() {
        assert_eq!(
            address_host("https://git.example:8443/shop/a"),
            Some("git.example")
        );
        assert_eq!(address_host("file:///tmp/shop-pack"), None);
        assert_eq!(address_host("https://user@github.com/a"), None);
    }

    #[test]
    fn wire_words_are_snake_case() {
        assert_eq!(
            serde_json::to_string(&SkillPackState::NotAsked).unwrap(),
            "\"not_asked\""
        );
        assert_eq!(
            serde_json::to_string(&FetchAnswer::NotNow).unwrap(),
            "\"not_now\""
        );
        assert_eq!(
            serde_json::to_string(&WorkRole::ChiefOfStaff).unwrap(),
            "\"chief_of_staff\""
        );
        assert_eq!(WorkRole::ChiefOfStaff.word(), "chief_of_staff");
    }

    #[test]
    fn a_choice_is_its_pin_s_fields_and_on_side_by_side() {
        let value = serde_json::to_value(choice("shop-pack")).unwrap();
        assert_eq!(value["pack"], "shop-pack");
        assert_eq!(value["on"], true);
        assert!(value.get("pin").is_none());
        let back: SkillPackChoice = serde_json::from_value(value).unwrap();
        assert_eq!(back, choice("shop-pack"));
    }
}
