//! View models for the intent views: every label, counter, status and
//! sentence they draw, derived without GPUI so it can be unit-tested.

use std::ops::RangeInclusive;

use chrono::{DateTime, FixedOffset, Utc};
use helmsmith_client::ClientError;
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Repo};
use helmsmith_protocol::ids::{IntentId, ItemId, RepoId};
use helmsmith_protocol::intent::{
    Answer, Content, Intent, IntentKind, IntentState, Item, ItemStatus, Phase, Question,
};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sign_ins::SignInsOverview;
use helmsmith_protocol::text;

use crate::limits_vm::{hold_for, hold_reason, LocalZone};
use crate::link::LinkError;
use crate::model::{Connection, ShellModel};
use crate::programs_vm::{program_status, program_warnings, waiting_text};
use crate::sign_ins_vm::{intent_sign_in_hold, waiting_sign_in_text, where_of};
use crate::tools_vm::MAX_SHOWN_MESSAGE_CHARS;
use crate::view_models::{
    agent_dot, capitalized, one_line, program_text, state_dot, state_kind, state_label,
    warning_kind_in, DotFill, DotStyle, ProgramWarning, RowPrograms, StateKind,
    DAEMON_UNREACHABLE_TEXT, FILE_UNREADABLE_TEXT, FOLDER_BUSY_TEXT, NOT_CONNECTED_TEXT,
};
use crate::workspaces::RuntimeShape;

// ---- Kinds -------------------------------------------------------------------

/// The name of a kind on a card or a header.
pub fn kind_label(kind: IntentKind) -> &'static str {
    match kind {
        IntentKind::NewFeature => "New feature",
        IntentKind::Enhancement => "Enhancement",
        IntentKind::Bug => "Bug",
        IntentKind::Refactor => "Refactor",
        IntentKind::Maintenance => "Maintenance",
        IntentKind::Task => "Task",
    }
}

/// One row of the create screen's kind list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindChoice {
    pub kind: IntentKind,
    pub title: &'static str,
    pub description: &'static str,
    /// The key binding that picks it (GPUI keystroke syntax).
    pub key: &'static str,
    /// The same binding as it is drawn.
    pub shortcut: &'static str,
}

/// The kinds the create screen offers, in order. Task is not offered.
pub const KIND_CHOICES: [KindChoice; 5] = [
    KindChoice {
        kind: IntentKind::NewFeature,
        title: "New feature",
        description: "a new capability",
        key: "alt-f",
        shortcut: "⌥F",
    },
    KindChoice {
        kind: IntentKind::Enhancement,
        title: "Enhancement",
        description: "extend an existing capability",
        key: "alt-e",
        shortcut: "⌥E",
    },
    KindChoice {
        kind: IntentKind::Bug,
        title: "Bug",
        description: "a capability that misbehaves",
        key: "alt-b",
        shortcut: "⌥B",
    },
    KindChoice {
        kind: IntentKind::Refactor,
        title: "Refactor",
        description: "restructure, same behavior",
        key: "alt-r",
        shortcut: "⌥R",
    },
    KindChoice {
        kind: IntentKind::Maintenance,
        title: "Maintenance",
        description: "upgrades, config, housekeeping",
        key: "alt-m",
        shortcut: "⌥M",
    },
];

// ---- State and filter --------------------------------------------------------

/// The state an intent shows: a draft shows its phase.
pub fn intent_state_label(intent: &Intent) -> &'static str {
    match intent.state {
        IntentState::Draft => match intent.phase {
            Phase::Polishing { .. } => "Polishing",
            Phase::Questions => "Questions",
            Phase::Review => "Review",
            Phase::Failed { .. } => "Polish failed",
        },
        IntentState::Complete => "Complete",
        IntentState::Queued => "Queued",
        IntentState::Sent => "Sent",
        IntentState::Resolved => "Resolved",
    }
}

/// The list's filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IntentFilterChoice {
    #[default]
    All,
    DraftAndPolishing,
    CompleteAndQueued,
    Sent,
    Resolved,
}

impl IntentFilterChoice {
    pub const ALL: [IntentFilterChoice; 5] = [
        IntentFilterChoice::All,
        IntentFilterChoice::DraftAndPolishing,
        IntentFilterChoice::CompleteAndQueued,
        IntentFilterChoice::Sent,
        IntentFilterChoice::Resolved,
    ];

