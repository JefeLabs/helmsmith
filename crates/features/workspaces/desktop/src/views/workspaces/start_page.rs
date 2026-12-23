//! The Workspaces page as the root's start page: its keys, the page the
//! app gives the root, what the root asks of it, and the card the root
//! gives each shell.

use std::ops::Deref;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{
    AnyView, App, AppContext as _, Context, FocusHandle, Focusable as _, KeyBinding, WeakEntity,
    Window,
};
use helmsmith_runtime_ssh::{DaemonLog, InstallKind};

use super::{CloseForm, WorkspaceCard, WorkspacesPage, FORM_KEY_CONTEXT, KEY_CONTEXT};
use crate::app_root::start_page::{Busy, PageEvent, StartPage, StartPageHandle, StartPageView};
use crate::app_root::{AppRoot, CloseWorkspaces};
use crate::check_vm::{CheckState, CheckTarget};
use crate::install_vm::{QuestionContext, StepsVm};
use crate::shell_state::{AppearanceState, ShellServices};
use crate::workspace_vm::{FormField, WorkspaceRowVm};
use crate::workspaces::{RuntimeId, Workspace, WorkspaceId};

/// escape: CloseWorkspaces (the page's context); escape in the page's New
/// form is CloseForm, in the form's context: it is deeper than the page's,
/// so its binding comes first, and the form's text box, which handles
/// Escape and passes it on, closes the form, not the page.
///
/// The app calls it right after the root's own
/// ([`crate::app_root::init`]).
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseWorkspaces, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CloseForm, Some(FORM_KEY_CONTEXT)),
    ]);
}

/// The root's start page: the Workspaces page, made once, whose events the
/// root hears (`AppRoot::on_page_event`) after the page's own update.
pub fn start_page(window: &mut Window, cx: &mut Context<AppRoot>) -> StartPage {
    let page = cx.new(|cx| WorkspacesPage::new(window, cx));
    let events = cx.subscribe_in(&page, window, |root, _, event: &PageEvent, window, cx| {
        root.on_page_event(event, window, cx)
    });
    StartPage {
        view: page.clone().into(),
        page: StartPageHandle::new(Rc::new(PageHandle(page.downgrade()))),
        events,
    }
}

/// The Workspace card of a shell of Workspace `workspace` at its runtime
/// `shown`.
pub fn workspace_card(
    root: WeakEntity<AppRoot>,
    services: ShellServices,
    workspace: Workspace,
    shown: RuntimeId,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| WorkspaceCard::new(root, services, workspace, shown, cx))
        .into()
}

/// The page as the root asks it: a weak handle, the root holding the view.
/// The feature's own type, so that the shell's trait is implemented on a
/// type of the crate that implements it.
struct PageHandle(WeakEntity<WorkspacesPage>);

impl Deref for PageHandle {
    type Target = WeakEntity<WorkspacesPage>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl StartPageView for PageHandle {
    fn set_appearance(&self, appearance: WeakEntity<AppearanceState>, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.set_appearance(appearance, cx));
    }

    fn focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        self.upgrade().map(|page| page.focus_handle(cx))
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.focus(window, cx));
    }

    fn notify(&self, cx: &mut App) -> bool {
        self.update(cx, |_, cx| cx.notify()).is_ok()
    }

    fn open_form(&self, window: &mut Window, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.open_form(window, cx));
    }

    fn open_add_runtime(&self, workspace: &WorkspaceId, window: &mut Window, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.open_add_runtime(workspace, window, cx));
    }

    fn form_refused(&self, field: FormField, text: String, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.form_refused(field, text, cx));
    }

    fn form_failed(&self, text: String, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.form_failed(text, cx));
    }

    fn remove_failed(&self, text: String, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.remove_failed(text, cx));
    }

    fn operation_failed(&self, text: String, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.operation_failed(text, cx));
    }

    fn set_busy(&self, busy: Busy, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.set_busy(busy, cx));
    }

    fn set_list(&self, rows: Vec<WorkspaceRowVm>, open_name: String, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.set_list(rows, open_name, cx));
    }

    fn set_notice(&self, notice: Option<String>, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.set_notice(notice, cx));
    }

    fn cancel_form(&self, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.cancel_form(cx));
    }

    fn close_form(&self, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.close_form(cx));
    }

    fn close_panel(&self, cx: &mut App) -> bool {
        self.update(cx, |page, cx| page.close_panel(cx))
            .unwrap_or(false)
    }

    fn show_form_check(&self, state: CheckState, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.show_form_check(state, cx));
    }

    fn show_check(
        &self,
        target: CheckTarget,
        name: String,
        title: String,
        state: CheckState,
        cx: &mut App,
    ) {
        let _ = self.update(cx, |page, cx| {
            page.show_check(target, name, title, state, cx)
        });
    }

    fn show_steps(&self, vm: StepsVm, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.show_steps(vm, cx));
    }

    fn ask_steps(
        &self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        context: QuestionContext,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.update(cx, |page, cx| {
            page.ask_steps(workspace, runtime, kind, context, window, cx)
        });
    }

    fn ask_local_restart(
        &self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        text: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.update(cx, |page, cx| {
            page.ask_local_restart(workspace, runtime, text, window, cx)
        });
    }

    fn show_log_reading(&self, title: String, since: Instant, from_steps: bool, cx: &mut App) {
        let _ = self.update(cx, |page, cx| {
            page.show_log_reading(title, since, from_steps, cx)
        });
    }

    fn show_log(&self, title: String, log: Result<DaemonLog, String>, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.show_log(title, log, cx));
    }

    fn forget_log(&self, ended: bool, cx: &mut App) {
        let _ = self.update(cx, |page, cx| page.forget_log(ended, cx));
    }
}
