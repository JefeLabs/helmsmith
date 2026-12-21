-- A flow's run on an intent: its flow as it was when the run started, where it is, and how
-- it ended. `version` is one higher at every write of the run.
CREATE TABLE flow_runs (
    id          TEXT PRIMARY KEY NOT NULL,
    intent_id   TEXT NOT NULL REFERENCES intents(id),
    goal_id     TEXT,
    flow_id     TEXT NOT NULL,
    revision    TEXT NOT NULL,   -- the flow's revision the run was started from
    flow_json   TEXT NOT NULL,   -- the flow itself, as the run runs it
    state       TEXT NOT NULL
        CHECK (state IN ('running', 'needs_you', 'done', 'failed', 'stopped')),
    executions  INTEGER NOT NULL DEFAULT 0, -- the step executions made, attempts included
    started_at  TEXT NOT NULL,
    ended_at    TEXT,
    output_json TEXT,            -- the flow's output, once done
    failure     TEXT,            -- why the run failed, in a sentence
    version     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX flow_runs_intent ON flow_runs (intent_id);
CREATE INDEX flow_runs_live ON flow_runs (state) WHERE state IN ('running', 'needs_you');

-- One attempt of one step of a run, counted from 1 per step.
CREATE TABLE flow_steps (
    run_id            TEXT NOT NULL REFERENCES flow_runs(id),
    step_id           TEXT NOT NULL,
    attempt           INTEGER NOT NULL,
    state             TEXT NOT NULL
        CHECK (state IN ('waiting', 'running', 'needs_you', 'done', 'failed', 'not_reached')),
    intent_id         TEXT REFERENCES intents(id), -- the step's own intent, for a step agent
    agent_id          TEXT,
    error_name        TEXT,
    error_message     TEXT,
    output_text       TEXT,
    output_json       TEXT,
    started_at        TEXT,
    ended_at          TEXT,
    deadline_at       TEXT,          -- its time limit, while it runs
    retry_at          TEXT,          -- when it is tried again, while it waits to be
    needs_you_reason  TEXT CHECK (needs_you_reason IS NULL
        OR needs_you_reason IN ('approval', 'merge_conflict', 'public_repository', 'agent')),
    needs_you_message TEXT,
    needs_you_since   TEXT,
    note              TEXT,          -- why it waits, or how it ended, in a sentence
    input_text        TEXT,          -- the input it was started with
    stop_owed         INTEGER NOT NULL DEFAULT 0 CHECK (stop_owed IN (0, 1)), -- ended, not yet stopped
    version           INTEGER NOT NULL DEFAULT 0, -- the run's version when this row was written
    PRIMARY KEY (run_id, step_id, attempt)
);
CREATE INDEX flow_steps_owed ON flow_steps (run_id) WHERE stop_owed = 1;

-- The run's state as the engine keeps it: flow-spec's, and its own bookkeeping, as JSON.
CREATE TABLE flow_run_state (
    run_id     TEXT PRIMARY KEY NOT NULL REFERENCES flow_runs(id),
    state_json TEXT NOT NULL
);

-- The run an intent was sent with, the intent whose run made it (a step's), and that step's
-- id; null for every intent made before.
ALTER TABLE intents ADD COLUMN flow_run_id TEXT;
ALTER TABLE intents ADD COLUMN parent_intent_id TEXT REFERENCES intents(id);
ALTER TABLE intents ADD COLUMN flow_step_id TEXT;
CREATE INDEX intents_parent ON intents (parent_intent_id) WHERE parent_intent_id IS NOT NULL;

-- The commit a working copy's branch was cut from, when Helmsmith cut it; null for a copy
-- made before, or taken up where an earlier start left it.
ALTER TABLE working_copies ADD COLUMN start_commit TEXT;
