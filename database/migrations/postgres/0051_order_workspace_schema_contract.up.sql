-- sdkwork:migration
-- id: 0051_order_workspace_schema_contract
-- engine: postgres
-- module: order
-- purpose: Verify that order lifecycle work remains on the single canonical
--   workspace schema after fresh baseline execution.
-- reversible: false
-- rollback: forward-fix (search_path is the application schema boundary)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DO $$
BEGIN
    IF current_schema() IS DISTINCT FROM current_database() THEN
        RAISE EXCEPTION 'order lifecycle must run on the canonical workspace schema';
    END IF;
END
$$;

COMMIT;
