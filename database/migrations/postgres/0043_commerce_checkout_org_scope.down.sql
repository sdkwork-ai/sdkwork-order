-- sdkwork:migration
-- id: 0043_commerce_checkout_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Restore the tenant + buyer checkout idempotency index when no buyer
--   holds the same idempotency key across more than one organization.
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
        FROM commerce_checkout_session
        GROUP BY tenant_id, owner_user_id, idempotency_key
        HAVING COUNT(DISTINCT organization_id) > 1
    ) THEN
        RAISE EXCEPTION 'cannot restore uk_checkout_session_idempotency while one buyer reused an idempotency key across organizations';
    END IF;
END
$$;

DROP INDEX IF EXISTS uk_checkout_session_scope_idempotency;

CREATE UNIQUE INDEX IF NOT EXISTS uk_checkout_session_idempotency
    ON commerce_checkout_session (tenant_id, owner_user_id, idempotency_key);

COMMIT;
