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

-- The links of a post go while its text is hidden (0126 A76; 09 §6.3), as a page's do
-- (0096). A hiding takes them from now on, and its end writes them again. A row of
-- `view.page_link` names the thread and not the post, and a post's text is in the log
-- alone, so what the others of a thread link is not to be told here: the links of every
-- thread that shows a hidden text go, and the worker writes those of its other posts again,
-- from the key queued below, on its first pass. Idempotent. As for every migration, no
-- server runs.
--
-- Read here are the ACLs as they stand and each post's record that holds its text,
-- `view.acl` and `view.post`, which are written in the transaction of the record they come
-- from, and not the feed, which may be behind.

-- The records of `pages` whose text an ACL in force hides, as in 0096.
CREATE TEMPORARY TABLE record_hidden ON COMMIT DROP AS
SELECT p.tenant, a."offset", p.partition
  FROM (SELECT tenant, split_part(target, ':', 3)::numeric AS at,
               split_part(target, ':', 4)::bigint AS "offset"
          FROM view.acl
         WHERE target LIKE 'acl:record:%' AND restrictions ? 'read'
           AND (jsonb_array_length(coalesce(extra->'parts', '[]')) = 0
                OR extra->'parts' ?| ARRAY['content', 'text'])) a
  JOIN view.partition p
    ON p.partition = (CASE WHEN a.at >= 9223372036854775808 THEN a.at - 18446744073709551616
                           ELSE a.at END)::bigint
   AND p.tenant = a.tenant AND p.name = 'pages';
CREATE INDEX ON record_hidden (tenant, "offset");
ANALYZE record_hidden;

-- The threads one of whose posts shows such a text, where the thread has a link at all.
CREATE TEMPORARY TABLE thread_hidden ON COMMIT DROP AS
SELECT h.tenant, o.thread_id, max(h.partition) AS partition, max(h."offset") AS "offset"
  FROM record_hidden h
  JOIN view.post o ON o.tenant = h.tenant AND o.latest_offset = h."offset"
 WHERE EXISTS (SELECT 1 FROM view.page_link l
                WHERE l.tenant = o.tenant AND l.from_page = o.thread_id AND NOT l.from_render)
 GROUP BY h.tenant, o.thread_id;
ANALYZE thread_hidden;

DELETE FROM view.page_link l USING thread_hidden h
 WHERE l.tenant = h.tenant AND l.from_page = h.thread_id AND NOT l.from_render;

-- The threads' links first, then the reports that counted them.
INSERT INTO ops.projection_work (projection, tenant, partition, "offset", key, restricts)
SELECT 'report', tenant, partition, "offset", 'thread:' || thread_id, true
  FROM thread_hidden ORDER BY tenant, thread_id;
INSERT INTO ops.projection_work (projection, tenant, partition, "offset", key, restricts)
SELECT 'report', h.tenant, max(h.partition), max(h."offset"), 'tenant', true
  FROM thread_hidden h
 WHERE EXISTS (SELECT 1 FROM view.report_state s WHERE s.tenant = h.tenant)
 GROUP BY h.tenant;

-- No cache keeps a list of what linked (03 §9.6): it carries its tenant's tag and no tag of
-- the thread's.
INSERT INTO ops.visibility_epoch (tenant, epoch, l0_epoch)
SELECT DISTINCT tenant, 0, (extract(epoch FROM clock_timestamp()) * 1000000)::bigint
  FROM thread_hidden
ON CONFLICT (tenant) DO UPDATE
   SET l0_epoch = greatest(ops.visibility_epoch.l0_epoch + 1, EXCLUDED.l0_epoch);
INSERT INTO ops.purge (tenant, tag, reason)
SELECT DISTINCT tenant, 'tenant:' || tenant, 'acl' FROM thread_hidden;

-- What takes a page away that was an interface message before it was moved tells the wikis
-- that read it (0126 A80; 03 §9.6). The page's moves say so, which are few, and are found
-- here without its other revisions: only a move's row names the record that holds its text.
CREATE INDEX IF NOT EXISTS entity_revision_moved
  ON view.entity_revision (tenant, entity_id) WHERE text_offset IS NOT NULL;
