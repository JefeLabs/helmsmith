//! Import, Export and Open pull request, in the Flows view's More.
//!
//! - **Import** reads one file off the UI thread and keeps a draft of each flow in it, never
//!   over a draft kept already, and shows the first.
//! - **Export** writes the flow shown, as it is on screen, as `{id}.flow.json`.
//! - **Open pull request** asks the daemon. A public repository is asked about once, in the
//!   daemon's words, and the answer's address is opened only by the person's click.
//!
//! The system's file dialogs are given by the app's `main` alone ([`FlowFileDialogs`]); a
//! shell given none opens no dialog. No log line holds a path, a flow or a daemon's sentence.

use std::path::PathBuf;
use std::rc::Rc;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::h_flex;
use gpui_kit::component::label::Label;
use gpui_kit::{
    div, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    Styled as _, TestSupportExt as _, Window,
};
use helmsmith_desktop::shell_state::Given;
use helmsmith_flows_model::files::{export_bytes, read_import, MAX_IMPORT_BYTES, TOO_LARGE};
use helmsmith_flows_model::keep::Draft;

use super::flow_panel::FlowPanel;
use crate::link::{CommandSource as _, FlowCommandsOf as _};

/// Element ids.
pub const FLOW_IMPORT_ID: &str = "flow-import";
pub const FLOW_EXPORT_ID: &str = "flow-export";
pub const FLOW_PULL_REQUEST_ID: &str = "flow-pull-request";
pub const FLOW_QUESTION_ID: &str = "flow-question";
pub const FLOW_QUESTION_OK_ID: &str = "flow-question-ok";
pub const FLOW_QUESTION_CANCEL_ID: &str = "flow-question-cancel";
pub const FLOW_OPEN_LINK_ID: &str = "flow-open-link";

/// Texts.
pub const PULL_REQUEST_OPENED: &str = "Pull request opened.";
pub const OPEN_ON_GITHUB: &str = "Open on GitHub";
pub const UNSAVED_FIRST: &str = "Save the flow first.";
pub const EXPORT_FAILED: &str = "Could not export the flow.";
pub const NOT_ON_BRANCH: &str = "The flow is not on its own branch.";
/// The daemon's code for a pull request of a public repository not yet confirmed.
pub const PUBLIC_NOT_ACKNOWLEDGED: &str = "public_not_acknowledged";

/// What the person is asked before a deletion's pull request pushes `branch`.
pub fn push_sentence(branch: &str) -> String {
    format!("This pushes branch {branch} and opens a pull request.")
}

/// The line of a flow left out of an import because a draft of it is kept here.
pub fn kept_line(id: &str) -> String {
    format!("{id} has unsaved edits here, so the file's version was left out.")
}

/// A dialog's answer: the path chosen, none when it was cancelled, or why it failed.
pub type PathAnswer = LocalBoxFuture<'static, Result<Option<PathBuf>, String>>;

/// The open dialog, for one file.
pub type OpenDialog = Rc<dyn Fn(&mut App) -> PathAnswer>;
/// The save dialog, offering a file's name.
pub type SaveDialog = Rc<dyn Fn(&str, &mut App) -> PathAnswer>;

/// The system's file dialogs, given by the app's `main` alone: without them Import and Export
/// do nothing.
#[derive(Clone)]
pub struct FlowFileDialogs {
    pub open: OpenDialog,
    pub save: SaveDialog,
}

/// Gives a shell the system's file dialogs. Named by the app's `main` alone.
pub fn with_platform(given: &mut Given) {
    let open: OpenDialog = Rc::new(|cx: &mut App| {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        async move {
            match picked.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Ok(None),
            }
        }
        .boxed_local()
    });
    let save: SaveDialog = Rc::new(|name: &str, cx: &mut App| {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let picked = cx.prompt_for_new_path(&home, Some(name));
        async move {
            match picked.await {
                Ok(Ok(path)) => Ok(path),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Ok(None),
            }
        }
        .boxed_local()
    });
    given.set(FlowFileDialogs { open, save });
}

/// The pull request's question or answer shown in the view.
#[derive(Clone)]
pub(crate) enum PullRequest {
    /// Asked first: flow `id`'s pull request pushes `branch`.
    Confirm { id: String, branch: String },
    /// The daemon's public question about flow `id`.
    Question { id: String, text: String },
    /// Opened, at `url`.
    Opened { url: String },
}

