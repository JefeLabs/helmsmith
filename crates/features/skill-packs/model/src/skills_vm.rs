//! The Skills view's rules, with no window: a pack's card ([`pack_card`]),
//! the cards' listing ([`skills_listing`]), where a pack comes from
//! ([`origin`]), which catalogue entry belongs to which pin ([`pack_read`]),
//! and a pack's page ([`pack_page`]) with who uses it ([`pack_uses`]). The
//! view draws what these answer.

use helmsmith_desktop_model::full_view_vm::{CardStatus, ItemCard, Listing};
use helmsmith_desktop_model::words::NOT_CONNECTED_TEXT;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::intent::{Intent, IntentState};
use helmsmith_protocol::skill_packs::{
    address_host, PackSkills, RoleName, SkillCatalog, SkillPackPin, SkillPackState,
    SkillPackStatus, SkillPacks, WorkRole, DEFAULT_PACKS,
};

use crate::skill_packs_vm::OLDER_LINE;

/// The view's label: its button in the Configs list, its breadcrumb, its
/// cards' heading and the window's title. Skill packs are its only cards
/// until command-line tools join them.
pub const SKILLS_LABEL: &str = "Skills & Tools";
/// The heading of a pack's skills on its page, apart from the label.
pub const SKILLS_HEADING: &str = "Skills";
/// The words over the cards while there is a pack.
pub const SKILLS_EXPLAINER: &str = "What agents know and can use. Skill packs work with every \
     agent program; command-line tools come later.";
/// The words with no packs.
pub const NO_PACKS_TEXT: &str =
    "This Workspace has no skill packs. New skill pack adds one in Settings.";
/// What one is called, in "Find a skill pack".
pub const PACK_NOUN: &str = "skill pack";
/// The add card's label.
pub const NEW_PACK_LABEL: &str = "New skill pack";
/// What a pack's page says first.
pub const PACK_EXPLAINER: &str = "A skill pack is a Claude Code plugin pinned to one commit of \
     its repository. It holds skills: written steps an agent follows for a kind of work, such \
     as planning, building test-first or reviewing. Each runtime fetches the Workspace's packs \
     once you say Fetch. Claude Code agents then get every pack that is on and fetched, except \
     in Ask turns, sandboxes and containers. An agent's role, or an intent, names the skills to \
     use, and sandboxed agents and other programs get those skills as text.";
/// The heading of who uses a pack.
pub const USES_HEADING: &str = "Where it's used";
/// The flows' line: no flow names a pack yet.
pub const FLOWS_USE_TEXT: &str = "A flow's steps cannot choose skill packs yet. Each Claude Code \
     step gets every pack that is on and fetched.";
/// The every-agent line of a pack that is off.
pub const OFF_EVERY_AGENT_TEXT: &str = "No agent gets this pack while it is off.";
/// No agent's role or intent uses the pack.
pub const AGENTS_NONE_TEXT: &str = "No agent's role uses its skills.";
/// No intent uses the pack.
pub const INTENTS_NONE_TEXT: &str = "No intent uses its skills.";
/// A card's count line while the catalogue reads.
pub const READING_SKILLS_TEXT: &str = "Reading the skills…";
/// A card's count line of a pack that is off.
pub const OFF_COUNT_TEXT: &str = "Skills not read while it is off";
/// A card's count line of a pack whose skills were not read.
pub const NOT_READ_COUNT_TEXT: &str = "Skills not read on this runtime";
/// The note while the list reads.
pub const LIST_READING_TEXT: &str = "Reading the skill packs…";
/// The note when the list never came.
pub const LIST_FAILED_TEXT: &str = "The skill packs could not be read.";
/// The note when the catalogue's read failed.
pub const READ_FAILED_TEXT: &str = "The skills could not be read.";
/// The note when the daemon has no catalogue.
pub const OLDER_SKILLS_TEXT: &str =
    "This runtime's daemon is older: upgrade it to see each pack's skills.";
