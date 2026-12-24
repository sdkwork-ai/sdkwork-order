-- sdkwork:migration
-- id: 0042_commerce_cart_org_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Scope the buyer's single active cart to the resolved organization as
--   well as the verified tenant and buyer. An organization login and a tenant
--   login for the same user must never share or overwrite one cart row.
-- reversible: true
-- rollback: down-migration (restore the tenant + buyer active-cart index; a user
--   with two active organization carts cannot be collapsed safely, so the down
--   migration fails closed instead of deleting buyer state)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DROP INDEX IF EXISTS uk_commerce_cart_owner_active;

CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_cart_owner_scope_active
    ON commerce_cart (tenant_id, organization_id, owner_user_id)
    WHERE status = 'active';

COMMIT;
