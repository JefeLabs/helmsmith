//! Moving the data folder, as the app shows it (the card on the Workspaces
//! page and Settings' Data folder section): what the app knows of its data
//! folder, the plan it gives `helmsmithd move-home`, what a check and a move
//! answer, and the order of a move's steps. GPUI-free: the views, and the
//! steps that stop daemons and run the program, are elsewhere
//! ([`MoveSteps`]).
//!
//! The daemon knows a nested home only by what it holds; the app is the side
//! that knows its Workspaces' homes, and names them. No text here holds a
//! path, and no `Debug` prints one.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use futures::future::LocalBoxFuture;
use helmsmith_protocol::daemon::{
    HomeKind, MovedFrom, AGENT_WRITABLE_FOLDERS, HELMSMITH_FOLDER, INSTANCE_LOCK_FILE, MOVED_FROM,
    MOVED_TO, OLD_HOME_FOLDER, RUNTIME_FOLDER,
};
use helmsmith_protocol::sign_ins::KeptFolder;
use serde::Deserialize;

use crate::workspaces::{
    workspace_folder, workspace_ids_on_disk, WorkspaceId, WorkspaceList, BUILT_IN_NAME,
};

/// The app's name before the rename, which the card warns never to open.
pub const OLD_APP_NAME: &str = "SmithAgents.app";
/// A home's state database: a folder holding one is a runtime's home.
const STATE_DATABASE: &str = "smithagents.db";
/// What a daemon makes at its start, and a move leaves out: a new home
/// holding it has started once.
const RUN_FOLDER: &str = "run";
/// What `helmsmithd move-home` puts before the one line it says on failure.
const STDERR_PREFIX: &str = "helmsmithd move-home: ";

/// The card's title, and Settings' section's.
pub const TITLE: &str = "Data folder";
/// What the card says before a move.
pub fn offer_intro() -> String {
    format!(
        "Your data is in the folder the app used before it was renamed, ~/{OLD_HOME_FOLDER}. \
         Move it to ~/{HELMSMITH_FOLDER}/{RUNTIME_FOLDER}, where Helmsmith keeps it now."
    )
}
/// The warnings the card gives before a move.
pub fn warnings() -> [String; 2] {
    [
        "macOS asks again for Screen Recording and for notifications: it knows Helmsmith as a \
         new app."
            .to_owned(),
        format!("Never open {OLD_APP_NAME} again: it would go on using the old folder."),
    ]
}
/// What the card says after a move, with its one button, Quit.
pub const MOVED_QUIT: &str = "Your data was moved. Quit Helmsmith and open it again to use the \
     new folder.";
/// What the card says after Go back, with its one button, Quit.
pub const WENT_BACK_QUIT: &str = "The new folder was set aside, not deleted. Quit Helmsmith and \
     open it again to use the old folder.";
/// What the card says when a move did not finish before its switch.
pub const STILL_OLD_QUIT: &str = "Your data is still in the old folder. Quit Helmsmith and open \
     it again.";
/// What the card says when Go back did not finish.
pub const STILL_NEW_QUIT: &str = "Your data is still in the new folder. Quit Helmsmith and open \
     it again.";
/// What the card says when the app already let go of its data folder, so
/// a press runs nothing.
pub const RELEASED_QUIT: &str = "Helmsmith already let go of its data folder. Quit Helmsmith and \
     open it again.";
/// What the card says on a moved home until Done.
pub const MOVED_INTRO: &str = "Your data was moved to the new folder. Your old data folder is \
     kept: other tools may use it too. It still holds your kept sign-in folders and the move's \
     backups.";
/// What the card says once Done was pressed, beside Move this sign-in: other
/// tools may use the old folder too, so it is kept, and it still holds the
/// sign-in folders the move kept and its backups. Never a word of removing
/// it.
pub const FORGOTTEN_TEXT: &str = "Helmsmith no longer reads your old data folder for its data. \
     Other tools may use it too, so it is kept. It still holds your kept sign-in folders and the \
     move's backups.";
