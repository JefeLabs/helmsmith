-- A daemon's routines: a prompt that runs on a schedule or on demand, as JSON (the wire's
-- NewRoutine). Pausing writes only `enabled`, never the stored routine.
CREATE TABLE routines (
    id               TEXT PRIMARY KEY NOT NULL,
    spec_json        TEXT NOT NULL,                -- the wire's NewRoutine, kept byte for byte
    enabled          INTEGER NOT NULL DEFAULT 1,   -- set only by POST …/enabled
    next_due_at      TEXT,                         -- UTC; null: on demand only, or paused
    considered_until TEXT,                         -- UTC; advanced in the routine clock's transaction
    changed_by       TEXT NOT NULL,                -- app | api: the client's claim, a display hint
    seen_at          TEXT,                         -- when a person last opened it
    runs_seen_until  TEXT,                         -- History last opened: the badge counts runs after it
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

-- Each run of a routine: started by a person, by its schedule, or as a catch-up, and the
-- due times that were missed.
CREATE TABLE routine_runs (
    id            TEXT PRIMARY KEY NOT NULL,
    routine_id    TEXT NOT NULL,             -- no foreign key: runs outlive a deleted routine
    label         TEXT NOT NULL,             -- the routine's label when the run was made
    flow_type     TEXT NOT NULL,             -- solo | crew | fleet, as the run was made
    started_by    TEXT NOT NULL,             -- person | schedule | catch_up
    automatic     INTEGER NOT NULL,          -- schedule or catch_up
    state         TEXT NOT NULL,             -- starting | held | started | skipped | not_run | missed | failed
    due_at        TEXT,
    started_at    TEXT,                      -- set at the claim; the caps count by it
    first_missed  TEXT,
    missed_count  INTEGER NOT NULL DEFAULT 0,
    intent_id     TEXT,                      -- Solo, Fleet
    flow_run_id   TEXT,                      -- Fleet
    flow_revision TEXT,                      -- Fleet
    goal_id       TEXT,                      -- Crew
    message_id    TEXT,                      -- Crew
    record_count  INTEGER NOT NULL DEFAULT 0,
    left_out      INTEGER NOT NULL DEFAULT 0,
    reason_code   TEXT,
    reason        TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX routine_runs_routine ON routine_runs (routine_id, created_at);
CREATE INDEX routine_runs_live ON routine_runs (state, automatic) WHERE state IN ('starting', 'held');
CREATE INDEX routine_runs_counted ON routine_runs (started_at) WHERE state IN ('starting', 'started', 'failed');
CREATE INDEX routine_runs_intent ON routine_runs (intent_id);
-- One automatic row per routine, due time and starter: a due time is recorded once,
-- even after the wall clock went back and an edit moved considered_until.
CREATE UNIQUE INDEX routine_runs_due ON routine_runs (routine_id, due_at, started_by) WHERE automatic = 1;
