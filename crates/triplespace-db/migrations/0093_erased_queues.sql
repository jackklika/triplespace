-- What the queues and the followers' rows hold of a text an erasure takes (ADR 0126 A57,
-- A58; 03 §9.6, §9.9, §9.10).
--
-- `ops.repo_cursor.rejects_taken` counts the erasures that took the rejects of the row's
-- open days. A running follower holds a copy of them: it compares the count with the one
-- it last knew before it saves its row or closes its day, and drops its copy where they
-- differ. Rejects a row holds now are reached by the next erasure, or become the day's
-- record of rejected lines within the day, which an erasure takes by its own offset.
ALTER TABLE ops.repo_cursor ADD COLUMN IF NOT EXISTS rejects_taken bigint NOT NULL DEFAULT 0;

-- An erasure takes the text of the errors the queue keeps, and finds them by this.
CREATE INDEX IF NOT EXISTS projection_work_failed
  ON ops.projection_work (tenant) WHERE last_error IS NOT NULL;

-- The rows an earlier erasure left. A row the worker has given up on stays until an
-- operator acts, with the title or the category of an erased text as its key, or an error
-- that quotes one. Where the row's tenant has erased a revision, or a mirrored entity was
-- taken down, the report rows that failed become the one row that computes the tenant's
-- reports again, and the other rows' errors lose their text, as an erasure leaves them
-- now. A row that is only waiting is worked as it is. Idempotent.
WITH erased AS (
  SELECT DISTINCT w.tenant FROM ops.projection_work w
   WHERE w.last_error IS NOT NULL
     AND (EXISTS (SELECT 1 FROM view.activity a
                   WHERE a.tenant = w.tenant AND a.log_type = 'erase')
          OR EXISTS (SELECT 1 FROM view.mirror_hold))
), failed AS (
  SELECT w.id, w.tenant,
         w.projection = 'report' AND (w.key LIKE 'title:%' OR w.key LIKE 'category:%') AS named
    FROM ops.projection_work w JOIN erased e ON e.tenant = w.tenant
   WHERE w.last_error IS NOT NULL
), gone AS (
  DELETE FROM ops.projection_work w USING failed f WHERE w.id = f.id AND f.named
), silent AS (
  UPDATE ops.projection_work w
     SET last_error = 'the text of this error went with an erasure'
    FROM failed f WHERE w.id = f.id AND NOT f.named
)
INSERT INTO ops.projection_work (projection, tenant, partition, "offset", key)
SELECT DISTINCT 'report', f.tenant, 0, 0, 'tenant' FROM failed f WHERE f.named;
