-- The update stream's fill has a second pass (ADR 0032 A25; 09 §9.7; 03 §4.11).
--
-- After a tenant's own entities, a fill records the shared entities that the tenant hides
-- and holds no row of, so that the shared stream's deltas for them stay out of the
-- tenant's stream from the fill on. `fill_shared` says that a fill under way has reached
-- that pass, where `fill_at` is the last shared entity ID it recorded. Idempotent.

ALTER TABLE ops.tenant_epoch ADD COLUMN IF NOT EXISTS fill_shared boolean NOT NULL DEFAULT false;
