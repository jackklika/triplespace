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
-- Idempotent. As for every migration, no server runs: one of an earlier version would
-- write a copy at a move again, and does not read a row with no state.

-- The revisions of every tenant's pages, each with the newest record at or below it that
-- wrote a text or left it out: a `create` or an `edit`, not a `move`. They are read from
-- the log, as far as `view.page` and `view.entity_revision` were written, because
-- `view.activity` is written after them and may be behind: a move it has not reached
-- would keep its copy. A record whose content is erased, as every record of a page erased
-- whole is, is no revision here and has no row. The operation is read where the record's
-- canonical CBOR puts it (01 §2.3): the body's first part is its salt and the content's
-- bytes, whose map begins with `ns`, where there is one, and `op`, so no title or text is
-- taken for it. The log is read partition by partition, from the list of the partitions of
-- pages: joined whole, it is scanned whole, a mirror's millions of records with it.
CREATE TEMPORARY TABLE page_revision ON COMMIT DROP AS
SELECT r.tenant, r.partition, r."offset", r.revid, r.page_id::text AS page_id, r.moves,
       max(r."offset") FILTER (WHERE NOT r.moves)
         OVER (PARTITION BY r.partition, r.page_id ORDER BY r."offset") AS holder
  FROM (SELECT p.tenant, r.partition, r."offset", r.revid, r.page_id,
               position('\x626f70646d6f7665'::bytea IN substring(r.body FOR 48)) > 0
               AND encode(substring(r.body FOR 48), 'hex') ~ (
                 '^(8.|9[0-7]|98..)8250.{32}'                       -- the parts; the salt
                 '(4.|5[0-7]|58..|59.{4}|5a.{8})(a.|b[0-7])'        -- the content; its map
                 '(626e73(0.|1[0-7]|18..|19.{4}|1a.{8}'             -- "ns", a whole number,
                 '|2.|3[0-7]|38..|39.{4}|3a.{8}))?'                 --   below nought or not
                 '626f70646d6f7665'                                 -- "op": "move"
               ) AS moves
          FROM log.partition p
          JOIN ops.projection_state s ON s.partition = p.partition AND s.projection = 'page'
         CROSS JOIN LATERAL (
               SELECT l.* FROM log.record l
                WHERE l.partition = p.partition AND l."offset" < s.applied_offset
                  AND l.payload_type = 'scatter:v0/page' AND l.erased & 1 = 0
                  AND l.revid IS NOT NULL AND l.page_id IS NOT NULL
               OFFSET 0) r
         WHERE p.name = 'pages') r;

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

-- The statistics still say that no state is empty, and a temporary table has none: with
-- neither, the next statement compares every move with every revision.
ANALYZE page_revision;
ANALYZE view.entity_revision;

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

ANALYZE page_untold;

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
INSERT INTO view.page_text (tenant, page_id, tsv)
SELECT p.tenant, p.page_id, setweight(to_tsvector('simple', p.title), 'A')
  FROM page_untold u JOIN view.page p USING (tenant, page_id)
 WHERE u.latest
ON CONFLICT (tenant, page_id) DO UPDATE SET tsv = EXCLUDED.tsv;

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
