//! The root's start page as the root knows it: what the page says to the
//! root ([`PageEvent`]), what the root disables on it by ([`Busy`]), and
//! what the root asks of it ([`StartPageView`]). The app gives the page
//! ([`Features::start_page`](crate::app_root::Features::start_page)); the
//! root names no feature's view.

use std::fmt;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{AnyView, App, Context, FocusHandle, Subscription, WeakEntity, Window};
use helmsmith_protocol::agent::Isolation;
use helmsmith_runtime_ssh::{Asked, DaemonLog, InstallKind};

use super::AppRoot;
use crate::check_vm::{CheckState, CheckTarget};
use crate::install_vm::{QuestionContext, StepsVm};
use crate::shell_state::{AppearanceState, ShellServices};
use crate::workspace_vm::{FormField, WorkspaceRowVm};
use crate::workspaces::{Place, RuntimeId, RuntimeRef, Workspace, WorkspaceId};

/// What the owner chose on the page.
#[derive(Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// A card's `Open`, or `Back to it` on the open Workspace.
    Open(WorkspaceId),
    /// `Back to <name>`.
    Back,
    /// The New form's `Create Workspace`, with a name already checked and
    /// trimmed ([`crate::workspace_vm::validate_name`]), its first runtime's
    /// name checked and trimmed
    /// ([`crate::workspace_vm::validate_runtime_name`]; `None` when blank),
    /// and the place of that runtime its fields make, each checked.
    /// `isolation` is `Some(Container)` when the form's Agent isolation says
    /// Container, `None` for Worktree: only a Container choice is kept.
    Create {
        name: String,
        runtime_name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
    },
    /// The Rename form's `Save`, with a name checked as Create's.
    Rename { id: WorkspaceId, name: String },
    /// A runtime's Edit form's `Save`: the runtime `runtime` of Workspace
    /// `workspace` gets the name `name`, checked and trimmed
    /// ([`crate::workspace_vm::validate_runtime_name`]; `None` when blank),
    /// and the place `place` its fields make, each checked, of the kind it
    /// has.
    EditRuntime {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        name: Option<String>,
        place: Place,
    },
    /// The question's `Remove`: Workspace `id` leaves the list.
    Remove(WorkspaceId),
    /// The New form's `Check the machine` (its fields checked as Create's),
    /// a row's, or `Check again`.
    Check(CheckTarget),
    /// A panel's `Close`: its operation has ended.
    ClosePanel,
    /// A runtime menu's Upgrade…, Restart daemon… or Reinstall daemon…: the root asks its question.
    Ask {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        kind: InstallKind,
    },
    /// A question confirmed: its own button was pressed, for the text it
    /// showed. `asked` is what that text said, taken as the question was
    /// built ([`asked`](crate::install_vm::asked)), which the run is asked
    /// with.
    Steps {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        kind: InstallKind,
        asked: Asked,
    },
    /// The steps' `Try again`: the root asks the question of the run the
    /// steps are of again. It runs nothing by itself.
    TryAgain,
    /// This computer's runtime menu's `Restart daemon…`: the root reads its
    /// daemon's health, then has the page ask (or says why not).
    AskLocalRestart {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
    /// The local restart's question confirmed: its `Restart` was pressed.
    LocalRestartConfirmed {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
    /// The steps' `Cancel`, on the row of "Copy the daemon" while it runs:
    /// the root ends the copy, and nothing else of the run.
    CancelCopy,
    /// A runtime menu's `Show daemon log`: the root reads the log of the
    /// daemon of the runtime `runtime` of Workspace `workspace` and shows
    /// it. Nothing is asked first: it changes nothing there.
    ShowLog {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
    /// The `Show daemon log` a failed "Start the daemon" offers on its row:
    /// the root reads the log of the daemon of the runtime the steps shown
    /// are of. The steps come back when that log's panel is closed.
    StepsLog,
    /// The question's `Remove`, asked from a runtime's menu: `runtime`
    /// leaves Workspace `workspace`.
    RemoveRuntime {
        workspace: WorkspaceId,
        runtime: RuntimeRef,
    },
    /// The Add form's `Add runtime`: a runtime named `name` (checked and
    /// trimmed; `None` when blank) at `place` (each field checked) for
    /// Workspace `workspace`, with `isolation` as [`PageEvent::Create`]'s.
    AddRuntime {
        workspace: WorkspaceId,
        name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
    },
}

/// The variant's name and the ids it holds, never a name, a place or a
/// check's target: an event is logged, and what a person typed is not.
impl fmt::Debug for PageEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageEvent::Open(id) => f.debug_tuple("Open").field(id).finish(),
            PageEvent::Back => f.write_str("Back"),
            PageEvent::Create { .. } => f.debug_struct("Create").finish_non_exhaustive(),
            PageEvent::Rename { id, .. } => f
                .debug_struct("Rename")
                .field("id", id)
                .finish_non_exhaustive(),
            PageEvent::EditRuntime {
                workspace, runtime, ..
            } => f
                .debug_struct("EditRuntime")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish_non_exhaustive(),
            PageEvent::Remove(id) => f.debug_tuple("Remove").field(id).finish(),
            PageEvent::Check(CheckTarget::Listed { workspace, runtime }) => f
                .debug_struct("Check")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::Check(CheckTarget::New { .. }) => f.write_str("Check(New)"),
            PageEvent::ClosePanel => f.write_str("ClosePanel"),
            PageEvent::Ask {
                workspace,
                runtime,
                kind,
            } => f
                .debug_struct("Ask")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .field("kind", kind)
                .finish(),
            PageEvent::Steps {
                workspace,
                runtime,
                kind,
                ..
            } => f
                .debug_struct("Steps")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .field("kind", kind)
                .finish_non_exhaustive(),
            PageEvent::TryAgain => f.write_str("TryAgain"),
            PageEvent::AskLocalRestart { workspace, runtime } => f
                .debug_struct("AskLocalRestart")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::LocalRestartConfirmed { workspace, runtime } => f
                .debug_struct("LocalRestartConfirmed")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::CancelCopy => f.write_str("CancelCopy"),
            PageEvent::ShowLog { workspace, runtime } => f
                .debug_struct("ShowLog")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::StepsLog => f.write_str("StepsLog"),
            PageEvent::RemoveRuntime { workspace, runtime } => f
                .debug_struct("RemoveRuntime")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::AddRuntime { workspace, .. } => f
                .debug_struct("AddRuntime")
                .field("workspace", workspace)
                .finish_non_exhaustive(),
        }
    }
}

