-- The folder, in the agent's worktree_path, that its program starts in: the working copy of
-- its own repository. Null: the program starts in worktree_path itself (every agent made
-- before this column, and every agent whose program does not start in one of its copies: no
-- set of working copies on this computer, or a set in a sandbox).
ALTER TABLE agents ADD COLUMN start_copy TEXT;
