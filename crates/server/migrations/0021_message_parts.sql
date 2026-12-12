-- A message is one part of a reply: what kind of part, the part itself (JSON), whether it may
-- still change, how many times it has changed, and when it last did.
ALTER TABLE messages ADD COLUMN kind TEXT;
ALTER TABLE messages ADD COLUMN part TEXT;
ALTER TABLE messages ADD COLUMN open INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN rev INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN updated_at TEXT;
CREATE INDEX messages_open ON messages (agent_id, seq) WHERE open = 1;
CREATE INDEX messages_todo ON messages (agent_id, seq) WHERE kind = 'todo';
