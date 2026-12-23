//! The rules of a flow's tab: [`FlowEditor`], inputs in, effects out. It
//! knows nothing of GPUI, the page or the link: the tab runs its effects and
//! draws its view model ([`FlowEditor::vm`]).
//!
//! The person's flow is never lost: every change is kept as a draft at
//! once, a change from elsewhere with edits standing shows both versions
//! and turns Save off, and only the person's own choice drops the edits.
//! What counts on Save is the daemon's answer.
//!
//! No `Debug` form here prints a flow, a flow's id, a description or text
//! being typed.

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::times::{created_text, LocalZone};
use helmsmith_protocol::flow::{FlowNotRun, FlowPlace, FlowProblem, FlowRecord, SaveFlowRequest};
use helmsmith_protocol::flow_page::{FlowLayout, FlowPageEvent, FlowPageMessage};
use serde_json::Value;

use crate::keep::{Draft, Saved};

/// The daemon's code for a flow that is not kept here.
pub const FLOW_NOT_FOUND: &str = "flow_not_found";
/// The daemon's code for a save over a revision that moved.
pub const FLOW_CHANGED: &str = "flow_changed";
/// The daemon's code for a save over a saved version that is not valid.
pub const FLOW_REPLACE_NEEDED: &str = "flow_replace_needed";

/// Texts the tab shows.
pub mod texts {
    pub const CONFLICT: &str =
        "This flow changed since you opened it. Your edits and the saved version are shown side by side.";
    pub const KEPT_MINE: &str = "Your edits are kept. Save replaces the version you were shown.";
    pub const DELETED_WITH_EDITS: &str = "This flow was deleted. Your edits are still here.";
    pub const DELETED: &str = "This flow was deleted.";
    pub const REPLACE_LOST: &str = "What the file holds now will be lost.";
    pub const NO_ANSWER: &str = "Could not save the flow. Your edits are kept on this computer.";
    pub const SILENT: &str = "The editor did not answer. Try again.";
    pub const UNAPPLIED: &str = "A field holds text that is not valid yet, so it is not part of the flow. Fix it or undo it first.";
    pub const TOO_LARGE: &str =
        "This flow is too large for the editor, so the last edits are not kept.";
    pub const CANNOT_SHOW: &str = "This flow's file cannot be drawn.";
    pub const STOPPED: &str = "This flow's editor stopped. Open it again to go on.";
    pub const READ_FAILED: &str = "Could not read this flow.";
    pub const NOT_SAVED_YET: &str = "Not saved yet";
    pub const RUNTIME_ONLY: &str = "This runtime only";
}

/// A refusal of the daemon's: its code and sentence. No code: the daemon
/// did not answer.
#[derive(Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: Option<String>,
    pub message: String,
}

impl Refusal {
    /// Whether it is the daemon's refusal `code`.
    pub fn is(&self, code: &str) -> bool {
        self.code.as_deref() == Some(code)
    }
}

/// Only the code: the daemon's sentence may name the flow.
impl std::fmt::Debug for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refusal")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

/// What the tab tells the editor.
#[derive(Clone, PartialEq)]
pub enum Input {
    /// The page listens: now, or again after its process ended.
    PageReady,
    PageSaid(FlowPageMessage),
    /// The page's process ended; `for_good` when it is not loaded again.
    PageEnded {
        for_good: bool,
    },
    /// The page did not answer `ask` in time.
    PageSilent {
        ask: u64,
    },
    /// What this computer keeps of the flow.
    Kept {
        draft: Option<Draft>,
        layout: FlowLayout,
    },
    /// Read the flow again: the tab opened, `flows_changed`, a reconnect,
    /// the tab shown, Try again.
    ReadAgain,
    Read {
        read: u64,
        answer: Result<FlowRecord, Refusal>,
    },
    SetDescription(String),
    Save,
    ConfirmReplace,
    CancelReplace,
    Saved(Result<FlowRecord, Refusal>),
    KeepMine,
    TakeSaved,
    KeepEditing,
    Discard,
    DismissTyped,
    Close,
    /// The flow as the person has it, for Duplicate and Export.
    Copy,
    /// The view was left: the field being typed in is taken, and nothing is refused.
    Rest,
}

/// The variant alone.
impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Input::PageReady => "PageReady",
            Input::PageSaid(message) => return write!(f, "PageSaid({message:?})"),
            Input::PageEnded { for_good } => return write!(f, "PageEnded({for_good})"),
            Input::PageSilent { ask } => return write!(f, "PageSilent({ask})"),
            Input::Kept { .. } => "Kept",
            Input::ReadAgain => "ReadAgain",
            Input::Read { read, .. } => return write!(f, "Read({read})"),
            Input::SetDescription(_) => "SetDescription",
            Input::Save => "Save",
            Input::ConfirmReplace => "ConfirmReplace",
            Input::CancelReplace => "CancelReplace",
            Input::Saved(_) => "Saved",
            Input::KeepMine => "KeepMine",
            Input::TakeSaved => "TakeSaved",
            Input::KeepEditing => "KeepEditing",
            Input::Discard => "Discard",
            Input::DismissTyped => "DismissTyped",
            Input::Close => "Close",
            Input::Copy => "Copy",
            Input::Rest => "Rest",
        };
        f.write_str(name)
    }
}

