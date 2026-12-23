//! Artifacts: typed records an intent or a group keeps, each a manifest and
//! its files. Agents leave them in their unit's `.artifacts/` folder, token
//! holders add them through the route, and the daemon makes a few kinds of
//! its own.
//!
//! What a manifest may say is checked here, by one rule for the daemon and
//! the app. The daemon fills every fact a manifest could claim: the ids, the
//! owner, who made it and when, and each file's type and size.

use std::io::Read;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, ArtifactId, GroupId, IntentId};
use crate::limits::PeriodUsage;
use crate::text::hidden;

/// The longest file name, in characters.
pub const FILE_NAME_MAX: usize = 100;
/// The most one file may hold.
pub const FILE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The most one artifact's files may hold together.
pub const ARTIFACT_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The most the artifacts of one group, or of one intent with no group, may
/// hold together.
pub const OWNER_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// The longest `manifest.json` read.
pub const MANIFEST_MAX_BYTES: usize = 64 * 1024;
/// The most files one artifact lists.
pub const MAX_FILES: usize = 64;
/// The longest title, in characters.
pub const TITLE_MAX_CHARS: usize = 200;
/// The most a runtime's artifacts may hold in all.
pub const TOTAL_MAX_BYTES: u64 = 32 * 1024 * 1024 * 1024;
/// The most read of a file the daemon parses: `result.json`, `tour.json` and
/// `findings.md`.
pub const BODY_READ_MAX: usize = 1024 * 1024;
/// The most entries read from one folder.
pub const MAX_DIR_ENTRIES: usize = 4096;

/// The longest decision, in characters.
pub const DECISION_MAX_CHARS: usize = 4000;

/// The longest step id, in characters.
const STEP_MAX_CHARS: usize = 32;
/// The longest slug before a criterion's `/AC-`, in characters.
const CRITERION_SLUG_MAX_CHARS: usize = 48;
/// The longest `command` of a `result.json`, in characters.
const CHECK_COMMAND_MAX_CHARS: usize = 2000;
/// The longest `summary` of a `result.json`, in characters.
const CHECK_SUMMARY_MAX_CHARS: usize = 4000;
/// The most steps of a code tour.
const TOUR_MAX_STEPS: usize = 200;
/// The longest repository name of a code tour's step, in characters.
const TOUR_REPO_MAX_CHARS: usize = 100;
/// The longest file path of a code tour's step, in characters.
const TOUR_FILE_MAX_CHARS: usize = 500;
/// The longest note of a code tour's step, in characters.
const TOUR_NOTE_MAX_CHARS: usize = 2000;

/// What an artifact is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Design,
    Plan,
    Review,
    ReviewSummary,
    CheckResult,
    Decision,
    Spending,
    ArchitectureDiagram,
    CodeTour,
    VisualComparison,
    PerformanceReport,
    Walkthrough,
}

impl ArtifactKind {
    /// Every kind, in the order above.
    pub const ALL: [ArtifactKind; 12] = [
        ArtifactKind::Design,
        ArtifactKind::Plan,
        ArtifactKind::Review,
        ArtifactKind::ReviewSummary,
        ArtifactKind::CheckResult,
        ArtifactKind::Decision,
        ArtifactKind::Spending,
        ArtifactKind::ArchitectureDiagram,
        ArtifactKind::CodeTour,
        ArtifactKind::VisualComparison,
        ArtifactKind::PerformanceReport,
        ArtifactKind::Walkthrough,
    ];

    /// The kind's word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            ArtifactKind::Design => "design",
            ArtifactKind::Plan => "plan",
            ArtifactKind::Review => "review",
            ArtifactKind::ReviewSummary => "review_summary",
            ArtifactKind::CheckResult => "check_result",
            ArtifactKind::Decision => "decision",
            ArtifactKind::Spending => "spending",
            ArtifactKind::ArchitectureDiagram => "architecture_diagram",
            ArtifactKind::CodeTour => "code_tour",
            ArtifactKind::VisualComparison => "visual_comparison",
            ArtifactKind::PerformanceReport => "performance_report",
            ArtifactKind::Walkthrough => "walkthrough",
        }
    }

    /// The kind whose word is `word`, matched exactly.
    pub fn from_word(word: &str) -> Option<ArtifactKind> {
        ArtifactKind::ALL.into_iter().find(|k| k.word() == word)
    }

    /// Whether this kind is made from `source`: an agent's folder, the
    /// route, or the daemon itself.
    pub fn made_from(self, source: ArtifactSource) -> bool {
        use ArtifactKind::*;
        match source {
            ArtifactSource::Folder => matches!(
                self,
                Design | Plan | Review | CheckResult | CodeTour | ArchitectureDiagram
            ),
            ArtifactSource::Route => matches!(
                self,
                Design
                    | Plan
                    | Review
                    | CheckResult
                    | CodeTour
                    | ArchitectureDiagram
                    | VisualComparison
                    | PerformanceReport
                    | Walkthrough
            ),
            ArtifactSource::Daemon => matches!(self, Decision | Spending | ReviewSummary),
        }
    }

    /// Whether this kind keeps files of `class`.
    pub fn holds(self, class: MediaClass) -> bool {
        use ArtifactKind::*;
        match self {
            VisualComparison => matches!(class, MediaClass::Image | MediaClass::Text),
            PerformanceReport => {
                matches!(
                    class,
                    MediaClass::Html | MediaClass::Image | MediaClass::Text
                )
            }
            Walkthrough => matches!(
                class,
                MediaClass::Video | MediaClass::Image | MediaClass::Text
            ),
            Design | Plan | Review | ReviewSummary | CheckResult | Decision | Spending
            | ArchitectureDiagram | CodeTour => class == MediaClass::Text,
        }
    }
}

/// How an artifact was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactSource {
    /// Filed from an agent's `.artifacts/` folder at the end of its turn.
    Folder,
    /// Added through `POST /v1/artifacts` by a holder of the runtime's token.
    Route,
    /// Made by the daemon itself.
    Daemon,
}

/// A file's type, on the wire as its MIME type. It comes from the file's
/// name, and its bytes must match it. SVG is never kept: a file opened as
/// SVG runs script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Media {
    #[serde(rename = "text/markdown")]
    Markdown,
    #[serde(rename = "text/plain")]
    Text,
    #[serde(rename = "application/json")]
    Json,
    #[serde(rename = "text/vnd.mermaid")]
    Mermaid,
    #[serde(rename = "text/html")]
    Html,
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/gif")]
    Gif,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "video/mp4")]
    Mp4,
    #[serde(rename = "video/webm")]
    Webm,
}