/// What Go back warns of.
pub const GO_BACK_WARNING: &str = "Going back discards what was done in the new folder since \
     the move: it is set aside, not deleted.";
/// What the card says when the move left other tools' files in the old
/// folder.
pub const OTHER_TOOLS_LEFT: &str = "Other tools' files in the old folder were left as they are.";
/// What the card says when a removed Workspace's folder stays behind.
pub const LEFT_BEHIND: &str = "A removed Workspace's folder had open agents, so it stays in the \
     old folder.";
/// What Settings' section says when there is nothing to offer.
pub const NOTHING_TEXT: &str = "Your data is in Helmsmith's folder.";
/// What Settings says when there is nothing to offer, from what each
/// sign-in says of a folder kept in the old folder: Done's sentence while
/// one is still there, since the old folder then still holds it; else
/// [`NOTHING_TEXT`].
pub fn settled_text(kept: impl IntoIterator<Item = Option<KeptFolder>>) -> &'static str {
    if kept.into_iter().any(|kept| kept == Some(KeptFolder::There)) {
        FORGOTTEN_TEXT
    } else {
        NOTHING_TEXT
    }
}
/// The buttons.
pub const MOVE_LABEL: &str = "Move my data";
pub const CHECK_LABEL: &str = "Check again";
pub const QUIT_LABEL: &str = "Quit Helmsmith";
pub const GO_BACK_LABEL: &str = "Go back to the old folder";
pub const DONE_LABEL: &str = "Done: forget the old folder";
pub const SHOW_LABEL: &str = "Show in Finder";

/// What the app knows of its data folder at its start: the user's home it
/// was resolved under, and how.
#[derive(Clone, PartialEq, Eq)]
pub struct DataFolder {
    pub user_home: PathBuf,
    pub kind: HomeKind,
}

impl fmt::Debug for DataFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataFolder")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl DataFolder {
    /// `~/.smithagents`, formed from the user's home by its parts, never
    /// made canonical: the daemon compares `moved-from` with it so.
    pub fn old_home(&self) -> PathBuf {
        self.user_home.join(OLD_HOME_FOLDER)
    }

    /// `~/.helmsmith/runtime`.
    pub fn new_home(&self) -> PathBuf {
        self.user_home.join(HELMSMITH_FOLDER).join(RUNTIME_FOLDER)
    }
}

/// How the card names a home: never by its path, and a Workspace's as the
/// list names it, as the sidebar does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeName {
    /// The built-in Workspace's, the data folder itself, by its name in the
    /// list ([`BUILT_IN_NAME`] unless it was given another).
    BuiltIn(String),
    /// A listed Workspace's, by its name.
    Workspace(String),
    /// The folder of a Workspace no longer in the list.
    Removed,
}

impl HomeName {
    fn of(list: &WorkspaceList, id: &WorkspaceId) -> HomeName {
        list.get(id).map_or(HomeName::Removed, |workspace| {
            HomeName::Workspace(workspace.name.clone())
        })
    }

    /// The built-in Workspace's, by its name in `list`.
    fn built_in(list: &WorkspaceList) -> HomeName {
        HomeName::BuiltIn(
            list.get(&WorkspaceId::local())
                .map_or_else(|| BUILT_IN_NAME.to_owned(), |local| local.name.clone()),
        )
    }

    /// The name in a sentence.
    pub fn in_sentence(&self) -> String {
        match self {
            HomeName::BuiltIn(name) | HomeName::Workspace(name) => name.clone(),
            HomeName::Removed => "a removed Workspace".to_owned(),
        }
    }
}

/// A home of a move: where it is, where it goes, and its name.
#[derive(Clone, PartialEq, Eq)]
pub struct MoveHome {
    pub old: PathBuf,
    pub new: PathBuf,
    pub name: HomeName,
}

