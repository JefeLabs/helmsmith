//! View models for the intent views: every label, counter, status and
//! sentence they draw, derived without GPUI so it can be unit-tested.

use chrono::{DateTime, FixedOffset, Utc};
use helmsmith_client::ClientError;
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Repo};
use helmsmith_protocol::ids::{IntentId, ItemId, RepoId};
use helmsmith_protocol::intent::{
    Answer, Content, Intent, IntentKind, IntentState, Item, ItemStatus, Phase, Question,
};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::queue::QueueGroups;
use helmsmith_protocol::references::{
    is_reference_path, is_secret_name, Reference, ReferenceAt, ReferenceKind,
};
use helmsmith_protocol::sign_ins::SignInsOverview;
use helmsmith_protocol::text;

use helmsmith_agents_model::agent_rows_vm::{
    agent_dot, program_text, state_dot, state_kind, state_label, warning_kind_in,
};
use helmsmith_desktop_model::banners::{DotFill, DotStyle, StateKind};
use helmsmith_desktop_model::connection::Connection;
use helmsmith_desktop_model::link_types::LinkError;
use helmsmith_desktop_model::markdown::{heading_of, stripped};
use helmsmith_desktop_model::shell_model::ShellCore;
use helmsmith_desktop_model::times::LocalZone;
use helmsmith_desktop_model::words::{
    daemon_text, one_line, MAX_SHOWN_MESSAGE_CHARS, NOT_CONNECTED_TEXT,
};
use helmsmith_desktop_model::workspaces::RuntimeShape;
use helmsmith_limits_model::limits_vm::{hold_for, hold_reason};
use helmsmith_programs_model::programs_vm::{
    program_status, program_warnings, waiting_text, ProgramWarning, RowPrograms,
};
use helmsmith_sign_ins_model::sign_ins_vm::{intent_sign_in_hold, waiting_sign_in_text, where_of};

pub use helmsmith_desktop_model::choices::default_repo;
pub use helmsmith_desktop_model::links::body_link_opens;
pub use helmsmith_desktop_model::markdown::body_text;
pub use helmsmith_desktop_model::times::{age_text, created_text};
pub use helmsmith_desktop_model::words::intent_error_text;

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
        IntentKind::Design => "Design",
        IntentKind::Plan => "Plan",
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

/// The kinds the create screen offers, in order: the five work kinds, then
/// the two whose result is a document. Task is not offered.
pub const KIND_CHOICES: [KindChoice; 7] = [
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
    KindChoice {
        kind: IntentKind::Design,
        title: "Design",
        description: "a design document",
        key: "alt-d",
        shortcut: "⌥D",
    },
    KindChoice {
        kind: IntentKind::Plan,
        title: "Plan",
        description: "a step-by-step plan",
        key: "alt-p",
        shortcut: "⌥P",
    },
];

// ---- References --------------------------------------------------------------

/// The kinds of Reference the create screen offers, each with its name.
pub const REFERENCE_KINDS: [(ReferenceKind, &str); 6] = [
    (ReferenceKind::Design, "Design"),
    (ReferenceKind::PlanTask, "Plan task"),
    (ReferenceKind::Adr, "ADR"),
    (ReferenceKind::JourneyStep, "Journey step"),
    (ReferenceKind::Criterion, "Criterion"),
    (ReferenceKind::Doc, "Document"),
];

/// The name of a Reference's kind on the screen.
pub fn reference_kind_label(kind: ReferenceKind) -> &'static str {
    REFERENCE_KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Document", |(_, label)| label)
}

/// Why a design or plan intent made now could not be started where it is: the
/// runtime's agents run in a sandbox or in containers, or the repository has no source
/// control. Said under the Design and Plan rows; the row still makes the intent, since
/// the defaults may change before it is sent. `None` when nothing known refuses it.
pub fn document_kind_note(
    defaults: Option<&helmsmith_protocol::intent::AgentDefaults>,
    repo_is_plain: bool,
) -> Option<&'static str> {
    use helmsmith_protocol::agent::Isolation;
    let sandbox = defaults.is_some_and(|d| d.isolation.sandbox.default.is_some());
    let container = defaults.is_some_and(|d| d.isolation.default == Isolation::Container);
    if sandbox {
        Some("Kept only from a worktree with no sandbox: this runtime's agents run in a sandbox.")
    } else if container {
        Some("Kept only from a worktree with no sandbox: this runtime's agents run in containers.")
    } else if repo_is_plain {
        Some("Kept only from a worktree with no sandbox: this repository has no source control.")
    } else {
        None
    }
}