/// The four classes of [`Media`] a kind keeps or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaClass {
    Text,
    Html,
    Image,
    Video,
}

impl Media {
    /// The type a file name's extension, in any case, names; `None` for
    /// anything else, `.svg` among them.
    pub fn of_name(name: &str) -> Option<Media> {
        let (_, extension) = name.rsplit_once('.')?;
        Some(match extension.to_ascii_lowercase().as_str() {
            "md" => Media::Markdown,
            "txt" => Media::Text,
            "json" => Media::Json,
            "mmd" => Media::Mermaid,
            "html" => Media::Html,
            "png" => Media::Png,
            "jpg" | "jpeg" => Media::Jpeg,
            "gif" => Media::Gif,
            "webp" => Media::Webp,
            "mp4" => Media::Mp4,
            "webm" => Media::Webm,
            _ => return None,
        })
    }

    /// The MIME type.
    pub fn mime(self) -> &'static str {
        match self {
            Media::Markdown => "text/markdown",
            Media::Text => "text/plain",
            Media::Json => "application/json",
            Media::Mermaid => "text/vnd.mermaid",
            Media::Html => "text/html",
            Media::Png => "image/png",
            Media::Jpeg => "image/jpeg",
            Media::Gif => "image/gif",
            Media::Webp => "image/webp",
            Media::Mp4 => "video/mp4",
            Media::Webm => "video/webm",
        }
    }

    /// Its class.
    pub fn class(self) -> MediaClass {
        match self {
            Media::Markdown | Media::Text | Media::Json | Media::Mermaid => MediaClass::Text,
            Media::Html => MediaClass::Html,
            Media::Png | Media::Jpeg | Media::Gif | Media::Webp => MediaClass::Image,
            Media::Mp4 | Media::Webm => MediaClass::Video,
        }
    }

    /// Whether it is plain text: Markdown, text, JSON or Mermaid. HTML is
    /// not, since it is shown as a page.
    pub fn is_text(self) -> bool {
        self.class() == MediaClass::Text
    }
}

/// Where a file's bytes are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Stored {
    /// In the runtime's data folder.
    Data,
    /// In a repository's records.
    Meta,
}

/// Who made an artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MadeBy {
    /// The agent whose folder it was filed from; `None` for the route's and
    /// the daemon's.
    #[serde(default)]
    pub agent: Option<AgentId>,
    /// That agent's role, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<crate::skill_packs::RoleName>,
}

/// One kept file of an artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactFile {
    pub name: String,
    pub media: Media,
    pub bytes: u64,
    pub stored: Stored,
}

/// A listed file that was not kept, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RefusedFile {
    /// Its name, cleaned and cut ([`shown_name`]).
    pub name: String,
    pub why: String,
}

/// What the daemon read from an artifact's files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ArtifactBody {
    /// A `check_result`'s `result.json`.
    Check(CheckResult),
    /// A `review`'s findings, read from `findings.md`.
    Review(ReviewFindings),
    /// A `spending` report.
    Spending(SpendingReport),
}

/// A check's command, its exit code and what it said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CheckResult {
    pub command: String,
    pub exit: i32,
    pub summary: String,
}

/// A review's findings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewFindings {
    pub findings: Vec<Finding>,
    /// Bracketed bullet lines that did not read as a finding.
    pub unread_lines: u32,
    /// Findings past the most kept, counted.
    pub more: u32,
}

/// One finding of a review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Finding {
    pub severity: Severity,
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub path: Option<String>,
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_u32")
    )]
    pub line: Option<u32>,
    pub text: String,
}

/// How much a finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Blocking,
    Major,
    Minor,
    Note,
}

/// What an owner's agents spent over a period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpendingReport {
    pub usage: PeriodUsage,
    /// The programs' own estimate in dollars, two decimals; `None` when no
    /// run reported one.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub est_usd: Option<String>,
    pub by_agent: Vec<AgentSpending>,
}

/// A program's own cost estimate as a spending report shows it: dollars
/// with two decimals, marked "est." where shown; `None` when no run
/// reported one.
#[must_use]
pub fn est_usd(cost_usd: Option<f64>) -> Option<String> {
    cost_usd
        .filter(|cost| cost.is_finite() && (0.0..EST_USD_BELOW).contains(cost))
        .map(|cost| format!("{cost:.2}"))
}

/// What an estimate stays below, in dollars: nine digits before the point.
const EST_USD_BELOW: f64 = 1e9;

/// Whether `text` is an estimate as [`est_usd`] writes one: 1 to 9 digits,
/// a point and two digits.
#[must_use]
pub fn is_est_usd(text: &str) -> bool {
    let Some((dollars, cents)) = text.split_once('.') else {
        return false;
    };
    (1..=9).contains(&dollars.len())
        && cents.len() == 2
        && dollars
            .bytes()
            .chain(cents.bytes())
            .all(|b| b.is_ascii_digit())
}

/// What one agent spent over the period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentSpending {
    pub agent: AgentId,
    pub counted_tokens: u64,
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub est_usd: Option<String>,
}

/// An artifact: its manifest, as the daemon keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Artifact {
    pub id: ArtifactId,
    pub kind: ArtifactKind,
    #[serde(default)]
    pub group: Option<GroupId>,
    #[serde(default)]
    pub intent: Option<IntentId>,
    /// The step of a plan it belongs to.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub step: Option<String>,
    /// The acceptance criterion it shows, `<slug>/AC-<n>`.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub criterion: Option<String>,
    pub made_by: MadeBy,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub made_at: DateTime<Utc>,
    pub title: String,
    pub files: Vec<ArtifactFile>,
    pub refused: Vec<RefusedFile>,
    /// The artifact of the same owner and origin this one replaces.
    #[serde(default)]
    pub supersedes: Option<ArtifactId>,
    #[serde(default)]
    pub body: Option<ArtifactBody>,
    pub made_from: ArtifactSource,
    /// Whether what it holds may be used: a review filed after its agent
    /// changed files, or whose agent's copies could not be read, is marked.
    #[serde(default, rename = "use", skip_serializing_if = "ArtifactUse::is_used")]
    pub use_: ArtifactUse,
}