impl fmt::Debug for MoveHome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MoveHome")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What the app gives `helmsmithd move-home`: the data folder, its new
/// place, each Workspace's home inside it, and the removed Workspaces'
/// folders it leaves where they are.
#[derive(Clone, PartialEq, Eq)]
pub struct MovePlan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub nested: Vec<MoveHome>,
    /// Removed Workspaces' folders with open agents: never moved
    /// (`--leave`).
    pub left: Vec<PathBuf>,
    /// The name of the built-in Workspace, whose home is the data folder.
    pub built_in: HomeName,
}

impl fmt::Debug for MovePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MovePlan")
            .field("nested", &self.nested)
            .field("left", &self.left.len())
            .finish_non_exhaustive()
    }
}

/// What `move-home` is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveMode {
    Check,
    Run,
    /// Every home in the new folder, for Go back to stop.
    ListNewHomes,
    GoBack,
    ForgetOld,
}

impl MoveMode {
    fn flag(self) -> &'static str {
        match self {
            MoveMode::Check => "--check",
            MoveMode::Run => "--run",
            MoveMode::ListNewHomes => "--list-new-homes",
            MoveMode::GoBack => "--go-back",
            MoveMode::ForgetOld => "--forget-old",
        }
    }
}

impl MovePlan {
    /// Every home, the built-in Workspace's first, each with its name: the
    /// old place when `old`, else the new.
    pub fn homes(&self, old: bool) -> Vec<(PathBuf, HomeName)> {
        let place = |home: &MoveHome| {
            if old {
                home.old.clone()
            } else {
                home.new.clone()
            }
        };
        let top = if old { &self.from } else { &self.to };
        std::iter::once((top.clone(), self.built_in.clone()))
            .chain(
                self.nested
                    .iter()
                    .map(|home| (place(home), home.name.clone())),
            )
            .collect()
    }

    /// `move-home`'s arguments for `mode`: every path is given, none is
    /// resolved there.
    pub fn args(&self, mode: MoveMode) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            "move-home".into(),
            mode.flag().into(),
            "--from".into(),
            self.from.clone().into(),
            "--to".into(),
            self.to.clone().into(),
        ];
        for home in &self.nested {
            let mut pair = home.old.clone().into_os_string();
            pair.push("=");
            pair.push(&home.new);
            args.push("--home-pair".into());
            args.push(pair);
        }
        for folder in &self.left {
            args.push("--leave".into());
            args.push(folder.clone().into());
        }
        args
    }

    /// This plan with the removed Workspace's folder `old` left where it
    /// is; any other folder is not this plan's to leave.
    fn leaving(&mut self, old: &Path) {
        let removed = self
            .nested
            .iter()
            .position(|home| home.old == old && home.name == HomeName::Removed);
        if let Some(at) = removed {
            self.left.push(self.nested.remove(at).old);
        }
    }

    /// The name of the home at `path`, old or new; `None` for any other.
    fn name_of(&self, path: &Path) -> Option<HomeName> {
        self.homes(true)
            .into_iter()
            .chain(self.homes(false))
            .find(|(home, _)| home == path)
            .map(|(_, name)| name)
    }
}

/// The plan of a move of `folder`'s old home: every Workspace's folder in it
/// that holds a state database, listed or not, paired with its place in the
/// new home. Both sides of each pair are [`workspace_folder`]'s.
pub fn plan_to_move(folder: &DataFolder, list: &WorkspaceList) -> MovePlan {
    let (from, to) = (folder.old_home(), folder.new_home());
    let nested = workspace_ids_on_disk(&from)
        .into_iter()
        .filter(|id| workspace_folder(&from, id).join(STATE_DATABASE).is_file())
        .map(|id| MoveHome {
            old: workspace_folder(&from, &id),
            new: workspace_folder(&to, &id),
            name: HomeName::of(list, &id),
        })
        .collect();
    MovePlan {
        from,
        to,
        nested,
        left: Vec::new(),
        built_in: HomeName::built_in(list),
    }
}

/// What the card offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveState {
    /// The data is in the old folder: the move.
    Offer,
    /// The data was moved and Done not pressed: Go back and Done.
    Moved(Moved),
    /// Nothing: the data is in the new folder (Done, or never moved), or
    /// the home was given (`--home`, a variable).
    Nothing,
}