/// What the page disables things by: whether an operation runs, the
/// Workspaces whose runtime a run holds, and whether another app process
/// holds the app home, so that this one runs nothing that changes a machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Busy {
    pub running: bool,
    pub held: Vec<WorkspaceId>,
    pub runs_elsewhere: bool,
    /// This app process could not take the app home's lock, for another
    /// reason than another process holding it, or its window was never told
    /// that it holds it: it holds none as far as it knows, so it runs
    /// nothing that changes a machine either.
    pub unlocked: bool,
    /// The listed runtime the check or the steps under way are of; `None`:
    /// none runs, or it is the New form's check.
    pub operation_of: Option<(WorkspaceId, RuntimeId)>,
}

/// What the root asks of its start page: the page's own operations, each
/// a no-op once the page is gone.
pub trait StartPageView {
    /// The page's focus handle, while the page exists.
    fn focus_handle(&self, cx: &App) -> Option<FocusHandle>;
    /// Gives the page the focus.
    fn focus(&self, window: &mut Window, cx: &mut App);
    /// Draws the page again; `false` once the page is gone.
    fn notify(&self, cx: &mut App) -> bool;
    /// Opens the New form.
    fn open_form(&self, window: &mut Window, cx: &mut App);
    /// Opens Workspace `workspace`'s Add form.
    fn open_add_runtime(&self, workspace: &WorkspaceId, window: &mut Window, cx: &mut App);
    /// The open form's `field` is refused, saying `text`.
    fn form_refused(&self, field: FormField, text: String, cx: &mut App);
    /// The open form's change failed, saying `text`.
    fn form_failed(&self, text: String, cx: &mut App);
    /// A removal failed, saying `text`.
    fn remove_failed(&self, text: String, cx: &mut App);
    /// An operation was refused or failed, saying `text`.
    fn operation_failed(&self, text: String, cx: &mut App);
    /// What the page disables things by.
    fn set_busy(&self, busy: Busy, cx: &mut App);
    /// The list's cards, and the open Workspace's name.
    fn set_list(&self, rows: Vec<WorkspaceRowVm>, open_name: String, cx: &mut App);
    /// The open shell's appearance, which the page's parts that paint as
    /// Settings does read their colors from. None by default.
    fn set_appearance(&self, _appearance: WeakEntity<AppearanceState>, _cx: &mut App) {}
    /// What loading the list said, above the rows.
    fn set_notice(&self, notice: Option<String>, cx: &mut App);
    /// Closes the open form unless its change is being saved.
    fn cancel_form(&self, cx: &mut App);
    /// Closes the open form.
    fn close_form(&self, cx: &mut App);
    /// Closes the open panel; whether steps set aside come back.
    fn close_panel(&self, cx: &mut App) -> bool;
    /// The New form's check, in `state`.
    fn show_form_check(&self, state: CheckState, cx: &mut App);
    /// The panel of the check of `target`, of the runtime shown as `name`
    /// and titled `title`, in `state`.
    fn show_check(
        &self,
        target: CheckTarget,
        name: String,
        title: String,
        state: CheckState,
        cx: &mut App,
    );
    /// The steps' panel, as `vm` says.
    fn show_steps(&self, vm: StepsVm, cx: &mut App);
    /// Asks the question of a run of `kind` on runtime `runtime` of
    /// Workspace `workspace`, `context` what it says.
    fn ask_steps(
        &self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        context: QuestionContext,
        window: &mut Window,
        cx: &mut App,
    );
    /// Asks whether this computer's daemon is restarted: the title, `text`,
    /// `Cancel` (focused) and `Restart`, which says
    /// [`PageEvent::LocalRestartConfirmed`].
    fn ask_local_restart(
        &self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        text: String,
        window: &mut Window,
        cx: &mut App,
    );
    /// The log's panel, titled `title`, while it is read since `since`.
    fn show_log_reading(&self, title: String, since: Instant, from_steps: bool, cx: &mut App);
    /// The log's panel, titled `title`, with what was read.
    fn show_log(&self, title: String, log: Result<DaemonLog, String>, cx: &mut App);
    /// Lets go of the log's panel and its lines; `ended` when its read ended.
    fn forget_log(&self, ended: bool, cx: &mut App);
}

