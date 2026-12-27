-- sdkwork:migration
-- id: 0047_order_owner_inclusive_keys
-- engine: postgres
-- module: order
-- purpose: Make order business, idempotency, catalog, cart, fulfillment,
--   refund-request, and demand-claim uniqueness keys owner-inclusive by
--   including organization_id alongside tenant_id, and remove nullable
--   COALESCE(organization_id, '0') expressions from unique indexes
--   (PAYMENT_SCOPE_SPEC.md section 7, DATABASE_SPEC.md section 16.5).
--   No table or column is added; the contract table registries need no change.
-- reversible: false
-- rollback: forward-fix (reverting would re-introduce cross-owner key collisions
--   and tenant-wide uniqueness pools; an old owner-less unique key cannot be
--   re-established without dropping owner-separated data)
-- transactional: true
-- lock: explicit
-- lock_timeout: 5s
-- statement_timeout: 60s

BEGIN;

DROP INDEX IF EXISTS uk_account_value_package_code;
CREATE UNIQUE INDEX IF NOT EXISTS uk_account_value_package_code
    ON commerce_account_value_package (tenant_id, organization_id, package_code);

DROP INDEX IF EXISTS uk_account_value_package_idempotency;
CREATE UNIQUE INDEX IF NOT EXISTS uk_account_value_package_idempotency
    ON commerce_account_value_package (tenant_id, organization_id, idempotency_key);

DROP INDEX IF EXISTS uk_membership_order_active_purchase_intent;
CREATE UNIQUE INDEX IF NOT EXISTS uk_membership_order_active_purchase_intent
    ON commerce_order (tenant_id, organization_id, owner_user_id, subject, purchase_intent_key)
    WHERE purchase_intent_key IS NOT NULL
      AND status IN ('draft', 'pending', 'pending_payment', 'unpaid', 'wait_pay', 'created');

DROP INDEX IF EXISTS uk_order_owner_idempotency;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_owner_idempotency
    ON commerce_order (tenant_id, organization_id, owner_user_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

DROP INDEX IF EXISTS uk_order_refund_request_idempotency;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_idempotency
    ON commerce_order_refund_request (tenant_id, organization_id, owner_user_id, idempotency_key);

DROP INDEX IF EXISTS uk_order_withdrawal_request_idempotency;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_withdrawal_request_idempotency
    ON commerce_order_withdrawal_request (tenant_id, organization_id, owner_user_id, idempotency_key);

DROP INDEX IF EXISTS uk_recharge_package_idempotency;
CREATE UNIQUE INDEX IF NOT EXISTS uk_recharge_package_idempotency
    ON commerce_recharge_package (tenant_id, organization_id, idempotency_key);

DROP INDEX IF EXISTS uk_recharge_package_no;
CREATE UNIQUE INDEX IF NOT EXISTS uk_recharge_package_no
    ON commerce_recharge_package (tenant_id, organization_id, package_no);

DROP INDEX IF EXISTS uk_token_bank_plan_code;
CREATE UNIQUE INDEX IF NOT EXISTS uk_token_bank_plan_code
    ON commerce_token_bank_plan (tenant_id, organization_id, plan_code);

DROP INDEX IF EXISTS uk_token_bank_plan_idempotency;
CREATE UNIQUE INDEX IF NOT EXISTS uk_token_bank_plan_idempotency
    ON commerce_token_bank_plan (tenant_id, organization_id, idempotency_key);

DROP INDEX IF EXISTS uk_commerce_cart_item_cart_sku;
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_cart_item_cart_sku
    ON commerce_cart_item (tenant_id, organization_id, cart_id, sku_id);

DROP INDEX IF EXISTS uk_commerce_membership_seat_refund_obligation_line;
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_obligation_line
    ON commerce_membership_seat_refund_obligation (tenant_id, organization_id, quote_line_id)
    WHERE quote_line_id IS NOT NULL;

DROP INDEX IF EXISTS uk_fulfillment_order_type;
CREATE UNIQUE INDEX IF NOT EXISTS uk_fulfillment_order_type
    ON commerce_fulfillment_order (tenant_id, organization_id, order_id, fulfillment_type);

DROP INDEX IF EXISTS uk_order_refund_request_seat_shrink_obligation;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_obligation
    ON commerce_order_refund_request (tenant_id, organization_id, membership_seat_refund_obligation_id)
    WHERE membership_seat_refund_obligation_id IS NOT NULL;

DROP INDEX IF EXISTS uq_commerce_demand_claim_awarded_demand;
CREATE UNIQUE INDEX IF NOT EXISTS uq_commerce_demand_claim_awarded_demand
    ON commerce_demand_claim (tenant_id, organization_id, demand_id)
    WHERE status IN ('accepted', 'in_delivery', 'delivered', 'completed');

DROP INDEX IF EXISTS uq_commerce_demand_claim_bidder_demand;
CREATE UNIQUE INDEX IF NOT EXISTS uq_commerce_demand_claim_bidder_demand
    ON commerce_demand_claim (tenant_id, organization_id, demand_id, bidder_user_id);

COMMIT;