/// A moved data folder, until Done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// The move's plan, as the new homes' markers say it.
    pub plan: MovePlan,
    /// The homes whose daemon has not started on the new folder yet: the
    /// built-in Workspace's and the listed Workspaces', never a removed
    /// one's, which nothing starts again.
    pub not_started: Vec<HomeName>,
    /// An old home has no `moved-to` yet: the next start of its daemon
    /// writes it.
    pub steps_left: bool,
    /// The homes of the new folder's Workspaces that no marker names (made
    /// after the move): Go back stops their daemons too.
    pub others: Vec<PathBuf>,
}

impl Moved {
    /// Done is offered once each new home of the built-in and the listed
    /// Workspaces has started, and no step is left.
    pub fn done_offered(&self) -> bool {
        self.not_started.is_empty() && !self.steps_left
    }

    /// Why Done is not offered yet; `None` when it is.
    pub fn done_waits(&self) -> Option<String> {
        if !self.not_started.is_empty() {
            let names: Vec<String> = self.not_started.iter().map(HomeName::in_sentence).collect();
            return Some(format!(
                "Done is offered once every Workspace has opened on the new folder. Open {} once \
                 first, then press Check again.",
                names.join(", ")
            ));
        }
        self.steps_left.then(|| {
            "Done is offered once Helmsmith has finished the move: open it again, then press \
             Check again."
                .to_owned()
        })
    }
}

/// What `moved-to` holds that the app reads.
#[derive(Deserialize)]
struct MovedTo {
    #[serde(default)]
    done: bool,
}

/// What a home's marker holds, or why not.
fn moved_from(home: &Path) -> Option<MovedFrom> {
    serde_json::from_slice(&fs::read(home.join(MOVED_FROM)).ok()?).ok()
}

/// What the card offers for `folder`, the app home being `app_home`, read
/// from the disk: the markers a move wrote, and each new home's run folder.
pub fn move_state(folder: &DataFolder, app_home: &Path, list: &WorkspaceList) -> MoveState {
    match folder.kind {
        HomeKind::OldNotMoved => MoveState::Offer,
        HomeKind::Given => MoveState::Nothing,
        HomeKind::New => moved_state(folder, app_home, list),
    }
}

fn moved_state(folder: &DataFolder, app_home: &Path, list: &WorkspaceList) -> MoveState {
    let (old, new) = (folder.old_home(), folder.new_home());
    if app_home != new || !moved_from(&new).is_some_and(|moved| moved.from == old) {
        return MoveState::Nothing;
    }
    if !old.is_dir() {
        // The person removed it: nothing is left to go back to or forget.
        return MoveState::Nothing;
    }
    let read_to = |home: &Path| -> Option<MovedTo> {
        serde_json::from_slice(&fs::read(home.join(MOVED_TO)).ok()?).ok()
    };
    if read_to(&old).is_some_and(|moved| moved.done) {
        return MoveState::Nothing;
    }
    let nested: Vec<MoveHome> = workspace_ids_on_disk(&new)
        .into_iter()
        .filter_map(|id| {
            let home = workspace_folder(&new, &id);
            let moved = moved_from(&home)?;
            moved.from.starts_with(&old).then(|| MoveHome {
                old: moved.from,
                new: home,
                name: HomeName::of(list, &id),
            })
        })
        .collect();
    let plan = MovePlan {
        from: old,
        to: new,
        nested,
        left: Vec::new(),
        built_in: HomeName::built_in(list),
    };
    let not_started = plan
        .homes(false)
        .into_iter()
        .filter(|(home, name)| *name != HomeName::Removed && !home.join(RUN_FOLDER).is_dir())
        .map(|(_, name)| name)
        .collect();
    let steps_left = plan
        .homes(true)
        .iter()
        .any(|(home, _)| read_to(home).is_none());
    let others = workspace_ids_on_disk(&plan.to)
        .into_iter()
        .map(|id| workspace_folder(&plan.to, &id))
        .filter(|home| {
            home.join(STATE_DATABASE).is_file()
                && !plan.nested.iter().any(|moved| moved.new == *home)
        })
        .collect();
    MoveState::Moved(Moved {
        plan,
        not_started,
        steps_left,
        others,
    })
}

