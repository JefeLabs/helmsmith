-- The missed rows only, by routine and due time: a range's schedule reads the rows whose
-- due times meet it (due_at at or after its start, first_missed before its end) without
-- walking every automatic run after the start.
CREATE INDEX routine_runs_missed ON routine_runs (routine_id, due_at, first_missed) WHERE state = 'missed';
