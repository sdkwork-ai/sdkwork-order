-- sdkwork:migration
-- id: 0054_order_schema_qualifier_contract
-- engine: postgres
-- module: order
-- purpose: Record the forward migration paired with baseline schema-qualifier
--   normalization and verify that normalized order tables resolve in the
--   active installation schema.
-- reversible: false
-- rollback: forward-fix (the baseline now uses installation-schema-relative names)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DO $$
BEGIN
    IF current_schema() IS NULL OR to_regclass('commerce_order') IS NULL THEN
        RAISE EXCEPTION 'order schema-qualifier contract failed: commerce_order does not resolve in the active schema';
    END IF;
END
$$;

COMMIT;