    pub fn label(self) -> &'static str {
        match self {
            IntentFilterChoice::All => "All",
            IntentFilterChoice::DraftAndPolishing => "Draft and polishing",
            IntentFilterChoice::CompleteAndQueued => "Complete and queued",
            IntentFilterChoice::Sent => "Sent",
            IntentFilterChoice::Resolved => "Resolved",
        }
    }

    /// The short name used in element ids.
    pub fn as_str(self) -> &'static str {
        match self {
            IntentFilterChoice::All => "all",
            IntentFilterChoice::DraftAndPolishing => "draft",
            IntentFilterChoice::CompleteAndQueued => "complete",
            IntentFilterChoice::Sent => "sent",
            IntentFilterChoice::Resolved => "resolved",
        }
    }

    pub fn matches(self, intent: &Intent) -> bool {
        match self {
            IntentFilterChoice::All => true,
            IntentFilterChoice::DraftAndPolishing => intent.state == IntentState::Draft,
            IntentFilterChoice::CompleteAndQueued => {
                matches!(intent.state, IntentState::Complete | IntentState::Queued)
            }
            IntentFilterChoice::Sent => intent.state == IntentState::Sent,
            IntentFilterChoice::Resolved => intent.state == IntentState::Resolved,
        }
    }
}

// ---- Body preview ------------------------------------------------------------

/// How many characters a preview line keeps.
const PREVIEW_CHARS: usize = 200;
/// How many characters of a line [`stripped`] strips marks from: plenty for
/// a [`PREVIEW_CHARS`] preview or the four lines of the agents list's card,
/// and a bound on [`without_links`], which scans the rest of the line again
/// for each `[` that opens no link.
const STRIPPED_CHARS: usize = 2_000;

/// The first heading and the first line of text of a Markdown body, as plain
/// text for a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyPreview {
    pub heading: Option<String>,
    pub line: Option<String>,
}

/// The heading text of `line` when it is a Markdown heading (one to six
/// `#` and a space).
fn heading_of(line: &str) -> Option<&str> {
    let marks = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&marks) {
        return None;
    }
    line[marks..].strip_prefix(' ')
}

/// `[text](url)` becomes `text`.
fn without_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let url = &after[close + 2..];
            url.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, consumed)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[consumed..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A line as plain text ([`stripped`]), cut to [`PREVIEW_CHARS`]
/// characters.
fn plain(line: &str) -> String {
    stripped(line).chars().take(PREVIEW_CHARS).collect()
}

/// A line without its marks: no list or quote marker, links reduced to their
/// text, no emphasis or code marks, trimmed. Only its first
/// [`STRIPPED_CHARS`] characters are read.
fn stripped(line: &str) -> String {
    let line = match line.char_indices().nth(STRIPPED_CHARS) {
        Some((end, _)) => &line[..end],
        None => line,
    };
    let line = line.trim();
    let line = ["- ", "* ", "> "]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))
        .unwrap_or_else(|| {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            match line[digits..].strip_prefix(". ") {
                Some(rest) if digits > 0 => rest,
                _ => line,
            }
        });
    let line = without_links(line)
        .replace("**", "")
        .replace("__", "")
        .replace('`', "");
    line.trim().to_owned()
}

/// A Markdown body as one line of plain text, for the agents list's card:
/// its fence lines left out, each other line without its marks
/// ([`stripped`], a heading's text without its `#`), the empty ones left
/// out, joined by one space.
pub(crate) fn plain_text(markdown: &str) -> String {
    markdown
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| !line.trim_start().starts_with("```"))
        .map(|line| stripped(heading_of(line).unwrap_or(line)))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn body_preview(markdown: &str) -> BodyPreview {
    let mut lines = markdown
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| !line.trim_start().starts_with("```"));
    let mut heading = None;
    let mut rest = Vec::new();
    for line in lines.by_ref() {
        if let Some(text) = heading_of(line) {
            heading = Some(plain(text));
            break;
        }
        rest.push(line);
    }
    // With a heading, the line is the first one after it; without, the first.
    let candidates: Vec<&str> = if heading.is_some() {
        lines.collect()
    } else {
        rest
    };
    let line = candidates
        .into_iter()
        .map(plain)
        .find(|text| !text.is_empty());
    BodyPreview {
        heading: heading.filter(|text| !text.is_empty()),
        line,
    }
}

// ---- Times -------------------------------------------------------------------

/// When an intent was created, in the given zone: "Nov 26, 2026, 6:15 AM".
pub fn created_text(at: DateTime<Utc>, offset: FixedOffset) -> String {
    at.with_timezone(&offset)
        .format("%b %-d, %Y, %-I:%M %p")
        .to_string()
}

