-- sdkwork:migration
-- id: 0043_commerce_checkout_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Include the resolved organization scope in the checkout idempotency
--   uniqueness contract so an organization login and a tenant login (or two
--   organizations) of the same buyer can never collide on one Idempotency-Key.
-- reversible: true
-- rollback: down-migration (refuses while the same buyer has checkout sessions
--   for one idempotency key in more than one organization)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DROP INDEX IF EXISTS uk_checkout_session_idempotency;

CREATE UNIQUE INDEX IF NOT EXISTS uk_checkout_session_scope_idempotency
    ON commerce_checkout_session (tenant_id, organization_id, owner_user_id, idempotency_key);

COMMIT;
