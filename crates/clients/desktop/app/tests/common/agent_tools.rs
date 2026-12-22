//! [`FakeAgentTools`], which stands in for the link's reads of an agent's folder: it records
//! each call and answers it when the test says so. Every value is made up.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::link::{AgentToolCommands, LinkError};
use helmsmith_protocol::agent_files::{
    AgentChanges, CopyChanges, CopyState, DiffSide, DocumentRef, FileDiff, FileText, FolderListing,
};
use helmsmith_protocol::ids::{AgentId, RepoId};

use super::hosts::Replies;

/// One read, as a panel sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolCall {
    /// One folder of the agent's folder, by its path (`""` for the agent's folder).
    Files(AgentId, String),
    Changes(AgentId),
    /// One file of the agent's folder, by its path.
    File(AgentId, String),
    /// One changed file of a working copy.
    Diff(AgentId, DocumentRef),
}

/// Reads of an agent's folder for tests: each call recorded, and answered with the next
/// answer queued for it (its agent, and for a folder its path). With none queued, a call is
/// answered at once with an empty folder or one working copy read with no changes, unless the
/// fake holds that kind of call: then it waits until the test releases it (or for ever).
#[derive(Default)]
pub struct FakeAgentTools {
    calls: RefCell<Vec<ToolCall>>,
    files: RefCell<HashMap<(AgentId, String), Replies<FolderListing>>>,
    changes: RefCell<HashMap<AgentId, Replies<AgentChanges>>>,
    holding_files: Cell<bool>,
    holding_changes: Cell<bool>,
    file: RefCell<HashMap<(AgentId, String), Replies<FileText>>>,
    diff: RefCell<HashMap<(AgentId, DocumentRef), Replies<FileDiff>>>,
    holding_documents: Cell<bool>,
}

impl FakeAgentTools {
    /// The daemon's refusal with this status, code and message (as `FakeHosts::api_error`).
    pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }

    /// The calls made so far, in order.
    pub fn calls(&self) -> Vec<ToolCall> {
        self.calls.borrow().clone()
    }

    /// The answer of the next read of `agent`'s folder at `path`.
    pub fn answer_files(
        &self,
        agent: AgentId,
        path: &str,
        answer: Result<FolderListing, LinkError>,
    ) {
        let mut files = self.files.borrow_mut();
        let replies = files.entry((agent, path.to_owned())).or_default();
        replies.queued.borrow_mut().push_back(answer);
    }

    /// From now on a folder read with no answer queued waits for
    /// [`release_files`](Self::release_files).
    pub fn hold_files(&self) {
        self.holding_files.set(true);
    }

    /// Answers the oldest held read of `agent`'s folder at `path`; one given up meanwhile
    /// takes nothing.
    pub fn release_files(
        &self,
        agent: AgentId,
        path: &str,
        answer: Result<FolderListing, LinkError>,
    ) {
        let files = self.files.borrow();
        let replies = files
            .get(&(agent, path.to_owned()))
            .unwrap_or_else(|| panic!("no read of that folder was made"));
        replies.release(answer);
    }

    /// The answer of the next changes read of `agent`.
    pub fn answer_changes(&self, agent: AgentId, answer: Result<AgentChanges, LinkError>) {
        let mut changes = self.changes.borrow_mut();
        changes
            .entry(agent)
            .or_default()
            .queued
            .borrow_mut()
            .push_back(answer);
    }

    /// From now on a changes read with no answer queued waits for
    /// [`release_changes`](Self::release_changes).
    pub fn hold_changes(&self) {
        self.holding_changes.set(true);
    }

    /// The answer of the next read of `agent`'s file at `path`.
    pub fn answer_file(&self, agent: AgentId, path: &str, answer: Result<FileText, LinkError>) {
        let mut file = self.file.borrow_mut();
        let replies = file.entry((agent, path.to_owned())).or_default();
        replies.queued.borrow_mut().push_back(answer);
    }

    /// The answer of the next read of `agent`'s diff `document`.
    pub fn answer_diff(
        &self,
        agent: AgentId,
        document: DocumentRef,
        answer: Result<FileDiff, LinkError>,
    ) {
        let mut diff = self.diff.borrow_mut();
        let replies = diff.entry((agent, document)).or_default();
        replies.queued.borrow_mut().push_back(answer);
    }

    /// From now on a file or diff read with no answer queued waits for
    /// [`release_file`](Self::release_file).
    pub fn hold_documents(&self) {
        self.holding_documents.set(true);
    }

    /// Answers the oldest held read of `agent`'s file at `path`.
    pub fn release_file(&self, agent: AgentId, path: &str, answer: Result<FileText, LinkError>) {
        let file = self.file.borrow();
        let replies = file
            .get(&(agent, path.to_owned()))
            .unwrap_or_else(|| panic!("no read of that file was made"));
        replies.release(answer);
    }

    /// Answers the oldest held changes read of `agent`; one given up meanwhile takes nothing.
    pub fn release_changes(&self, agent: AgentId, answer: Result<AgentChanges, LinkError>) {
        let changes = self.changes.borrow();
        let replies = changes
            .get(&agent)
            .unwrap_or_else(|| panic!("no changes read was made"));
        replies.release(answer);
    }
}

impl AgentToolCommands for FakeAgentTools {
    fn files(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>> {
        self.calls
            .borrow_mut()
            .push(ToolCall::Files(agent, path.clone()));
        let mut files = self.files.borrow_mut();
        let replies = files.entry((agent, path)).or_default();
        if self.holding_files.get() || !replies.queued.borrow().is_empty() {
            return replies.reply();
        }
        let empty = FolderListing {
            entries: Vec::new(),
            truncated: false,
        };
        async move { Ok(empty) }.boxed_local()
    }

    fn changes(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<AgentChanges, LinkError>> {
        self.calls.borrow_mut().push(ToolCall::Changes(agent));
        let mut changes = self.changes.borrow_mut();
        let replies = changes.entry(agent).or_default();
        if self.holding_changes.get() || !replies.queued.borrow().is_empty() {
            return replies.reply();
        }
        let empty = AgentChanges {
            copies: vec![CopyChanges {
                name: "repo".into(),
                repo_id: RepoId::new(),
                git: true,
                base: None,
                files: Vec::new(),
                truncated: false,
                state: CopyState::Read,
                note: None,
            }],
        };
        async move { Ok(empty) }.boxed_local()
    }

    fn file(
        &self,
        agent: AgentId,
        path: String,
    ) -> LocalBoxFuture<'static, Result<FileText, LinkError>> {
        self.calls
            .borrow_mut()
            .push(ToolCall::File(agent, path.clone()));
        let mut file = self.file.borrow_mut();
        let replies = file.entry((agent, path)).or_default();
        if self.holding_documents.get() || !replies.queued.borrow().is_empty() {
            return replies.reply();
        }
        let empty = FileText::Text {
            text: String::new(),
            truncated: false,
        };
        async move { Ok(empty) }.boxed_local()
    }

    fn diff(
        &self,
        agent: AgentId,
        document: DocumentRef,
    ) -> LocalBoxFuture<'static, Result<FileDiff, LinkError>> {
        self.calls
            .borrow_mut()
            .push(ToolCall::Diff(agent, document.clone()));
        let mut diff = self.diff.borrow_mut();
        let replies = diff.entry((agent, document)).or_default();
        if self.holding_documents.get() || !replies.queued.borrow().is_empty() {
            return replies.reply();
        }
        let empty = FileDiff {
            base: None,
            original: DiffSide::Absent,
            modified: DiffSide::Absent,
        };
        async move { Ok(empty) }.boxed_local()
    }
}
