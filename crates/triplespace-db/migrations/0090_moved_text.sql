-- A move's revision names the record that holds its text (01 §5.1, §5.3; 03 §4.2; 0006
-- A78). It held a copy of the text, which an erasure of the record that wrote the text
-- did not reach. `text_offset` is that record, in the row's own partition; a row has a
-- state or names one, never both, so no text is kept twice. A row with neither is a
-- page's revision whose text is not held: erased, or withheld by its source.
ALTER TABLE view.entity_revision ADD COLUMN IF NOT EXISTS text_offset bigint;
ALTER TABLE view.entity_revision ALTER COLUMN state DROP NOT NULL;
ALTER TABLE view.entity_revision DROP CONSTRAINT IF EXISTS entity_revision_one_text;
ALTER TABLE view.entity_revision ADD CONSTRAINT entity_revision_one_text
  CHECK (state IS NULL OR text_offset IS NULL);

-- Every row is brought to what the projection writes now, so that no rebuild is needed.
-- Idempotent.

-- The revisions of every tenant's pages, each with the newest record at or below it that
-- wrote a text or left it out: a `create` or an `edit`, not a `move`. A page erased whole
-- has no rows, and its records are not `edit` rows.
CREATE TEMPORARY TABLE page_revision ON COMMIT DROP AS
SELECT a.tenant, a.partition, a."offset", a.revid, a.target_id AS page_id,
       a.log_type IS NOT DISTINCT FROM 'move' AS moves,
       max(a."offset") FILTER (WHERE a.log_type IS DISTINCT FROM 'move')
         OVER (PARTITION BY a.partition, a.target_id ORDER BY a."offset") AS holder
  FROM view.activity a
  JOIN log.partition p USING (partition)
  JOIN log.record r USING (partition, "offset")
 WHERE p.name = 'pages' AND r.payload_type = 'scatter:v0/page'
   AND a.kind = 'edit' AND a.revid IS NOT NULL AND a.target_id IS NOT NULL;

-- A revision whose text is not held had no row, so the text before it was read in its
-- place.
INSERT INTO view.entity_revision (tenant, revid, entity_id, partition, "offset", state)
SELECT tenant, revid, page_id, partition, "offset", NULL FROM page_revision WHERE NOT moves
ON CONFLICT DO NOTHING;

-- A move names the holder, and its copy goes.
INSERT INTO view.entity_revision AS e
       (tenant, revid, entity_id, partition, "offset", state, text_offset)
SELECT tenant, revid, page_id, partition, "offset", NULL, holder
  FROM page_revision WHERE moves AND holder IS NOT NULL
ON CONFLICT (tenant, revid) DO UPDATE
   SET state = NULL, text_offset = EXCLUDED.text_offset
 WHERE e.text_offset IS DISTINCT FROM EXCLUDED.text_offset;

-- The pages with a move that showed a text which is not held, and those whose latest text
-- is not held (`latest`): an erasure took it while a move after it showed the page's text.
CREATE TEMPORARY TABLE page_untold ON COMMIT DROP AS
SELECT r.tenant, r.page_id::bigint AS page_id,
       bool_or(r."offset" = r.newest) AS latest,
       max(r.partition) AS partition, max(r."offset") AS "offset"
  FROM (SELECT x.*, max(x."offset") OVER (PARTITION BY x.partition, x.page_id) AS newest
          FROM page_revision x) r
  JOIN view.entity_revision h ON h.partition = r.partition AND h."offset" = r.holder
 WHERE h.state IS NULL AND (r.moves OR r."offset" = r.newest)
 GROUP BY r.tenant, r.page_id;

-- What the latest text made of a page goes where that text is not held: the page keeps the
-- words of its title, and has no length, redirect, links or categories.
UPDATE view.page p
   SET len = NULL, is_redirect = false
  FROM page_untold u
 WHERE u.latest AND p.tenant = u.tenant AND p.page_id = u.page_id;
DELETE FROM view.redirect d USING page_untold u
 WHERE u.latest AND d.tenant = u.tenant AND d.page_id = u.page_id;
DELETE FROM view.page_link l USING page_untold u
 WHERE u.latest AND l.tenant = u.tenant AND l.from_page = u.page_id;
DELETE FROM view.page_category c USING page_untold u
 WHERE u.latest AND c.tenant = u.tenant AND c.page_id = u.page_id;
UPDATE view.page_text t
   SET tsv = setweight(to_tsvector('simple', p.title), 'A')
  FROM page_untold u JOIN view.page p USING (tenant, page_id)
 WHERE u.latest AND t.tenant = u.tenant AND t.page_id = u.page_id;

-- The reports that listed what those pages linked are built again by the worker.
INSERT INTO ops.projection_work (projection, tenant, partition, "offset", key)
SELECT 'report', u.tenant, max(u.partition), max(u."offset"), 'tenant'
  FROM page_untold u
 WHERE u.latest AND EXISTS (SELECT 1 FROM view.report_state s WHERE s.tenant = u.tenant)
 GROUP BY u.tenant;

-- No cache keeps what those pages said (03 §9.6), and the old row versions are vacuumed
-- away as an erasure's are (01 §5.2).
UPDATE view.page p SET generation = p.generation + 1
  FROM page_untold u WHERE p.tenant = u.tenant AND p.page_id = u.page_id;
INSERT INTO ops.purge (tenant, tag, reason, partition, "offset")
SELECT tenant, 'page:' || page_id, 'erase', partition, "offset" FROM page_untold;
INSERT INTO ops.erase_vacuum (relation, xid)
SELECT t.relation, pg_current_xact_id()
  FROM unnest(ARRAY['view.entity_revision', 'view.page', 'view.page_text', 'view.page_link',
                    'view.page_category', 'view.redirect']) AS t(relation)
 WHERE EXISTS (SELECT 1 FROM page_untold)
ON CONFLICT DO NOTHING;