/// A skill's text while it is read.
pub const TEXT_READING_TEXT: &str = "Reading…";
/// A skill's text that could not be read.
pub const TEXT_FAILED_TEXT: &str = "The text could not be read.";
/// A skill's file that is not text.
pub const BINARY_TEXT: &str = "This skill's file is not text.";
/// A skill no longer in the pack.
pub const SKILL_GONE_TEXT: &str = "This skill is no longer in the pack.";
/// After a cut text.
pub const CUT_TEXT: &str = "Cut at 256 KB: the pack's SKILL.md has the rest.";
/// The most intents named under "Where it's used".
pub const USES_SHOWN: usize = 10;

/// What the app holds of the catalogue. `Older`: the daemon answered the
/// catalogue 404.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogRead {
    Reading,
    Read(SkillCatalog),
    Older,
    Failed,
}

/// What the app holds of the list: `Failed` after a failed read at connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListRead<'a> {
    Reading,
    Read(&'a SkillPacks),
    Failed,
}

/// A pack's catalogue entry, paired with its pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackRead<'a> {
    /// The catalogue reads, or its entry is of another moment than the pin.
    Reading,
    /// Read at the pin's commit.
    Read(&'a PackSkills),
    /// Its skills are not read: it is off, not fetched, or the catalogue
    /// failed.
    NotRead,
}

/// The entry of `status`'s pack in `catalog`: `Read` only when it was read
/// at the pin's commit; `Reading` while the catalogue reads, or while its
/// entry was read at another commit; else `NotRead`.
pub fn pack_read<'a>(status: &SkillPackStatus, catalog: &'a CatalogRead) -> PackRead<'a> {
    let held = match catalog {
        CatalogRead::Reading => return PackRead::Reading,
        CatalogRead::Older | CatalogRead::Failed => return PackRead::NotRead,
        CatalogRead::Read(held) => held,
    };
    let pin = &status.choice.pin;
    match held.packs.iter().find(|entry| entry.pack == pin.pack) {
        Some(entry) if entry.read && entry.commit.as_deref() == Some(pin.commit.as_str()) => {
            PackRead::Read(entry)
        }
        Some(entry) if entry.read => PackRead::Reading,
        _ => PackRead::NotRead,
    }
}

/// Where a pack comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackOrigin {
    /// One of the default packs, at its own address.
    BuiltIn,
    /// Added in Settings, from `host`.
    Added { host: String },
}

/// Where `pin` comes from: built-in when its pack and address are a default
/// pack's; else the host of its address ("this computer" for a `file://`
/// address, "another address" for any other).
pub fn origin(pin: &SkillPackPin) -> PackOrigin {
    let built_in = DEFAULT_PACKS
        .iter()
        .any(|default| default.pack == pin.pack && default.address == pin.address);
    if built_in {
        return PackOrigin::BuiltIn;
    }
    let host = match address_host(&pin.address) {
        Some(host) => host,
        None if pin.address.starts_with("file://") => "this computer",
        None => "another address",
    };
    PackOrigin::Added {
        host: host.to_owned(),
    }
}

/// `Built-in · {version}`.
pub fn built_in_line(version: &str) -> String {
    format!("Built-in · {version}")
}

/// `Added from {host} · {version}`.
pub fn added_line(host: &str, version: &str) -> String {
    format!("Added from {host} · {version}")
}

fn origin_line(pin: &SkillPackPin) -> String {
    match origin(pin) {
        PackOrigin::BuiltIn => built_in_line(&pin.version),
        PackOrigin::Added { host } => added_line(&host, &pin.version),
    }
}

/// A built-in role's label.
pub fn role_label(role: WorkRole) -> &'static str {
    match role {
        WorkRole::ChiefOfStaff => "Chief of staff",
        WorkRole::Designer => "Designer",
        WorkRole::Checker => "Checker",
        WorkRole::Planner => "Planner",
        WorkRole::Builder => "Builder",
        WorkRole::Reviewer => "Reviewer",
        WorkRole::Merger => "Merger",
        WorkRole::Researcher => "Researcher",
    }
}

/// The cards' heading: `{SKILLS_LABEL} on {runtime}`.
pub fn cards_heading(runtime: &str) -> String {
    format!("{SKILLS_LABEL} on {runtime}")
}