/// How long ago `since` was: "now", "5m", "4h" or "3d".
pub fn age_text(since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - since).num_seconds();
    match seconds {
        s if s < 60 => "now".to_owned(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}

// ---- Cards -------------------------------------------------------------------

/// The dot of an intent. `agent` is the dot of the agent a Sent intent
/// started, when the model has it, and `warning` why the program a Queued
/// intent would run is held or cannot run. Its colors mean what an agent's
/// do ([`state_dot`]), each with the fill that color has there:
/// - green, solid: something runs for it (a polish pass);
/// - yellow, half: it waits on the person (the polish's questions, its
///   review, or a complete intent's Send);
/// - red, split: it failed (a polish pass failed);
/// - clear, a ring: nothing happens (queued, it waits its turn; sent, its
///   agent is not in the app); resolved, the ring dimmed.
///
/// A Sent intent's dot is `agent`, its agent's dot ([`agent_dot`]), when
/// there is one. A Queued intent whose program `warning` says is held or
/// cannot run is blocked (the stopped agent's dot): it cannot start until its
/// program is fixed. No other state reads `warning`.
pub fn intent_dot(
    intent: &Intent,
    agent: Option<DotStyle>,
    warning: Option<ProgramWarning>,
) -> DotStyle {
    let (token, fill, dimmed) = match intent.state {
        IntentState::Draft => match intent.phase {
            Phase::Polishing { .. } => ("status-ok", DotFill::Solid, false),
            Phase::Questions | Phase::Review => ("status-warn", DotFill::Half, false),
            Phase::Failed { .. } => ("status-error", DotFill::Split, false),
        },
        IntentState::Complete => ("status-warn", DotFill::Half, false),
        IntentState::Queued => match warning {
            Some(_) => return state_dot(StateKind::Dead),
            None => ("muted-foreground", DotFill::Ring, false),
        },
        IntentState::Sent => match agent {
            Some(dot) => return dot,
            None => ("muted-foreground", DotFill::Ring, false),
        },
        IntentState::Resolved => ("muted-foreground", DotFill::Ring, true),
    };
    DotStyle {
        token,
        fill,
        dimmed,
    }
}

/// One card of the list.
#[derive(Clone, PartialEq)]
pub struct IntentCardVm {
    pub id: IntentId,
    pub slug: String,
    pub title: String,
    pub meta: String,
    pub preview: BodyPreview,
    pub dot: DotStyle,
    /// The shape its dot is drawn in: the runtime's, while its Workspace has
    /// two or more usable runtimes; else the circle.
    pub shape: RuntimeShape,
    /// The hue of the agent a Sent intent started, when the model has it.
    pub accent_hue: Option<f32>,
    pub a11y_label: String,
}

/// The slug, the title, the meta line and the preview are the intent's own
/// text, and the label holds the title and may name the runtime: all are
/// shown as their length, never their words.
impl std::fmt::Debug for IntentCardVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntentCardVm")
            .field("id", &self.id)
            .field("slug_len", &self.slug.len())
            .field("title_len", &self.title.len())
            .field("meta_len", &self.meta.len())
            .field(
                "preview_heading_len",
                &self.preview.heading.as_ref().map(String::len),
            )
            .field(
                "preview_line_len",
                &self.preview.line.as_ref().map(String::len),
            )
            .field("dot", &self.dot)
            .field("shape", &self.shape)
            .field("accent_hue", &self.accent_hue)
            .field("a11y_label_len", &self.a11y_label.len())
            .finish_non_exhaustive()
    }
}

