-- What an intent carries for coordinated work: the group whose queue rules hold it (null:
-- none), the role its agent plays (a role's id; null: none), the documents it refers to and
-- the skills its brief names (JSON arrays). Existing intents read with none of them.
ALTER TABLE intents ADD COLUMN group_id TEXT;
ALTER TABLE intents ADD COLUMN role TEXT;
ALTER TABLE intents ADD COLUMN references_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE intents ADD COLUMN skills_json TEXT NOT NULL DEFAULT '[]';
CREATE INDEX intents_by_group ON intents (group_id) WHERE group_id IS NOT NULL;

-- The role an agent plays (a role's id; null: none).
ALTER TABLE agents ADD COLUMN role TEXT;
-- A reviewer's mark once its working copies were seen changed or unread (a word; null:
-- none), kept so every later filing of that agent is marked too.
ALTER TABLE agents ADD COLUMN review_mark TEXT;
-- The SHA-256 (hex) of the local settings file the daemon copied into a working copy (null:
-- none copied), so a reviewer's check leaves out only that file, unchanged.
ALTER TABLE working_copies ADD COLUMN settings_hash TEXT;
-- A reviewer's or checker's copy as the daemon found it right after checking it out, before
-- the agent's first turn: each file's path, mode, hash and size (null: none recorded). Its
-- check compares the copy with this, not with the commit's blobs.
ALTER TABLE working_copies ADD COLUMN review_baseline BLOB;

-- The queue's groups: lower rank starts first among grouped intents; cap names a row of
-- queue_caps; hold, when set, keeps the group's intents waiting with that sentence.
CREATE TABLE queue_groups (
    id   TEXT PRIMARY KEY NOT NULL,
    rank INTEGER NOT NULL,
    cap  TEXT,
    hold TEXT
);

-- A cap shared by the groups that name it: at most max of their agents work at once.
CREATE TABLE queue_caps (
    name  TEXT PRIMARY KEY NOT NULL,
    max   INTEGER NOT NULL CHECK (max >= 1),
    label TEXT NOT NULL
);