/// `1 skill`, `{n} skills`.
pub fn skill_count(n: usize) -> String {
    match n {
        1 => "1 skill".to_owned(),
        n => format!("{n} skills"),
    }
}

/// A card's status words: each state's, and Off.
pub const READY_STATUS: &str = "Ready";
pub const FETCHING_STATUS: &str = "Fetching";
pub const NOT_FETCHED_STATUS: &str = "Not fetched";
pub const NOT_NOW_STATUS: &str = "Not now";
pub const FETCH_FAILED_STATUS: &str = "Fetch failed";
pub const OFF_STATUS: &str = "Off";

fn card_status(status: &SkillPackStatus) -> CardStatus {
    let (text, token) = if status.choice.on {
        match status.state {
            SkillPackState::Ready => (READY_STATUS, "status-ok"),
            SkillPackState::Fetching => (FETCHING_STATUS, "status-info"),
            SkillPackState::NotAsked => (NOT_FETCHED_STATUS, "status-warn"),
            SkillPackState::NotNow => (NOT_NOW_STATUS, "status-info"),
            SkillPackState::Failed => (FETCH_FAILED_STATUS, "status-error"),
        }
    } else {
        (OFF_STATUS, "status-info")
    };
    CardStatus {
        text: text.to_owned(),
        token,
    }
}

/// A pack's card: id and name the pack's; status from its state (Off when
/// not on); lines: the description (when read), the count or why it is not
/// read, the origin and version. Every card opens; it is muted when off.
pub fn pack_card(status: &SkillPackStatus, read: PackRead<'_>) -> ItemCard {
    let pin = &status.choice.pin;
    let mut lines = Vec::new();
    match read {
        PackRead::Read(entry) => {
            lines.extend(entry.description.clone());
            lines.push(skill_count(entry.skills.len()));
        }
        PackRead::Reading => lines.push(READING_SKILLS_TEXT.to_owned()),
        PackRead::NotRead if !status.choice.on => lines.push(OFF_COUNT_TEXT.to_owned()),
        PackRead::NotRead => lines.push(NOT_READ_COUNT_TEXT.to_owned()),
    }
    lines.push(origin_line(pin));
    ItemCard {
        id: pin.pack.clone(),
        name: pin.pack.clone(),
        status: Some(card_status(status)),
        lines,
        opens: true,
        muted: !status.choice.on,
        pinned: false,
    }
}

/// The cards in the list's order, and the notes: not connected, a daemon
/// older than skill packs, the list reading, a list that never came or a
/// failed catalogue (`failed` true, so the frame offers Try again), or an
/// older catalogue (no Try again). `read` once the list is known.
pub fn skills_listing(
    list: ListRead<'_>,
    catalog: &CatalogRead,
    connected: bool,
    older: bool,
) -> Listing {
    let note = |text: &str| vec![text.to_owned()];
    if !connected {
        return Listing {
            notes: note(NOT_CONNECTED_TEXT),
            ..Listing::default()
        };
    }
    if older {
        return Listing {
            notes: note(OLDER_LINE),
            ..Listing::default()
        };
    }
    let list = match list {
        ListRead::Reading => {
            return Listing {
                notes: note(LIST_READING_TEXT),
                ..Listing::default()
            }
        }
        ListRead::Failed => {
            return Listing {
                notes: note(LIST_FAILED_TEXT),
                failed: true,
                ..Listing::default()
            }
        }
        ListRead::Read(list) => list,
    };
    let items = list
        .packs
        .iter()
        .map(|status| pack_card(status, pack_read(status, catalog)))
        .collect();
    let (notes, failed) = match catalog {
        CatalogRead::Failed => (note(READ_FAILED_TEXT), true),
        CatalogRead::Older => (note(OLDER_SKILLS_TEXT), false),
        CatalogRead::Reading | CatalogRead::Read(_) => (Vec::new(), false),
    };
    Listing {
        items,
        notes,
        read: true,
        failed,
    }
}

/// One line under "Where it's used".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseVm {
    pub text: String,
}