/// What the tab does for the editor.
#[derive(Clone, PartialEq)]
pub enum Effect {
    /// Read the flow; its answer comes back as `Input::Read` with `read`.
    Read {
        read: u64,
    },
    ToPage(FlowPageEvent),
    /// Give `Input::PageSilent` for `ask` if the page has not answered it
    /// in time.
    WaitFor {
        ask: u64,
    },
    Save(SaveFlowRequest),
    /// Keep the draft; `None` empties it.
    KeepDraft(Option<Draft>),
    KeepLayout(FlowLayout),
    /// The flow as the person has it, for Duplicate or Export.
    HandOver {
        flow: Value,
        layout: FlowLayout,
    },
    CloseTab,
}

/// The variant and its numbers alone.
impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Effect::Read { read } => write!(f, "Read({read})"),
            Effect::ToPage(event) => write!(f, "ToPage({event:?})"),
            Effect::WaitFor { ask } => write!(f, "WaitFor({ask})"),
            Effect::Save(request) => write!(f, "Save(replace: {})", request.replace),
            Effect::KeepDraft(draft) => write!(f, "KeepDraft({draft:?})"),
            Effect::KeepLayout(layout) => write!(f, "KeepLayout({} steps)", layout.len()),
            Effect::HandOver { .. } => f.write_str("HandOver"),
            Effect::CloseTab => f.write_str("CloseTab"),
        }
    }
}

/// A banner's button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerAction {
    KeepEditing,
    Discard,
    KeepMine,
    TakeSaved,
    DiscardAndClose,
    Close,
    Replace,
    Cancel,
    TryAgain,
    /// The page stopped for good: the flow is shown anew, with a new page.
    OpenAgain,
}

impl BannerAction {
    /// The input each button gives: KeepEditing, Discard, KeepMine,
    /// TakeSaved and TryAgain (ReadAgain) the one they name; Replace
    /// ConfirmReplace; Cancel CancelReplace. DiscardAndClose is Discard,
    /// and Close the tab's own close, which for a deleted flow with no
    /// edits asks the page nothing. OpenAgain is a Close, which asks a page
    /// that is gone nothing; the view then shows the same flow anew.
    pub fn input(self) -> Input {
        match self {
            BannerAction::KeepEditing => Input::KeepEditing,
            BannerAction::Discard | BannerAction::DiscardAndClose => Input::Discard,
            BannerAction::KeepMine => Input::KeepMine,
            BannerAction::TakeSaved => Input::TakeSaved,
            BannerAction::Close | BannerAction::OpenAgain => Input::Close,
            BannerAction::Replace => Input::ConfirmReplace,
            BannerAction::Cancel => Input::CancelReplace,
            BannerAction::TryAgain => Input::ReadAgain,
        }
    }
}

/// A banner under the tab's header, and its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub text: String,
    pub actions: Vec<BannerAction>,
}

/// What the tab draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorVm {
    pub title: String,
    pub place: String,
    pub description: String,
    pub can_edit: bool,
    pub can_save: bool,
    pub saving: bool,
    pub unsaved: bool,
    pub banner: Option<Banner>,
    pub problem: Option<String>,
    pub not_run: Vec<String>,
    /// Text to show for copying: it was being typed when the page, the tab
    /// or the app ended.
    pub typed: Option<String>,
}

/// Equal as JavaScript reads them: numbers by value (1.0 is 1), keys in
/// any order.
pub fn same_flow(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_flow(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_flow(v, w)))
        }
        _ => a == b,
    }
}

/// What an ask waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Save,
    Close,
    Copy,
    /// The view was left: the answer is an edit, and nothing else follows.
    Rest,
}

/// A banner the editor holds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Notice {
    Restored(DateTime<Utc>),
    Conflict,
    KeptMine,
    DeletedWithEdits,
    Deleted,
    Replace(String),
    ReadFailed,
}

/// Whether a save refused as `flow_changed` was sent again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resave {
    /// No refusal yet.
    Idle,
    /// A read runs; if it shows the same flow, the save is sent again.
    Pending,
    /// It was sent again: a second refusal is shown.
    Done,
}

/// What the record says of the flow besides the flow.
#[derive(Debug, Clone, Default)]
struct Meta {
    place: Option<FlowPlace>,
    problem: Option<FlowProblem>,
    not_run: Vec<FlowNotRun>,
    read_only: bool,
}

/// The round before a reopen: what it opened, and on which base.
#[derive(Clone)]
struct Previous {
    round: u64,
    flow: Value,
    base: Option<Saved>,
}

/// The rules of one flow's tab.
pub struct FlowEditor {
    id: String,
    kept: Option<(Option<Draft>, FlowLayout)>,
    first_read: Option<Result<FlowRecord, Refusal>>,
    opened: bool,
    page_ready: bool,
    page_gone: bool,
    round: u64,
    previous: Option<Previous>,
    base: Option<Saved>,
    flow: Value,
    layout: FlowLayout,
    meta: Meta,
    conflict: Option<Saved>,
    notice: Option<Notice>,
    problem: Option<String>,
    cannot_show: bool,
    live_typed: Option<String>,
    shown_typed: Option<String>,
    asks: u64,
    waiting: Option<(u64, Purpose)>,
    close_refused: bool,
    reads: u64,
    waiting_read: Option<u64>,
    saving: bool,
    read_after_save: bool,
    last_request: Option<SaveFlowRequest>,
    resave: Resave,
    /// A Close waits for the save that runs, or whose ask waits.
    close_waiting: bool,
}

