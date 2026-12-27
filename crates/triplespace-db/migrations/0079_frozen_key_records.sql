-- A frozen tenant's `config` takes `key:` records (01 §4.3; 08 §6.3; 0111 A4). A rotation
-- appends its record to every tenant's `config` in one transaction, so one frozen or
-- deleted tenant would otherwise stop the whole instance from leaving a key, a leaked one
-- included; and a tenant passed over would have a key chain that stops at a key the
-- instance has left. Every other record of a frozen tenant is refused as before. The
-- triggers `log.set_frozen` attached call this function by name, so they take it at once.
CREATE OR REPLACE FUNCTION log.refuse_frozen() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.payload_type = 'scatter:v0/config' AND starts_with(NEW.key, 'key:')
     AND EXISTS (SELECT 1 FROM log.partition p
                 WHERE p.partition = NEW.partition AND p.name = 'config') THEN
    RETURN NEW;
  END IF;
  RAISE EXCEPTION 'ts-tenant-frozen: the tenant is frozen; it takes no writes'
    USING ERRCODE = 'TSFRZ';
END $$;