/// Whether an artifact's findings may be used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactUse {
    /// They may be used.
    #[default]
    Used,
    /// The reviewer changed files before it filed them.
    ChangedFiles,
    /// The reviewer's working copies could not be read.
    ChangesUnread,
}

impl ArtifactUse {
    /// Its word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            Self::Used => "used",
            Self::ChangedFiles => "changed_files",
            Self::ChangesUnread => "changes_unread",
        }
    }

    /// Why its findings were not used; none when they may be.
    pub fn sentence(self) -> Option<&'static str> {
        match self {
            Self::Used => None,
            Self::ChangedFiles => Some("This review changed files; its findings were not used."),
            Self::ChangesUnread => {
                Some("This review's working copies could not be read; its findings were not used.")
            }
        }
    }

    /// Whether it is [`ArtifactUse::Used`].
    pub fn is_used(&self) -> bool {
        *self == Self::Used
    }
}

impl Artifact {
    /// The artifact as `artifact_added` and the list carry it: without its
    /// body, which can hold hundreds of findings; a client reads it from
    /// `GET /v1/artifacts/{id}`.
    #[must_use]
    pub fn for_event(&self) -> Artifact {
        Artifact {
            body: None,
            ..self.clone()
        }
    }
}

/// The answer of `GET /v1/artifacts`, newest first, each without its body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Artifacts {
    pub artifacts: Vec<Artifact>,
}

/// The query of `GET /v1/artifacts`: exactly one of the two.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactsQuery {
    #[serde(default)]
    pub intent: Option<IntentId>,
    #[serde(default)]
    pub group: Option<GroupId>,
}

/// What an agent's `manifest.json`, or the route's manifest part, says.
/// Unknown fields are ignored, and so is every fact only the daemon says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GivenManifest {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub step: Option<String>,
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_string")
    )]
    pub criterion: Option<String>,
    pub files: Vec<GivenFile>,
}

/// A file a manifest lists; any other field of the entry is ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GivenFile {
    pub name: String,
}

/// The manifest part of `POST /v1/artifacts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NewArtifact {
    #[serde(flatten)]
    pub manifest: GivenManifest,
    #[serde(default)]
    pub intent: Option<IntentId>,
    #[serde(default)]
    pub group: Option<GroupId>,
}

/// A manifest [`check_manifest`] took: its kind, its checked title, step and
/// criterion, the files to keep and the listed names it refused. Made only
/// by [`check_manifest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedManifest {
    kind: ArtifactKind,
    title: String,
    step: Option<String>,
    criterion: Option<String>,
    files: Vec<String>,
    refused: Vec<RefusedFile>,
}

impl CheckedManifest {
    pub fn kind(&self) -> ArtifactKind {
        self.kind
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn step(&self) -> Option<&str> {
        self.step.as_deref()
    }

    pub fn criterion(&self) -> Option<&str> {
        self.criterion.as_deref()
    }

    /// The names to keep, as listed.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// The listed names refused before any file was read.
    pub fn refused(&self) -> &[RefusedFile] {
        &self.refused
    }
}

/// Why a file is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileRefusal {
    NotAllowed,
    NotForKind,
    NotAFileName,
    Missing,
    Link,
    TooLarge,
    ArtifactTooLarge,
    NotText,
    NotJson,
    Dropped,
    /// A read or a write failed while it was copied.
    Unreadable,
}

impl FileRefusal {
    /// The reason, as an artifact's refused list shows it.
    pub fn sentence(self) -> &'static str {
        match self {
            FileRefusal::NotAllowed => "not an image, a video, text or HTML",
            FileRefusal::NotForKind => "not kept in this kind of artifact",
            FileRefusal::NotAFileName => "not a file name",
            FileRefusal::Missing => "listed but not there",
            FileRefusal::Link => "a link, not a file",
            FileRefusal::TooLarge => "larger than 64 MiB",
            FileRefusal::ArtifactTooLarge => "would pass the artifact's 256 MiB",
            FileRefusal::NotText => "not UTF-8 text",
            FileRefusal::NotJson => "not JSON",
            FileRefusal::Dropped => "Dropped to keep these artifacts within 4 GiB.",
            FileRefusal::Unreadable => "could not be read",
        }
    }
}

/// Whether `name` may name a kept file: 1 to 100 of `A-Z a-z 0-9 . _ -`,
/// not starting with `.` (so never `.` or `..`, and never a path), and never
/// `manifest.json` in any case.
pub fn is_file_name(name: &str) -> bool {
    (1..=FILE_NAME_MAX).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.starts_with('.')
        && !name.eq_ignore_ascii_case("manifest.json")
}

/// A name as a refusal shows it: its hidden characters dropped, at most 100
/// characters.
pub fn shown_name(name: &str) -> String {
    name.chars()
        .take(4 * FILE_NAME_MAX)
        .filter(|c| !hidden(*c))
        .take(FILE_NAME_MAX)
        .collect()
}

/// A title made from a document's text: its first line, hidden characters
/// dropped, trimmed, at most 200 characters.
pub fn clean_title(text: &str) -> String {
    let first = text.split(['\n', '\r']).next().unwrap_or_default();
    let kept: String = first.chars().filter(|c| !hidden(*c)).collect();
    kept.trim().chars().take(TITLE_MAX_CHARS).collect()
}

/// Whether `leading`, a file's first bytes, match `media`. Images and videos
/// are judged by their leading bytes; text and HTML always match here, since
/// [`TextCheck`] judges those.
pub fn media_matches(media: Media, leading: &[u8]) -> bool {
    match media {
        Media::Png => leading.starts_with(b"\x89PNG\r\n\x1a\n"),
        Media::Jpeg => leading.starts_with(&[0xff, 0xd8, 0xff]),
        Media::Gif => leading.starts_with(b"GIF87a") || leading.starts_with(b"GIF89a"),
        Media::Webp => {
            leading.len() >= 12 && leading.starts_with(b"RIFF") && &leading[8..12] == b"WEBP"
        }
        Media::Mp4 => leading.len() >= 8 && &leading[4..8] == b"ftyp",
        Media::Webm => leading.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        Media::Markdown | Media::Text | Media::Json | Media::Mermaid | Media::Html => true,
    }
}

/// Checks text as it streams in chunks: valid UTF-8 with no NUL byte. A
/// character cut by a chunk's end is carried into the next.
#[derive(Debug, Default)]
pub struct TextCheck {
    /// The start of a character the last chunk cut, at most three bytes.
    carry: Vec<u8>,
}

