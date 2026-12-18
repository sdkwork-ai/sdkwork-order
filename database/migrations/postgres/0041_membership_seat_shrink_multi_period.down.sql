-- sdkwork:migration
-- id: 0041_membership_seat_shrink_multi_period
-- engine: postgres
-- module: sdkwork-order
-- purpose: Reverse only the additive multi-period structure. Committed
--   membership shrinks, frozen quotes and PSP refunds are financial evidence
--   and are never deleted by a down-migration.

BEGIN;

CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_request
    ON commerce_order_refund_request (tenant_id, membership_seat_shrink_request_id)
    WHERE membership_seat_shrink_request_id IS NOT NULL;

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_quote_line;
DROP INDEX IF EXISTS idx_commerce_membership_seat_refund_obligation_period;
DROP INDEX IF EXISTS uk_commerce_membership_seat_refund_obligation_line;

ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT uk_commerce_membership_seat_refund_obligation_request
    UNIQUE (tenant_id, request_id);

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS period_id,
    DROP COLUMN IF EXISTS quote_line_id;

DROP TABLE IF EXISTS commerce_membership_seat_refund_quote_line;

COMMIT;