/// A card. Its meta names a program: a Sent intent's agent's, before the
/// agent's state; a Queued intent's own, else the runtime's default
/// (`programs.default`, else [`AgentProgram::default`] until the defaults
/// are read), while `programs` warns of it or it is not the default. A
/// program that is fine follows the intent's state word ("<created> |
/// Queued | agy | <age>"). A warned program reads as line 1 of an agent's
/// row draws it ([`program_text`]: "agy (held)", "Codex (cannot run)") and
/// leads the meta, the state word after it ("Claude Code (held) | Queued |
/// <created> | <age>"), so a meta cut from the right still says why the
/// card is blocked. Its dot
/// ([`intent_dot`]) reads `programs`' warnings: a Sent intent's agent's, and
/// a Queued intent's program's, its own or the default; it is drawn in
/// `shape`. Its label is "<title>, <state>", then the warned program's
/// clause as an agent's row says it ("agy is held", "Codex cannot run"),
/// then ", on <runtime>" when `runtime` is given.
fn card(
    agents: &[&Agent],
    intent: &Intent,
    now: DateTime<FixedOffset>,
    programs: &RowPrograms,
    shape: RuntimeShape,
    runtime: Option<&str>,
) -> IntentCardVm {
    let default_program = programs.default.unwrap_or_default();
    let agent = intent
        .agent_id
        .filter(|_| intent.state == IntentState::Sent)
        .and_then(|id| agents.iter().copied().find(|a| a.id == id));
    let queued_program =
        (intent.state == IntentState::Queued).then(|| intent.program.unwrap_or(default_program));
    // The program the card speaks of, and why it is warned of.
    let program = agent.map(|agent| agent.program).or(queued_program);
    let warning = program.and_then(|program| programs.warning_kind_of(program));
    let state = intent_state_label(intent);
    let named = match agent {
        Some(agent) => Some(program_text(agent.program.name(), warning)),
        None => queued_program
            .filter(|program| warning.is_some() || *program != default_program)
            .map(|program| program_text(program.name(), warning)),
    };
    let created = created_text(intent.created_at, *now.offset());
    let mut meta = match named {
        // Why it is blocked, then its state, lead: a narrow card cuts the
        // line from the right.
        Some(named) if warning.is_some() => vec![named, state.to_owned(), created],
        named => [Some(created), Some(state.to_owned()), named]
            .into_iter()
            .flatten()
            .collect(),
    };
    if let Some(agent) = agent {
        meta.push(state_label(state_kind(agent.state)).to_owned());
    }
    let since = match intent.state {
        IntentState::Sent => intent.sent_at.unwrap_or(intent.updated_at),
        _ => intent.updated_at,
    };
    meta.push(age_text(since, now.with_timezone(&Utc)));
    let mut a11y_label = format!("{}, {state}", intent.content.title);
    if let (Some(program), Some(warning)) = (program, warning) {
        a11y_label.push_str(", ");
        a11y_label.push_str(program.name());
        a11y_label.push(' ');
        a11y_label.push_str(warning.words());
    }
    if let Some(runtime) = runtime {
        a11y_label.push_str(", on ");
        a11y_label.push_str(runtime);
    }
    IntentCardVm {
        id: intent.id,
        slug: intent.slug.clone(),
        title: intent.content.title.clone(),
        meta: meta.join(" | "),
        // As the detail draws it: a draft still in pass 1 shows its seed.
        preview: body_preview(body_text(intent)),
        dot: intent_dot(
            intent,
            agent.map(|a| agent_dot(state_kind(a.state), programs.warning_kind_of(a.program))),
            programs.warning_kind_of(intent.program.unwrap_or(default_program)),
        ),
        shape,
        accent_hue: agent.map(|a| a.color.h),
        a11y_label,
    }
}

/// The model's cards, in its order, for `filter`, against the model's
/// default program. It reads the agent defaults only, no programs status, so
/// no card is blocked here, every dot is the circle and no label names a
/// runtime: the list draws [`intent_cards_for`] with what `row_programs`
/// reads and the shown runtime's shape and words.
pub fn intent_cards(
    model: &ShellModel,
    filter: IntentFilterChoice,
    now: DateTime<FixedOffset>,
) -> Vec<IntentCardVm> {
    let intents = model.intents();
    let agents = model.agents();
    let programs = RowPrograms {
        default: model.agent_defaults().map(|defaults| defaults.program),
        ..RowPrograms::default()
    };
    intent_cards_for(
        &intents,
        &agents,
        filter,
        now,
        &programs,
        RuntimeShape::Circle,
        None,
    )
}

/// The cards the list draws from pre-fetched `intents` and `agents`, against
/// what `programs` knows of the runtime's programs: its default program, so
/// a Queued intent's card names its own program when it is not the default,
/// and their warnings, so a card's dot shows what they block and its meta
/// and label say why. Each dot is
/// drawn in `shape`, and each label names `runtime`, when given, after the
/// state.
pub fn intent_cards_for(
    intents: &[&Intent],
    agents: &[&Agent],
    filter: IntentFilterChoice,
    now: DateTime<FixedOffset>,
    programs: &RowPrograms,
    shape: RuntimeShape,
    runtime: Option<&str>,
) -> Vec<IntentCardVm> {
    intents
        .iter()
        .copied()
        .filter(|intent| filter.matches(intent))
        .map(|intent| card(agents, intent, now, programs, shape, runtime))
        .collect()
}

/// What the list says instead of cards, if anything.
pub fn list_empty_text(model: &ShellModel, filter: IntentFilterChoice) -> Option<&'static str> {
    let intents = model.intents();
    list_empty_text_for(&intents, model.intents_loaded(), model.connection(), filter)
}

/// What the list says instead of cards, from pre-fetched intent state.
pub fn list_empty_text_for(
    intents: &[&Intent],
    intents_loaded: bool,
    connection: Connection,
    filter: IntentFilterChoice,
) -> Option<&'static str> {
    if !intents_loaded && connection != Connection::Connected {
        return Some(NOT_CONNECTED_TEXT);
    }
    if intents.is_empty() {
        Some("No intents yet. Press + to describe what you want.")
    } else if intents.iter().any(|intent| filter.matches(intent)) {
        None
    } else {
        Some("No intents match this filter.")
    }
}

// ---- Detail ------------------------------------------------------------------

/// The review sections of the detail screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionKind {
    Questions,
    Preconditions,
    Criteria,
    Stories,
    DependsOn,
}