/// Numbers and flags alone: never the flow, its id or its text.
impl std::fmt::Debug for FlowEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlowEditor")
            .field("opened", &self.opened)
            .field("round", &self.round)
            .field("unsaved", &self.unsaved())
            .field("conflict", &self.conflict.is_some())
            .field("notice", &self.notice.as_ref().map(notice_kind))
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

fn notice_kind(notice: &Notice) -> &'static str {
    match notice {
        Notice::Restored(_) => "restored",
        Notice::Conflict => "conflict",
        Notice::KeptMine => "kept mine",
        Notice::DeletedWithEdits => "deleted with edits",
        Notice::Deleted => "deleted",
        Notice::Replace(_) => "replace",
        Notice::ReadFailed => "read failed",
    }
}

impl FlowEditor {
    /// The tab of flow `id`, before anything is read.
    pub fn new(id: String) -> Self {
        Self {
            id,
            kept: None,
            first_read: None,
            opened: false,
            page_ready: false,
            page_gone: false,
            round: 0,
            previous: None,
            base: None,
            flow: Value::Null,
            layout: FlowLayout::new(),
            meta: Meta::default(),
            conflict: None,
            notice: None,
            problem: None,
            cannot_show: false,
            live_typed: None,
            shown_typed: None,
            asks: 0,
            waiting: None,
            close_refused: false,
            reads: 0,
            waiting_read: None,
            saving: false,
            read_after_save: false,
            last_request: None,
            resave: Resave::Idle,
            close_waiting: false,
        }
    }

    /// The round the page was last opened with; 0 before.
    pub fn round(&self) -> u64 {
        self.round
    }

    /// Whether a Close is under way: its ask waits, or it waits for a save.
    pub fn closing(&self) -> bool {
        self.close_waiting || matches!(self.waiting, Some((_, Purpose::Close)))
    }

    /// Whether the page was asked and has not answered yet.
    pub fn asking(&self) -> bool {
        self.waiting.is_some()
    }

    /// Takes in `input`, at `now`; what the tab must do.
    pub fn apply(&mut self, input: Input, now: DateTime<Utc>) -> Vec<Effect> {
        match input {
            Input::PageReady => self.page_ready(),
            Input::PageSaid(message) => self.page_said(message, now),
            Input::PageEnded { for_good } => self.page_ended(for_good),
            Input::PageSilent { ask } => self.silent(ask),
            Input::Kept { draft, layout } => self.take_kept(draft, layout),
            Input::ReadAgain => self.read_again(),
            Input::Read { read, answer } => self.read(read, answer, now),
            Input::SetDescription(text) => self.set_description(&text, now),
            Input::Save => self.save(),
            Input::ConfirmReplace => self.confirm_replace(),
            Input::CancelReplace => self.drop_notice(|n| matches!(n, Notice::Replace(_))),
            Input::KeepEditing => self.drop_notice(|n| matches!(n, Notice::Restored(_))),
            Input::Saved(answer) => self.saved(answer, now),
            Input::KeepMine => self.keep_mine(now),
            Input::TakeSaved => self.take_saved(),
            Input::Discard => self.discard(),
            Input::DismissTyped => self.dismiss_typed(now),
            Input::Close => self.close(),
            Input::Copy => self.copy(),
            Input::Rest => self.rest(),
        }
    }

    /// What the tab draws, its times in the machine's zone.
    pub fn vm(&self) -> EditorVm {
        self.vm_in(&chrono::Local)
    }

    /// What the tab draws, its times in `zone`.
    pub fn vm_in(&self, zone: &dyn LocalZone) -> EditorVm {
        let unsaved = self.unsaved();
        EditorVm {
            title: if unsaved {
                format!("Flow: {} •", self.id)
            } else {
                format!("Flow: {}", self.id)
            },
            place: self.place_text(),
            description: self
                .flow
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            can_edit: self.opened && !self.meta.read_only && !self.cannot_show,
            can_save: self.save_open() && (unsaved || self.live_typed.is_some()),
            saving: self.saving,
            unsaved,
            banner: self.banner(zone),
            problem: self.problem_text(),
            not_run: self
                .meta
                .not_run
                .iter()
                .map(|n| n.message.clone())
                .collect(),
            typed: self.shown_typed.clone(),
        }
    }

    // ------------------------------------------------------------- views

    fn unsaved(&self) -> bool {
        self.opened
            && match &self.base {
                None => true,
                Some(base) => !same_flow(&self.flow, &base.flow),
            }
    }

    /// Whether a save may be sent: there are edits, and nothing stops it.
    fn can_save(&self) -> bool {
        self.save_open() && self.unsaved()
    }

    /// Whether nothing stops a save: the flow is shown and editable, both
    /// versions are not being compared, no save runs and no banner waits
    /// for an answer. Edits may still be only in a field being typed in.
    fn save_open(&self) -> bool {
        self.opened
            && !self.meta.read_only
            && !self.cannot_show
            && self.conflict.is_none()
            && !self.saving
            && !matches!(
                self.notice,
                Some(Notice::DeletedWithEdits | Notice::Deleted | Notice::Replace(_))
            )
    }

