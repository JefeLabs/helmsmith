-- The folder, in the agent's worktree_path, that its program starts in: the working copy of
-- its own repository. Null: the program starts in worktree_path itself (every agent made
-- before this column, and every agent with no set of working copies on this computer).
ALTER TABLE agents ADD COLUMN start_copy TEXT;
