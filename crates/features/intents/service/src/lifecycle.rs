use super::*;
use crate::rows::intents::IntentRows;
use helmsmith_agents_service::rows::agents::AgentRows;
use helmsmith_agents_service::rows::messages::MessageRows;
use helmsmith_isolation_service::sandbox::settings::unplaced_refusal;
use helmsmith_protocol::references::{check_references, Reference};
use helmsmith_protocol::skill_packs::{check_skills, RoleName, WorkRole};

impl IntentService {
    pub async fn get(&self, id: IntentId) -> Result<Intent, IntentError> {
        self.inner
            .store
            .get_intent(id)
            .await?
            .ok_or(IntentError::NotFound)
    }

    pub async fn list(&self, filter: IntentFilter) -> Result<Vec<Intent>, IntentError> {
        Ok(self.inner.store.list_intents(filter).await?)
    }

    pub async fn list_page(
        &self,
        filter: IntentFilter,
        after: Option<(DateTime<Utc>, IntentId)>,
        limit: u32,
    ) -> Result<Vec<Intent>, IntentError> {
        Ok(self
            .inner
            .store
            .list_intents_page(filter, after, limit)
            .await?)
    }

    pub async fn versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, IntentError> {
        self.get(id).await?;
        Ok(self.inner.store.list_versions(id).await?)
    }

    /// Creates a draft from a chat or text seed and starts polish pass 1.
    pub async fn create(&self, req: CreateIntentRequest) -> Result<Intent, IntentError> {
        self.create_with(req, CreateExtras::default()).await
    }