impl TextCheck {
    pub fn new() -> TextCheck {
        TextCheck::default()
    }

    /// Checks the next chunk.
    ///
    /// # Errors
    ///
    /// [`FileRefusal::NotText`] on a NUL byte or bytes that are not UTF-8.
    pub fn push(&mut self, chunk: &[u8]) -> Result<(), FileRefusal> {
        if chunk.contains(&0) {
            return Err(FileRefusal::NotText);
        }
        let joined;
        let bytes = if self.carry.is_empty() {
            chunk
        } else {
            joined = [self.carry.as_slice(), chunk].concat();
            joined.as_slice()
        };
        match std::str::from_utf8(bytes) {
            Ok(_) => {
                self.carry.clear();
                Ok(())
            }
            // Only a character cut by the chunk's end may wait for the next.
            Err(e) if e.error_len().is_none() => {
                self.carry = bytes[e.valid_up_to()..].to_vec();
                Ok(())
            }
            Err(_) => Err(FileRefusal::NotText),
        }
    }

    /// Ends the text.
    ///
    /// # Errors
    ///
    /// [`FileRefusal::NotText`] when a character is still cut.
    pub fn finish(self) -> Result<(), FileRefusal> {
        if self.carry.is_empty() {
            Ok(())
        } else {
            Err(FileRefusal::NotText)
        }
    }
}

/// The deepest a JSON document may nest its arrays and objects.
const JSON_MAX_DEPTH: usize = 128;

/// Passes a JSON document's bytes through, failing once its arrays and
/// objects nest deeper than [`JSON_MAX_DEPTH`]. Brackets inside strings are
/// not counted.
struct DepthLimited<R> {
    inner: R,
    depth: usize,
    in_string: bool,
    escaped: bool,
}

impl<R: Read> Read for DepthLimited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        for &b in &buf[..n] {
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.in_string = false;
                }
                continue;
            }
            match b {
                b'"' => self.in_string = true,
                b'[' | b'{' => {
                    self.depth += 1;
                    if self.depth > JSON_MAX_DEPTH {
                        return Err(std::io::Error::other("nested too deep"));
                    }
                }
                b']' | b'}' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
        Ok(n)
    }
}

/// Checks that `from` reads as one JSON document, building no tree of it,
/// nested no deeper than 128.
///
/// # Errors
///
/// [`FileRefusal::NotJson`] when it does not.
pub fn check_json<R: Read>(from: R) -> Result<(), FileRefusal> {
    let limited = DepthLimited {
        inner: from,
        depth: 0,
        in_string: false,
        escaped: false,
    };
    serde_json::from_reader::<_, serde::de::IgnoredAny>(limited)
        .map(|_| ())
        .map_err(|_| FileRefusal::NotJson)
}

/// Checks a whole text or HTML file: [`TextCheck`], then [`check_json`] for
/// JSON. Images and videos are judged by [`media_matches`] instead, and pass
/// here.
///
/// # Errors
///
/// [`FileRefusal::NotText`] or [`FileRefusal::NotJson`].
pub fn check_text(media: Media, bytes: &[u8]) -> Result<(), FileRefusal> {
    if !matches!(media.class(), MediaClass::Text | MediaClass::Html) {
        return Ok(());
    }
    let mut check = TextCheck::new();
    check.push(bytes)?;
    check.finish()?;
    if media == Media::Json {
        check_json(bytes)?;
    }
    Ok(())
}

/// Whether `step` is a step id: a lower-case letter or digit, then up to 31
/// more of them or `-`.
fn is_step_id(step: &str) -> bool {
    is_slug(step, STEP_MAX_CHARS)
}

/// Whether `criterion` is a criterion id, `<slug>/AC-<n>`, `n` from 1 to
/// 9999.
fn is_criterion_id(criterion: &str) -> bool {
    let Some((slug, number)) = criterion.split_once("/AC-") else {
        return false;
    };
    is_slug(slug, CRITERION_SLUG_MAX_CHARS)
        && (1..=4).contains(&number.len())
        && number.bytes().all(|b| b.is_ascii_digit())
        && !number.starts_with('0')
}

/// Whether `text` is 1 to `max` of lower-case letters, digits and `-`, not
/// starting with `-`.
fn is_slug(text: &str, max: usize) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && text.len() <= max
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Checks a title, a step and a criterion by the rules every artifact meets,
/// answering the first problem's sentence. A title is one line of 1 to 200
/// characters, none of them hidden.
///
/// # Errors
///
/// The first problem's sentence.
pub fn check_title_step_criterion(
    title: &str,
    step: Option<&str>,
    criterion: Option<&str>,
) -> Result<(), &'static str> {
    if title.trim().is_empty()
        || title.chars().count() > TITLE_MAX_CHARS
        || title.chars().any(hidden)
    {
        return Err("A title is one line of 1 to 200 characters.");
    }
    if step.is_some_and(|s| !is_step_id(s)) {
        return Err("Not a step id.");
    }
    if criterion.is_some_and(|c| !is_criterion_id(c)) {
        return Err("Not a criterion id.");
    }
    Ok(())
}

/// Checks what a manifest says, made from `source`. The first problem with
/// its kind, title, step, criterion or list refuses the whole of it; a
/// listed name that cannot be kept is only refused itself.
///
/// # Errors
///
/// The first problem's sentence.
pub fn check_manifest(
    given: &GivenManifest,
    source: ArtifactSource,
) -> Result<CheckedManifest, &'static str> {
    let kind = ArtifactKind::from_word(&given.kind).ok_or("Not a kind of artifact.")?;
    if !kind.made_from(source) {
        return Err("This kind of artifact is not made here.");
    }
    check_title_step_criterion(
        &given.title,
        given.step.as_deref(),
        given.criterion.as_deref(),
    )?;
    if given.files.is_empty() || given.files.len() > MAX_FILES {
        return Err("An artifact lists 1 to 64 files.");
    }
    let mut seen = std::collections::HashSet::new();
    if !given
        .files
        .iter()
        .all(|f| seen.insert(f.name.to_lowercase()))
    {
        return Err("A file is listed twice.");
    }
    let mut files = Vec::new();
    let mut refused = Vec::new();
    for GivenFile { name } in &given.files {
        let why = if !is_file_name(name) {
            Some(FileRefusal::NotAFileName)
        } else {
            match Media::of_name(name) {
                None => Some(FileRefusal::NotAllowed),
                Some(media) if !kind.holds(media.class()) => Some(FileRefusal::NotForKind),
                Some(_) => None,
            }
        };
        match why {
            Some(why) => refused.push(RefusedFile {
                name: shown_name(name),
                why: why.sentence().to_owned(),
            }),
            None => files.push(name.clone()),
        }
    }
    Ok(CheckedManifest {
        kind,
        title: given.title.clone(),
        step: given.step.clone(),
        criterion: given.criterion.clone(),
        files,
        refused,
    })
}

