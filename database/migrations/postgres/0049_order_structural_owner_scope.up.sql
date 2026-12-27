-- sdkwork:migration
-- id: 0049_order_structural_owner_scope
-- engine: postgres
-- module: sdkwork-order
-- purpose: Make exchange currency rates, demand-claim timeline events, and
--   order cancellations owner-scoped by adding organization_id (and
--   tenant_id for exchange rates), backfilling from owning rule/claim/order
--   rows, and widening lookup indexes to bind exact
--   (tenant_id, organization_id) ownership (PAYMENT_SCOPE_SPEC.md section 5/7,
--   DATABASE_SPEC.md section 16.5).
-- reversible: false
-- rollback: forward-fix (reverting would drop owner attribution on audit and
--   exchange rows and re-introduce cross-owner index collisions)
-- transactional: true
-- lock: explicit
-- lock_timeout: 5s
-- statement_timeout: 60s

BEGIN;

ALTER TABLE commerce_exchange_currency_rate
    ADD COLUMN IF NOT EXISTS tenant_id TEXT NOT NULL DEFAULT '0';
ALTER TABLE commerce_exchange_currency_rate
    ADD COLUMN IF NOT EXISTS organization_id TEXT NOT NULL DEFAULT '0';
UPDATE commerce_exchange_currency_rate AS rate_row
SET tenant_id = rule.tenant_id,
    organization_id = rule.organization_id
FROM commerce_exchange_rule AS rule
WHERE rule.id = rate_row.rule_id
  AND (rate_row.tenant_id = '0' OR rate_row.organization_id = '0');
DROP INDEX IF EXISTS uk_exchange_currency_rate_pair;
CREATE UNIQUE INDEX IF NOT EXISTS uk_exchange_currency_rate_pair
    ON commerce_exchange_currency_rate (tenant_id, organization_id, rule_id, currency_code);
DROP INDEX IF EXISTS idx_exchange_currency_rate_rule;
CREATE INDEX IF NOT EXISTS idx_exchange_currency_rate_rule
    ON commerce_exchange_currency_rate (tenant_id, organization_id, rule_id);

ALTER TABLE commerce_demand_claim_event
    ADD COLUMN IF NOT EXISTS organization_id TEXT NOT NULL DEFAULT '0';
UPDATE commerce_demand_claim_event AS event
SET organization_id = claim.organization_id
FROM commerce_demand_claim AS claim
WHERE claim.id = event.claim_id
  AND claim.tenant_id = event.tenant_id
  AND event.organization_id = '0';
DROP INDEX IF EXISTS idx_commerce_demand_claim_event_claim;
CREATE INDEX IF NOT EXISTS idx_commerce_demand_claim_event_claim
    ON commerce_demand_claim_event (tenant_id, organization_id, claim_id, created_at ASC, id ASC);
DROP INDEX IF EXISTS idx_commerce_demand_claim_event_tenant_type;
CREATE INDEX IF NOT EXISTS idx_commerce_demand_claim_event_tenant_type
    ON commerce_demand_claim_event (tenant_id, organization_id, event_type, created_at DESC, id DESC);

ALTER TABLE commerce_order_cancellation
    ADD COLUMN IF NOT EXISTS organization_id TEXT NOT NULL DEFAULT '0';
UPDATE commerce_order_cancellation AS cancellation
SET organization_id = order_row.organization_id
FROM commerce_order AS order_row
WHERE order_row.id = cancellation.order_id
  AND order_row.tenant_id = cancellation.tenant_id
  AND cancellation.organization_id = '0';
DROP INDEX IF EXISTS idx_order_cancellation_order;
CREATE INDEX IF NOT EXISTS idx_order_cancellation_order
    ON commerce_order_cancellation (tenant_id, organization_id, order_id, status, created_at DESC, id DESC);

COMMIT;