impl SectionKind {
    pub const ALL: [SectionKind; 5] = [
        SectionKind::Questions,
        SectionKind::Preconditions,
        SectionKind::Criteria,
        SectionKind::Stories,
        SectionKind::DependsOn,
    ];

    pub fn title(self) -> &'static str {
        match self {
            SectionKind::Questions => "Questions",
            SectionKind::Preconditions => "Preconditions",
            SectionKind::Criteria => "Acceptance criteria",
            SectionKind::Stories => "Stories",
            SectionKind::DependsOn => "Depends on",
        }
    }

    /// The short name used in element ids.
    pub fn as_str(self) -> &'static str {
        match self {
            SectionKind::Questions => "questions",
            SectionKind::Preconditions => "preconditions",
            SectionKind::Criteria => "criteria",
            SectionKind::Stories => "stories",
            SectionKind::DependsOn => "depends_on",
        }
    }
}

/// A section's header: title, counter, status and whether it starts open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionVm {
    pub kind: SectionKind,
    pub title: &'static str,
    pub counter: String,
    pub status: String,
    /// Questions still to answer, or items still to review.
    pub pending: u32,
    /// Items dropped (0 for Questions).
    pub skipped: u32,
    pub starts_open: bool,
}

/// The items of an item section; empty for Questions.
pub fn section_items(content: &Content, kind: SectionKind) -> &[Item] {
    match kind {
        SectionKind::Questions => &[],
        SectionKind::Preconditions => &content.preconditions,
        SectionKind::Criteria => &content.criteria,
        SectionKind::Stories => &content.stories,
        SectionKind::DependsOn => &content.depends_on,
    }
}

pub fn section_vm(content: &Content, kind: SectionKind) -> SectionVm {
    let (counter, status, pending, skipped) = if kind == SectionKind::Questions {
        let all = content.questions.len();
        let open = content.questions_open() as usize;
        let status = if open > 0 {
            format!("{open} to answer")
        } else if all == 0 {
            "none".to_owned()
        } else {
            "✓ done".to_owned()
        };
        (
            format!("{} of {all} answered", all - open),
            status,
            open as u32,
            0,
        )
    } else {
        let items = section_items(content, kind);
        let count = |status| items.iter().filter(|i| i.status == status).count();
        let (accepted, pending, dropped) = (
            count(ItemStatus::Accepted),
            count(ItemStatus::Pending),
            count(ItemStatus::Dropped),
        );
        let depends = kind == SectionKind::DependsOn;
        let counter = if depends {
            format!("{accepted} picked")
        } else {
            format!("{accepted} of {} accepted", items.len() - dropped)
        };
        let status = if pending > 0 {
            format!("{pending} to review")
        } else if items.is_empty() || (depends && accepted == 0) {
            "none".to_owned()
        } else {
            "✓ done".to_owned()
        };
        (counter, status, pending as u32, dropped as u32)
    };
    SectionVm {
        kind,
        title: kind.title(),
        counter,
        status,
        pending,
        skipped,
        starts_open: pending > 0,
    }
}

/// What a question shows under it once decided: "→ <label>" or "→ Skipped".
pub fn answer_text(question: &Question) -> Option<String> {
    match &question.answer {
        Answer::Unanswered => None,
        Answer::Skipped => Some("→ Skipped".to_owned()),
        Answer::Option { option_id } => {
            let label = question
                .options
                .iter()
                .find(|option| &option.id == option_id)
                .map_or(option_id.as_str(), |option| option.label.as_str());
            Some(format!("→ {label}"))
        }
    }
}

/// What a draft shows while the daemon polishes it.
pub fn polishing_text(pass: u8) -> String {
    format!("Polishing… (pass {pass} of 2)")
}

/// "Polish failed: <message>", the message cleaned and cut at 300
/// characters, then "…", as [`start_error_text`]'s is; "Polish failed."
/// when nothing of the message is left once cleaned.
pub fn polish_failed_text(message: &str) -> String {
    let message = text::line(message, MAX_SHOWN_MESSAGE_CHARS);
    if message.is_empty() {
        return "Polish failed.".to_owned();
    }
    let mut kept: String = message.chars().take(START_ERROR_CHARS).collect();
    if kept.len() < message.len() {
        kept.push('…');
    }
    format!("Polish failed: {kept}")
}

/// The body to show: the current behavior, or the seed text when that is
/// blank.
pub fn body_text(intent: &Intent) -> &str {
    if intent.content.current_behavior.trim().is_empty() {
        &intent.seed.text
    } else {
        &intent.content.current_behavior
    }
}

/// Whether a link in an intent's body may open: only an absolute `http` or
/// `https` URL (in any case) with a host. The body is model output, so a
/// file, another app's scheme (or this one's), `javascript:`, `mailto:`, a
/// relative path and anything unparsable open nothing.
pub fn body_link_opens(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
}

