//! Repository, agent, and message endpoints.

use std::path::Path;

use helmsmith_protocol::agent::{
    AddRepoRequest, AddSourceControl, Agent, AgentPatch, AgentProgram, ChatMessage,
    CloseAgentRequest, CreateAgentRequest, DeliverAnswer, Repo, RepoMatch, SendMessageRequest,
    SetSourceControlRequest, SwitchSourceControl, TurnMode,
};
use helmsmith_protocol::agent_files::{AgentChanges, FileDiff, FileText, FolderListing};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::{SandboxRecord, SandboxRecordRow};

use super::chat::{keep_last, MAX_TAIL_PAGES, TAIL_PAGE};
use super::{Client, MAX_ANSWER_BYTES, MAX_MESSAGE_PAGES, MESSAGE_PAGE};
use crate::error::ClientError;

impl Client {
    /// Adds the folder at `path` as a repository, with the source control
    /// `choice` says: none, the git repository it is in, or a new one.
    pub async fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> Result<Repo, ClientError> {
        let body = AddRepoRequest {
            path: path.to_path_buf(),
            source_control: Some(choice),
            clone_from: None,
        };
        self.fetch_mutation(self.http.post(self.url("/v1/repos")).json(&body))
            .await
    }

    /// Clones the repository at `clone_from` (an https address) into the folder at
    /// `path`, and adds it as a git repository. A long operation: a clone can take minutes.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`invalid_clone_source`, `clone_not_https`, `clone_in_progress`,
    /// `clone_hooks_would_run`, `clone_refused`, `clone_failed`, and the add's own codes),
    /// or the transport's.
    pub async fn clone_repo(&self, path: &Path, clone_from: &str) -> Result<Repo, ClientError> {
        let body = AddRepoRequest {
            path: path.to_path_buf(),
            source_control: Some(AddSourceControl::Clone),
            clone_from: Some(clone_from.to_owned()),
        };
        self.fetch_long_op(self.http.post(self.url("/v1/repos")).json(&body))
            .await
    }

    /// Turns source control on (git) or off for repository `id`; answered
    /// with the repository as it then is.
    pub async fn set_source_control(&self, id: RepoId, on: bool) -> Result<Repo, ClientError> {
        let body = SetSourceControlRequest {
            source_control: if on {
                SwitchSourceControl::Git
            } else {
                SwitchSourceControl::None
            },
        };
        self.fetch_mutation(
            self.http
                .patch(self.url(&format!("/v1/repos/{id}")))
                .json(&body),
        )
        .await
    }

