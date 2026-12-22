-- The artifacts the runtime keeps: one row each, its wire record in artifact_json and its files
-- in <home>/artifacts/<id>/. An artifact belongs to a group, an intent, or both, and outlives
-- them and its agent, so no column references intents or agents. source is the key an artifact
-- of the same owner replaces, its origin as a prefix (doc:, folder: or daemon:); null for one
-- that replaces none. data_bytes counts its kept files.
CREATE TABLE artifacts (
    id            TEXT PRIMARY KEY NOT NULL,
    kind          TEXT NOT NULL,
    group_id      TEXT,
    intent_id     TEXT,
    agent_id      TEXT,
    source        TEXT,
    content_hash  TEXT NOT NULL,
    data_bytes    INTEGER NOT NULL,
    made_at       TEXT NOT NULL,
    artifact_json TEXT NOT NULL
);
CREATE INDEX artifacts_by_intent ON artifacts (intent_id, made_at);
CREATE INDEX artifacts_by_group ON artifacts (group_id, made_at);
CREATE INDEX artifacts_by_source ON artifacts (intent_id, group_id, source, made_at);
