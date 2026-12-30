-- The update streams that may still hold what a restriction hides begin a new epoch (ADR
-- 0126 A49, A51; 09 §9.7; 02 §6.3).
--
-- Until now a read restriction on an entity, or on a set, took the entity itself out of the
-- stream and no other: the deltas stored for an item an inverse rule projected its
-- statement onto still name it, and those of the other members of its cluster may hold
-- what it said, in the body they share. A restriction written from now on withdraws them
-- too, before it is answered. For one written before, each tenant that has such a
-- restriction and a filled stream gets a fill, as one on a namespace does
-- (`triplespace_projections::rdf_work::refill`): it empties what the stream stored, and a
-- consumer finds the epoch changed and reads a dump again. A stream that is not filled is
-- emptied by the fill it waits for. Idempotent: run again, it begins another epoch.

WITH begun AS (
  UPDATE ops.tenant_epoch t
     SET filled = false, fill_at = NULL, fill_start = NULL
   WHERE t.enabled AND t.filled AND NOT t.loading
     AND EXISTS (SELECT 1 FROM view.acl a
                  WHERE a.tenant = t.tenant AND a.restrictions ? 'read'
                    AND (a.target LIKE 'acl:entity:%' OR a.target LIKE 'acl:set:%'))
  RETURNING t.tenant)
INSERT INTO ops.projection_work (projection, tenant, partition, "offset", key)
SELECT 'rdf_delta', tenant, 0, 0, '0:*' FROM begun;
