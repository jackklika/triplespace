-- The mark of a rebuild that has not finished (03 §6.1; 0013 A133, A134). A rebuild empties every
-- view in one transaction and replays the log in many, so the views are short of the log
-- until the last commits, and stay so where it stops: a page can be there and not yet what
-- hides it. The mark is set in the transaction that empties them and taken away once they
-- are whole, and while it stands nothing is served from them and nothing works on them. A
-- restore sets it before it loads the log, and keeps it until all it restores is there
-- (0013 A135).
-- One row, or none. Idempotent.

CREATE TABLE IF NOT EXISTS ops.rebuild (
  one     boolean     PRIMARY KEY DEFAULT true CHECK (one),
  run     uuid        NOT NULL DEFAULT gen_random_uuid(),  -- which rebuild: only the one that emptied the views last takes the mark away
  started timestamptz NOT NULL DEFAULT now(),
  restore boolean     NOT NULL DEFAULT false  -- a restore's: it holds it to its last step, and no other rebuild takes it over
);
-- Left: a restore makes the views from the log with a rebuild of its own.
COMMENT ON TABLE ops.rebuild IS 'backup: left';