/// What the create screen's Add reference row holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceDraft {
    pub kind: ReferenceKind,
    pub repo: Option<RepoId>,
    pub path: String,
    pub anchor: String,
}

/// The Reference a draft makes: its path and anchor trimmed (an empty
/// anchor is none), in its repository, with no commit (the person's
/// references follow their copy) and no label (the file's name is shown).
/// The daemon also checks the runtime's own secret files and the home
/// folder's keys.
///
/// # Errors
///
/// The sentence shown under the row.
pub fn reference_of(draft: &ReferenceDraft) -> Result<Reference, &'static str> {
    let repo_id = draft.repo.ok_or("Choose a repository.")?;
    let path = draft.path.trim();
    if !is_reference_path(path) {
        return Err("Write a path inside the repository, such as docs/design.md.");
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    if is_secret_name(name, &[]) {
        return Err("A secret file cannot be referenced.");
    }
    let anchor = draft.anchor.trim();
    Ok(Reference {
        kind: draft.kind,
        at: ReferenceAt::Repo {
            repo_id,
            path: path.to_owned(),
            commit: None,
        },
        anchor: (!anchor.is_empty()).then(|| anchor.to_owned()),
        label: None,
    })
}

/// A Reference as a list shows it: its shown label, its kind and its
/// repository's folder (or "an artifact"), joined by ` · `.
pub fn reference_line(reference: &Reference, repos: &[Repo]) -> String {
    let place = match &reference.at {
        ReferenceAt::Repo { repo_id, .. } => repos
            .iter()
            .find(|repo| repo.id == *repo_id)
            .and_then(|repo| repo.path.file_name())
            .map_or_else(
                || "a repository not here".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            ),
        ReferenceAt::Artifact { .. } => "an artifact".to_owned(),
    };
    format!(
        "{} · {} · {place}",
        reference.shown_label(),
        reference_kind_label(reference.kind)
    )
}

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

/// The first heading and the first line of text of a Markdown body, as plain
/// text for a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyPreview {
    pub heading: Option<String>,
    pub line: Option<String>,
}

/// A line as plain text ([`stripped`]), cut to [`PREVIEW_CHARS`]
/// characters.
fn plain(line: &str) -> String {
    stripped(line).chars().take(PREVIEW_CHARS).collect()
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

/// The list's switch that shows the intents a routine made.
pub const FROM_ROUTINES_LABEL: &str = "From routines";
/// What the list says when the only intents the filter would show are a
/// routine's, hidden by the switch.
pub const ROUTINE_INTENTS_HIDDEN_TEXT: &str =
    "Intents a routine made are hidden. Turn on From routines to see them.";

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
    /// `From {label}` for an intent a routine made.
    pub routine: Option<String>,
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
            .field("routine_len", &self.routine.as_ref().map(String::len))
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
        routine: intent.routine_origin().map(|origin| {
            // As the routines' own views show a label: one clean line.
            let label = helmsmith_desktop_model::words::shown_text(
                &origin.label,
                helmsmith_protocol::routine::LABEL_MAX,
            );
            format!("From {label}")
        }),
    }
}

/// The model's cards, in its order, for `filter` with the intents a routine
/// made hidden (the list's switch as it opens), against the model's default
/// program. It reads the agent defaults only, no programs status, so
/// no card is blocked here, every dot is the circle and no label names a
/// runtime: the list draws [`intent_cards_for`] with what `row_programs`
/// reads and the shown runtime's shape and words.
pub fn intent_cards(
    model: &ShellCore,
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
        false,
    )
}

/// The cards the list draws from pre-fetched `intents` and `agents`, against
/// what `programs` knows of the runtime's programs: its default program, so
/// a Queued intent's card names its own program when it is not the default,
/// and their warnings, so a card's dot shows what they block and its meta
/// and label say why. Each dot is
/// drawn in `shape`, and each label names `runtime`, when given, after the
/// state. The intents a routine made are left out unless `from_routines`.
#[allow(clippy::too_many_arguments)]
pub fn intent_cards_for(
    intents: &[&Intent],
    agents: &[&Agent],
    filter: IntentFilterChoice,
    now: DateTime<FixedOffset>,
    programs: &RowPrograms,
    shape: RuntimeShape,
    runtime: Option<&str>,
    from_routines: bool,
) -> Vec<IntentCardVm> {
    intents
        .iter()
        .copied()
        .filter(|intent| shown(intent, filter, from_routines))
        .map(|intent| card(agents, intent, now, programs, shape, runtime))
        .collect()
}