    /// [`Self::create`], with what the daemon's own callers (Submit) add to
    /// the new intent: its base branch and origin are stored with it, and
    /// its fixed items are in its content from the first version on. A
    /// fixed dependency on an intent that does not exist is `Invalid`; on
    /// one in another repository, `DependencyCrossRepo`.
    pub async fn create_with(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.create_now(req, extras).await })
            .await
    }

    /// Runs [`Self::create_with`] inline when the caller already executes inside
    /// a detached [`TaskScope`] task (avoiding a redundant spawn).
    ///
    /// # Errors
    ///
    /// As [`Self::create_with`].
    pub async fn create_inline(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        self.create_now(req, extras).await
    }

    /// Body of [`Self::create_with`], run detached from the caller.
    pub(super) async fn create_now(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        let store = &self.inner.store;
        let (repo_id, seed) = match req.seed {
            SeedInput::Chat {
                agent_id,
                from_seq,
                to_seq,
            } => {
                let agent = store
                    .get_agent(agent_id)
                    .await?
                    .ok_or(IntentError::AgentNotFound)?;
                let messages = load_messages(store, agent_id, from_seq, to_seq).await?;
                let text = seed_from_transcript(&messages, from_seq, to_seq, MAX_SEED_BYTES)
                    .map_err(|e| match e {
                        SeedError::Empty => {
                            IntentError::Invalid("no user or assistant messages in range".into())
                        }
                        SeedError::BadRange => {
                            IntentError::Invalid("from_seq is greater than to_seq".into())
                        }
                    })?;
                let source = SeedSource::Chat {
                    agent_id,
                    session_id: agent.harness_session_id.clone(),
                    from_seq,
                    to_seq,
                };
                (
                    req.repo_id.unwrap_or(agent.repo_id),
                    Seed {
                        source,
                        text,
                        kind: req.kind,
                    },
                )
            }
            SeedInput::Text(text) => {
                let repo_id = req.repo_id.ok_or_else(|| {
                    IntentError::Invalid("a repository is required for a text seed".into())
                })?;
                if text.trim().is_empty() {
                    return Err(IntentError::Invalid("seed text is empty".into()));
                }
                // A chat seed is cut to this size; typed text is refused instead.
                if text.len() > MAX_SEED_BYTES {
                    return Err(IntentError::Invalid(format!(
                        "seed text must be at most {MAX_SEED_BYTES} bytes"
                    )));
                }
                (
                    repo_id,
                    Seed {
                        source: SeedSource::Text,
                        text,
                        kind: req.kind,
                    },
                )
            }
        };
        error::named_repo(store, repo_id)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        let more_repo_ids = error::checked_more_repos(store, repo_id, &req.more_repo_ids).await?;
        let references = self.checked_references(req.references).await?;
        let CreateExtras {
            base_branch,
            origin,
            fixed_criteria,
            fixed_dependency,
            program,
            group_id,
            role,
            skills,
        } = extras;
        check_role_and_skills(role.as_ref(), &skills)?;
        let depends_on = match fixed_dependency {
            None => vec![],
            Some(target) => {
                let other = store.get_intent(target).await?.ok_or_else(|| {
                    IntentError::Invalid("the intent this one depends on does not exist".into())
                })?;
                if other.repo_id != repo_id {
                    return Err(IntentError::DependencyCrossRepo);
                }
                vec![fixed_item(other.content.title, Some(target))]
            }
        };

        let id = IntentId::new();
        let now = Utc::now();
        let content = Content {
            title: DEFAULT_TITLE.into(),
            kind: seed.kind.unwrap_or(IntentKind::Task),
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: fixed_criteria
                .into_iter()
                .map(|text| fixed_item(text, None))
                .collect(),
            stories: vec![],
            depends_on,
        };
        let intent = Intent {
            id,
            repo_id,
            more_repo_ids,
            slug: self.provisional_slug(repo_id, id).await?,
            state: IntentState::Draft,
            phase: Phase::Polishing { pass: 1 },
            seed,
            content: content.clone(),
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch,
            origin,
            program,
            flow_run_id: None,
            parent_intent_id: None,
            group_id,
            role,
            references,
            skills,
        };
        let first = IntentVersion {
            intent_id: id,
            version: 1,
            author: VersionAuthor::Seed,
            content,
            at: now,
        };
        store.insert_intent(&intent, &first).await?;
        self.inner
            .bus
            .publish(EventKind::IntentCreated(intent.clone()));
        self.start_polish(id, 1);
        Ok(intent)
    }

    /// Makes a `Complete` intent with no polish, phase `Review`, from what
    /// its caller already decided: its title, kind, current behavior and
    /// criteria (accepted and fixed, in order), References, role, skills and
    /// group. It is checked as a create is (the title, the repositories, the
    /// References, the role and the skills), gets a free slug from its
    /// title and its first version, and is published. It takes no
    /// dependency and no origin.
    ///
    /// # Errors
    ///
    /// `Invalid` for a rule broken; `RepoNotFound`; `InvalidRepositories`;
    /// the store's.
    pub async fn make_complete_intent(
        &self,
        new: NewCompleteIntent,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.make_complete_now(new).await })
            .await
    }

    /// Body of [`Self::make_complete_intent`], run detached from the caller.
    async fn make_complete_now(&self, new: NewCompleteIntent) -> Result<Intent, IntentError> {
        let store = &self.inner.store;
        let title = new.title.trim().to_owned();
        if title.is_empty() || title.chars().count() > TITLE_MAX || title.contains('\n') {
            return Err(IntentError::Invalid(format!(
                "title must be one line of 1 to {TITLE_MAX} characters"
            )));
        }
        if new.behavior.chars().count() > BEHAVIOR_MAX {
            return Err(IntentError::Invalid(format!(
                "current behavior must be at most {BEHAVIOR_MAX} characters"
            )));
        }
        error::named_repo(store, new.repo_id)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        let more_repo_ids =
            error::checked_more_repos(store, new.repo_id, &new.more_repo_ids).await?;
        check_role_and_skills(new.role.as_ref(), &new.skills)?;
        let references = self.checked_references(new.references).await?;
        let content = Content {
            title: title.clone(),
            kind: new.kind,
            current_behavior: new.behavior,
            questions: vec![],
            preconditions: vec![],
            criteria: new
                .criteria
                .into_iter()
                .map(|text| fixed_item(text, None))
                .collect(),
            stories: vec![],
            depends_on: vec![],
        };
        let id = IntentId::new();
        let base_slug = slugify(&title);
        let mut attempt = 0;
        loop {
            let now = Utc::now();
            let intent = Intent {
                id,
                repo_id: new.repo_id,
                more_repo_ids: more_repo_ids.clone(),
                slug: self.free_slug(new.repo_id, &base_slug, "").await?,
                state: IntentState::Complete,
                phase: Phase::Review,
                seed: Seed {
                    source: SeedSource::Text,
                    text: title.clone(),
                    kind: Some(new.kind),
                },
                content: content.clone(),
                agent_id: None,
                created_at: now,
                updated_at: now,
                queued_at: None,
                sent_at: None,
                resolved_at: None,
                last_start_error: None,
                base_branch: new.base_branch.clone(),
                origin: None,
                program: new.program,
                flow_run_id: None,
                parent_intent_id: None,
                group_id: new.group_id,
                role: new.role.clone(),
                references: references.clone(),
                skills: new.skills.clone(),
            };
            let first = IntentVersion {
                intent_id: id,
                version: 1,
                author: VersionAuthor::Seed,
                content: content.clone(),
                at: now,
            };
            match store.insert_intent(&intent, &first).await {
                Ok(()) => {
                    self.inner
                        .bus
                        .publish(EventKind::IntentCreated(intent.clone()));
                    return Ok(intent);
                }
                // Another intent took the slug since it was picked.
                Err(StoreError::Conflict(_)) if attempt < SLUG_SAVE_ATTEMPTS => attempt += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// `refs` as an intent's References, when each passes
    /// [`check_references`] and the checks that need this computer
    /// ([`Self::refuse_secret_references`]).
    ///
    /// # Errors
    ///
    /// `Invalid` naming the first Reference that fails, never its text; the
    /// store's.
    pub(super) async fn checked_references(
        &self,
        refs: Vec<Reference>,
    ) -> Result<Vec<Reference>, IntentError> {
        check_references(&refs).map_err(IntentError::Invalid)?;
        self.refuse_secret_references(&refs).await?;
        Ok(refs)
    }

    pub async fn update(&self, id: IntentId, patch: Patch) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            svc.refuse_owned_intent_id(id).await?;
            svc.update_now(id, patch).await
        })
        .await
    }

    pub(super) async fn update_now(
        &self,
        id: IntentId,
        patch: Patch,
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let store = &self.inner.store;
        let mut intent = self.get(id).await?;
        match intent.state {
            IntentState::Draft => {
                if matches!(intent.phase, Phase::Polishing { .. }) {
                    return Err(IntentError::Polishing);
                }
            }
            IntentState::Complete => {}
            actual => {
                return Err(IntentError::InvalidState {
                    expected: "draft or complete",
                    actual,
                    phase: None,
                })
            }
        }
        // Validate everything before touching the intent.
        let title = match patch.title {
            Some(t) => {
                let t = t.trim().to_string();
                if t.is_empty() || t.chars().count() > TITLE_MAX {
                    return Err(IntentError::Invalid(format!(
                        "title must be 1 to {TITLE_MAX} characters"
                    )));
                }
                Some(t)
            }
            None => None,
        };
        if patch
            .current_behavior
            .as_ref()
            .is_some_and(|b| b.chars().count() > BEHAVIOR_MAX)
        {
            return Err(IntentError::Invalid(format!(
                "current behavior must be at most {BEHAVIOR_MAX} characters"
            )));
        }
        let new_repo = patch.repo_id.filter(|r| *r != intent.repo_id);
        // A fixed dependency (which a move would clear) is on an intent of
        // this repository; checked first, origin or not.
        if new_repo.is_some() && intent.content.depends_on.iter().any(|d| d.fixed) {
            return Err(IntentError::FixedDependency);
        }
        // Its agent starts from a branch of this repository that holds its
        // files: in another repository that branch is not there, or is not
        // the same.
        if new_repo.is_some() && intent.feedback_origin().is_some() {
            return Err(IntentError::EvidenceInRepo);
        }
        let more_repo_ids =
            patched_more_repos(store, &intent, new_repo, patch.more_repo_ids).await?;
        let references = match patch.references {
            Some(refs) => Some(self.checked_references(refs).await?),
            None => None,
        };
        if title.is_none()
            && new_repo.is_none()
            && patch.kind.is_none()
            && patch.current_behavior.is_none()
            && more_repo_ids.is_none()
            && references.is_none()
        {
            return Ok(intent);
        }
        if let Some(refs) = references {
            intent.references = refs;
        }
        if let Some(ids) = more_repo_ids {
            intent.more_repo_ids = ids;
        }
        if let Some(repo_id) = new_repo {
            error::named_repo(store, repo_id)
                .await?
                .ok_or(IntentError::RepoNotFound)?;
            // Keep the slug unless the new repository already uses it.
            if store.slug_exists(repo_id, &intent.slug).await? {
                intent.slug = self.free_slug(repo_id, &intent.slug, "").await?;
            }
            intent.repo_id = repo_id;
            // Dependencies must live in the same repository.
            intent.content.depends_on.clear();
        }
        if let Some(t) = title {
            intent.content.title = t;
        }
        if let Some(k) = patch.kind {
            intent.content.kind = k;
            // Pass 1 (and its retry) keeps the seed's kind, so the user's
            // choice must land there too.
            intent.seed.kind = Some(k);
        }
        if let Some(b) = patch.current_behavior {
            intent.content.current_behavior = b;
        }
        recompute_state(&mut intent);
        touch(&mut intent);
        store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// Sets the intent's program (`None`: the runtime's default one) while it
    /// is a draft that is not being polished, Complete or Queued; else
    /// `InvalidState`. Publishes the intent and wakes the scheduler (a Queued
    /// intent that waited on a program is tried again). A polish pass is not
    /// the intent's: it runs under the runtime's default program.
    pub async fn set_program(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            svc.refuse_owned_intent_id(id).await?;
            svc.set_program_now(id, program).await
        })
        .await
    }

    pub(super) async fn set_program_now(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        match intent.state {
            IntentState::Draft => {
                if matches!(intent.phase, Phase::Polishing { .. }) {
                    return Err(IntentError::Polishing);
                }
            }
            IntentState::Complete | IntentState::Queued => {}
            actual => {
                return Err(IntentError::InvalidState {
                    expected: "draft, complete or queued",
                    actual,
                    phase: None,
                })
            }
        }
        if intent.program != program {
            intent.program = program;
            touch(&mut intent);
            self.inner.store.save_intent(&intent).await?;
            self.publish_updated(&intent);
        }
        drop(reservation);
        self.kick_scheduler();
        Ok(intent)
    }

    /// Accepts, edits or drops one item. Valid in a draft's review phase and
    /// in a complete intent (a changed decision reopens or keeps it). A
    /// fixed item cannot be edited or dropped (`Invalid`); accepting it
    /// again changes nothing.
    pub async fn review(
        &self,
        id: IntentId,
        item_id: ItemId,
        action: ReviewAction,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            svc.refuse_owned_intent_id(id).await?;
            svc.review_now(id, item_id, action).await
        })
        .await
    }

    /// Body of [`Self::review`], run detached from the caller.
    pub(super) async fn review_now(
        &self,
        id: IntentId,
        item_id: ItemId,
        action: ReviewAction,
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let open = match intent.state {
            IntentState::Draft => intent.phase == Phase::Review,
            IntentState::Complete => true,
            _ => false,
        };
        if !open {
            return Err(wrong_state_or_phase(&intent, "the review phase"));
        }
        let c = &intent.content;
        let fixed = c
            .preconditions
            .iter()
            .chain(&c.criteria)
            .chain(&c.stories)
            .chain(&c.depends_on)
            .any(|i| i.id == item_id && i.fixed);
        if fixed {
            return match action {
                ReviewAction::Accept => Ok(intent),
                ReviewAction::Edit(_) | ReviewAction::Drop => {
                    Err(IntentError::Invalid(FIXED_ITEM.into()))
                }
            };
        }
        let text = match &action {
            ReviewAction::Edit(t) => {
                let t = t.trim();
                if t.is_empty() || t.chars().count() > ITEM_MAX {
                    return Err(IntentError::Invalid(format!(
                        "text must be 1 to {ITEM_MAX} characters"
                    )));
                }
                Some(t.to_string())
            }
            _ => None,
        };
        let is_dep = intent.content.depends_on.iter().any(|d| d.id == item_id);
        // Held until the save below (see `Inner::dependencies`).
        let _confirming = if is_dep && !matches!(action, ReviewAction::Drop) {
            let guard = self.inner.dependencies.lock().await;
            let target = intent
                .content
                .depends_on
                .iter()
                .find(|d| d.id == item_id)
                .and_then(|d| d.intent_ref);
            self.check_dependency(&intent, target).await?;
            Some(guard)
        } else {
            None
        };
        let c = &mut intent.content;
        let item = c
            .preconditions
            .iter_mut()
            .chain(c.criteria.iter_mut())
            .chain(c.stories.iter_mut())
            .chain(c.depends_on.iter_mut())
            .find(|i| i.id == item_id)
            .ok_or_else(|| IntentError::Invalid("unknown item".into()))?;
        match (action, text) {
            (ReviewAction::Accept, _) => item.status = ItemStatus::Accepted,
            (ReviewAction::Drop, _) => item.status = ItemStatus::Dropped,
            (ReviewAction::Edit(_), t) => {
                item.text = t.unwrap_or_default();
                item.edited = true;
                item.status = ItemStatus::Accepted;
            }
        }
        recompute_state(&mut intent);
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// A dependency about to be confirmed: the target must still exist, be in
    /// the intent's repository, and not close a cycle with the confirmed edges.
    pub(super) async fn check_dependency(
        &self,
        intent: &Intent,
        target: Option<IntentId>,
    ) -> Result<(), IntentError> {
        let target =
            target.ok_or_else(|| IntentError::Invalid("dependency has no target".into()))?;
        let other = self
            .inner
            .store
            .get_intent(target)
            .await?
            .ok_or_else(|| IntentError::Invalid("the dependency no longer exists".into()))?;
        if other.flow_step_origin().is_some() {
            return Err(IntentError::Invalid(
                crate::flow_step::NOT_A_DEPENDENCY.into(),
            ));
        }
        if other.routine_origin().is_some() {
            return Err(IntentError::Invalid(
                crate::routine_intent::NOT_A_DEPENDENCY_ROUTINE.into(),
            ));
        }
        if other.repo_id != intent.repo_id {
            return Err(IntentError::DependencyCrossRepo);
        }
        let same_repo = self
            .inner
            .store
            .list_intents(IntentFilter {
                state: None,
                repo_id: Some(intent.repo_id),
            })
            .await?;
        let edges: HashMap<IntentId, Vec<IntentId>> = same_repo
            .into_iter()
            .filter(|o| o.id != intent.id)
            .filter_map(|o| {
                let confirmed: Vec<IntentId> = o
                    .content
                    .depends_on
                    .iter()
                    .filter(|d| d.status == ItemStatus::Accepted)
                    .filter_map(|d| d.intent_ref)
                    .collect();
                (!confirmed.is_empty()).then_some((o.id, confirmed))
            })
            .collect();
        if would_create_cycle(&edges, intent.id, target) {
            return Err(IntentError::DependencyCycle);
        }
        Ok(())
    }

    /// Records the answer to one steering question; only in the questions
    /// phase. The answer that closes the last open question also moves the
    /// intent to `Polishing{pass: 2}` in the same store write, under the
    /// reservation, so exactly one caller starts pass 2.
    pub async fn answer(
        &self,
        id: IntentId,
        question_id: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            svc.refuse_owned_intent_id(id).await?;
            svc.answer_now(id, question_id, answer).await
        })
        .await
    }

    /// Body of [`Self::answer`], run detached from the caller.
    pub(super) async fn answer_now(
        &self,
        id: IntentId,
        question_id: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.phase != Phase::Questions || intent.state != IntentState::Draft {
            return Err(wrong_state_or_phase(&intent, "the questions phase"));
        }
        let question = intent
            .content
            .questions
            .iter_mut()
            .find(|q| q.id == question_id)
            .ok_or_else(|| IntentError::Invalid("unknown question".into()))?;
        if question.answer != Answer::Unanswered {
            return Err(IntentError::AlreadyAnswered);
        }
        question.answer = match answer {
            AnswerInput::Skip => Answer::Skipped,
            AnswerInput::Option(option_id) => {
                if !question.options.iter().any(|o| o.id == option_id) {
                    return Err(IntentError::Invalid("unknown option".into()));
                }
                Answer::Option { option_id }
            }
        };
        let start_pass2 = intent.content.questions_open() == 0;
        if start_pass2 {
            intent.phase = Phase::Polishing { pass: 2 };
        }
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        if start_pass2 {
            self.start_polish(id, 2);
        }
        Ok(intent)
    }

    /// Re-runs the pass recorded in `Phase::Failed`.
    pub async fn retry_polish(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            svc.refuse_owned_intent_id(id).await?;
            svc.retry_polish_now(id).await
        })
        .await
    }

    /// Body of [`Self::retry_polish`], run detached from the caller.
    pub(super) async fn retry_polish_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let pass = match (intent.state, &intent.phase) {
            (IntentState::Draft, Phase::Failed { pass: 2, .. }) => 2,
            (IntentState::Draft, Phase::Failed { .. }) => 1,
            (IntentState::Draft, Phase::Polishing { .. }) => return Err(IntentError::Polishing),
            _ => return Err(wrong_state_or_phase(&intent, "a failed polish")),
        };
        intent.phase = Phase::Polishing { pass };
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        self.start_polish(id, pass);
        Ok(intent)
    }

    /// For daemon start, before anything else runs: every intent still in
    /// `Polishing` lost its job with the previous daemon and becomes
    /// `Failed`, ready for a retry. Returns how many were changed.
    pub async fn recover(&self) -> Result<u64, IntentError> {
        let mut changed = 0;
        for (id, pass) in self.inner.store.polishing_intent_ids().await? {
            if self
                .record_failure(id, pass, RESTART_MESSAGE.into())
                .await?
            {
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Changes what an idea intent's origin records about its package
    /// (what "Open pull request" and "Create implementation intent" made)
    /// under the intent's reservation, then saves and publishes the intent;
    /// nothing else of it changes. `Invalid` for an intent that is not an
    /// idea package.
    pub async fn update_idea(
        &self,
        id: IntentId,
        change: impl FnOnce(&mut IdeaPackage),
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let idea = intent
            .feedback_origin_mut()
            .and_then(|origin| origin.idea.as_mut())
            .ok_or_else(|| IntentError::Invalid("this intent is not an idea package".into()))?;
        change(idea);
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// Marks a `Sent` intent `Resolved` (whatever its agent is doing), which
    /// may let intents depending on it start. A routine's intent waiting
    /// `Queued` is resolved too, in one step under the start lock, so the
    /// queue cannot start it in between; its run ends at its routine's next
    /// pass.
    pub async fn resolve(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            svc.refuse_step_intent_id(id).await?;
            let waiting_routine =
                svc.inner.store.get_intent(id).await?.is_some_and(|i| {
                    i.routine_origin().is_some() && i.state == IntentState::Queued
                });
            if waiting_routine {
                match svc.withdraw_and_resolve_now(id).await? {
                    crate::Withdrawn::Ended(intent) => return Ok(intent),
                    crate::Withdrawn::Gone => return Err(IntentError::NotFound),
                    // The queue started it first: resolved as any sent intent is.
                    crate::Withdrawn::NotWaiting(_) => {}
                }
            }
            svc.resolve_now(id).await
        })
        .await
    }

    /// Body of [`Self::resolve`], run detached from the caller.
    pub(super) async fn resolve_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.state != IntentState::Sent {
            return Err(wrong_state_or_phase(&intent, "sent"));
        }
        let guard = self.resolve_guard();
        if let Some(guard) = &guard {
            match guard.may_resolve(&intent).await {
                Ok(()) => {}
                Err(GuardRefusal::Live(sentence)) => {
                    return Err(IntentError::FlowRunning(sentence))
                }
                Err(GuardRefusal::Store(e)) => return Err(IntentError::Store(e)),
            }
        }
        intent.state = IntentState::Resolved;
        intent.resolved_at = Some(Utc::now());
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        if intent.flow_run_id.is_some() {
            self.remove_integration_copies(id).await;
        }
        drop(reservation);
        if let Some(guard) = &guard {
            guard.after_resolve(&intent).await;
        }
        self.kick_scheduler();
        Ok(intent)
    }

    /// The clean integration copies of a flow run's intent, removed once it
    /// is resolved; a copy with changes, or one that could not be checked,
    /// is kept with its sentence. A failure is logged by its code with the
    /// intent's id, and never fails the resolve.
    async fn remove_integration_copies(&self, id: IntentId) {
        let removed = self
            .inner
            .agents
            .remove_clean_unit_copies(helmsmith_kernel::paths::UnitKey::Intent(id))
            .await;
        if let Err(e) = removed {
            let (_, code) = e.status_and_code();
            tracing::warn!(intent_id = %id, code, "the integration copies of a resolved intent could not be removed");
        }
    }

    /// The stored agent defaults (see [`Store::agent_defaults`]), with a
    /// stored model that is not a model name reported as absent: the app's
    /// whole-record save sends it back, which then writes it away instead of
    /// being refused with 400 `invalid_model`. A run still reads the stored
    /// value itself (and logs it once).
    pub async fn agent_defaults(&self) -> Result<AgentDefaults, IntentError> {
        let defaults = self.inner.store.agent_defaults().await?;
        Ok(reported_without_bad_models(defaults))
    }

    /// Stores the agent defaults, has the limits monitor publish its status
    /// at once, and wakes the scheduler (a limit turned off starts the
    /// intents it held without waiting for a sample). A queue limit or a
    /// limit of 0 is stored as none (off); a queue limit above
    /// [`QUEUE_LIMIT_MAX`], or a limit outside its range, is `Invalid`, a
    /// program's model that is not a model name is `InvalidModel`, and
    /// nothing is stored. The record is replaced whole. Returns what was
    /// stored.
    pub async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, IntentError> {
        self.put_agent_defaults(defaults.into()).await
    }

    /// [`set_agent_defaults`](Self::set_agent_defaults) for a request's
    /// record: the queue limit and the limits are replaced whole (a body
    /// without `limits` turns every limit off), and the program and the
    /// programs' models and efforts each only when the request has them,
    /// else what is stored stays. Its read of what is stored and its write
    /// are one step: two saves at once never lose one's settings. A route this
    /// save adds or changes that no sandbox tool can place is
    /// `InvalidSandboxSettings`; a route stored before is never refused again.
    pub async fn put_agent_defaults(
        &self,
        request: AgentDefaultsRequest,
    ) -> Result<AgentDefaults, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            let queue_limit = request.queue_limit.filter(|&n| n > 0);
            if queue_limit.is_some_and(|n| n > QUEUE_LIMIT_MAX) {
                return Err(IntentError::Invalid(format!(
                    "queue limit must be 0 to {QUEUE_LIMIT_MAX} (0 or none means no limit)"
                )));
            }
            let limits = request.limits.validated().map_err(IntentError::Invalid)?;
            // A model given is a model name, in every program, whichever
            // one runs; one that stays as stored was checked when it came.
            if let Some(given) = &request.programs {
                let named = |p: AgentProgram| given.of(p).model.as_deref();
                if AgentProgram::ALL
                    .into_iter()
                    .filter_map(named)
                    .any(|model| !is_model_name(model))
                {
                    return Err(IntentError::InvalidModel);
                }
            }
            if let Some(isolation) = &request.isolation {
                if isolation.default == Isolation::Folder {
                    return Err(IntentError::InvalidIsolation);
                }
                if !isolation.container.is_valid() {
                    return Err(IntentError::InvalidIsolationSettings);
                }
                if let Some(sandbox) = &isolation.sandbox {
                    svc.sandbox_refusal(sandbox)?;
                }
            }
            // The read of what is stored and the write are one step: a save
            // that leaves a member out never writes back what another save
            // replaced meanwhile.
            let saving = svc.inner.agent_defaults.lock().await;
            let whole = request.program.is_some()
                && request.programs.is_some()
                && request
                    .isolation
                    .as_ref()
                    .is_some_and(|isolation| isolation.sandbox.is_some());
            let sandbox = request
                .isolation
                .as_ref()
                .and_then(|isolation| isolation.sandbox.as_ref());
            let stored = svc.stored_with_routes_checked(sandbox, whole).await?;
            // The program, each program's model and effort and the
            // isolation: as given, and what is stored for the one a request
            // leaves out.
            let (program, programs, isolation) =
                match (request.program, request.programs, request.isolation) {
                    // An isolation that brings its sandbox is taken whole; what is
                    // stored was read for its routes only.
                    (Some(program), Some(programs), Some(isolation))
                        if isolation.sandbox.is_some() =>
                    {
                        (
                            program,
                            programs,
                            isolation.into_settings(&IsolationSettings::default()),
                        )
                    }
                    (program, programs, isolation) => {
                        let isolation = match isolation {
                            Some(given) => given.into_settings(&stored.isolation),
                            None => stored.isolation,
                        };
                        (
                            program.unwrap_or(stored.program),
                            programs.unwrap_or(stored.programs),
                            isolation,
                        )
                    }
                };
            let defaults = AgentDefaults {
                queue_limit,
                limits,
                program,
                programs,
                isolation,
            };
            svc.inner
                .store
                .set_setting(AGENT_DEFAULTS_KEY, &defaults)
                .await?;
            drop(saving);
            if let Some(limits) = svc.inner.agents.limits() {
                limits.refresh().await;
            }
            svc.kick_scheduler();
            // What is stored stays as it is (a model kept from before is
            // written away by a save that carries `programs`); the answer
            // reports what a read of the defaults reports.
            Ok(reported_without_bad_models(defaults))
        })
        .await
    }

    /// What is stored, read by a save that holds the defaults' lock, once the routes of the
    /// `sandbox` the save brings (if it does) that it adds or changes are checked against it: a
    /// route no sandbox tool can place is `InvalidSandboxSettings`. `whole`: the save brings the
    /// program, the programs and an isolation with its sandbox, so it writes the record over;
    /// for it alone a stored record that cannot be read (`StoreError::Corrupt`) reads as the
    /// defaults, which hold no route, so every route of the save is checked, and the save writes
    /// the record over as before. Any other store error is the error: a failing store never
    /// refuses a stored route.
    async fn stored_with_routes_checked(
        &self,
        sandbox: Option<&SandboxSettings>,
        whole: bool,
    ) -> Result<AgentDefaults, IntentError> {
        let stored = match self.inner.store.agent_defaults().await {
            Err(StoreError::Corrupt(_)) if whole => AgentDefaults::default(),
            read => read?,
        };
        if let Some(rule) =
            sandbox.and_then(|s| unplaced_refusal(&s.routes, &stored.isolation.sandbox.routes))
        {
            return Err(IntentError::InvalidSandboxSettings(rule));
        }
        Ok(stored)
    }

    /// `Err` with the first rule `sandbox` breaks. A route may not name a
    /// program's sign-in or folder variable: the programs' own rules say
    /// which, and with no programs service Claude Code's do.
    fn sandbox_refusal(&self, sandbox: &SandboxSettings) -> Result<(), IntentError> {
        let rule = match self.inner.agents.programs() {
            Some(programs) => {
                let rules = programs.rules();
                refusal(sandbox, |name| rules.program_of(name).is_some())
            }
            None => refusal(sandbox, |name| assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name)),
        };
        rule.map_or(Ok(()), |rule| {
            Err(IntentError::InvalidSandboxSettings(rule))
        })
    }

    pub(super) fn publish_updated(&self, intent: &Intent) {
        self.inner
            .bus
            .publish(EventKind::IntentUpdated(intent.clone()));
    }
}

