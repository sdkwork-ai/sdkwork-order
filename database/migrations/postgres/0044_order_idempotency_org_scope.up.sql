-- sdkwork:migration
-- id: 0044_order_idempotency_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Scope the shared command idempotency ledger key by the resolved
--   organization as well as the verified tenant, so an organization login and a
--   tenant login (or two organizations) never replay each other's response for
--   the same Idempotency-Key.
-- reversible: true
-- rollback: down-migration (refuses while one idempotency key exists in more
--   than one organization of the same tenant and scope)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DROP INDEX IF EXISTS idx_commerce_idempotency_key_scope;

CREATE UNIQUE INDEX IF NOT EXISTS idx_commerce_idempotency_key_scope
    ON commerce_idempotency_key (tenant_id, organization_id, scope, idempotency_key);

COMMIT;
