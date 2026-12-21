-- Work with no intent: one row per session, made with its agent.
CREATE TABLE work_sessions (
    id         TEXT PRIMARY KEY NOT NULL,
    created_at TEXT NOT NULL
);
-- The session of an agent with no intent (none for an agent made before this migration),
-- and whether the agent works in its unit's working copies.
ALTER TABLE agents ADD COLUMN work_session_id TEXT REFERENCES work_sessions(id);
ALTER TABLE agents ADD COLUMN has_set INTEGER NOT NULL DEFAULT 0;

-- The repositories an intent works in beside its own (intents.repo_id), in the order chosen,
-- as a JSON array of ids.
ALTER TABLE intents ADD COLUMN more_repo_ids_json TEXT NOT NULL DEFAULT '[]';
-- The unit's branch name, fixed at the intent's first start with working copies.
ALTER TABLE intents ADD COLUMN work_branch TEXT;

-- Each working copy of a unit of work: an intent's or a session's.
CREATE TABLE working_copies (
    id              TEXT PRIMARY KEY NOT NULL,
    intent_id       TEXT REFERENCES intents(id),
    work_session_id TEXT REFERENCES work_sessions(id),
    repo_id         TEXT NOT NULL REFERENCES repos(id),
    name            TEXT NOT NULL,   -- its folder's name in worktree/
    path            TEXT,            -- as made; null for a copy inside a sandbox
    branch          TEXT NOT NULL,
    base            TEXT NOT NULL,   -- the branch its changes are counted against
    ord             INTEGER NOT NULL, -- its place in the unit's set
    created_at      TEXT NOT NULL,
    last_used_at    TEXT NOT NULL,   -- the end of the last turn run in its unit
    git_entry       TEXT,            -- its entry in the repository's git folder, read when made
    kept_json       TEXT,            -- the last refusal of its removal: code and sentence
    removed_at      TEXT,            -- when its folder was removed, or found gone
    CHECK ((intent_id IS NULL) <> (work_session_id IS NULL))
);
CREATE UNIQUE INDEX working_copies_intent ON working_copies (intent_id, repo_id)
    WHERE intent_id IS NOT NULL AND removed_at IS NULL;
CREATE UNIQUE INDEX working_copies_session ON working_copies (work_session_id, repo_id)
    WHERE work_session_id IS NOT NULL AND removed_at IS NULL;
CREATE UNIQUE INDEX working_copies_path ON working_copies (path) WHERE removed_at IS NULL;
CREATE INDEX working_copies_repo ON working_copies (repo_id);