/// `defaults` as the API reports them: a program's stored model that is not a
/// model name is reported as absent. The stored record is not touched.
fn reported_without_bad_models(mut defaults: AgentDefaults) -> AgentDefaults {
    let settings = &mut defaults.programs;
    for model in [
        &mut settings.claude_code.model,
        &mut settings.agy.model,
        &mut settings.codex.model,
    ] {
        if model.as_deref().is_some_and(|m| !is_model_name(m)) {
            *model = None;
        }
    }
    defaults
}

pub(super) async fn load_messages(
    store: &Store,
    agent_id: AgentId,
    from_seq: Option<u64>,
    to_seq: Option<u64>,
) -> Result<Vec<helmsmith_protocol::agent::ChatMessage>, StoreError> {
    if let (Some(f), Some(t)) = (from_seq, to_seq) {
        if f > t {
            return Ok(Vec::new());
        }
    }
    store
        .list_messages_range(
            agent_id,
            from_seq,
            to_seq,
            Some(&[Role::User, Role::Assistant]),
            None,
        )
        .await
}

/// Checks an intent's role and skills as the daemon's callers give them: the
/// role is never the chief of staff's, and the skills pass [`check_skills`].
///
/// # Errors
///
/// `Invalid` with the rule.
pub(super) fn check_role_and_skills(
    role: Option<&RoleName>,
    skills: &[String],
) -> Result<(), IntentError> {
    if role.and_then(RoleName::work_role) == Some(WorkRole::ChiefOfStaff) {
        return Err(IntentError::Invalid(
            "An intent cannot be the chief of staff's.".into(),
        ));
    }
    check_skills(skills).map_err(IntentError::Invalid)
}

