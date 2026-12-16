-- An agent's own model and thinking level (an operation's); NULL: its program's defaults.
ALTER TABLE agents ADD COLUMN model TEXT;
ALTER TABLE agents ADD COLUMN effort TEXT;