/// What stops a move, as the card says it: by agent name or by home name,
/// never by path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocker {
    /// An open agent with a working copy in a home.
    WorkingCopy(String),
    /// An open agent working in a container.
    Container(String),
    /// An open agent working in a sandbox.
    Sandbox(String),
    /// A working copy of an intent not yet resolved, by its title.
    IntentCopy(String),
    /// A working copy of a session still open, by its agent's name (empty
    /// when none is known).
    SessionCopy(String),
    /// A home's daemon runs: Move my data stops it first.
    DaemonRunning(HomeName),
    /// A runtime's home inside the old folder that the app does not know.
    UnknownHome,
    /// A folder inside the old folder that looks like a runtime's home but
    /// is incomplete.
    IncompleteHome,
}

impl Blocker {
    /// The card's sentence.
    pub fn sentence(&self) -> String {
        match self {
            Blocker::WorkingCopy(name) => format!(
                "{name} has an open working copy in the data folder. Deliver or close the agent \
                 first."
            ),
            Blocker::Container(name) => {
                format!("{name} works in a container. Close the agent first.")
            }
            Blocker::Sandbox(name) => format!("{name} works in a sandbox. Close the agent first."),
            Blocker::IntentCopy(title) => format!(
                "{title} is still open with a working copy. Resolve it, then press Check again."
            ),
            Blocker::SessionCopy(name) if name.is_empty() => "A session is still open with a \
                 working copy. Close it, then press Check again."
                .to_owned(),
            Blocker::SessionCopy(name) => format!(
                "{name} is still open with a working copy. Close the session, then press Check \
                 again."
            ),
            // A daemon is a runtime's, never a Workspace's: the home is that
            // of the Workspace's runtime on this computer.
            Blocker::DaemonRunning(HomeName::BuiltIn(name) | HomeName::Workspace(name)) => {
                format!(
                    "The daemon of {name}'s runtime on this computer is running. {MOVE_LABEL} \
                     stops it first."
                )
            }
            Blocker::DaemonRunning(HomeName::Removed) => {
                format!(
                    "The daemon of a removed Workspace is running. {MOVE_LABEL} stops it first."
                )
            }
            Blocker::UnknownHome => "A folder inside the old data folder holds a runtime's data \
                 that Helmsmith does not know. Move it out of the data folder, then press Check \
                 again."
                .to_owned(),
            Blocker::IncompleteHome => "A folder inside the old data folder looks like a \
                 runtime's data but is incomplete, so the move stops. Move it out, then press \
                 Check again."
                .to_owned(),
        }
    }

    /// Whether it keeps Move my data from being pressed: a running daemon
    /// of the plan does not, since the press stops it first.
    pub fn stops_the_move(&self) -> bool {
        !matches!(self, Blocker::DaemonRunning(_))
    }
}

/// One line of `move-home --check`.
#[derive(Deserialize)]
#[serde(tag = "blocker", rename_all = "snake_case")]
enum CheckLine {
    OpenWorkingCopy { name: String, home: PathBuf },
    OpenContainer { name: String, home: PathBuf },
    OpenSandbox { name: String, home: PathBuf },
    IntentWorkingCopy { title: String, home: PathBuf },
    SessionWorkingCopy { name: String, home: PathBuf },
    DaemonRunning { home: PathBuf },
    HomeNotInPlan {},
    IncompleteHome {},
}

/// What a check found: what holds the move, and the plan to press it with,
/// which leaves each removed Workspace's folder with open agents where it
/// is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub blockers: Vec<Blocker>,
    pub plan: MovePlan,
}

impl Checked {
    /// Whether something keeps Move my data from being pressed.
    pub fn holds(&self) -> bool {
        self.blockers.iter().any(Blocker::stops_the_move)
    }