/// Whether the list shows `intent`: `filter` matches it, and it is a
/// person's or `from_routines` is on.
fn shown(intent: &Intent, filter: IntentFilterChoice, from_routines: bool) -> bool {
    filter.matches(intent) && (from_routines || intent.routine_origin().is_none())
}

/// What the list says instead of cards, if anything, with the intents a
/// routine made hidden (the list's switch as it opens).
pub fn list_empty_text(model: &ShellCore, filter: IntentFilterChoice) -> Option<&'static str> {
    let intents = model.intents();
    list_empty_text_for(
        &intents,
        model.intents_loaded(),
        model.connection(),
        filter,
        false,
    )
}

/// What the list says instead of cards, from pre-fetched intent state: with
/// the switch off and only a routine's intents matching the filter, that they
/// are hidden.
pub fn list_empty_text_for(
    intents: &[&Intent],
    intents_loaded: bool,
    connection: Connection,
    filter: IntentFilterChoice,
    from_routines: bool,
) -> Option<&'static str> {
    if !intents_loaded && connection != Connection::Connected {
        return Some(NOT_CONNECTED_TEXT);
    }
    if intents.is_empty() {
        Some("No intents yet. Press + to describe what you want.")
    } else if intents
        .iter()
        .any(|intent| shown(intent, filter, from_routines))
    {
        None
    } else if intents.iter().any(|intent| filter.matches(intent)) {
        Some(ROUTINE_INTENTS_HIDDEN_TEXT)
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

pub fn dependency_vm(model: &ShellCore, item: &Item) -> DependencyVm {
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
    model: &ShellCore,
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
            groups: model.queue_groups(),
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
    /// The queue's groups and caps, while known ([`group_reason`]).
    pub groups: Option<&'a QueueGroups>,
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
    let grouped = holds
        .groups
        .and_then(|groups| group_reason(intents, agents, groups, intent));
    if let Some(GroupReason::Hold(hold)) = &grouped {
        return hold.clone();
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
    if let Some(GroupReason::CapFull {
        label,
        running,
        max,
    }) = grouped
    {
        return format!("Waiting: {label} ({running} of {max}) is in use.");
    }
    "Waiting for a free agent slot.".to_owned()
}

/// Why a queued intent's group keeps it waiting ([`group_reason`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupReason {
    /// The group is held, with this sentence.
    Hold(String),
    /// The group's cap is full: `running` of the cap's `max` agents work.
    CapFull {
        label: String,
        running: usize,
        max: u32,
    },
}

/// Why `intent`'s group keeps it waiting, as `groups` say: its hold, else its cap
/// when full. A cap's running agents are those `Working` or `Quiet` for an intent of a
/// group naming that cap, counted from the app's own agents and intents, so it can be a
/// moment behind the daemon. None for an intent with no group, a group with no row, or a
/// cap with no row or with room.
pub fn group_reason(
    intents: &[&Intent],
    agents: &[&Agent],
    groups: &QueueGroups,
    intent: &Intent,
) -> Option<GroupReason> {
    let group_of = |id| groups.groups.iter().find(|group| group.id == id);
    let group = group_of(intent.group_id?)?;
    if let Some(hold) = &group.hold {
        return Some(GroupReason::Hold(hold.clone()));
    }
    let cap_name = group.cap.as_deref()?;
    let cap = groups.caps.iter().find(|cap| cap.name == cap_name)?;
    let capped = |other: &Intent| {
        other
            .group_id
            .and_then(group_of)
            .is_some_and(|group| group.cap.as_deref() == Some(cap_name))
    };
    let running = agents
        .iter()
        .filter(|agent| matches!(agent.state, AgentState::Working | AgentState::Quiet))
        .filter(|agent| {
            agent
                .intent_id
                .is_some_and(|id| intents.iter().any(|other| other.id == id && capped(other)))
        })
        .count();
    (running >= cap.max as usize).then(|| GroupReason::CapFull {
        label: cap.label.clone(),
        running,
        max: cap.max,
    })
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
pub fn works_in_folder(model: &ShellCore, intent: &Intent) -> bool {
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
    helmsmith_desktop_model::links::is_github_address(url, "pull") && body_link_opens(url)
}

// ---- Create and settings -----------------------------------------------------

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
