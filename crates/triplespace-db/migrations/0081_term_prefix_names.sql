-- The prefix index of `view.term` leaves descriptions out (0082 A3; 03 §4.3). The search it
-- serves (03 §11.6) matches labels and aliases; descriptions were nearly half of its rows,
-- a fifth of its size, and never read. Every tenant's rows and the shared rows stay in it,
-- so mirrored entities are found as before.
--
-- The new index is built beside the old one, so that searches go on; edits wait until it
-- is there.

CREATE INDEX term_prefix_names ON view.term (tenant, lang, kind, lower(text) text_pattern_ops)
  WHERE kind <> 2;
DROP INDEX IF EXISTS view.term_prefix;
ALTER INDEX view.term_prefix_names RENAME TO term_prefix;
