-- sdkwork:migration
-- id: 0042_commerce_cart_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Reverse the organization-scoped active-cart index. Refuses when one
--   user still has active carts in more than one organization, because restoring
--   the narrower tenant + buyer index would otherwise fail or force silent data
--   deletion.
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
        FROM commerce_cart
        WHERE status = 'active'
        GROUP BY tenant_id, owner_user_id
        HAVING COUNT(*) > 1
    ) THEN
        RAISE EXCEPTION 'cannot restore uk_commerce_cart_owner_active while one buyer has active carts in multiple organizations';
    END IF;
END
$$;

DROP INDEX IF EXISTS uk_commerce_cart_owner_scope_active;

CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_cart_owner_active
    ON commerce_cart (tenant_id, owner_user_id)
    WHERE status = 'active';

COMMIT;