/// Checks that the kept `files` hold the file `kind` must hold.
///
/// # Errors
///
/// A sentence naming the kind and what it must hold.
pub fn must_hold(kind: ArtifactKind, files: &[ArtifactFile]) -> Result<(), String> {
    let named = |name: &'static str| (files.iter().any(|f| f.name == name), name);
    let of_class = |class: MediaClass, what: &'static str| {
        (files.iter().any(|f| f.media.class() == class), what)
    };
    let (held, what) = match kind {
        ArtifactKind::Design => named("design.md"),
        ArtifactKind::Plan => named("plan.md"),
        ArtifactKind::Review => named("findings.md"),
        ArtifactKind::CheckResult => named("result.json"),
        ArtifactKind::CodeTour => named("tour.json"),
        ArtifactKind::Decision => named("decision.md"),
        ArtifactKind::Spending => named("spending.json"),
        ArtifactKind::ArchitectureDiagram => (
            files.iter().any(|f| f.media == Media::Mermaid),
            "a .mmd file",
        ),
        ArtifactKind::VisualComparison => of_class(MediaClass::Image, "an image"),
        ArtifactKind::PerformanceReport => of_class(MediaClass::Html, "an .html file"),
        ArtifactKind::Walkthrough => of_class(MediaClass::Video, "a video"),
        ArtifactKind::ReviewSummary => (true, ""),
    };
    if held {
        Ok(())
    } else {
        Err(format!("A {} artifact must hold {what}.", kind.word()))
    }
}

/// The most findings one review keeps; the rest are counted.
pub const MAX_FINDINGS: usize = 500;

/// The longest path of a finding, in characters.
const FINDING_PATH_MAX_CHARS: usize = 500;

/// The highest line a finding names.
const FINDING_LINE_MAX: u32 = 10_000_000;

/// The longest text of a finding kept, in characters.
const FINDING_TEXT_MAX_CHARS: usize = 1000;

/// A severity's word, in any case.
fn severity_of(word: &str) -> Option<Severity> {
    match word.to_ascii_lowercase().as_str() {
        "blocking" => Some(Severity::Blocking),
        "major" => Some(Severity::Major),
        "minor" => Some(Severity::Minor),
        "note" => Some(Severity::Note),
        _ => None,
    }
}

/// `rest` as `<path>:<line>: <text>`: the path with no white space, at most
/// 500 characters, and the line from 1 to 10,000,000.
fn placed(rest: &str) -> Option<(&str, u32, &str)> {
    let (path, after) = rest.split_once(':')?;
    let (line, text) = after.split_once(": ")?;
    let path_ok = !path.is_empty()
        && path.chars().count() <= FINDING_PATH_MAX_CHARS
        && !path.chars().any(char::is_whitespace);
    let line: u32 = line
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| line.parse().ok())
        .flatten()?;
    (path_ok && (1..=FINDING_LINE_MAX).contains(&line)).then_some((path, line, text))
}

/// One finding line, after its leading spaces: `- [<severity>] <path>:<line>:
/// <text>` or `- [<severity>] <text>`, `*` for `-` too.
fn finding_of(line: &str) -> Option<Finding> {
    let inner = line
        .strip_prefix("- [")
        .or_else(|| line.strip_prefix("* ["))?;
    let (word, rest) = inner.split_once(']')?;
    let severity = severity_of(word)?;
    let rest = rest.strip_prefix(' ')?.trim();
    if rest.is_empty() {
        return None;
    }
    // A place is kept only for a path inside its repository; another is
    // dropped, and its text kept.
    let (path, line, text) = match placed(rest) {
        Some((path, line, text)) if is_inner_path(path) => {
            (Some(path.to_owned()), Some(line), text.trim())
        }
        Some((_, _, text)) => (None, None, text.trim()),
        None => (None, None, rest),
    };
    let text: String = without_hidden(text)
        .chars()
        .take(FINDING_TEXT_MAX_CHARS)
        .collect();
    if text.trim().is_empty() {
        return None;
    }
    Some(Finding {
        severity,
        path,
        line,
        text,
    })
}

/// A review's findings, read from its `findings.md`: each line, after its
/// leading spaces, of the form `- [<severity>] <path>:<line>: <text>` or
/// `- [<severity>] <text>` (`*` for `-` too), the severity one of
/// `blocking`, `major`, `minor` and `note` in any case. A bracketed bullet
/// that does not read so is counted in `unread_lines`; every other line is
/// ignored. Past [`MAX_FINDINGS`], the rest are counted in `more`.
#[must_use]
pub fn parse_findings(text: &str) -> ReviewFindings {
    let mut findings = Vec::new();
    let mut unread_lines = 0u32;
    let mut more = 0u32;
    for line in text.lines() {
        let line = line.trim_start();
        if !(line.starts_with("- [") || line.starts_with("* [")) {
            continue;
        }
        match finding_of(line) {
            Some(_) if findings.len() == MAX_FINDINGS => more = more.saturating_add(1),
            Some(finding) => findings.push(finding),
            None => unread_lines = unread_lines.saturating_add(1),
        }
    }
    ReviewFindings {
        findings,
        unread_lines,
        more,
    }
}

/// `text` with every hidden character dropped, as a title is cleaned.
fn without_hidden(text: &str) -> String {
    text.chars().filter(|c| !hidden(*c)).collect()
}

/// The shape `result.json` is read as.
#[derive(Deserialize)]
struct GivenCheckResult {
    command: String,
    exit: i32,
    summary: String,
}