    fn place_text(&self) -> String {
        if !self.opened {
            return String::new();
        }
        if self.base.is_none() && self.conflict.is_none() {
            return texts::NOT_SAVED_YET.to_owned();
        }
        match self.meta.place {
            Some(FlowPlace::Main) => "main".to_owned(),
            Some(FlowPlace::MainFetched) => "main (fetched)".to_owned(),
            Some(FlowPlace::Branch) => format!("flows/{} · Not merged", self.id),
            Some(FlowPlace::Runtime) => texts::RUNTIME_ONLY.to_owned(),
            None => String::new(),
        }
    }

    fn banner(&self, zone: &dyn LocalZone) -> Option<Banner> {
        let banner = |text: String, actions: Vec<BannerAction>| Some(Banner { text, actions });
        match &self.notice {
            Some(Notice::Restored(at)) => {
                let time = created_text(*at, *zone.local(*at).offset());
                banner(
                    format!("Unsaved changes from {time}."),
                    vec![BannerAction::KeepEditing, BannerAction::Discard],
                )
            }
            Some(Notice::Conflict) => banner(
                texts::CONFLICT.to_owned(),
                vec![BannerAction::KeepMine, BannerAction::TakeSaved],
            ),
            Some(Notice::KeptMine) => banner(texts::KEPT_MINE.to_owned(), Vec::new()),
            Some(Notice::DeletedWithEdits) => banner(
                texts::DELETED_WITH_EDITS.to_owned(),
                vec![BannerAction::KeepMine, BannerAction::DiscardAndClose],
            ),
            Some(Notice::Deleted) => banner(texts::DELETED.to_owned(), vec![BannerAction::Close]),
            Some(Notice::Replace(sentence)) => banner(
                format!("{sentence} {}", texts::REPLACE_LOST),
                vec![BannerAction::Replace, BannerAction::Cancel],
            ),
            Some(Notice::ReadFailed) => {
                banner(texts::READ_FAILED.to_owned(), vec![BannerAction::TryAgain])
            }
            None if self.page_gone => {
                banner(texts::STOPPED.to_owned(), vec![BannerAction::OpenAgain])
            }
            None => None,
        }
    }

    fn problem_text(&self) -> Option<String> {
        let record = self.meta.problem.as_ref().map(|p| p.message.clone());
        if self.cannot_show {
            return Some(match record {
                Some(sentence) => format!("{} {sentence}", texts::CANNOT_SHOW),
                None => texts::CANNOT_SHOW.to_owned(),
            });
        }
        self.problem.clone().or(record)
    }

    // -------------------------------------------------------------- draft

    /// The draft as the person has the flow now: `None` once it equals the
    /// base and no typed text is kept.
    fn draft_effect(&self, now: DateTime<Utc>) -> Effect {
        let typed = self.live_typed.clone().or_else(|| self.shown_typed.clone());
        let same = self
            .base
            .as_ref()
            .is_some_and(|base| same_flow(&self.flow, &base.flow));
        if typed.is_none() && same {
            return Effect::KeepDraft(None);
        }
        let mut draft = Draft::new(self.base.clone(), self.flow.clone(), now);
        draft.typed = typed;
        Effect::KeepDraft(Some(draft))
    }

    /// `flow` with the description of the flow the editor holds laid over
    /// it: the header edits the description, the page never does.
    fn with_description(&self, mut flow: Value) -> Value {
        if let Some(object) = flow.as_object_mut() {
            match self.flow.get("description") {
                Some(description) => {
                    object.insert("description".to_owned(), description.clone());
                }
                None => {
                    object.remove("description");
                }
            }
        }
        flow
    }

    // --------------------------------------------------------------- page

    fn page_ready(&mut self) -> Vec<Effect> {
        if self.page_gone {
            return Vec::new();
        }
        self.page_ready = true;
        if self.opened {
            self.open_effects()
        } else {
            self.try_open()
        }
    }

    /// The page opened anew with the flow as the person has it, and the
    /// comparison again if a conflict stands.
    fn open_effects(&mut self) -> Vec<Effect> {
        self.round += 1;
        self.cannot_show = false;
        // The field it was typed in is gone with the round: the text is
        // offered to copy.
        if let Some(typed) = self.live_typed.take() {
            self.shown_typed = Some(typed);
        }
        let mut out = vec![Effect::ToPage(FlowPageEvent::Open {
            round: self.round,
            flow: self.flow.clone(),
            layout: self.layout.clone(),
            read_only: self.meta.read_only,
        })];
        if let Some(saved) = &self.conflict {
            out.push(Effect::ToPage(FlowPageEvent::Compare {
                round: self.round,
                mine: self.flow.clone(),
                saved: saved.flow.clone(),
            }));
        }
        out
    }

    /// The flow opened again after it changed, when the page listens; else
    /// the page's next ready opens it.
    fn reopen(&mut self) -> Vec<Effect> {
        if self.page_ready && !self.page_gone {
            self.open_effects()
        } else {
            Vec::new()
        }
    }