impl FlowPanel {
    fn dialogs(&self, cx: &App) -> Option<FlowFileDialogs> {
        self.services()
            .connection
            .read(cx)
            .given()
            .get::<FlowFileDialogs>()
            .cloned()
    }

    /// Import: one file chosen, read off the UI thread, each flow kept as a draft never saved
    /// unless one is kept here already; the first is shown.
    pub(crate) fn import(&mut self, cx: &mut Context<Self>) {
        self.picker_mut().more_open = false;
        let Some(dialogs) = self.dialogs(cx) else {
            return;
        };
        let chosen = (dialogs.open)(cx);
        let task = cx.spawn(async move |this, cx| {
            let path = match chosen.await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(_) => {
                    tracing::debug!("the open dialog failed");
                    return;
                }
            };
            let read = cx
                .background_executor()
                .spawn(async move { read_file(&path) })
                .await;
            let _ = this.update(cx, |this, cx| this.imported(read, cx));
        });
        self.picker_mut().track(task);
        cx.notify();
    }

    fn imported(&mut self, read: Result<Vec<u8>, String>, cx: &mut Context<Self>) {
        let imported = read.and_then(|bytes| read_import(&bytes));
        let imported = match imported {
            Ok(imported) => imported,
            Err(sentence) => {
                self.picker_mut().notice = Some(sentence);
                cx.notify();
                return;
            }
        };
        let mut lines = imported.lines();
        let now = self.now_utc(cx);
        let flows = self.flows_state().clone();
        let mut first = None;
        for (id, flow) in imported.flows {
            let kept = flows
                .read(cx)
                .kept()
                .is_some_and(|kept| kept.drafts.contains_key(&id));
            if kept {
                lines.push(kept_line(&id));
                continue;
            }
            flows.update(cx, |flows, cx| {
                flows.keep_draft(&id, Some(Draft::new(None, flow, now)), cx);
            });
            first.get_or_insert(id);
        }
        tracing::debug!(lines = lines.len(), "a flow file was imported");
        self.picker_mut().notice = (!lines.is_empty()).then(|| lines.join(" "));
        if let Some(id) = first {
            if self.shown_id() == Some(id.as_str()) {
                // The flow shown has a new draft: it is shown anew, which reads the draft.
                self.reshow(id, cx);
            } else {
                self.show_other(id, cx);
            }
        }
        cx.notify();
    }

    /// Export: the flow shown, as it is on screen, written where the person chooses.
    pub(crate) fn export(&mut self, cx: &mut Context<Self>) {
        self.picker_mut().more_open = false;
        let (Some(dialogs), Some(id)) = (self.dialogs(cx), self.shown_id().map(str::to_owned))
        else {
            return;
        };
        let Some(copy) = self.flow_on_screen(&id, cx) else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            let Some((flow, _)) = copy.await else {
                return;
            };
            let name = format!("{id}.flow.json");
            let Ok(chosen) = this.update(cx, |_, cx| (dialogs.save)(&name, cx)) else {
                return;
            };
            let written = match chosen.await {
                Ok(Some(path)) => {
                    let bytes = export_bytes(&flow);
                    cx.background_executor()
                        .spawn(async move { std::fs::write(path, bytes).is_ok() })
                        .await
                }
                Ok(None) => return,
                Err(_) => false,
            };
            if !written {
                tracing::warn!("an exported flow could not be written");
                let _ = this.update(cx, |this, cx| {
                    this.picker_mut().notice = Some(EXPORT_FAILED.to_owned());
                    cx.notify();
                });
            }
        });
        self.picker_mut().track(task);
    }

    /// Open pull request of flow `id`: a public repository is asked about first.
    pub(crate) fn open_pull_request(&mut self, id: String, _: &mut Window, cx: &mut Context<Self>) {
        self.ask_pull_request(id, false, cx);
    }

    pub(crate) fn ask_pull_request(
        &mut self,
        id: String,
        acknowledged: bool,
        cx: &mut Context<Self>,
    ) {
        self.picker_mut().more_open = false;
        self.picker_mut().notice = None;
        self.set_pull_request(None);
        let answer = self
            .services()
            .connection
            .read(cx)
            .flow_commands()
            .map(|commands| commands.open_flow_pull_request(&id, acknowledged));
        let Some(answer) = answer else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(answer) => {
                        this.set_pull_request(Some(PullRequest::Opened { url: answer.url }))
                    }
                    Err(e) => {
                        tracing::debug!(failure = %e.logged(), "a flow's pull request was refused");
                        let refusal = super::flow_panel::refusal_of(&e);
                        if refusal.is(PUBLIC_NOT_ACKNOWLEDGED) {
                            this.set_pull_request(Some(PullRequest::Question {
                                id,
                                text: refusal.message,
                            }));
                        } else {
                            this.picker_mut().notice = Some(super::flow_picker::notice_of(&e));
                        }
                    }
                }
                cx.notify();
            });
        });
        self.picker_mut().track(task);
        cx.notify();
    }

    /// Asks first whether `branch` may be pushed for flow `id`'s pull request: nothing is pushed
    /// until the person confirms.
    pub(crate) fn confirm_pull_request(
        &mut self,
        id: String,
        branch: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker_mut().notice = None;
        self.set_pull_request(Some(PullRequest::Confirm { id, branch }));
        cx.notify();
    }

    /// Opens the pull request's address, through the filter of external links.
    fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Some(target) = helmsmith_center_host::external_target(url) {
            cx.open_url(target.as_str());
        }
    }
}

