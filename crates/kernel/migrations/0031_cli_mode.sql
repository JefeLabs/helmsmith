-- An agent's CLI mark: set while CLI is open, and until its log is imported.
ALTER TABLE agents ADD COLUMN cli_terminal_id TEXT;      -- the wire's in_cli
ALTER TABLE agents ADD COLUMN cli_session_id TEXT;       -- the session CLI resumed or began
ALTER TABLE agents ADD COLUMN cli_last_session TEXT;     -- the session of the last entry imported
ALTER TABLE agents ADD COLUMN cli_last_entry TEXT;       -- the last log entry imported
ALTER TABLE agents ADD COLUMN cli_opened_at TEXT;        -- UTC; not null: the mark is open
ALTER TABLE agents ADD COLUMN cli_folder TEXT;           -- the folder CLI ran in
ALTER TABLE agents ADD COLUMN cli_config_dir TEXT;       -- Claude Code's configuration folder
ALTER TABLE agents ADD COLUMN cli_process_id INTEGER;    -- the CLI's leader, which leads its group
ALTER TABLE agents ADD COLUMN cli_process_started TEXT;  -- that process's start, as the system reports it
ALTER TABLE messages ADD COLUMN from_cli INTEGER NOT NULL DEFAULT 0;