/// Who uses a pack: the every-agent line, the agents and the intents named
/// (or the line that says none), and the flows' line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackUsesVm {
    pub every_agent: String,
    pub agents: Vec<UseVm>,
    pub agents_none: Option<String>,
    pub intents: Vec<UseVm>,
    pub intents_more: Option<String>,
    pub intents_none: Option<String>,
    pub flows: &'static str,
}

/// The every-agent line of a pack that is on and ready on `runtime`.
pub fn every_agent_ready_line(runtime: &str) -> String {
    format!(
        "Claude Code agents on {runtime} get this pack in their turns when their Claude Code is \
         2.1.348 or newer, except Ask turns, and Plan turns when the pack declares an MCP or LSP \
         server. Sandboxed and container agents do not get it yet."
    )
}

/// The every-agent line of a pack that is on and not ready on `runtime`.
pub fn every_agent_unfetched_line(runtime: &str) -> String {
    format!("No agent gets this pack until it is fetched on {runtime}.")
}

fn every_agent_line(status: &SkillPackStatus, runtime: &str) -> String {
    match (status.choice.on, status.state) {
        (false, _) => OFF_EVERY_AGENT_TEXT.to_owned(),
        (true, SkillPackState::Ready) => every_agent_ready_line(runtime),
        (true, _) => every_agent_unfetched_line(runtime),
    }
}

/// `and {n} more`, after the intents named.
pub fn more_line(n: usize) -> String {
    format!("and {n} more")
}

/// The skills of `pack` one piece of work is pointed at, as the daemon
/// points a turn: its named skills (`<pack>:<skill>`) when it names any,
/// else its role's, which only a read entry says.
fn skills_used<'a>(
    pack: &str,
    named: &'a [String],
    role: Option<&RoleName>,
    read: PackRead<'a>,
) -> Vec<&'a str> {
    if !named.is_empty() {
        return named
            .iter()
            .filter_map(|name| name.split_once(':'))
            .filter(|(of, _)| *of == pack)
            .map(|(_, skill)| skill)
            .collect();
    }
    match (role.and_then(RoleName::work_role), read) {
        (Some(role), PackRead::Read(entry)) => entry
            .skills
            .iter()
            .filter(|skill| skill.roles.contains(&role))
            .map(|skill| skill.name.as_str())
            .collect(),
        _ => Vec::new(),
    }
}

fn agent_line(agent: &Agent, skills: &[&str]) -> String {
    let skills = skills.join(", ");
    match &agent.role {
        Some(role) => {
            let label: &str = match role.work_role() {
                Some(role) => role_label(role),
                None => role.as_str(),
            };
            format!("{}, {label}: {skills}", agent.name)
        }
        None => format!("{}: {skills}", agent.name),
    }
}

/// Who uses `status`'s pack on `runtime`, as the daemon points a turn: an
/// intent's named skills when it names any, else its role's, through
/// `read`'s roles. An agent is resolved through its intent, found among all
/// of `intents` (resolved ones too), with its own role; an agent with no
/// intent, through its role alone. The intents named leave resolved ones
/// out, at most [`USES_SHOWN`] of them, then "and {n} more". Closed agents
/// are left out.
pub fn pack_uses(
    status: &SkillPackStatus,
    read: PackRead<'_>,
    runtime: &str,
    agents: &[&Agent],
    intents: &[&Intent],
) -> PackUsesVm {
    let pack = status.choice.pin.pack.as_str();
    let agents: Vec<UseVm> = agents
        .iter()
        .filter(|agent| agent.closed_at.is_none())
        .filter_map(|agent| {
            let own = agent
                .intent_id
                .and_then(|id| intents.iter().find(|intent| intent.id == id));
            let named = own.map_or(&[][..], |intent| intent.skills.as_slice());
            let skills = skills_used(pack, named, agent.role.as_ref(), read);
            (!skills.is_empty()).then(|| UseVm {
                text: agent_line(agent, &skills),
            })
        })
        .collect();
    let used: Vec<UseVm> = intents
        .iter()
        .filter(|intent| intent.state != IntentState::Resolved)
        .filter_map(|intent| {
            let skills = skills_used(pack, &intent.skills, intent.role.as_ref(), read);
            (!skills.is_empty()).then(|| UseVm {
                text: format!("{}: {}", intent.slug, skills.join(", ")),
            })
        })
        .collect();
    let more = used.len().saturating_sub(USES_SHOWN);
    PackUsesVm {
        every_agent: every_agent_line(status, runtime),
        agents_none: agents.is_empty().then(|| AGENTS_NONE_TEXT.to_owned()),
        agents,
        intents_none: used.is_empty().then(|| INTENTS_NONE_TEXT.to_owned()),
        intents_more: (more > 0).then(|| more_line(more)),
        intents: used.into_iter().take(USES_SHOWN).collect(),
        flows: FLOWS_USE_TEXT,
    }
}