    pub async fn list_repos(&self) -> Result<Vec<Repo>, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/repos"))).await
    }

    /// Which source repository has the `origin` the identity `repository`
    /// (`<host>/<owner>/<name>`) names, and whether it has the local branch
    /// `branch`.
    pub async fn repo_match(
        &self,
        repository: &str,
        branch: &str,
    ) -> Result<RepoMatch, ClientError> {
        let mut url = self.parse_url("/v1/repos/match")?;
        url.query_pairs_mut()
            .append_pair("repository", repository)
            .append_pair("branch", branch);
        self.fetch_read(self.http.get(url)).await
    }

    pub async fn create_agent(&self, repo_id: RepoId) -> Result<Agent, ClientError> {
        self.create_agent_with(&CreateAgentRequest {
            repo_id,
            base: None,
            program: None,
            isolation: None,
            sandbox: None,
        })
        .await
    }

    /// An idle agent on a new branch cut from the local branch `base` of
    /// repository `repo_id`.
    pub async fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> Result<Agent, ClientError> {
        self.create_agent_with(&CreateAgentRequest {
            repo_id,
            base: Some(base.to_owned()),
            program: None,
            isolation: None,
            sandbox: None,
        })
        .await
    }

    /// An idle agent that runs as `program`, as [`Self::create_agent`] makes one.
    pub async fn create_agent_with_program(
        &self,
        repo_id: RepoId,
        program: AgentProgram,
    ) -> Result<Agent, ClientError> {
        self.create_agent_with(&CreateAgentRequest {
            repo_id,
            base: None,
            program: Some(program),
            isolation: None,
            sandbox: None,
        })
        .await
    }

    /// Creates an agent from a full [`CreateAgentRequest`] (supporting both `base` and `program`).
    /// Read as a long operation: a container agent's clone may take longer than a mutation.
    pub async fn create_agent_with(&self, req: &CreateAgentRequest) -> Result<Agent, ClientError> {
        self.fetch_long_op(self.http.post(self.url("/v1/agents")).json(req))
            .await
    }

    pub async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, ClientError> {
        let url = self.url(&format!("/v1/agents?include_closed={include_closed}"));
        self.fetch_read(self.http.get(url)).await
    }

    pub async fn get_agent(&self, id: AgentId) -> Result<Agent, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}"));
        self.fetch_read(self.http.get(url)).await
    }

    /// Sets the agent's own model and thinking level: `PATCH /v1/agents/{id}`
    /// with `patch`, whose member left out is kept and whose `null` returns
    /// it to the runtime's. Answered with the agent as it then is; its next
    /// turn uses the choice.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`ClientError::Api`: 404 `agent_not_found`, 409
    /// `agent_closed`, 400 `invalid_model`, 400 `effort_unsupported`), or the
    /// transport's.
    pub async fn patch_agent(&self, id: AgentId, patch: &AgentPatch) -> Result<Agent, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}"));
        self.fetch_mutation(self.http.patch(url).json(patch)).await
    }

    pub async fn close_agent(&self, id: AgentId) -> Result<(), ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/close"));
        self.send_mutation(self.http.post(url)).await
    }

    /// Closes an agent, discarding a container agent's work that was not
    /// delivered: `POST /v1/agents/{id}/close` with `discard_undelivered`.
    ///
    /// # Errors
    ///
    /// The daemon's refusal, or the transport's.
    pub async fn close_agent_discarding(&self, id: AgentId) -> Result<(), ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/close"));
        let body = CloseAgentRequest {
            discard_undelivered: true,
        };
        self.send_mutation(self.http.post(url).json(&body)).await
    }

    /// Pushes a container agent's branch: `POST /v1/agents/{id}/deliver`. Read as a long
    /// operation: a push may take longer than a mutation.
    ///
    /// # Errors
    ///
    /// The daemon's refusal, or the transport's.
    pub async fn deliver_agent(&self, id: AgentId) -> Result<DeliverAnswer, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/deliver"));
        self.fetch_long_op(self.http.post(url)).await
    }

    /// The agent's sandbox records, newest first: at most `limit` (the daemon's most is 100),
    /// older than the record `before` when given.
    ///
    /// # Errors
    ///
    /// `ClientError::Api` 404 `agent_not_found` for an agent the daemon does not know, or 400
    /// `bad_request` for a `before` below 1; any transport error.
    pub async fn sandbox_records(
        &self,
        id: AgentId,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<Vec<SandboxRecordRow>, ClientError> {
        let query: Vec<String> = [
            before.map(|before| format!("before={before}")),
            limit.map(|limit| format!("limit={limit}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut path = format!("/v1/agents/{id}/sandbox-records");
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query.join("&"));
        }
        self.fetch_read(self.http.get(self.url(&path))).await
    }

    /// One of the agent's sandbox records, with its entries.
    ///
    /// # Errors
    ///
    /// `ClientError::Api` 404 `agent_not_found` for an agent the daemon does not know, 404
    /// `not_found` for a record the agent does not have, or 400 `bad_request` for a `record`
    /// below 1; any transport error.
    pub async fn sandbox_record(
        &self,
        id: AgentId,
        record: i64,
    ) -> Result<SandboxRecord, ClientError> {
        let path = format!("/v1/agents/{id}/sandbox-records/{record}");
        self.fetch_read(self.http.get(self.url(&path))).await
    }

    /// One folder of the agent's folder: `path` is relative to it, separated by `/`; empty
    /// for the folder itself.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`agent_not_found`, `agent_closed`, `agent_files_unavailable`,
    /// `agent_files_conditional_settings`, `invalid_path`, `agent_files_timeout`), or the
    /// transport's.
    pub async fn agent_files(&self, id: AgentId, path: &str) -> Result<FolderListing, ClientError> {
        let params: &[(&str, &str)] = if path.is_empty() {
            &[]
        } else {
            &[("path", path)]
        };
        let url = self.segments_url(&format!("/v1/agents/{id}/files"), &[], params)?;
        self.fetch_read(self.http.get(url)).await
    }

    /// One file of the agent's folder, `path` from it: its text, each value of the agent's
    /// environment masked and cut at 1 MiB, or a binary file's size.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`agent_not_found`, `agent_closed`, `agent_files_unavailable`,
    /// `invalid_path`, `agent_files_timeout`, and the refusals of a turn's start:
    /// `agent_env_unresolved`, `program_held`), or the transport's.
    pub async fn agent_file(&self, id: AgentId, path: &str) -> Result<FileText, ClientError> {
        let url = self.segments_url(&format!("/v1/agents/{id}/file"), &[], &[("path", path)])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// Both sides of one changed file of the agent's working copy `copy`: `path` from the
    /// copy's folder, `from` a renamed file's path before. Each side masked and cut as
    /// [`Client::agent_file`]'s text, or a binary file's size, or absent.
    ///
    /// # Errors
    ///
    /// As [`Client::agent_file`]; `invalid_path` also for a copy that is not one of the
    /// agent's, or has no source control.
    pub async fn agent_diff(
        &self,
        id: AgentId,
        copy: &str,
        path: &str,
        from: Option<&str>,
    ) -> Result<FileDiff, ClientError> {
        let mut params = vec![("copy", copy), ("path", path)];
        params.extend(from.map(|from| ("from", from)));
        let url = self.segments_url(&format!("/v1/agents/{id}/diff"), &[], &params)?;
        self.fetch_read(self.http.get(url)).await
    }

    /// What each of the agent's working copies changes since it left its base: committed,
    /// uncommitted and untracked files, a copy in the order of the agent's `working_copies`.
    /// For a repository added without source control, `git` is false and nothing is listed.
    /// One copy's trouble is that copy's `state` alone (`timed_out`, `gone` or `unreadable`,
    /// with no files, and a `note` when the person can act on it), and the others are still
    /// answered.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`agent_not_found`, `agent_closed`, `agent_files_unavailable`,
    /// `git_not_installed`, and `git_error` for a fault of the daemon or the machine), or the
    /// transport's.
    pub async fn agent_changes(&self, id: AgentId) -> Result<AgentChanges, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/changes"));
        self.fetch_read(self.http.get(url)).await
    }

    /// Queues `text` for the agent and returns the stored user message; the
    /// turn runs in the daemon and reports through [`Client::events`].
    pub async fn send_message(&self, id: AgentId, text: &str) -> Result<ChatMessage, ClientError> {
        self.post_message(id, text, None).await
    }

    /// As [`Client::send_message`], its turn to run in `mode`; the stored
    /// user message carries it.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`ClientError::Api`, e.g. 409 `turn_in_progress`,
    /// 400 `mode_unsupported`, 409 `mode_unavailable`), or no connection.
    pub async fn send_message_as(
        &self,
        id: AgentId,
        text: &str,
        mode: TurnMode,
    ) -> Result<ChatMessage, ClientError> {
        self.post_message(id, text, Some(mode)).await
    }

    /// Posts `text` to the agent's messages, with `mode` when one is given
    /// (none: the body has no `mode`, so the daemon runs Agent).
    async fn post_message(
        &self,
        id: AgentId,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/messages"));
        let body = SendMessageRequest {
            text: text.to_owned(),
            mode,
        };
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    /// One page of messages for `id` with `seq > after_seq`, up to `limit` items.
    pub async fn messages_page(
        &self,
        id: AgentId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        let url = self.url(&format!(
            "/v1/agents/{id}/messages?after={after_seq}&limit={limit}"
        ));
        self.fetch_read(self.http.get(url)).await
    }

    /// The last `keep` messages of the agent, oldest first: every page is read, only the tail is kept.
    ///
    /// # Errors
    ///
    /// A failed page read; more than `MAX_TAIL_PAGES` pages.
    pub async fn last_messages(
        &self,
        id: AgentId,
        keep: usize,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        keep_last(
            |after| self.messages_page(id, after, TAIL_PAGE as u32),
            TAIL_PAGE,
            keep,
            MAX_TAIL_PAGES,
        )
        .await
    }

    /// Every message of the agent with `seq > after_seq`, oldest first,
    /// fetched page by page up to [`MAX_MESSAGE_PAGES`] pages and cumulative
    /// [`MAX_ANSWER_BYTES`].
    pub async fn messages(
        &self,
        id: AgentId,
        after_seq: u64,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        let mut all = Vec::new();
        let mut after = after_seq;
        let mut total_bytes = 0usize;
        for page_index in 0..MAX_MESSAGE_PAGES {
            let url = self.url(&format!(
                "/v1/agents/{id}/messages?after={after}&limit={MESSAGE_PAGE}"
            ));
            let (page, bytes): (Vec<ChatMessage>, usize) = self
                .fetch_raw_with_timeout(self.http.get(url), self.timeouts.read)
                .await?;
            total_bytes = total_bytes.saturating_add(bytes);
            if total_bytes > MAX_ANSWER_BYTES {
                return Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_ANSWER_BYTES,
                });
            }
            let full = page.len() == MESSAGE_PAGE;
            let last_seq = page.last().map_or(after, |m| m.seq);
            all.extend(page);
            if !full || last_seq <= after {
                return Ok(all);
            }
            if page_index + 1 == MAX_MESSAGE_PAGES {
                return Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_ANSWER_BYTES,
                });
            }
            after = last_seq;
        }
        Ok(all)
    }
}