/// Whether the header (title, kind) can be edited: a draft that is not being
/// polished, or a complete intent.
pub fn header_editable(intent: &Intent) -> bool {
    match intent.state {
        IntentState::Draft => !matches!(intent.phase, Phase::Polishing { .. }),
        IntentState::Complete => true,
        IntentState::Queued | IntentState::Sent | IntentState::Resolved => false,
    }
}

/// One depends-on item as the section draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyVm {
    pub item_id: ItemId,
    /// The slug of the intent it points at, when the model has that intent.
    pub slug: Option<String>,
    pub title: String,
    pub status: ItemStatus,
}

pub fn dependency_vm(model: &ShellModel, item: &Item) -> DependencyVm {
    let target = item.intent_ref.and_then(|id| model.intent(id));
    dependency_vm_for(target, item)
}

pub fn dependency_vm_for(target: Option<&Intent>, item: &Item) -> DependencyVm {
    DependencyVm {
        item_id: item.id,
        slug: target.map(|intent| intent.slug.clone()),
        title: target.map_or_else(|| item.text.clone(), |intent| intent.content.title.clone()),
        status: item.status,
    }
}

/// Why a queued intent has not started yet: its dependencies not resolved;
/// else, on a plain folder (one intent works in it at a time), the intent
/// that holds the folder ([`folder_holder`]), or that another agent is
/// working in it; else its program's sign-in hold
/// ([`waiting_sign_in_text`]); else its program's hold for its usage limit
/// or for failing runs in the programs status ([`waiting_text`]), which
/// comes before a plan hold of the same program; else the first hold of the
/// model's limits status that applies to it and its program ([`hold_for`]),
/// as [`hold_reason`] reads it at `now` in `zone`; else that it waits for a
/// free agent slot. Before the limits hold, a program still held (a hold
/// none of the sentences above words, or one without an end) reads
/// "Waiting: <program> is held.", and one that cannot run "Waiting:
/// <program> cannot run.", by the warnings that make its card's dot blocked.
///
/// The status is the last one the model has, also while the app is not
/// connected, so the reason shown then is the last one known and can be out
/// of date: a hold that has ended since, or a time that has passed (which
/// reads with its date). The model knows no runtime, so the programs'
/// warnings are read as at this computer: where a program is words a
/// warning's line, never whether it is warned of.
pub fn queued_reason(
    model: &ShellModel,
    intent: &Intent,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> String {
    let intents = model.intents();
    let agents = model.agents();
    let warnings = program_warnings(model.programs(), &where_of(None), model.limits(), now, zone);
    queued_reason_for(
        &intents,
        &agents,
        model.repos(),
        Holds {
            limits: model.limits(),
            sign_ins: model.sign_ins(),
            programs: model.programs(),
            default_program: model.default_program(),
            warnings: &warnings,
        },
        intent,
        now,
        zone,
    )
}

/// What may hold a queued intent besides its dependencies and its folder:
/// the limits status, the sign-ins overview, the programs status, the
/// program an intent with none of its own uses (the defaults', while unknown
/// the default program's), and the programs' warnings as the cards' dots
/// read them ([`RowPrograms::warnings`], from [`program_warnings`]).
#[derive(Clone, Copy, Default)]
pub struct Holds<'a> {
    pub limits: Option<&'a LimitsStatus>,
    pub sign_ins: Option<&'a SignInsOverview>,
    pub programs: Option<&'a ProgramsStatus>,
    pub default_program: AgentProgram,
    pub warnings: &'a [(AgentProgram, ProgramWarning, String)],
}

/// A warning's line can be the daemon's sentence or name a machine: of the
/// warnings, only the programs and why each is warned of are printed.
impl std::fmt::Debug for Holds<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let warnings: Vec<(AgentProgram, ProgramWarning)> = self
            .warnings
            .iter()
            .map(|(program, kind, _)| (*program, *kind))
            .collect();
        f.debug_struct("Holds")
            .field("limits", &self.limits)
            .field("sign_ins", &self.sign_ins)
            .field("programs", &self.programs)
            .field("default_program", &self.default_program)
            .field("warnings", &warnings)
            .finish()
    }
}

