-- sdkwork:migration
-- id: 0045_after_sales_idempotency_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Restore the tenant-scoped after-sales idempotency indexes when no
--   idempotency key spans more than one organization of a tenant.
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
        FROM commerce_after_sales_request
        WHERE idempotency_key IS NOT NULL
        GROUP BY tenant_id, order_id, idempotency_key
        HAVING COUNT(DISTINCT organization_id) > 1
    ) THEN
        RAISE EXCEPTION 'cannot restore uk_after_sales_request_idempotency while one idempotency key spans organizations';
    END IF;
    IF EXISTS (
        SELECT 1
        FROM commerce_after_sales_return_shipment
        GROUP BY tenant_id, after_sales_id, idempotency_key
        HAVING COUNT(DISTINCT organization_id) > 1
    ) THEN
        RAISE EXCEPTION 'cannot restore idx_after_sales_return_shipment_idempotency while one idempotency key spans organizations';
    END IF;
END
$$;

DROP INDEX IF EXISTS uk_after_sales_request_scope_idempotency;

CREATE UNIQUE INDEX IF NOT EXISTS uk_after_sales_request_idempotency
    ON commerce_after_sales_request(tenant_id, order_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

DROP INDEX IF EXISTS uk_after_sales_return_shipment_scope_idempotency;

CREATE INDEX IF NOT EXISTS idx_after_sales_return_shipment_idempotency
    ON commerce_after_sales_return_shipment(tenant_id, after_sales_id, idempotency_key);

COMMIT;
