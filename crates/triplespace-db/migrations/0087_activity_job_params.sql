-- The feed holds only the public parameters of a job's event (ADR 0118 A32, A33; 09 §9.5).
--
-- A row written before the projection kept to the public list holds the event's parameters
-- whole: a start's source and options, a failure's error, the rejected lines. This brings
-- each such row to what the projection writes now, so that no rebuild is needed. The list
-- is the projection's (`JOB_PARAMS_SHOWN`); a row that holds none of the others is left
-- alone. Idempotent.

UPDATE view.activity a
   SET params = (SELECT coalesce(jsonb_object_agg(e.key, e.value), '{}'::jsonb)
                   FROM jsonb_each(a.params) e
                  WHERE e.key IN ('counts', 'by', 'reason', 'revert', 'reverted_by', 'skipped', 'idle'))
 WHERE a.log_type = 'job'
   AND jsonb_typeof(a.params) = 'object'
   AND EXISTS (SELECT 1 FROM jsonb_object_keys(a.params) k
                WHERE k NOT IN ('counts', 'by', 'reason', 'revert', 'reverted_by', 'skipped', 'idle'));
