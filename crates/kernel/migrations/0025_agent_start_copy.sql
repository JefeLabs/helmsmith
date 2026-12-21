-- The folder, in the agent's worktree_path, that its program starts in: the working copy of
-- its own repository. Null: the program starts in worktree_path itself (every agent made
-- before this column, and every agent whose program does not start in one of its copies: no
-- set of working copies on this computer, or a set in a sandbox).
ALTER TABLE agents ADD COLUMN start_copy TEXT;

-- 1: the copy was checked out on this computer with nothing of its repository's run on it,
-- because a sandboxed or container agent may have written the branch it was cut from or
-- checked out on. Its unit's copies are then read guarded, and its branch counts as one such
-- an agent may have written. 0: every other copy, and every copy made before this column.
ALTER TABLE working_copies ADD COLUMN from_sandbox INTEGER NOT NULL DEFAULT 0;