/// One skill's row on a pack's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRowVm {
    pub name: String,
    pub description: Option<String>,
}

/// A pack's page: its title, the explainer, what it is (its description,
/// where it comes from), where it stands here, who uses it, and its skills,
/// or why they are not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackPageVm {
    pub title: String,
    pub explainer: &'static str,
    pub about: Vec<String>,
    pub state_line: String,
    pub uses: PackUsesVm,
    pub skills: Vec<SkillRowVm>,
    pub not_read: Option<String>,
}

/// The page's state line of a pack that is off.
pub const OFF_STATE_TEXT: &str = "Off. Turn it on in Settings, Skill packs.";

/// `Fetched on {runtime}.`
pub fn fetched_line(runtime: &str) -> String {
    format!("Fetched on {runtime}.")
}

/// `Not fetched on {runtime}. Settings, Skill packs asks to fetch it.`
pub fn not_fetched_line(runtime: &str) -> String {
    format!("Not fetched on {runtime}. Settings, Skill packs asks to fetch it.")
}

/// `Fetching on {runtime}…`
pub fn fetching_line(runtime: &str) -> String {
    format!("Fetching on {runtime}…")
}

/// `The fetch failed: {sentence}`
pub fn fetch_failed_line(sentence: &str) -> String {
    format!("The fetch failed: {sentence}")
}

/// Where `status` stands on `runtime`, in one line.
pub fn state_line(status: &SkillPackStatus, runtime: &str) -> String {
    if !status.choice.on {
        return OFF_STATE_TEXT.to_owned();
    }
    match status.state {
        SkillPackState::Ready => fetched_line(runtime),
        SkillPackState::NotAsked | SkillPackState::NotNow => not_fetched_line(runtime),
        SkillPackState::Fetching => fetching_line(runtime),
        SkillPackState::Failed => fetch_failed_line(status.sentence.as_deref().unwrap_or_default()),
    }
}

/// `Fetch this pack on {runtime} to see its skills.`
pub fn fetch_to_see_line(runtime: &str) -> String {
    format!("Fetch this pack on {runtime} to see its skills.")
}

/// The page of `status`'s pack on `runtime`.
pub fn pack_page(
    status: &SkillPackStatus,
    read: PackRead<'_>,
    runtime: &str,
    agents: &[&Agent],
    intents: &[&Intent],
) -> PackPageVm {
    let pin = &status.choice.pin;
    let mut about = Vec::new();
    if let PackRead::Read(entry) = read {
        about.extend(entry.description.clone());
    }
    about.push(origin_line(pin));
    let (skills, not_read) = match read {
        PackRead::Read(entry) => (
            entry
                .skills
                .iter()
                .map(|skill| SkillRowVm {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                })
                .collect(),
            None,
        ),
        PackRead::Reading => (Vec::new(), Some(READING_SKILLS_TEXT.to_owned())),
        PackRead::NotRead => (Vec::new(), Some(fetch_to_see_line(runtime))),
    };
    PackPageVm {
        title: pin.pack.clone(),
        explainer: PACK_EXPLAINER,
        about,
        state_line: state_line(status, runtime),
        uses: pack_uses(status, read, runtime, agents, intents),
        skills,
        not_read,
    }
}

/// `text` without its leading YAML front matter: a first line `---`, through
/// the next line that is `---`. A text whose front matter never ends is
/// answered whole.
pub fn without_front_matter(text: &str) -> &str {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return text;
    };
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        at += line.len();
        if line.trim_end() == "---" {
            return &rest[at..];
        }
    }
    text
}
