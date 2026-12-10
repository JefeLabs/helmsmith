-- A person's prompt-based operations, as JSON (the wire's NewPromptOperation). A plugin's
-- are read from its manifest and never stored.
CREATE TABLE prompt_operations (
    id          TEXT PRIMARY KEY NOT NULL,
    spec_json   TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- The operation a monitor runs when it alerts (a plugin's monitor or a person's), and that
-- monitor's run cap as JSON (the wire's CapSetting).
CREATE TABLE monitor_follow_ups (
    monitor_id    TEXT PRIMARY KEY NOT NULL,
    operation_id  TEXT NOT NULL,
    run_cap_json  TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX monitor_follow_ups_operation ON monitor_follow_ups (operation_id);

-- Each call of an operation, by a person or by an alert.
CREATE TABLE operation_calls (
    id            TEXT PRIMARY KEY NOT NULL,
    operation_id  TEXT NOT NULL,
    label         TEXT NOT NULL,      -- the operation's label when it was called
    started_by    TEXT NOT NULL,      -- person | alert
    alert_id      TEXT,
    monitor_id    TEXT,
    automatic     INTEGER NOT NULL DEFAULT 0,
    state         TEXT NOT NULL,      -- starting | started | not_run | failed
    outcome       TEXT NOT NULL,      -- chat | intent
    agent_id      TEXT,
    intent_id     TEXT,
    record_count  INTEGER NOT NULL,
    left_out      INTEGER NOT NULL,
    reason        TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
-- One automatic run per alert, ever.
CREATE UNIQUE INDEX operation_calls_automatic ON operation_calls (alert_id) WHERE automatic = 1;
CREATE INDEX operation_calls_agent ON operation_calls (agent_id);
CREATE INDEX operation_calls_monitor ON operation_calls (monitor_id, created_at);
CREATE INDEX operation_calls_created ON operation_calls (created_at);
-- What is starting now: read for every alert under the evaluation lock, and at a start to fail
-- what a stopped daemon left starting (a call by hand is `starting` too, so no partial WHERE).
CREATE INDEX operation_calls_state ON operation_calls (state, automatic, outcome);
-- An alert's calls, by hand or automatic (the unique index above covers automatic ones only).
CREATE INDEX operation_calls_alert ON operation_calls (alert_id);

-- The records a call handed over, in order, at most 2,000.
CREATE TABLE operation_call_records (
    call_id   TEXT NOT NULL REFERENCES operation_calls(id) ON DELETE CASCADE,
    ord       INTEGER NOT NULL,
    plugin_id TEXT NOT NULL,
    resource  TEXT NOT NULL,
    item_id   TEXT NOT NULL,
    PRIMARY KEY (call_id, ord)
);
CREATE INDEX operation_call_records_item ON operation_call_records (plugin_id, resource, item_id);

-- An agent's own model and thinking level (an operation's); NULL: its program's defaults.
ALTER TABLE agents ADD COLUMN model TEXT;
ALTER TABLE agents ADD COLUMN effort TEXT;