    /// The card's lines: each blocker, then whether a folder stays behind.
    pub fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.blockers.iter().map(Blocker::sentence).collect();
        if !self.plan.left.is_empty() {
            lines.push(LEFT_BEHIND.to_owned());
        }
        lines
    }
}

/// What `move-home --check` printed for `plan`, one JSON line each. An
/// open agent in a removed Workspace's folder holds nothing: that folder is
/// left where it is.
///
/// # Errors
/// A sentence, naming nothing of what was printed, when a line is not one.
pub fn read_check(stdout: &str, plan: &MovePlan) -> Result<Checked, String> {
    let mut left = plan.clone();
    // Each blocker in the order printed, a running daemon with its home:
    // one of a folder left behind is not stopped, so it is not said to be.
    let mut found: Vec<(Blocker, Option<PathBuf>)> = Vec::new();
    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        let read: CheckLine = serde_json::from_str(line)
            .map_err(|_| "The check's answer could not be read.".to_owned())?;
        let (agent, home) = match read {
            CheckLine::OpenWorkingCopy { name, home } => (Blocker::WorkingCopy(name), home),
            CheckLine::OpenContainer { name, home } => (Blocker::Container(name), home),
            CheckLine::OpenSandbox { name, home } => (Blocker::Sandbox(name), home),
            CheckLine::IntentWorkingCopy { title, home } => (Blocker::IntentCopy(title), home),
            CheckLine::SessionWorkingCopy { name, home } => (Blocker::SessionCopy(name), home),
            CheckLine::DaemonRunning { home } => {
                let blocker = plan
                    .name_of(&home)
                    .map_or(Blocker::UnknownHome, Blocker::DaemonRunning);
                found.push((blocker, Some(home)));
                continue;
            }
            CheckLine::HomeNotInPlan {} => {
                found.push((Blocker::UnknownHome, None));
                continue;
            }
            CheckLine::IncompleteHome {} => {
                found.push((Blocker::IncompleteHome, None));
                continue;
            }
        };
        if plan.name_of(&home) == Some(HomeName::Removed) {
            left.leaving(&home);
        } else {
            found.push((agent, None));
        }
    }
    let blockers = found
        .into_iter()
        .filter(|(_, daemon)| daemon.as_ref().is_none_or(|home| !left.left.contains(home)))
        .map(|(blocker, _)| blocker)
        .collect();
    Ok(Checked {
        blockers,
        plan: left,
    })
}

/// What a move did, by its counts: the report's paths are never kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveReport {
    pub copied_files: u64,
    pub databases: usize,
    pub rewritten: usize,
    pub listed: usize,
    pub kept_in_place: usize,
    pub left_behind: usize,
    pub other_tools: usize,
    pub steps_left: bool,
}

#[derive(Deserialize)]
struct ReportLine {
    copied_files: u64,
    databases: Vec<serde_json::Value>,
    rewritten: Vec<Rewrite>,
    listed: Vec<serde_json::Value>,
    kept_in_place: Vec<serde_json::Value>,
    #[serde(default)]
    left_behind: Vec<serde_json::Value>,
    #[serde(default)]
    other_tools: Vec<serde_json::Value>,
    #[serde(default)]
    steps_left: bool,
}

#[derive(Deserialize)]
struct Rewrite {
    count: usize,
}

/// The report `move-home --run` printed.
///
/// # Errors
/// A sentence, naming nothing of what was printed, when it is not one.
pub fn read_report(stdout: &str) -> Result<MoveReport, String> {
    let read: ReportLine = serde_json::from_str(stdout.trim())
        .map_err(|_| "The move's report could not be read.".to_owned())?;
    Ok(MoveReport {
        copied_files: read.copied_files,
        databases: read.databases.len(),
        rewritten: read.rewritten.iter().map(|place| place.count).sum(),
        listed: read.listed.len(),
        kept_in_place: read.kept_in_place.len(),
        left_behind: read.left_behind.len(),
        other_tools: read.other_tools.len(),
        steps_left: read.steps_left,
    })
}

