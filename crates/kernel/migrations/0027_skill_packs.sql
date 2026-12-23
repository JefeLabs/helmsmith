-- The skill packs the app chose, in its order, each pinned to a commit, with the person's answer
-- to the fetch question for that pin and how its fetch ended. A row's answer, fetch and failure
-- belong to its pin (commit_id and address): a new pin starts with none.
CREATE TABLE skill_packs (
    pack            TEXT PRIMARY KEY NOT NULL,
    position        INTEGER NOT NULL,
    address         TEXT NOT NULL,
    version         TEXT NOT NULL,
    commit_id       TEXT NOT NULL,
    enabled         INTEGER NOT NULL,
    answer          TEXT CHECK (answer IN ('fetch', 'not_now')),
    answered_commit TEXT,  -- the commit the answer was given for
    fetched_commit  TEXT,  -- the commit fetched and checked, renamed into its folder
    failure         TEXT,  -- why the last fetch of answered_commit failed, in a sentence
    fetched_at      TEXT
);
