-- The database refuses to rewrite the log (ADR 0013 §2, A126; 03 §2.4). What a record says
-- is written once: a later statement may take parts of its body away, which is an erasure,
-- or delete it from a partition whose history is `latest`, which is a compaction, and
-- nothing else. The tree, the checkpoints and the manifests are written once whole. These
-- are triggers, not grants, because an erasure and a compaction need `UPDATE` and `DELETE`
-- on the same tables, and because they hold the owner too, which a small install connects
-- as. A condition decides in the statement itself whether there is anything to refuse, so an
-- append, which moves `next_offset`, calls no function. Idempotent.
--
-- Not judged here: whether an insert is at the partition's next offset, which the tree
-- shows, and whether a new body is the old one with parts taken away, which the record's
-- commitment shows on every read. An erased tenant's tables are dropped, which no trigger
-- sees; its other rows may go once its record table is gone.

CREATE OR REPLACE FUNCTION log.refuse_rewrite() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  RAISE EXCEPTION 'log-append-only: % on log.% is refused: %', TG_OP, TG_TABLE_NAME, TG_ARGV[0]
    USING ERRCODE = 'LOGAO';
END $$;

CREATE OR REPLACE FUNCTION log.refuse_delete() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF EXISTS (SELECT 1 FROM log.partition p
             WHERE p.partition = OLD.partition AND p.history = 'latest') THEN
    RETURN OLD;
  END IF;
  RAISE EXCEPTION 'log-append-only: DELETE on log.% is refused: only a partition whose history is `latest` is compacted', TG_TABLE_NAME
    USING ERRCODE = 'LOGAO';
END $$;

-- Row triggers on `log.record` are copied to every partition's table, those created later
-- included, so a statement that names the table of one partition is judged as well. The
-- body may change where a part is newly erased; the mask's top bit, its sign, stands for
-- every part from the sixteenth on, so with it set another may be erased and not show.
CREATE OR REPLACE TRIGGER append_only_update BEFORE UPDATE ON log.record FOR EACH ROW
WHEN ((OLD.partition, OLD."offset", OLD.appended_at, OLD.payload_type, OLD.key, OLD.commitment,
       OLD.revid, OLD.logid, OLD.page_id, OLD.header, OLD.leaf)
        IS DISTINCT FROM
      (NEW.partition, NEW."offset", NEW.appended_at, NEW.payload_type, NEW.key, NEW.commitment,
       NEW.revid, NEW.logid, NEW.page_id, NEW.header, NEW.leaf)
   OR (OLD.erased & ~NEW.erased) <> 0
   OR (OLD.erased = NEW.erased AND OLD.erased >= 0 AND OLD.body IS DISTINCT FROM NEW.body))
EXECUTE FUNCTION log.refuse_rewrite('a record is changed only by erasing parts of its body');

CREATE OR REPLACE TRIGGER append_only_delete BEFORE DELETE ON log.record FOR EACH ROW
EXECUTE FUNCTION log.refuse_delete();

-- The registry row: `next_offset` moves forward, and an `origin` not yet known is filled in.
CREATE OR REPLACE TRIGGER append_only_update BEFORE UPDATE ON log.partition FOR EACH ROW
WHEN (NEW.next_offset < OLD.next_offset
   OR (OLD.origin IS NOT NULL AND NEW.origin IS DISTINCT FROM OLD.origin)
   OR (OLD.partition, OLD.tenant, OLD.name, OLD.graph_iri, OLD.history, OLD.integrity,
       OLD.export, OLD.segment_k, OLD.hash)
        IS DISTINCT FROM
      (NEW.partition, NEW.tenant, NEW.name, NEW.graph_iri, NEW.history, NEW.integrity,
       NEW.export, NEW.segment_k, NEW.hash))
EXECUTE FUNCTION log.refuse_rewrite('a partition is fixed when it is created, and its size only grows');

CREATE OR REPLACE TRIGGER append_only_delete BEFORE DELETE ON log.partition FOR EACH ROW
WHEN (to_regclass('log.record_' || lpad(to_hex(OLD.partition), 16, '0')) IS NOT NULL)
EXECUTE FUNCTION log.refuse_rewrite('its record table is still there');

CREATE OR REPLACE TRIGGER append_only_update BEFORE UPDATE ON log.merkle_node FOR EACH ROW
EXECUTE FUNCTION log.refuse_rewrite('a node of the tree is written once');
CREATE OR REPLACE TRIGGER append_only_delete BEFORE DELETE ON log.merkle_node FOR EACH ROW
WHEN (to_regclass('log.record_' || lpad(to_hex(OLD.partition), 16, '0')) IS NOT NULL)
EXECUTE FUNCTION log.refuse_rewrite('its partition''s record table is still there');

CREATE OR REPLACE TRIGGER append_only_update BEFORE UPDATE ON log.checkpoint FOR EACH ROW
EXECUTE FUNCTION log.refuse_rewrite('a checkpoint is signed once');
CREATE OR REPLACE TRIGGER append_only_delete BEFORE DELETE ON log.checkpoint FOR EACH ROW
WHEN (to_regclass('log.record_' || lpad(to_hex(OLD.partition), 16, '0')) IS NOT NULL)
EXECUTE FUNCTION log.refuse_rewrite('its partition''s record table is still there');

CREATE OR REPLACE TRIGGER append_only_update BEFORE UPDATE ON log.segment_manifest FOR EACH ROW
EXECUTE FUNCTION log.refuse_rewrite('a manifest is signed once');
CREATE OR REPLACE TRIGGER append_only_delete BEFORE DELETE ON log.segment_manifest FOR EACH ROW
WHEN (to_regclass('log.record_' || lpad(to_hex(OLD.partition), 16, '0')) IS NOT NULL)
EXECUTE FUNCTION log.refuse_rewrite('its partition''s record table is still there');

CREATE OR REPLACE TRIGGER append_only_truncate BEFORE TRUNCATE ON log.partition
EXECUTE FUNCTION log.refuse_rewrite('the log is not emptied');
CREATE OR REPLACE TRIGGER append_only_truncate BEFORE TRUNCATE ON log.record
EXECUTE FUNCTION log.refuse_rewrite('the log is not emptied');
CREATE OR REPLACE TRIGGER append_only_truncate BEFORE TRUNCATE ON log.merkle_node
EXECUTE FUNCTION log.refuse_rewrite('the log is not emptied');
CREATE OR REPLACE TRIGGER append_only_truncate BEFORE TRUNCATE ON log.checkpoint
EXECUTE FUNCTION log.refuse_rewrite('the log is not emptied');
CREATE OR REPLACE TRIGGER append_only_truncate BEFORE TRUNCATE ON log.segment_manifest
EXECUTE FUNCTION log.refuse_rewrite('the log is not emptied');