impl MoveReport {
    /// The card's lines.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Copied {} files, and checked {} databases against their backups.",
            self.copied_files, self.databases
        )];
        if self.rewritten > 0 {
            lines.push(format!(
                "The old folder's path was changed to the new one in {} places.",
                self.rewritten
            ));
        }
        if self.listed > 0 {
            lines.push(format!(
                "{} places still name the old folder in a way that was not changed: check them \
                 by hand.",
                self.listed
            ));
        }
        if self.kept_in_place > 0 {
            lines.push(
                "Your sign-in folders stay in the old folder, so those sign-ins keep working."
                    .to_owned(),
            );
        }
        if self.left_behind > 0 {
            lines.push(LEFT_BEHIND.to_owned());
        }
        if self.other_tools > 0 {
            lines.push(OTHER_TOOLS_LEFT.to_owned());
        }
        if self.steps_left {
            lines.push(
                "A last step was left: Helmsmith finishes it when it opens again.".to_owned(),
            );
        }
        lines
    }
}

/// Why Move my data ended without a report, and whether the data was
/// moved anyway: the program said it did, but its report could not be
/// read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveFailed {
    pub why: String,
    pub moved: bool,
}

/// What the card says once Move my data ended: its lines, then the
/// sentence beside Quit, as the move really ended.
pub fn after_move(moved: Result<MoveReport, MoveFailed>) -> (Vec<String>, &'static str) {
    match moved {
        Ok(report) => (report.lines(), MOVED_QUIT),
        Err(failed) if failed.moved => (vec![failed.why], MOVED_QUIT),
        Err(failed) => (
            vec![format!("The move did not finish: {}", failed.why)],
            STILL_OLD_QUIT,
        ),
    }
}

/// What the card says once Go back ended, as it really ended: until its
/// last step, the rename aside, the new folder is the one in use.
pub fn after_go_back(went: Result<(), String>) -> (Vec<String>, &'static str) {
    match went {
        Ok(()) => (Vec::new(), WENT_BACK_QUIT),
        Err(why) => (
            vec![format!("Going back did not finish: {why}")],
            STILL_NEW_QUIT,
        ),
    }
}

/// The one line `move-home` says on failure, without its program's name;
/// a fixed sentence when it said none.
pub fn failure_line(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map_or_else(
            || "The move's program ended without saying why.".to_owned(),
            |line| line.strip_prefix(STDERR_PREFIX).unwrap_or(line).to_owned(),
        )
}

/// What a move's steps do, given by the app (and by a test, which records
/// them).
pub trait MoveSteps {
    /// Whether the app already let go of its data folder: a press, of this
    /// card or of the other one, ended. No press runs then.
    fn released(&self) -> bool;
    /// Stops the app's links to its daemons on this computer and its writes
    /// under the data folder: after it, the app starts and saves nothing
    /// there, until it is opened again. The future ends once each link's
    /// thread has, so no connect of one can start a daemon again.
    fn release(&self) -> LocalBoxFuture<'static, ()>;
    /// Stops the daemon on `home`, if one runs, and returns once its lock
    /// is free.
    fn stop_daemon(&self, home: PathBuf) -> LocalBoxFuture<'static, Result<(), String>>;
    /// Runs `helmsmithd` with `args`: what it printed, or its one line of
    /// failure.
    fn run(&self, args: Vec<OsString>) -> LocalBoxFuture<'static, Result<String, String>>;
}

/// Check again: what holds the move, and the plan to press it with.
///
/// # Errors
/// The program's sentence, or why its answer could not be read.
pub async fn check(steps: &dyn MoveSteps, plan: &MovePlan) -> Result<Checked, String> {
    let out = steps.run(plan.args(MoveMode::Check)).await?;
    read_check(&out, plan)
}

