-- A name belongs to the issuer that gave it (0007 §1): beside the tenant's own Alice stand
-- the Alices of every wiki its imported pages came from. `local` marks the tenant's own
-- accounts, those of its issuer code (and in the farm's rows, '', the farm code's), for
-- every lookup by name to ask for. The actor projection writes it (0013 A129; 03 §4.5).
--
-- `actor_local_name` said `issuer = 'local'`, which no row has had since issuer codes were
-- derived (0079 §1), so it held nothing. It is over the exact name, as MediaWiki's is: a wiki
-- being adopted may have both Alice and ALICE. That a new name differs from the others by
-- more than case is checked where the name is chosen (19 §2.3).

ALTER TABLE view.actor ADD COLUMN IF NOT EXISTS local boolean NOT NULL DEFAULT false;

UPDATE view.actor a SET local = true
  FROM view.registry r
 WHERE r.tenant = ''
   AND ((r.kind = 'tenant' AND r.code = a.tenant AND r.config->>'issuer' = a.issuer)
     OR (r.kind = 'farm' AND a.tenant = '' AND r.config->>'code' = a.issuer));

DROP INDEX IF EXISTS view.actor_local_name;
CREATE UNIQUE INDEX actor_local_name ON view.actor (tenant, name)
  WHERE local AND name IS NOT NULL;