/// Reads a `check_result`'s `result.json`.
///
/// # Errors
///
/// One sentence, whatever is wrong with it.
pub fn parse_check_result(bytes: &[u8]) -> Result<CheckResult, &'static str> {
    const REFUSED: &str = "result.json must give command, exit and summary.";
    let given: GivenCheckResult = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
    let command = without_hidden(&given.command);
    // A summary keeps its line breaks; any other hidden character is a space.
    let summary = crate::text::keep_lines(&given.summary);
    let command_chars = command.chars().count();
    if !(1..=CHECK_COMMAND_MAX_CHARS).contains(&command_chars)
        || summary.chars().count() > CHECK_SUMMARY_MAX_CHARS
    {
        return Err(REFUSED);
    }
    Ok(CheckResult {
        command,
        exit: given.exit,
        summary,
    })
}

/// The shape `tour.json` is read as.
#[derive(Deserialize)]
struct GivenTour {
    steps: Vec<GivenTourStep>,
}

#[derive(Deserialize)]
struct GivenTourStep {
    repo: String,
    file: String,
    lines: [u32; 2],
    note: String,
}

/// Whether a character may not stand in a tour's repository name or path:
/// a backslash, a NUL, or a hidden or control character.
fn unsafe_in_tour(c: char) -> bool {
    c == '\\' || hidden(c)
}

/// Whether `repo` is one plain name: never `.` or `..`, and no `/`, `\`,
/// `:`, NUL, or hidden or control character.
fn is_plain_repo_name(repo: &str) -> bool {
    !matches!(repo, "." | "..")
        && !repo
            .chars()
            .any(|c| matches!(c, '/' | ':') || unsafe_in_tour(c))
}

