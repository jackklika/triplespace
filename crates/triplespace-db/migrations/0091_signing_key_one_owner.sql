-- One actor owns a signing key (22 §1.2 rule 13; 0129 §1, A5; 0024 A32): the rule that a
-- key signs for one account on a tenant is this unique index, where it was a lock and a
-- read in the write path. A log from before 0024 A32 may hold one key registered by two
-- actors; such a copy signed for nobody, and its row goes: the row with the lowest
-- `(registered, actor_key)` stays, the actor that registered the key first. The
-- projection writes none for a later actor's record of a key that is held.
DELETE FROM view.signing_key AS later
 USING view.signing_key AS first
 WHERE first.tenant = later.tenant
   AND first.key_id = later.key_id
   AND (first.registered, first.actor_key) < (later.registered, later.actor_key);
DROP INDEX IF EXISTS view.signing_key_by_id;
CREATE UNIQUE INDEX IF NOT EXISTS signing_key_one_owner ON view.signing_key (tenant, key_id);
