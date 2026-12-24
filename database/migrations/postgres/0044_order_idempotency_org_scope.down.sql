-- sdkwork:migration
-- id: 0044_order_idempotency_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Restore the tenant + scope + key idempotency index when no key is
--   shared across organizations.
-- reversible: true
-- rollback: forward-fix
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DO $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM commerce_idempotency_key
        GROUP BY tenant_id, scope, idempotency_key
        HAVING COUNT(DISTINCT organization_id) > 1
    ) THEN
        RAISE EXCEPTION 'cannot restore idx_commerce_idempotency_key_scope while one idempotency key spans organizations';
    END IF;
END
$$;

DROP INDEX IF EXISTS idx_commerce_idempotency_key_scope;

CREATE UNIQUE INDEX IF NOT EXISTS idx_commerce_idempotency_key_scope
    ON commerce_idempotency_key (tenant_id, scope, idempotency_key);

COMMIT;