    fn page_said(&mut self, message: FlowPageMessage, now: DateTime<Utc>) -> Vec<Effect> {
        match message {
            FlowPageMessage::Flow {
                round,
                flow,
                ask,
                unapplied,
            } => self.flow_said(round, flow, ask, unapplied, now),
            FlowPageMessage::Layout { round, layout } => {
                if round != self.round || !self.opened {
                    return Vec::new();
                }
                self.layout = layout.clone();
                vec![Effect::KeepLayout(layout)]
            }
            FlowPageMessage::Typing { round, text } => {
                if round != self.round || !self.opened || self.meta.read_only {
                    return Vec::new();
                }
                self.live_typed = text;
                vec![self.draft_effect(now)]
            }
            FlowPageMessage::TooLarge { ask, .. } => {
                // The last edits did not reach the app: a close is refused
                // once, so the sentence is seen.
                self.problem = Some(texts::TOO_LARGE.to_owned());
                match self.answering(ask) {
                    Some(Purpose::Close) => self.close_refused = true,
                    // The save's ask is answered with no save: a close that waited for it
                    // is dropped, as for any other ending of a save.
                    Some(Purpose::Save) => self.close_waiting = false,
                    _ => {}
                }
                Vec::new()
            }
            FlowPageMessage::CannotShow { round, ask } => {
                if round == self.round {
                    self.cannot_show = true;
                }
                match self.answering(ask) {
                    Some(Purpose::Close) => vec![Effect::CloseTab],
                    Some(Purpose::Copy) => vec![self.hand_over()],
                    Some(Purpose::Save) => self.no_save(),
                    Some(Purpose::Rest) | None => Vec::new(),
                }
            }
        }
    }

    /// The purpose of the ask `ask` answers, which then waits no more.
    fn answering(&mut self, ask: Option<u64>) -> Option<Purpose> {
        let (waiting, purpose) = self.waiting?;
        if ask == Some(waiting) {
            self.waiting = None;
            Some(purpose)
        } else {
            None
        }
    }

    fn flow_said(
        &mut self,
        round: u64,
        flow: Value,
        ask: Option<u64>,
        unapplied: bool,
        now: DateTime<Utc>,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.opened && !self.meta.read_only {
            if round == self.round {
                out.extend(self.took_flow(flow, now));
            } else if self.previous.as_ref().is_some_and(|p| p.round == round) {
                out.extend(self.late_edit(flow, now));
            }
        }
        if let Some(purpose) = self.answering(ask) {
            out.extend(self.answered(purpose, unapplied));
        }
        out
    }

    /// A flow of the round shown: the person's, unless it is the same.
    fn took_flow(&mut self, flow: Value, now: DateTime<Utc>) -> Vec<Effect> {
        let flow = self.with_description(flow);
        if same_flow(&flow, &self.flow) {
            return Vec::new();
        }
        self.flow = flow;
        self.problem = None;
        vec![self.draft_effect(now)]
    }

    /// A flow of the round before a reopen, differing from what that round
    /// opened: the person's edit on the old base, in conflict with the new
    /// one.
    fn late_edit(&mut self, flow: Value, now: DateTime<Utc>) -> Vec<Effect> {
        let Some(previous) = self.previous.clone() else {
            return Vec::new();
        };
        let flow = self.with_description(flow);
        if same_flow(&flow, &previous.flow) {
            return Vec::new();
        }
        self.previous = None;
        self.conflict = self.base.take();
        self.base = previous.base;
        self.flow = flow;
        self.notice = Some(Notice::Conflict);
        let mut out = Vec::new();
        if let Some(saved) = &self.conflict {
            out.push(Effect::ToPage(FlowPageEvent::Compare {
                round: self.round,
                mine: self.flow.clone(),
                saved: saved.flow.clone(),
            }));
        }
        out.push(self.draft_effect(now));
        out
    }

    fn answered(&mut self, purpose: Purpose, unapplied: bool) -> Vec<Effect> {
        if purpose == Purpose::Rest {
            return Vec::new();
        }
        if unapplied {
            self.close_waiting = false;
            self.problem = Some(texts::UNAPPLIED.to_owned());
            if purpose == Purpose::Close {
                self.close_refused = true;
            }
            return Vec::new();
        }
        match purpose {
            Purpose::Save if self.can_save() => self.send_save(false),
            Purpose::Save => self.no_save(),
            Purpose::Close => vec![Effect::CloseTab],
            Purpose::Copy => vec![self.hand_over()],
            Purpose::Rest => Vec::new(),
        }
    }

    /// A save's ask answered with nothing to save: a Close that waited is made.
    fn no_save(&mut self) -> Vec<Effect> {
        if std::mem::take(&mut self.close_waiting) {
            vec![Effect::CloseTab]
        } else {
            Vec::new()
        }
    }

    fn hand_over(&self) -> Effect {
        Effect::HandOver {
            flow: self.flow.clone(),
            layout: self.layout.clone(),
        }
    }

    fn page_ended(&mut self, for_good: bool) -> Vec<Effect> {
        self.page_ready = false;
        if for_good {
            self.page_gone = true;
        }
        if let Some(typed) = self.live_typed.take() {
            self.shown_typed = Some(typed);
        }
        match self.waiting {
            Some((ask, _)) => self.silent(ask),
            None => Vec::new(),
        }
    }

    fn silent(&mut self, ask: u64) -> Vec<Effect> {
        match self.answering(Some(ask)) {
            Some(Purpose::Close) => vec![Effect::CloseTab],
            Some(Purpose::Save | Purpose::Copy) => {
                self.problem = Some(texts::SILENT.to_owned());
                self.close_waiting = false;
                Vec::new()
            }
            Some(Purpose::Rest) | None => Vec::new(),
        }
    }