/// An item the daemon sets (see [`CreateExtras`]): accepted, and kept as it
/// is by polish and review.
pub(super) fn fixed_item(text: String, intent_ref: Option<IntentId>) -> Item {
    Item {
        id: ItemId::new(),
        text,
        status: ItemStatus::Accepted,
        edited: false,
        intent_ref,
        fixed: true,
    }
}

/// The intent's current content as a version by `author`; the store numbers it.
pub(super) fn snapshot(intent: &Intent, author: VersionAuthor) -> IntentVersion {
    IntentVersion {
        intent_id: intent.id,
        version: 0,
        author,
        content: intent.content.clone(),
        at: intent.updated_at,
    }
}

/// `Complete` iff everything is decided, else `Draft`; other states stay.
pub(super) fn recompute_state(intent: &mut Intent) {
    if matches!(intent.state, IntentState::Draft | IntentState::Complete) {
        intent.state = if intent.is_complete_content() {
            IntentState::Complete
        } else {
            IntentState::Draft
        };
    }
}

/// Sets `updated_at` to now, and strictly after its previous value, so the
/// updates published for one intent are ordered in time even on a coarse clock.
pub(super) fn touch(intent: &mut Intent) {
    let now = Utc::now();
    intent.updated_at = if now > intent.updated_at {
        now
    } else {
        intent.updated_at + TimeDelta::microseconds(1)
    };
}

