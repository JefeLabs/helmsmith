-- When an operation's call was claimed `starting`: at its writing for a call
-- claimed at once, later for an alert's call that waited for a free slot. The
-- caps and the day count a call from it; a row with none counts from its
-- `created_at`.
ALTER TABLE operation_calls ADD COLUMN claimed_at TEXT;