/// The start page as the root holds it: what it asks of the page.
#[derive(Clone)]
pub struct StartPageHandle(Rc<dyn StartPageView>);

impl StartPageHandle {
    pub fn new(page: Rc<dyn StartPageView>) -> Self {
        Self(page)
    }

    /// Hands the page to `f`.
    pub fn update<R>(&self, cx: &mut App, f: impl FnOnce(&dyn StartPageView, &mut App) -> R) -> R {
        f(&*self.0, cx)
    }

    /// Whether the page holds the focus.
    pub fn contains_focused(&self, window: &Window, cx: &App) -> bool {
        self.0
            .focus_handle(cx)
            .is_some_and(|focus| focus.contains_focused(window, cx))
    }
}

/// The start page the app gives the root: its view, which the root draws
/// and keeps, what the root asks of it, and the root's subscription to
/// what it says (`AppRoot::on_page_event`).
pub struct StartPage {
    pub view: AnyView,
    pub page: StartPageHandle,
    pub events: Subscription,
}

/// Makes the root's start page, once, as the root is made.
pub type MakeStartPage = fn(&mut Window, &mut Context<AppRoot>) -> StartPage;

/// Makes the Workspace card of the shell of Workspace `workspace` at its
/// runtime `shown`, which the root gives that shell.
pub type MakeWorkspaceCard =
    fn(WeakEntity<AppRoot>, ShellServices, Workspace, RuntimeId, &mut App) -> AnyView;