/// Move my data: the app lets go of the folder, stops each daemon on the
/// old homes (the built-in runtime's, then each Workspace's), then runs the
/// move. `plan` is the one the last check answered ([`Checked::plan`]).
///
/// # Errors
/// A daemon that did not stop, or the program's sentence: nothing moved
/// then. Or why its report could not be read, the data moved. Nothing is
/// started again: the app is opened again.
pub async fn move_my_data(
    steps: &dyn MoveSteps,
    plan: &MovePlan,
) -> Result<MoveReport, MoveFailed> {
    let before = |why| MoveFailed { why, moved: false };
    if steps.released() {
        return Err(before(RELEASED_QUIT.to_owned()));
    }
    steps.release().await;
    for (home, _) in plan.homes(true) {
        steps.stop_daemon(home).await.map_err(before)?;
    }
    let out = steps.run(plan.args(MoveMode::Run)).await.map_err(before)?;
    // The program ended well: the data moved, whatever its report says.
    read_report(&out).map_err(|why| MoveFailed { why, moved: true })
}

/// One line of `move-home --list-new-homes`.
#[derive(Deserialize)]
struct NewHomeLine {
    home: PathBuf,
}

/// Whether Go back stops the daemon of `home`, one it was told of (a
/// Workspace's made since the move, or one the daemon found): only when it
/// is in the new folder `new`, outside every folder an agent can write in,
/// with a real run folder and a lock file that is no link. A home an agent
/// planted is never stopped.
fn may_stop(home: &Path, new: &Path) -> bool {
    let Ok(inside) = home.strip_prefix(new) else {
        return false;
    };
    let planted = inside.components().any(|part| {
        matches!(part, std::path::Component::ParentDir)
            || AGENT_WRITABLE_FOLDERS
                .iter()
                .any(|agents| part.as_os_str() == *agents)
    });
    let kind = |path: PathBuf| {
        fs::symlink_metadata(path)
            .ok()
            .map(|found| found.file_type())
    };
    let run = home.join(RUN_FOLDER);
    !planted
        && kind(run.clone()).is_some_and(|found| found.is_dir())
        && kind(run.join(INSTANCE_LOCK_FILE)).is_some_and(|found| found.is_file())
}

/// Go back to the old folder: the app lets go of the new folder, stops the
/// daemon of every home in it (the moved ones, the Workspaces' made since,
/// and any other the daemon finds there by what it holds, each as
/// [`may_stop`] allows), then sets the new folder aside.
///
/// # Errors
/// The program's sentence, why its list could not be read, or a daemon
/// that did not stop: then nothing is set aside.
pub async fn go_back(steps: &dyn MoveSteps, moved: &Moved) -> Result<(), String> {
    let plan = &moved.plan;
    if steps.released() {
        return Err(RELEASED_QUIT.to_owned());
    }
    steps.release().await;
    let listed = steps.run(plan.args(MoveMode::ListNewHomes)).await?;
    let mut homes: Vec<PathBuf> = plan
        .homes(false)
        .into_iter()
        .map(|(home, _)| home)
        .collect();
    let mut told = moved.others.clone();
    for line in listed.lines().filter(|line| !line.trim().is_empty()) {
        let read: NewHomeLine = serde_json::from_str(line)
            .map_err(|_| "The list of the new folder's homes could not be read.".to_owned())?;
        told.push(read.home);
    }
    homes.extend(told.into_iter().filter(|home| may_stop(home, &plan.to)));
    let mut stopped: Vec<PathBuf> = Vec::new();
    for home in homes {
        if !stopped.contains(&home) {
            steps.stop_daemon(home.clone()).await?;
            stopped.push(home);
        }
    }
    steps.run(plan.args(MoveMode::GoBack)).await.map(drop)
}

/// Done: the old folder is no longer read for the data. It is never
/// deleted: other tools may use it too, and it still holds the kept sign-in
/// folders and the backups.
///
/// # Errors
/// [`RELEASED_QUIT`] once a press let go of the data folder, or the
/// program's sentence.
pub async fn forget_old(steps: &dyn MoveSteps, plan: &MovePlan) -> Result<(), String> {
    if steps.released() {
        return Err(RELEASED_QUIT.to_owned());
    }
    steps.run(plan.args(MoveMode::ForgetOld)).await.map(drop)
}

#[cfg(test)]
mod tests;
