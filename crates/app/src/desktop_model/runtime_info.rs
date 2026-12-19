//! What the features other than the limits' add to a runtime's info area:
//! one line's shape ([`RuntimeInfoLineVm`]), the lines they give
//! ([`GivenLines`]), each feature's part of them ([`RuntimeInfoPart`]), and
//! the one function that puts the parts together ([`given_lines`]).

use std::fmt;

use chrono::{DateTime, Utc};

use super::shell_model::ShellCore;
use super::times::LocalZone;

/// One line of the runtime's info area: its text, drawn in `status-warn`
/// when `warning`.
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeInfoLineVm {
    pub text: String,
    pub warning: bool,
}

/// The line may hold a path or the daemon's sentence: only its length is
/// printed.
impl fmt::Debug for RuntimeInfoLineVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeInfoLineVm")
            .field("text", &self.text.len())
            .field("warning", &self.warning)
            .finish()
    }
}

/// The lines the features give a runtime's info area besides the limits':
/// a program's sign-in hold on a queued intent, each held program's line,
/// each note of a program that did not say its version, and git's line.
/// Each is the feature's own sentence, as it would show it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GivenLines {
    /// While an intent is Queued: the first program held for its sign-in.
    pub sign_in_hold: Option<String>,
    /// Each held program's line.
    pub programs: Vec<String>,
    /// Each program that did not say its version, by the daemon's sentence.
    pub notes: Vec<String>,
    /// git's line.
    pub git: Option<RuntimeInfoLineVm>,
}

/// The lines may hold paths and the daemon's sentences: only whether each
/// is there, and how many, is printed.
impl fmt::Debug for GivenLines {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GivenLines")
            .field("sign_in_hold", &self.sign_in_hold.is_some())
            .field("programs", &self.programs.len())
            .field("notes", &self.notes.len())
            .field("git", &self.git)
            .finish()
    }
}

impl GivenLines {
    /// `other` after these: a hold or a git line these lack is taken from it,
    /// and its lists follow these'.
    fn merge(&mut self, other: GivenLines) {
        let GivenLines {
            sign_in_hold,
            programs,
            notes,
            git,
        } = other;
        if self.sign_in_hold.is_none() {
            self.sign_in_hold = sign_in_hold;
        }
        self.programs.extend(programs);
        self.notes.extend(notes);
        if self.git.is_none() {
            self.git = git;
        }
    }
}

/// One feature's part of a runtime's info area, read from the shell's state
/// at `now`, its times in `zone`.
pub type RuntimeInfoPart = fn(&ShellCore, DateTime<Utc>, &dyn LocalZone) -> GivenLines;

/// The lines `parts` give, in their order, all read at the one `now` and in
/// the one `zone`.
pub fn given_lines(
    parts: &[RuntimeInfoPart],
    core: &ShellCore,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> GivenLines {
    let mut lines = GivenLines::default();
    for part in parts {
        lines.merge(part(core, now, zone));
    }
    lines
}
