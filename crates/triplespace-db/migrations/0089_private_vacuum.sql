-- The erasure worker over `private` (01 §5.2; 03 §9.10; 0126 §2; 0013 A130): an erasure
-- that deletes a row of `private` (a binding's, a login's) queues the table as it queues
-- those of `log` and `view`, and the accounts service's role, which already updates and
-- deletes every row of the schema, vacuums it. The public API's role is given nothing
-- here: it has no privilege on `private`, and vacuums none of its tables.
GRANT MAINTAIN ON ALL TABLES IN SCHEMA private TO ts_accounts;
ALTER DEFAULT PRIVILEGES IN SCHEMA private GRANT MAINTAIN ON TABLES TO ts_accounts;
