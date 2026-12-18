-- sdkwork:migration
-- id: 0040_membership_seat_shrink_refund_execution
-- engine: postgres
-- module: sdkwork-order
-- purpose: Revert the dedicated seat-shrink partial refund execution link and
--   payment snapshot columns. Completed PSP refund evidence remains in payment.
-- reversible: true
-- rollback: down-migration
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: none.

BEGIN;

DROP INDEX IF EXISTS uk_order_refund_request_seat_shrink_obligation;
DROP INDEX IF EXISTS uk_order_refund_request_seat_shrink_request;

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_quote
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_quote_payment_snapshot;

ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_seat_shrink_link;
ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_purpose;
ALTER TABLE commerce_order_refund_request
    DROP COLUMN IF EXISTS membership_seat_refund_obligation_id;
ALTER TABLE commerce_order_refund_request
    DROP COLUMN IF EXISTS membership_seat_shrink_request_id;
ALTER TABLE commerce_order_refund_request
    DROP COLUMN IF EXISTS purpose;

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_status;
UPDATE commerce_membership_seat_refund_obligation
   SET status = 'pending_psp_unwired'
 WHERE status IN ('pending_psp', 'submitted');
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_status
    CHECK (status IN ('pending_psp_unwired', 'submitted', 'completed', 'failed'));

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS psp_idempotency_key;
ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS captured_currency_code;
ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS captured_amount_minor;
ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS provider_code;
ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS payment_method;
ALTER TABLE commerce_membership_seat_refund_obligation
    DROP COLUMN IF EXISTS payment_attempt_id;

ALTER TABLE commerce_membership_seat_refund_quote
    DROP COLUMN IF EXISTS captured_currency_code;
ALTER TABLE commerce_membership_seat_refund_quote
    DROP COLUMN IF EXISTS captured_amount_minor;
ALTER TABLE commerce_membership_seat_refund_quote
    DROP COLUMN IF EXISTS provider_code;
ALTER TABLE commerce_membership_seat_refund_quote
    DROP COLUMN IF EXISTS payment_method;
ALTER TABLE commerce_membership_seat_refund_quote
    DROP COLUMN IF EXISTS payment_attempt_id;

COMMIT;
