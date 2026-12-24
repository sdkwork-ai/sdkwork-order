-- sdkwork:migration
-- id: 0045_after_sales_idempotency_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Bind after-sales request and return-shipment idempotency uniqueness
--   to the resolved organization scope. An organization login and a tenant
--   login (or two organizations) sharing the same client key must never replay
--   or collide with another scope's after-sales state, and the replay reads are
--   scoped by the same organization predicate.
-- reversible: true
-- rollback: down-migration (restore the superseded indexes when no idempotency
--   key spans more than one organization of a tenant)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DROP INDEX IF EXISTS uk_after_sales_request_idempotency;

CREATE UNIQUE INDEX IF NOT EXISTS uk_after_sales_request_scope_idempotency
    ON commerce_after_sales_request(tenant_id, organization_id, order_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

DROP INDEX IF EXISTS idx_after_sales_return_shipment_idempotency;

CREATE UNIQUE INDEX IF NOT EXISTS uk_after_sales_return_shipment_scope_idempotency
    ON commerce_after_sales_return_shipment(tenant_id, organization_id, after_sales_id, idempotency_key);

COMMIT;
