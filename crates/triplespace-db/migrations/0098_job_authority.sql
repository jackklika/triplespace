-- What a queued job may do (09 §9.5; 0118 §6; 0126 A78): beside the account that submitted
-- it, what the request had less than that account, the grants of its credential and what the
-- blocks on its address took, and the right it was submitted under. The job evaluates the
-- account anew when it runs and does no more than this leaves. The key and the address are
-- not kept. A row queued before the column was there has none: a job that writes for its
-- submitter is then failed and asked for again, and an export reads nothing hidden.
-- Idempotent.

ALTER TABLE ops.job_queue ADD COLUMN IF NOT EXISTS authority jsonb;