/// [`queued_reason`] from the parts of the model.
pub fn queued_reason_for(
    intents: &[&Intent],
    agents: &[&Agent],
    repos: &[Repo],
    holds: Holds<'_>,
    intent: &Intent,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> String {
    let find_intent = |id| intents.iter().copied().find(|i| i.id == id);
    let waiting: Vec<&str> = intent
        .content
        .depends_on
        .iter()
        .filter(|item| item.status == ItemStatus::Accepted)
        .filter_map(|item| item.intent_ref)
        .filter_map(|id| match find_intent(id) {
            Some(target) if target.state == IntentState::Resolved => None,
            Some(target) => Some(target.slug.as_str()),
            None => Some("another intent"),
        })
        .collect();
    if !waiting.is_empty() {
        return format!("Waiting for {} to be resolved.", waiting.join(", "));
    }
    if works_in_folder_for(repos, intent) {
        if let Some(holder) = folder_holder_for(intents, agents, intent) {
            return format!(
                "Waiting for \"{}\" to be resolved or its agent closed. One intent works in \
                 this folder at a time.",
                holder.content.title
            );
        }
        let busy = agents.iter().copied().any(|agent| {
            agent.repo_id == intent.repo_id
                && agent.works_in_place()
                && matches!(agent.state, AgentState::Working | AgentState::Quiet)
        });
        if busy {
            return "Waiting: another agent is working in this folder.".to_owned();
        }
    }
    if let Some(text) = holds
        .sign_ins
        .and_then(|overview| intent_sign_in_hold(overview, intent, holds.default_program))
        .and_then(|(program, reason)| waiting_sign_in_text(program, reason))
    {
        return text;
    }
    let program = intent.program.unwrap_or(holds.default_program);
    if let Some(text) = holds
        .programs
        .and_then(|status| program_status(status, program))
        .and_then(|entry| waiting_text(entry, holds.limits, now, zone))
    {
        return text;
    }
    if let Some(warning) = warning_kind_in(holds.warnings, program) {
        return format!("Waiting: {} {}.", program.name(), warning.words());
    }
    if let Some(hold) = holds
        .limits
        .and_then(|status| hold_for(status, intent.repo_id, program))
    {
        return hold_reason(hold, now, zone);
    }
    "Waiting for a free agent slot.".to_owned()
}

/// The intent that holds the folder of `intent`'s repository: another of its
/// intents that is Sent while the model still has its agent (it holds the
/// folder until it is Resolved or its agent is closed); of several, the one
/// sent first.
fn folder_holder_for<'a>(
    intents: &[&'a Intent],
    agents: &[&Agent],
    intent: &Intent,
) -> Option<&'a Intent> {
    intents
        .iter()
        .copied()
        .filter(|other| {
            other.id != intent.id
                && other.repo_id == intent.repo_id
                && other.state == IntentState::Sent
                && other
                    .agent_id
                    .is_some_and(|id| agents.iter().any(|a| a.id == id))
        })
        .min_by_key(|other| (other.sent_at.unwrap_or(other.updated_at), other.id.0))
}

/// Whether `intent`'s repository is a plain folder, as the model has it: its
/// agent works in the folder itself, on no branch, so resolving it means the
/// work is finished there rather than landed on a default branch.
pub fn works_in_folder(model: &ShellModel, intent: &Intent) -> bool {
    works_in_folder_for(model.repos(), intent)
}

pub fn works_in_folder_for(repos: &[Repo], intent: &Intent) -> bool {
    repos
        .iter()
        .any(|repo| repo.id == intent.repo_id && repo.is_plain())
}

/// The daemon's own start of a start error, which the sentence already says.
const DAEMON_START_PREFIX: &str = "could not start the agent:";
/// How many characters of a start error the detail shows.
const START_ERROR_CHARS: usize = 300;

/// Why the daemon could not start an intent's agent, from its
/// `last_start_error`: "The agent could not start: <message>". The message
/// (stored as the daemon got it: any length, any lines) is cleaned onto one
/// line (the plugin contract's `text::line`: each hidden character a space),
/// loses the daemon's "could not start the agent:" (once, in any case), and
/// is cut to [`START_ERROR_CHARS`] characters, with "…" when cut. With
/// nothing left, the sentence is "The agent could not start."
pub fn start_error_text(message: &str) -> String {
    let message = text::line(message, MAX_SHOWN_MESSAGE_CHARS);
    let message = message
        .get(..DAEMON_START_PREFIX.len())
        .filter(|start| start.eq_ignore_ascii_case(DAEMON_START_PREFIX))
        .map_or(message.as_str(), |start| {
            message[start.len()..].trim_start()
        });
    if message.is_empty() {
        return "The agent could not start.".to_owned();
    }
    let mut kept: String = message.chars().take(START_ERROR_CHARS).collect();
    if kept.len() < message.len() {
        kept.push('…');
    }
    format!("The agent could not start: {kept}")
}

// ---- Idea intents ------------------------------------------------------------

/// Whether an idea intent's actions ("Open pull request…", "Create
/// implementation intent") are offered: `intent`'s origin is an idea package,
/// and it is Resolved, or Sent with its agent (`agent`: its state, when the
/// model has it) Done.
pub fn idea_actions_shown(intent: &Intent, agent: Option<AgentState>) -> bool {
    let idea = intent.feedback_origin().is_some_and(|o| o.idea.is_some());
    idea && match intent.state {
        IntentState::Resolved => true,
        IntentState::Sent => agent == Some(AgentState::Done),
        IntentState::Draft | IntentState::Complete | IntentState::Queued => false,
    }
}

