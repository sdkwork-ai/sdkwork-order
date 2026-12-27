-- sdkwork:migration
-- id: 0048_order_owner_aware_foreign_keys
-- engine: postgres
-- module: order
-- purpose: Make cart and membership seat-shrink/refund parent foreign keys
--   owner-aware by including tenant_id and organization_id alongside the
--   referenced parent id, and add the parent owner-inclusive id indexes
--   those constraints require (PAYMENT_SCOPE_SPEC.md section 3,
--   DATABASE_SPEC.md section 16.3).
-- reversible: false
-- rollback: forward-fix (reverting would re-introduce cross-owner parent
--   references; the owner-inclusive foreign keys are integrity evidence)
-- transactional: true
-- lock: explicit
-- lock_timeout: 5s
-- statement_timeout: 60s

BEGIN;

CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_cart_scope_id
    ON commerce_cart (tenant_id, organization_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_shrink_request_scope_id
    ON commerce_membership_seat_shrink_request (tenant_id, organization_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_quote_line_scope_id
    ON commerce_membership_seat_refund_quote_line (tenant_id, organization_id, id);

ALTER TABLE commerce_cart_item DROP CONSTRAINT IF EXISTS fk_commerce_cart_item_cart;
ALTER TABLE commerce_cart_item
    ADD CONSTRAINT fk_commerce_cart_item_cart
    FOREIGN KEY (tenant_id, organization_id, cart_id)
    REFERENCES commerce_cart (tenant_id, organization_id, id) ON DELETE CASCADE;

ALTER TABLE commerce_membership_seat_refund_quote DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_quote_request;
ALTER TABLE commerce_membership_seat_refund_quote
    ADD CONSTRAINT fk_commerce_membership_seat_refund_quote_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_quote_line DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_quote_line_request;
ALTER TABLE commerce_membership_seat_refund_quote_line
    ADD CONSTRAINT fk_commerce_membership_seat_refund_quote_line_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_obligation DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_request;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_obligation DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_quote_line;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_quote_line
    FOREIGN KEY (tenant_id, organization_id, quote_line_id)
    REFERENCES commerce_membership_seat_refund_quote_line (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

COMMIT;