    /// Asks the page to apply the field being typed in and answer.
    fn ask(&mut self, purpose: Purpose) -> Vec<Effect> {
        self.asks += 1;
        self.waiting = Some((self.asks, purpose));
        vec![
            Effect::ToPage(FlowPageEvent::Ask {
                round: self.round,
                ask: self.asks,
            }),
            Effect::WaitFor { ask: self.asks },
        ]
    }

    /// Whether an ask waits that is not a Rest's: a Rest's gives way to any other.
    fn ask_waits(&self) -> bool {
        matches!(self.waiting, Some((_, purpose)) if purpose != Purpose::Rest)
    }

    /// Whether the page can be asked: it listens and is not gone.
    fn page_answers(&self) -> bool {
        self.page_ready && !self.page_gone
    }

    // ------------------------------------------------------------ opening

    fn take_kept(&mut self, draft: Option<Draft>, layout: FlowLayout) -> Vec<Effect> {
        if self.opened || self.kept.is_some() {
            return Vec::new();
        }
        self.kept = Some((draft, layout));
        self.try_open()
    }

    /// Opens the flow once the kept files, the first read and the page are
    /// all there: a draft from before is never written over unread.
    fn try_open(&mut self) -> Vec<Effect> {
        if self.opened || !self.page_ready || self.kept.is_none() {
            return Vec::new();
        }
        let Some(answer) = self.first_read.take() else {
            return Vec::new();
        };
        let found = match answer {
            Ok(record) => Some(record),
            Err(refusal) if refusal.is(FLOW_NOT_FOUND) => None,
            Err(_) => {
                self.notice = Some(Notice::ReadFailed);
                return Vec::new();
            }
        };
        let Some((draft, layout)) = self.kept.take() else {
            return Vec::new();
        };
        self.layout = layout;
        self.notice = None;
        match found {
            Some(record) => self.open_found(record, draft),
            None => self.open_missing(draft),
        }
    }

    fn open_found(&mut self, record: FlowRecord, draft: Option<Draft>) -> Vec<Effect> {
        self.take_meta(&record);
        let saved = Saved {
            revision: record.revision,
            flow: record.flow,
        };
        self.opened = true;
        let Some(draft) = draft else {
            self.flow = saved.flow.clone();
            self.base = Some(saved);
            return self.open_effects();
        };
        self.shown_typed.clone_from(&draft.typed);
        if same_flow(&draft.flow, &saved.flow) {
            self.flow = saved.flow.clone();
            self.base = Some(saved);
            let mut out = self.open_effects();
            if self.shown_typed.is_none() {
                out.push(Effect::KeepDraft(None));
            }
            return out;
        }
        let restored = draft
            .base
            .as_ref()
            .is_some_and(|base| same_flow(&base.flow, &saved.flow));
        self.flow = draft.flow;
        if restored {
            self.base = Some(saved);
            self.notice = Some(Notice::Restored(draft.saved_at));
        } else {
            self.base = draft.base;
            self.conflict = Some(saved);
            self.notice = Some(Notice::Conflict);
        }
        self.open_effects()
    }

    /// The first read found no flow: a draft never saved opens as it is,
    /// one with a base says the flow was deleted, and with none nothing
    /// opens.
    fn open_missing(&mut self, draft: Option<Draft>) -> Vec<Effect> {
        let Some(draft) = draft else {
            self.notice = Some(Notice::Deleted);
            return Vec::new();
        };
        self.shown_typed.clone_from(&draft.typed);
        if draft.base.is_some() {
            self.notice = Some(Notice::DeletedWithEdits);
        }
        self.base = draft.base;
        self.flow = draft.flow;
        self.opened = true;
        self.open_effects()
    }

    fn take_meta(&mut self, record: &FlowRecord) {
        self.meta = Meta {
            place: Some(record.place),
            problem: record.problem.clone(),
            not_run: record.not_run.clone(),
            read_only: record.read_only,
        };
    }

    // ------------------------------------------------------------ reading

    fn read_again(&mut self) -> Vec<Effect> {
        if self.saving {
            self.read_after_save = true;
            return Vec::new();
        }
        self.start_read()
    }

    fn start_read(&mut self) -> Vec<Effect> {
        self.reads += 1;
        self.waiting_read = Some(self.reads);
        vec![Effect::Read { read: self.reads }]
    }

