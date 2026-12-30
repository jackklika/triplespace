-- The activity table holds a row for each act and for nothing else (0126 A66; 03 §9.10).
--
-- An erasure wrote a row for each record it took a part of, whatever the record. The record
-- of a setting, a link, a binding, a login or an uploaded version is no act the table
-- lists, and a rebuild gives it no row, but the erasure gave it one: a time and a position,
-- with a setting's comment and who set it where its content alone went. This deletes those
-- rows. Only an erased record can have one. Idempotent.

DELETE FROM view.activity a
 USING log.record r
 WHERE r.partition = a.partition
   AND r."offset" = a."offset"
   AND r.erased <> 0
   AND r.payload_type IN ('scatter:v0/config', 'scatter:v0/link-account', 'scatter:v0/binding',
                          'scatter:v0/login', 'scatter:v0/upload');
