-- The roles hold on the log what they use of it (ADR 0013 §4, A126; 03 §1.2). The migration
-- `0004_roles` gave the server, the accounts service, the notifier and the federation
-- service every privilege on every table of `log`. What each needs is less:
--
--   ts_server, ts_accounts   append, erase and compact: SELECT and INSERT on every table,
--                            UPDATE of a partition's `next_offset` and of what an erasure
--                            changes of a record, and DELETE of records, for compaction
--   ts_notify, ts_federation read
--
-- What an UPDATE or a DELETE may do is the triggers' to judge (scatter-log-postgres
-- `0005_append_only`). A table added to `log` later is append-only too, until the migration
-- that adds it grants more. triplespace_db::grants repeats these.

REVOKE INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA log FROM ts_notify, ts_federation;
REVOKE USAGE, UPDATE ON ALL SEQUENCES IN SCHEMA log FROM ts_notify, ts_federation;
REVOKE UPDATE, DELETE ON ALL TABLES IN SCHEMA log FROM ts_server, ts_accounts;
GRANT UPDATE (next_offset) ON log.partition TO ts_server, ts_accounts;
GRANT UPDATE (body, erased, erased_by), DELETE ON log.record TO ts_server, ts_accounts;
ALTER DEFAULT PRIVILEGES IN SCHEMA log REVOKE INSERT, UPDATE, DELETE ON TABLES FROM ts_notify, ts_federation;
ALTER DEFAULT PRIVILEGES IN SCHEMA log REVOKE USAGE, UPDATE ON SEQUENCES FROM ts_notify, ts_federation;
ALTER DEFAULT PRIVILEGES IN SCHEMA log REVOKE UPDATE, DELETE ON TABLES FROM ts_server, ts_accounts;

-- The record table of a new partition, as `0041_provision` made it but for the grants,
-- which are `triplespace_db::grants::grant_partition`'s: a bulk append copies into this
-- table by name, and everything else names `log.record`.
CREATE OR REPLACE FUNCTION log.create_record_table(p bigint) RETURNS void
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
DECLARE
  n text;
  t text;
BEGIN
  SELECT name INTO n FROM log.partition WHERE partition = p;
  IF NOT FOUND THEN
    RAISE EXCEPTION 'partition % is not registered', p;
  END IF;
  -- `scatter_log_postgres::ids::record_table`: the partition as 16 hex digits.
  t := 'record_' || lpad(to_hex(p), 16, '0');
  IF to_regclass('log.' || t) IS NOT NULL THEN
    RAISE EXCEPTION 'the record table of partition % exists', p;
  END IF;
  EXECUTE format(
    'CREATE TABLE log.%I PARTITION OF log.record FOR VALUES IN (%s) WITH (autovacuum_vacuum_scale_factor = 0.01, autovacuum_vacuum_insert_scale_factor = 0.01, autovacuum_analyze_scale_factor = 0.005, autovacuum_vacuum_cost_limit = 2000)',
    t, p);
  EXECUTE format('CREATE INDEX ON log.%I (key, "offset" DESC)', t);
  IF n = 'accounts' THEN
    EXECUTE format('REVOKE ALL ON log.%I FROM ts_server, ts_notify, ts_federation, ts_verify', t);
    EXECUTE format('GRANT SELECT, INSERT ON log.%I TO ts_accounts', t);
  ELSE
    EXECUTE format('GRANT SELECT, INSERT ON log.%I TO ts_server, ts_accounts', t);
    EXECUTE format('GRANT SELECT ON log.%I TO ts_notify, ts_federation, ts_verify', t);
  END IF;
END $$;