    fn read(
        &mut self,
        read: u64,
        answer: Result<FlowRecord, Refusal>,
        now: DateTime<Utc>,
    ) -> Vec<Effect> {
        if self.waiting_read != Some(read) {
            return Vec::new();
        }
        self.waiting_read = None;
        if !self.opened {
            self.first_read = Some(answer);
            return self.try_open();
        }
        let resave = self.resave == Resave::Pending;
        if resave {
            self.resave = Resave::Done;
        }
        let out = match answer {
            Ok(record) => self.read_record(record, resave, now),
            Err(refusal) if refusal.is(FLOW_NOT_FOUND) => self.read_missing(),
            // The read after a `flow_changed` failed: the save ends here, and says why.
            Err(refusal) if resave => {
                self.problem = Some(match refusal.code {
                    Some(_) => refusal.message,
                    None => texts::NO_ANSWER.to_owned(),
                });
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        // A save sent once more after `flow_changed` keeps a waiting Close; none drops it.
        if resave && !self.saving {
            self.close_waiting = false;
        }
        out
    }

    /// The flow read again while it is shown.
    fn read_record(&mut self, record: FlowRecord, resave: bool, now: DateTime<Utc>) -> Vec<Effect> {
        self.take_meta(&record);
        // The flow is here again.
        if matches!(
            self.notice,
            Some(Notice::Deleted | Notice::DeletedWithEdits)
        ) {
            self.notice = None;
        }
        let saved = Saved {
            revision: record.revision,
            flow: record.flow,
        };
        let same_as_base = self
            .base
            .as_ref()
            .is_some_and(|base| same_flow(&base.flow, &saved.flow));
        if same_as_base {
            self.base = Some(saved);
            let mut out = self.end_conflict();
            if resave && self.can_save() {
                out.extend(self.send_save(false));
            }
            return out;
        }
        if !self.unsaved() && self.conflict.is_none() {
            self.previous = Some(Previous {
                round: self.round,
                flow: self.flow.clone(),
                base: self.base.clone(),
            });
            self.flow = saved.flow.clone();
            self.base = Some(saved);
            self.notice = None;
            let mut out = self.reopen();
            // Typed text is kept on the new base, so a draft from before
            // never reads as an edit of the old version after a restart.
            if self.live_typed.is_some() || self.shown_typed.is_some() {
                out.push(self.draft_effect(now));
            }
            return out;
        }
        if same_flow(&saved.flow, &self.flow) {
            self.base = Some(saved);
            let mut out = self.end_conflict();
            out.push(self.draft_effect(now));
            return out;
        }
        self.conflict_with(saved, now)
    }

    /// Both versions shown, Save off, and the person's draft written again,
    /// so a draft another writer emptied is put back.
    fn conflict_with(&mut self, saved: Saved, now: DateTime<Utc>) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.page_answers() {
            out.push(Effect::ToPage(FlowPageEvent::Compare {
                round: self.round,
                mine: self.flow.clone(),
                saved: saved.flow.clone(),
            }));
        }
        self.conflict = Some(saved);
        self.notice = Some(Notice::Conflict);
        out.push(self.draft_effect(now));
        out
    }

    /// A standing conflict ends: the page's comparison too.
    fn end_conflict(&mut self) -> Vec<Effect> {
        if self.conflict.take().is_none() {
            return Vec::new();
        }
        if self.notice == Some(Notice::Conflict) {
            self.notice = None;
        }
        if self.page_answers() {
            vec![Effect::ToPage(FlowPageEvent::EndCompare {
                round: self.round,
            })]
        } else {
            Vec::new()
        }
    }

    fn read_missing(&mut self) -> Vec<Effect> {
        if self.base.is_none() {
            return Vec::new();
        }
        let out = self.end_conflict();
        self.notice = Some(if self.unsaved() {
            Notice::DeletedWithEdits
        } else {
            Notice::Deleted
        });
        out
    }

    // ------------------------------------------------------------- saving

    /// Save asks the page first whenever it listens, edits or not: the
    /// only edit may be text in a field, applied when the page is asked.
    /// Its answer sends the save if there is then something to save.
    fn save(&mut self) -> Vec<Effect> {
        if !self.save_open() || self.ask_waits() {
            return Vec::new();
        }
        self.resave = Resave::Idle;
        if self.page_answers() {
            self.ask(Purpose::Save)
        } else if self.unsaved() {
            self.send_save(false)
        } else {
            Vec::new()
        }
    }

    fn send_save(&mut self, replace: bool) -> Vec<Effect> {
        let request = SaveFlowRequest {
            flow: self.flow.clone(),
            base_revision: self.base.as_ref().map(|base| base.revision.clone()),
            replace,
        };
        self.saving = true;
        self.problem = None;
        // A read begun before the save's answer is dropped by its number.
        self.waiting_read = None;
        self.last_request = Some(request.clone());
        vec![Effect::Save(request)]
    }

    fn confirm_replace(&mut self) -> Vec<Effect> {
        if !matches!(self.notice, Some(Notice::Replace(_))) || self.saving {
            return Vec::new();
        }
        self.notice = None;
        let Some(last) = self.last_request.clone() else {
            return Vec::new();
        };
        self.saving = true;
        self.waiting_read = None;
        let request = SaveFlowRequest {
            replace: true,
            ..last
        };
        self.last_request = Some(request.clone());
        vec![Effect::Save(request)]
    }

    fn saved(&mut self, answer: Result<FlowRecord, Refusal>, now: DateTime<Utc>) -> Vec<Effect> {
        if !self.saving {
            return Vec::new();
        }
        self.saving = false;
        let mut out = match answer {
            Ok(record) => {
                self.take_meta(&record);
                self.base = Some(Saved {
                    revision: record.revision,
                    flow: record.flow,
                });
                self.problem = None;
                self.notice = None;
                self.resave = Resave::Idle;
                let mut out = vec![self.draft_effect(now)];
                if std::mem::take(&mut self.close_waiting) {
                    out.push(Effect::CloseTab);
                }
                out
            }
            Err(refusal) => self.refused(refusal),
        };
        if std::mem::take(&mut self.read_after_save) && self.waiting_read.is_none() {
            out.extend(self.start_read());
        }
        out
    }

    fn refused(&mut self, refusal: Refusal) -> Vec<Effect> {
        if refusal.is(FLOW_CHANGED) && self.resave == Resave::Idle {
            self.resave = Resave::Pending;
            return self.start_read();
        }
        self.close_waiting = false;
        if refusal.is(FLOW_REPLACE_NEEDED) {
            self.notice = Some(Notice::Replace(refusal.message));
            return Vec::new();
        }
        self.problem = Some(match refusal.code {
            Some(_) => refusal.message,
            None => texts::NO_ANSWER.to_owned(),
        });
        Vec::new()
    }

    // ----------------------------------------------------------- choices

    fn drop_notice(&mut self, which: fn(&Notice) -> bool) -> Vec<Effect> {
        if self.notice.as_ref().is_some_and(which) {
            self.notice = None;
        }
        Vec::new()
    }

    fn keep_mine(&mut self, now: DateTime<Utc>) -> Vec<Effect> {
        if let Some(saved) = self.conflict.take() {
            self.base = Some(saved);
            self.notice = Some(Notice::KeptMine);
            let mut out = Vec::new();
            if self.page_answers() {
                out.push(Effect::ToPage(FlowPageEvent::EndCompare {
                    round: self.round,
                }));
            }
            out.push(self.draft_effect(now));
            return out;
        }
        if self.notice == Some(Notice::DeletedWithEdits) {
            self.base = None;
            self.notice = None;
            return vec![self.draft_effect(now)];
        }
        Vec::new()
    }

    fn take_saved(&mut self) -> Vec<Effect> {
        let Some(saved) = self.conflict.take() else {
            return Vec::new();
        };
        self.flow = saved.flow.clone();
        self.base = Some(saved);
        self.forget_edits()
    }

    /// The saved version shown, typed text forgotten, the draft emptied.
    fn forget_edits(&mut self) -> Vec<Effect> {
        self.live_typed = None;
        self.shown_typed = None;
        self.notice = None;
        self.problem = None;
        self.previous = None;
        let mut out = self.reopen();
        out.push(Effect::KeepDraft(None));
        out
    }

    fn discard(&mut self) -> Vec<Effect> {
        if self.conflict.is_some() {
            return self.take_saved();
        }
        if self.notice == Some(Notice::DeletedWithEdits) || (self.opened && self.base.is_none()) {
            self.notice = None;
            return vec![Effect::KeepDraft(None), Effect::CloseTab];
        }
        let Some(base) = &self.base else {
            return Vec::new();
        };
        self.flow = base.flow.clone();
        self.forget_edits()
    }

    fn dismiss_typed(&mut self, now: DateTime<Utc>) -> Vec<Effect> {
        if self.shown_typed.take().is_none() {
            return Vec::new();
        }
        vec![self.draft_effect(now)]
    }

    fn set_description(&mut self, text: &str, now: DateTime<Utc>) -> Vec<Effect> {
        if !self.opened || self.meta.read_only {
            return Vec::new();
        }
        let mut flow = self.flow.clone();
        if let Some(object) = flow.as_object_mut() {
            if text.is_empty() {
                object.remove("description");
            } else {
                object.insert("description".to_owned(), Value::String(text.to_owned()));
            }
        }
        if same_flow(&flow, &self.flow) {
            return Vec::new();
        }
        self.flow = flow;
        vec![self.draft_effect(now)]
    }

    fn close(&mut self) -> Vec<Effect> {
        if self.notice == Some(Notice::Deleted) {
            // A deleted flow with no edits: nothing to ask, nothing to keep.
            return vec![Effect::KeepDraft(None), Effect::CloseTab];
        }
        // A save that runs, or whose ask waits, goes on; the Close waits for it. A second
        // Close goes at once.
        if self.saving || matches!(self.waiting, Some((_, Purpose::Save))) {
            if std::mem::replace(&mut self.close_waiting, true) {
                self.close_waiting = false;
                return vec![Effect::CloseTab];
            }
            return Vec::new();
        }
        let second = matches!(self.waiting, Some((_, Purpose::Close)));
        if !self.opened || self.close_refused || second || !self.page_answers() {
            return vec![Effect::CloseTab];
        }
        self.ask(Purpose::Close)
    }

    /// The view was left: with the page listening, a flow opened and no ask waiting, the
    /// page is asked for the field being typed in. Its answer is an edit, and nothing else.
    fn rest(&mut self) -> Vec<Effect> {
        if !self.opened || !self.page_answers() || self.waiting.is_some() {
            return Vec::new();
        }
        self.ask(Purpose::Rest)
    }

    fn copy(&mut self) -> Vec<Effect> {
        if !self.opened {
            return Vec::new();
        }
        if !self.page_answers() {
            return vec![self.hand_over()];
        }
        self.ask(Purpose::Copy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn same_flow_reads_numbers_and_keys_as_javascript_does() {
        assert!(same_flow(
            &json!({"a": 1.0, "b": [1, 2]}),
            &json!({"b": [1.0, 2], "a": 1})
        ));
        assert!(!same_flow(&json!({"a": 1}), &json!({"a": 1, "b": null})));
        assert!(!same_flow(&json!([1, 2]), &json!([2, 1])));
        assert!(!same_flow(&json!("1"), &json!(1)));
    }

    #[test]
    fn each_banner_button_gives_its_input() {
        assert_eq!(BannerAction::DiscardAndClose.input(), Input::Discard);
        assert_eq!(BannerAction::Replace.input(), Input::ConfirmReplace);
        assert_eq!(BannerAction::Cancel.input(), Input::CancelReplace);
        assert_eq!(BannerAction::TryAgain.input(), Input::ReadAgain);
        assert_eq!(BannerAction::Close.input(), Input::Close);
    }
}
