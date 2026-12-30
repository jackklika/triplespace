-- What a page's text says goes from the views while that text is hidden (0126 A69; 09
-- §6.3): its words, its links and categories, where it redirects and its length. A hiding
-- takes them from now on, and its end writes them again from the text
-- `view.entity_revision` keeps. The rows of the pages whose text was hidden before are
-- brought to the same form here. Idempotent. As for every migration, no server runs: one
-- of an earlier version would write the rows of a move after a hidden text again.
--
-- Read here are the ACLs as they stand and each page's newest revision, `view.acl` and
-- `view.entity_revision`, which are written in the transaction of the record they come
-- from. `view.activity`, whose bits say the same, is written after it and may be behind.

-- The records whose text an ACL in force hides: the content among its parts, or no part
-- named (0023 §5). A target names its partition as the log does, unsigned; the tables hold
-- it signed.
CREATE TEMPORARY TABLE text_hidden ON COMMIT DROP AS
SELECT a.tenant,
       (CASE WHEN a.at >= 9223372036854775808 THEN a.at - 18446744073709551616
             ELSE a.at END)::bigint AS partition,
       a."offset"
  FROM (SELECT tenant, split_part(target, ':', 3)::numeric AS at,
               split_part(target, ':', 4)::bigint AS "offset"
          FROM view.acl
         WHERE target LIKE 'acl:record:%' AND restrictions ? 'read'
           AND (jsonb_array_length(coalesce(extra->'parts', '[]')) = 0
                OR extra->'parts' ?| ARRAY['content', 'text'])) a;

-- A temporary table has no statistics, and the plan of what joins it is made from a guess.
-- The index is for more records than a hash in memory holds.
CREATE INDEX ON text_hidden (partition, "offset");
ANALYZE text_hidden;

-- The pages that show one of those texts: the newest revision's own, or the one a move or
-- an upload after it keeps (0006 A78). Each is asked on its own: asked as one of two, a
-- page would be held against every hidden record of its partition.
CREATE TEMPORARY TABLE page_hidden ON COMMIT DROP AS
SELECT p.tenant, p.page_id, p.ns, n.partition, n."offset"
  FROM (SELECT DISTINCT r.tenant, r.entity_id::bigint AS page_id
          FROM text_hidden h
          JOIN view.entity_revision r ON r.partition = h.partition AND r."offset" = h."offset"
         WHERE r.entity_id ~ '^[0-9]+$') o
  JOIN view.page p ON p.tenant = o.tenant AND p.page_id = o.page_id
  JOIN LATERAL (SELECT r.partition, r."offset", r.text_offset
                  FROM view.entity_revision r
                 WHERE r.tenant = o.tenant AND r.entity_id = o.page_id::text
                 ORDER BY r."offset" DESC LIMIT 1) n ON true
 WHERE EXISTS (SELECT 1 FROM text_hidden h
                WHERE h.partition = n.partition AND h."offset" = n."offset")
    OR EXISTS (SELECT 1 FROM text_hidden h
                WHERE h.partition = n.partition AND h."offset" = n.text_offset);

ANALYZE page_hidden;

UPDATE view.page p
   SET len = NULL, is_redirect = false, generation = p.generation + 1
  FROM page_hidden h
 WHERE p.tenant = h.tenant AND p.page_id = h.page_id;
DELETE FROM view.redirect d USING page_hidden h
 WHERE d.tenant = h.tenant AND d.page_id = h.page_id;
DELETE FROM view.page_link l USING page_hidden h
 WHERE l.tenant = h.tenant AND l.from_page = h.page_id;
DELETE FROM view.page_category c USING page_hidden h
 WHERE c.tenant = h.tenant AND c.page_id = h.page_id;
INSERT INTO view.page_text (tenant, page_id, tsv)
SELECT p.tenant, p.page_id, setweight(to_tsvector('simple', p.title), 'A')
  FROM page_hidden h JOIN view.page p USING (tenant, page_id)
ON CONFLICT (tenant, page_id) DO UPDATE SET tsv = EXCLUDED.tsv;

-- The reports that listed what those pages linked are built again by the worker.
INSERT INTO ops.projection_work (projection, tenant, partition, "offset", key)
SELECT 'report', h.tenant, max(h.partition), max(h."offset"), 'tenant'
  FROM page_hidden h
 WHERE EXISTS (SELECT 1 FROM view.report_state s WHERE s.tenant = h.tenant)
 GROUP BY h.tenant;

-- No cache keeps what those pages said (03 §9.6). An answer that drew the text, a list or a
-- page that transcludes it, carries its tenant's tag and no tag of the page's. An
-- Interface page of the primary wiki is a message of every wiki (0095 §2; 0126 A68), in
-- its answers and in the posts its L1 keeps under its L0 epoch (03 §12.1).
CREATE TEMPORARY TABLE tenant_told ON COMMIT DROP AS
SELECT tenant FROM page_hidden
 UNION
SELECT code FROM view.registry
 WHERE tenant = '' AND kind = 'tenant'
   AND EXISTS (SELECT 1 FROM page_hidden WHERE ns = 8);
INSERT INTO ops.visibility_epoch (tenant, epoch, l0_epoch)
SELECT tenant, 0, (extract(epoch FROM clock_timestamp()) * 1000000)::bigint FROM tenant_told
ON CONFLICT (tenant) DO UPDATE
   SET l0_epoch = greatest(ops.visibility_epoch.l0_epoch + 1, EXCLUDED.l0_epoch);
INSERT INTO ops.purge (tenant, tag, reason, partition, "offset")
SELECT tenant, 'page:' || page_id, 'acl', partition, "offset" FROM page_hidden
 UNION ALL
SELECT tenant, 'tenant:' || tenant, 'acl', NULL, NULL FROM tenant_told;
