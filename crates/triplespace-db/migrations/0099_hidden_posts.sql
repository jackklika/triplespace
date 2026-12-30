-- Report work that a restriction or a hiding queued is never given up, and is not discarded
-- (0126 A75; 03 §6.1): until it is applied the stored reports may name what is hidden, and
-- each report is read live. The queue says which of its rows are such work. Which of the
-- titles and categories that wait came from a hidden text, nothing kept, so every row that
-- waits for the reports is taken for one: the reports are read live until the worker has
-- applied them, those it had given up on among them.
ALTER TABLE ops.projection_work ADD COLUMN IF NOT EXISTS restricts boolean NOT NULL DEFAULT false;
UPDATE ops.projection_work SET restricts = true WHERE projection = 'report' AND NOT restricts;
CREATE INDEX IF NOT EXISTS projection_work_restricts
  ON ops.projection_work (projection, tenant) WHERE restricts;