/// The file's bytes, read up to one byte past the limit whatever its kind (a pipe or a file
/// that grows has no size to trust): more than the limit is refused.
fn read_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let not_a_flow = || helmsmith_flows_model::files::NOT_A_FLOW.to_owned();
    let file = std::fs::File::open(path).map_err(|_| not_a_flow())?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| not_a_flow())?;
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err(TOO_LARGE.to_owned());
    }
    Ok(bytes)
}

/// Whether Import may run, Export has a flow, and the pull request may be opened, and why
/// the last is off: (import, export, pull request, its reason).
pub(crate) fn more_state(panel: &FlowPanel, cx: &App) -> (bool, bool, bool, &'static str) {
    let flows = panel.flows_state().read(cx);
    let ready = super::flow_picker::ready(flows);
    let unsaved = panel.shown_vm(cx).is_some_and(|vm| vm.unsaved);
    let shown = panel.shown_id().map(str::to_owned);
    let on_branch = shown.as_deref().is_some_and(|id| {
        flows.list().is_some_and(|list| {
            list.flows.iter().any(|flow| {
                flow.id == id && flow.place == helmsmith_protocol::flow::FlowPlace::Branch
            })
        })
    });
    let why = if unsaved {
        UNSAVED_FIRST
    } else {
        NOT_ON_BRANCH
    };
    (ready, shown.is_some(), on_branch && !unsaved, why)
}

/// The pull request's question, or its answer with the link.
pub(crate) fn pull_request_view(
    panel: &FlowPanel,
    cx: &mut Context<FlowPanel>,
) -> Option<impl IntoElement> {
    let state = panel.pull_request()?.clone();
    // Confirming the push asks the daemon as a first ask; the public question's answer says
    // the person acknowledged it.
    let (id, text, ok, acknowledged) = match state {
        PullRequest::Confirm { id, branch } => {
            (id, push_sentence(&branch), "Open pull request", false)
        }
        PullRequest::Question { id, text } => (id, text, "Open the pull request", true),
        PullRequest::Opened { url } => return Some(opened_view(url, cx).into_any_element()),
    };
    Some(
        h_flex()
            .id(FLOW_QUESTION_ID)
            .test_support()
            .px_3()
            .py_2()
            .gap_2()
            .child(div().flex_1().min_w_0().child(Label::new(text)))
            .child(
                Button::new(FLOW_QUESTION_CANCEL_ID)
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_pull_request(None);
                        cx.notify();
                    })),
            )
            .child(
                Button::new(FLOW_QUESTION_OK_ID)
                    .label(ok)
                    .primary()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_pull_request(id.clone(), acknowledged, cx);
                    })),
            )
            .into_any_element(),
    )
}

/// The pull request opened, with its link.
fn opened_view(url: String, cx: &mut Context<FlowPanel>) -> impl IntoElement {
    h_flex()
        .id(FLOW_QUESTION_ID)
        .test_support()
        .px_3()
        .py_2()
        .gap_2()
        .child(div().flex_1().child(Label::new(PULL_REQUEST_OPENED)))
        .child(
            Button::new(FLOW_OPEN_LINK_ID)
                .label(OPEN_ON_GITHUB)
                .on_click(cx.listener(move |this, _, _, cx| this.open_link(&url, cx))),
        )
}