/// `base` for 1, else `base-n` with `base` shortened so the result stays
/// within the slug limit (`base` is a `slugify` result, so ASCII).
pub(super) fn numbered_slug(base: &str, n: u32) -> String {
    if n <= 1 {
        return base.to_string();
    }
    let suffix = format!("-{n}");
    let keep = SLUG_MAX.saturating_sub(suffix.len()).min(base.len());
    let stem = base[..keep].trim_end_matches('-');
    let stem = if stem.is_empty() { "intent" } else { stem };
    format!("{stem}{suffix}")
}

/// The repositories `intent` names beside its own once patched, or `None`
/// when the patch leaves them: `ids`, the patch's list, whole, checked
/// against the primary the patch leaves (`new_repo`, else the intent's);
/// with no list, a new primary leaves the intent's list and the rest stay.
async fn patched_more_repos(
    store: &Store,
    intent: &Intent,
    new_repo: Option<RepoId>,
    ids: Option<Vec<RepoId>>,
) -> Result<Option<Vec<RepoId>>, IntentError> {
    let primary = new_repo.unwrap_or(intent.repo_id);
    match ids {
        Some(ids) => error::checked_more_repos(store, primary, &ids)
            .await
            .map(Some),
        None => Ok(new_repo.map(|primary| {
            let mut kept = intent.more_repo_ids.clone();
            kept.retain(|id| *id != primary);
            kept
        })),
    }
}