/// What an idea's agent could not do, as its line says it: "Not done: …",
/// on one line.
pub fn not_done_text(not_done: &str) -> String {
    format!("Not done: {}", one_line(not_done))
}

/// Whether the detail shows (and opens) `url` as an idea's pull request:
/// exactly `https://github.com/<owner>/<name>/pull/<number>`, as the daemon
/// checks it, and a link that opens ([`body_link_opens`]).
pub fn shows_pull_request_url(url: &str) -> bool {
    crate::feedback::submit_vm::is_github_address(url, "pull") && body_link_opens(url)
}

// ---- Create and settings -----------------------------------------------------

/// The repository the create screen starts with: `last_used` while it still
/// exists, else the oldest.
pub fn default_repo(repos: &[Repo], last_used: Option<RepoId>) -> Option<RepoId> {
    last_used
        .filter(|id| repos.iter().any(|repo| repo.id == *id))
        .or_else(|| {
            repos
                .iter()
                .min_by_key(|repo| repo.created_at)
                .map(|r| r.id)
        })
}

/// How many characters of a daemon's message a line shows.
const MESSAGE_CHARS: usize = 300;
/// What a failed command says when the daemon's answer has no sentence to
/// show.
const COULD_NOT_TEXT: &str = "The daemon could not do that.";

/// What a failed intent command says, as one line: our sentence for a known
/// code, else the daemon's message (cleaned onto one line as
/// [`start_error_text`]'s is, first letter capitalized, at most 300
/// characters, "…" when cut). An answer that was not the
/// daemon's JSON (`http_<status>`: a proxy's page, a plain-text rejection)
/// shows none of its body.
pub fn intent_error_text(error: &LinkError) -> String {
    match error {
        LinkError::Client(ClientError::Api { code, .. }) => match intent_code_text(code) {
            Some(text) => text.to_owned(),
            None => daemon_text(error),
        },
        _ => daemon_text(error),
    }
}

/// What a failed idea action ("Open pull request", "Create implementation
/// intent") says: as [`intent_error_text`], except that the daemon's own
/// sentence for `invalid_state` is shown ("the agent is still working",
/// "the idea intent has not been sent yet"), not that the intent changed.
pub fn idea_action_error_text(error: &LinkError) -> String {
    match error {
        LinkError::Client(ClientError::Api { code, .. }) if code == "invalid_state" => {
            daemon_text(error)
        }
        _ => intent_error_text(error),
    }
}

/// The daemon's message of `error` by [`intent_error_text`]'s rules, or our
/// sentence for a failure that has none.
fn daemon_text(error: &LinkError) -> String {
    match error {
        LinkError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        LinkError::Stopped => "The daemon link has stopped".to_owned(),
        LinkError::Client(
            ClientError::Timeout
            | ClientError::Connect(_)
            | ClientError::Transport(_)
            | ClientError::Decode { .. }
            | ClientError::ResponseTooLarge { .. }
            | ClientError::WebSocket(_)
            | ClientError::EventsHandshakeTooLarge
            | ClientError::InvalidPathSegment,
        ) => DAEMON_UNREACHABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::File { .. }) => FILE_UNREADABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::Api { code, message, .. }) => {
            let line = text::line(message, MAX_SHOWN_MESSAGE_CHARS);
            if code.starts_with("http_") || line.is_empty() {
                return COULD_NOT_TEXT.to_owned();
            }
            let mut kept: String = line.chars().take(MESSAGE_CHARS).collect();
            if kept.len() < line.len() {
                kept.push('…');
            }
            capitalized(&kept)
        }
    }
}

/// Our sentence for a daemon error code an intent command can answer with.
fn intent_code_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "polishing" => "The intent is still being polished.",
        "invalid_state" => "The intent changed, so this is no longer possible.",
        "already_answered" => "That question is already answered.",
        "dependency_cycle" => "Those intents would depend on each other.",
        "dependency_cross_repo" => "A dependency must be in the same repository.",
        "intent_not_found" => "That intent no longer exists.",
        "repo_not_found" => "That repository no longer exists.",
        "folder_busy" => FOLDER_BUSY_TEXT,
        _ => return None,
    })
}

/// The queue limits Agent defaults offers.
pub const QUEUE_LIMIT_CHOICES: RangeInclusive<u32> = 1..=16;

/// A queue limit as the picker shows it; `None` and `0` mean no limit.
pub fn queue_limit_label(limit: Option<u32>) -> String {
    match limit {
        None | Some(0) => "No limit".to_owned(),
        Some(n) => n.to_string(),
    }
}