/// Whether `file` is a path inside its repository: each of its parts a
/// plain name (no `..`, `.`, root or prefix), with no backslash, NUL, or
/// hidden or control character.
fn is_inner_path(file: &str) -> bool {
    !file.chars().any(unsafe_in_tour)
        && std::path::Path::new(file)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

/// Checks a `code_tour`'s `tour.json`: 1 to 200 steps, each one plain
/// repository name, a path inside it, a range of lines and a note. A
/// reader of a step still matches its repository against the agent's own
/// and checks the path stays inside it once resolved.
///
/// # Errors
///
/// One sentence, whatever is wrong with it.
pub fn check_code_tour(bytes: &[u8]) -> Result<(), &'static str> {
    const REFUSED: &str = "tour.json is not a code tour.";
    let tour: GivenTour = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
    let step_ok = |s: &GivenTourStep| {
        let repo_chars = s.repo.chars().count();
        let file_chars = s.file.chars().count();
        let [from, to] = s.lines;
        (1..=TOUR_REPO_MAX_CHARS).contains(&repo_chars)
            && is_plain_repo_name(&s.repo)
            && (1..=TOUR_FILE_MAX_CHARS).contains(&file_chars)
            && is_inner_path(&s.file)
            && 1 <= from
            && from <= to
            && s.note.chars().count() <= TOUR_NOTE_MAX_CHARS
    };
    if (1..=TOUR_MAX_STEPS).contains(&tour.steps.len()) && tour.steps.iter().all(step_ok) {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_never_paths_or_hidden() {
        let long = "a".repeat(100);
        for good in [
            "design.md",
            "desktop-before.png",
            "a_b.c-1.json",
            long.as_str(),
        ] {
            assert!(is_file_name(good), "{good}");
        }
        let too_long = "a".repeat(101);
        for bad in [
            "",
            ".",
            "..",
            ".env",
            "a/b",
            "../x",
            "a b",
            "manifest.json",
            "Manifest.JSON",
            too_long.as_str(),
            "é.md",
        ] {
            assert!(!is_file_name(bad), "{bad}");
        }
    }

    #[test]
    fn media_come_from_the_name_and_svg_is_none() {
        assert_eq!(Media::of_name("Shot.PNG"), Some(Media::Png));
        assert_eq!(
            Media::of_name("flow.mmd").map(Media::mime),
            Some("text/vnd.mermaid")
        );
        for none in ["x.svg", "x", "x.exe", "x.htm"] {
            assert_eq!(Media::of_name(none), None, "{none}");
        }
        assert_eq!(serde_json::to_string(&Media::Png).unwrap(), "\"image/png\"");
    }

    #[test]
    fn bytes_must_match_the_name_s_type() {
        assert!(media_matches(Media::Png, b"\x89PNG\r\n\x1a\n...."));
        assert!(!media_matches(Media::Png, b"<html><script>"));
        assert!(media_matches(Media::Webm, &[0x1a, 0x45, 0xdf, 0xa3, 0, 0]));
        assert_eq!(check_text(Media::Markdown, b"# Hi\n"), Ok(()));
        assert_eq!(
            check_text(Media::Markdown, b"a\0b"),
            Err(FileRefusal::NotText)
        );
        assert_eq!(
            check_text(Media::Markdown, &[0xff, 0xfe]),
            Err(FileRefusal::NotText)
        );
        assert_eq!(check_text(Media::Json, b"{"), Err(FileRefusal::NotJson));
    }

    #[test]
    fn text_is_checked_as_it_streams_and_json_depth_is_bounded() {
        let mut c = TextCheck::new();
        let e = "é".as_bytes();
        assert_eq!(c.push(&[b'a', e[0]]), Ok(())); // a character cut by the chunk's end
        assert_eq!(c.push(&[e[1], b'b']), Ok(()));
        assert_eq!(c.finish(), Ok(()));
        let mut cut = TextCheck::new();
        assert_eq!(cut.push(&[e[0]]), Ok(()));
        assert_eq!(cut.finish(), Err(FileRefusal::NotText));
        let balanced = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert_eq!(check_json(balanced.as_bytes()), Err(FileRefusal::NotJson));
        assert_eq!(check_json(&b"[0,0,0]"[..]), Ok(()));
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert_eq!(check_json(nested(128).as_bytes()), Ok(()));
        assert_eq!(
            check_json(nested(129).as_bytes()),
            Err(FileRefusal::NotJson)
        );
        assert_eq!(check_json(&br#"["[[[[\"[", {"a": "}}}"}]"#[..]), Ok(()));
    }

    #[test]
    fn a_title_is_cleaned_to_one_line_of_at_most_200_characters() {
        assert_eq!(clean_title("Flow\u{1b}[31m list\nsecond"), "Flow[31m list");
        assert_eq!(clean_title(&"é".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn each_source_makes_only_its_kinds() {
        use ArtifactSource::*;
        assert!(
            ArtifactKind::CheckResult.made_from(Folder)
                && ArtifactKind::CheckResult.made_from(Route)
        );
        assert!(
            !ArtifactKind::Walkthrough.made_from(Folder)
                && ArtifactKind::Walkthrough.made_from(Route)
        );
        for daemon_only in [
            ArtifactKind::Spending,
            ArtifactKind::Decision,
            ArtifactKind::ReviewSummary,
        ] {
            assert!(
                !daemon_only.made_from(Folder)
                    && !daemon_only.made_from(Route)
                    && daemon_only.made_from(Daemon)
            );
        }
    }

    #[test]
    fn a_manifest_is_refused_with_its_first_problem_and_bad_names_are_listed_not_fatal() {
        let m = |kind: &str, files: &[&str]| GivenManifest {
            kind: kind.into(),
            title: "Flow list".into(),
            step: Some("s3".into()),
            criterion: Some("add-flows/AC-2".into()),
            files: files
                .iter()
                .map(|n| GivenFile { name: (*n).into() })
                .collect(),
        };
        assert_eq!(
            check_manifest(&m("poster", &["a.md"]), ArtifactSource::Folder).unwrap_err(),
            "Not a kind of artifact."
        );
        assert_eq!(
            check_manifest(&m("spending", &["a.json"]), ArtifactSource::Folder).unwrap_err(),
            "This kind of artifact is not made here."
        );
        let ok = check_manifest(
            &m(
                "code_tour",
                &["tour.json", "../../etc/passwd", "shot.png", "x.svg"],
            ),
            ArtifactSource::Folder,
        )
        .unwrap();
        assert_eq!(ok.files(), ["tour.json"]);
        assert_eq!(
            ok.refused()
                .iter()
                .map(|r| r.why.as_str())
                .collect::<Vec<_>>(),
            [
                "not a file name",
                "not kept in this kind of artifact",
                "not an image, a video, text or HTML"
            ]
        );
        assert_eq!(
            check_manifest(&m("plan", &["a.md", "a.md"]), ArtifactSource::Folder).unwrap_err(),
            "A file is listed twice."
        );
        assert_eq!(
            check_manifest(&m("plan", &["a.md", "A.md"]), ArtifactSource::Folder).unwrap_err(),
            "A file is listed twice."
        );
    }

    #[test]
    fn a_manifest_s_title_step_criterion_and_count_are_checked_in_order() {
        let base = GivenManifest {
            kind: "plan".into(),
            title: "Plan".into(),
            step: None,
            criterion: None,
            files: vec![GivenFile {
                name: "plan.md".into(),
            }],
        };
        let refused = |f: &dyn Fn(&mut GivenManifest)| {
            let mut m = base.clone();
            f(&mut m);
            check_manifest(&m, ArtifactSource::Route).unwrap_err()
        };
        assert!(check_manifest(&base, ArtifactSource::Route).is_ok());
        assert_eq!(
            refused(&|m| m.title = String::new()),
            "A title is one line of 1 to 200 characters."
        );
        assert_eq!(
            refused(&|m| m.title = "a\nb".into()),
            "A title is one line of 1 to 200 characters."
        );
        assert_eq!(
            refused(&|m| m.title = "é".repeat(201)),
            "A title is one line of 1 to 200 characters."
        );
        assert_eq!(refused(&|m| m.step = Some("S3".into())), "Not a step id.");
        assert_eq!(
            refused(&|m| m.step = Some("a".repeat(33))),
            "Not a step id."
        );
        assert_eq!(
            refused(&|m| m.criterion = Some("add-flows/AC-0".into())),
            "Not a criterion id."
        );
        assert_eq!(
            refused(&|m| m.criterion = Some("add-flows/AC-10000".into())),
            "Not a criterion id."
        );
        assert_eq!(
            refused(&|m| m.files.clear()),
            "An artifact lists 1 to 64 files."
        );
        assert_eq!(
            refused(&|m| m.files = (0..65)
                .map(|i| GivenFile {
                    name: format!("f{i}.md")
                })
                .collect()),
            "An artifact lists 1 to 64 files."
        );
    }

    #[test]
    fn a_refused_name_is_shown_cleaned_and_cut() {
        let shown = shown_name(&format!("a\u{1b}[31m{}", "b".repeat(300)));
        assert!(!shown.contains('\u{1b}') && shown.chars().count() <= 100);
    }

    #[test]
    fn check_results_and_code_tours_have_their_shapes() {
        assert_eq!(
            parse_check_result(br#"{"command":"cargo test","exit":0,"summary":"412 passed"}"#)
                .unwrap()
                .exit,
            0
        );
        assert!(parse_check_result(br#"{"command":"","exit":0,"summary":""}"#).is_err());
        assert_eq!(check_code_tour(br#"{"steps":[{"repo":"shop-web","file":"src/a.rs","lines":[12,40],"note":"risk"}]}"#), Ok(()));
        for bad in [
            &br#"{"steps":[]}"#[..],
            br#"{"steps":[{"repo":"shop-web","file":"../x","lines":[1,2],"note":""}]}"#,
            br#"{"steps":[{"repo":"shop-web","file":"a","lines":[5,2],"note":""}]}"#,
        ] {
            assert_eq!(check_code_tour(bad), Err("tour.json is not a code tour."));
        }
    }

    #[test]
    fn a_tour_step_names_one_plain_repository_and_a_path_inside_it() {
        let tour = |repo: &str, file: &str| {
            serde_json::to_vec(&serde_json::json!({
                "steps": [{"repo": repo, "file": file, "lines": [1, 2], "note": ""}]
            }))
            .unwrap()
        };
        assert_eq!(check_code_tour(&tour("shop-web", "src/a.rs")), Ok(()));
        assert_eq!(
            check_code_tour(&tour("shop-web", "./src/a.rs")),
            Err("tour.json is not a code tour.")
        );
        for repo in [
            ".",
            "..",
            "shop/web",
            "shop\\web",
            "c:shop",
            "shop\0web",
            "shop\u{202e}web",
            "shop\tweb",
        ] {
            assert_eq!(
                check_code_tour(&tour(repo, "a.rs")),
                Err("tour.json is not a code tour."),
                "{repo:?}"
            );
        }
        for file in [
            "a\\..\\b",
            "a\0b",
            "/etc/passwd",
            "a/../b",
            "a\u{200b}b",
            "a\nb",
            "a\\b",
        ] {
            assert_eq!(
                check_code_tour(&tour("shop-web", file)),
                Err("tour.json is not a code tour."),
                "{file:?}"
            );
        }
    }

    #[test]
    fn a_kind_must_hold_its_file() {
        let file = |name: &str| ArtifactFile {
            name: name.into(),
            media: Media::of_name(name).unwrap(),
            bytes: 1,
            stored: Stored::Data,
        };
        assert_eq!(
            must_hold(ArtifactKind::Design, &[file("design.md")]),
            Ok(())
        );
        assert_eq!(
            must_hold(ArtifactKind::Design, &[file("notes.md")]),
            Err("A design artifact must hold design.md.".to_string())
        );
        assert_eq!(
            must_hold(ArtifactKind::Walkthrough, &[file("steps.json")]),
            Err("A walkthrough artifact must hold a video.".to_string())
        );
        assert_eq!(
            must_hold(ArtifactKind::ArchitectureDiagram, &[file("a.md")]),
            Err("A architecture_diagram artifact must hold a .mmd file.".to_string())
        );
        assert_eq!(
            must_hold(ArtifactKind::VisualComparison, &[file("a.png")]),
            Ok(())
        );
        assert_eq!(
            must_hold(ArtifactKind::PerformanceReport, &[file("r.html")]),
            Ok(())
        );
    }

    #[test]
    fn est_usd_has_two_decimals_and_none_stays_none() {
        assert_eq!(est_usd(Some(41.2)).as_deref(), Some("41.20"));
        assert_eq!(est_usd(Some(0.004)).as_deref(), Some("0.00"));
        assert_eq!(est_usd(None), None);
        assert_eq!(est_usd(Some(f64::NAN)), None);
        assert_eq!(est_usd(Some(f64::INFINITY)), None);
        assert_eq!(est_usd(Some(-0.004)), None);
        assert_eq!(est_usd(Some(1e300)), None);
        assert!(is_est_usd("41.20") && is_est_usd("0.00"));
        for bad in ["", "41.2", "-1.00", "1e3", "1234567890.00", "4 1.20"] {
            assert!(!is_est_usd(bad), "{bad}");
        }
    }

    #[test]
    fn each_severity_with_and_without_a_place() {
        let f = parse_findings(
            "## Findings\n- [blocking] src/flows/store.rs:42: the lock is held across an await\n\
             - [MAJOR] no test for a closed bus\n* [minor] web/src/a.ts:7: unused import\n- [note] fine otherwise\n",
        );
        assert_eq!(f.findings.len(), 4);
        assert_eq!(
            f.findings[0],
            Finding {
                severity: Severity::Blocking,
                path: Some("src/flows/store.rs".into()),
                line: Some(42),
                text: "the lock is held across an await".into()
            }
        );
        assert_eq!(
            (f.findings[1].severity, f.findings[1].path.as_deref()),
            (Severity::Major, None)
        );
        assert_eq!(
            (f.findings[2].path.as_deref(), f.findings[2].line),
            (Some("web/src/a.ts"), Some(7))
        );
        assert_eq!(f.findings[3].severity, Severity::Note);
        assert_eq!((f.unread_lines, f.more), (0, 0));
    }

    #[test]
    fn a_bracketed_line_that_does_not_parse_is_counted_not_kept() {
        let f = parse_findings(
            "- [urgent] x\n- [major]\n- plain bullet\nSome prose [major] here.\n```\n- [major] in a fence counts too\n```\n",
        );
        assert_eq!((f.findings.len(), f.unread_lines), (1, 2));
    }

    #[test]
    fn past_500_findings_the_rest_are_counted_in_more() {
        let text: String = (0..503).map(|i| format!("- [note] f{i}\n")).collect();
        let f = parse_findings(&text);
        assert_eq!((f.findings.len(), f.more), (500, 3));
    }

    #[test]
    fn a_long_finding_is_cut_on_a_character_boundary() {
        let f = parse_findings(&format!("- [minor] {}", "é".repeat(1500)));
        assert_eq!(f.findings[0].text.chars().count(), 1000);
    }

    #[test]
    fn findings_and_results_keep_no_hidden_character_and_no_outer_path() {
        let f = parse_findings(
            "- [major] src/a.rs:3: red \u{1b}[31mtext\u{202e}\n- [minor] /etc/passwd:3: an outer path\n- [note] ../x.rs:2: a climbing path\n",
        );
        assert_eq!(f.findings[0].text, "red [31mtext");
        assert_eq!(f.findings[0].path.as_deref(), Some("src/a.rs"));
        for outer in &f.findings[1..] {
            assert_eq!(
                (outer.path.as_deref(), outer.line),
                (None, None),
                "{outer:?}"
            );
        }
        assert_eq!(f.findings[1].text, "an outer path");
        let result =
            parse_check_result(br#"{"command":"cargo\u001b test","exit":1,"summary":"a\u202eb"}"#)
                .unwrap();
        assert_eq!(
            (result.command.as_str(), result.summary.as_str()),
            ("cargo test", "a b")
        );
        let lines =
            parse_check_result(br#"{"command":"x","exit":1,"summary":"1 passed\n2 failed"}"#)
                .unwrap();
        assert_eq!(lines.summary, "1 passed\n2 failed");
    }

    #[test]
    fn a_place_is_a_path_with_no_space_and_a_line_in_range() {
        let f = parse_findings(
            "- [major] a b.rs:3: spaced path\n- [major] a.rs:0: line zero\n- [major] note: not a place\n  - [minor] a.rs:10000000: the last line\n",
        );
        assert_eq!(f.findings.len(), 4);
        assert!(f.findings[..3]
            .iter()
            .all(|x| x.path.is_none() && x.line.is_none()));
        assert_eq!(f.findings[2].text, "note: not a place");
        assert_eq!(f.findings[3].line, Some(10_000_000));
    }

    #[test]
    fn wire_words() {
        assert_eq!(ArtifactKind::CheckResult.word(), "check_result");
        assert_eq!(serde_json::to_value(Stored::Data).unwrap(), "data");
        assert_eq!(
            serde_json::to_value(ArtifactSource::Route).unwrap(),
            "route"
        );
        let body = ArtifactBody::Check(CheckResult {
            command: "x".into(),
            exit: 1,
            summary: String::new(),
        });
        assert_eq!(serde_json::to_value(&body).unwrap()["type"], "check");
        for kind in ArtifactKind::ALL {
            assert_eq!(ArtifactKind::from_word(kind.word()), Some(kind));
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.word());
        }
    }
}
