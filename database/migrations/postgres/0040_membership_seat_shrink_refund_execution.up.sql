-- sdkwork:migration
-- id: 0040_membership_seat_shrink_refund_execution
-- engine: postgres
-- module: sdkwork-order
-- purpose: Link the dedicated team-seat-shrink partial refund request to the
--   frozen quote/obligation and persist the captured payment evidence needed to
--   submit exactly one PSP partial refund with a stable idempotency key.
-- reversible: true
-- rollback: down-migration - a completed PSP refund remains external evidence
--   and is not reversed.
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: pending_psp_unwired -> pending_psp. Existing quote rows without a
--   payment snapshot stay nullable and fail closed at execution.

BEGIN;

ALTER TABLE commerce_membership_seat_refund_quote
    ADD COLUMN IF NOT EXISTS payment_attempt_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_method TEXT,
    ADD COLUMN IF NOT EXISTS provider_code TEXT,
    ADD COLUMN IF NOT EXISTS captured_amount_minor BIGINT,
    ADD COLUMN IF NOT EXISTS captured_currency_code VARCHAR(3);

ALTER TABLE commerce_membership_seat_refund_obligation
    ADD COLUMN IF NOT EXISTS payment_attempt_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_method TEXT,
    ADD COLUMN IF NOT EXISTS provider_code TEXT,
    ADD COLUMN IF NOT EXISTS captured_amount_minor BIGINT,
    ADD COLUMN IF NOT EXISTS captured_currency_code VARCHAR(3),
    ADD COLUMN IF NOT EXISTS psp_idempotency_key TEXT;

ALTER TABLE commerce_order_refund_request
    ADD COLUMN IF NOT EXISTS purpose TEXT NOT NULL DEFAULT 'order_refund',
    ADD COLUMN IF NOT EXISTS membership_seat_shrink_request_id TEXT,
    ADD COLUMN IF NOT EXISTS membership_seat_refund_obligation_id TEXT;

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_status;
UPDATE commerce_membership_seat_refund_obligation
   SET status = 'pending_psp'
 WHERE status = 'pending_psp_unwired';
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_status
    CHECK (status IN ('pending_psp', 'submitted', 'completed', 'failed'));

ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_purpose;
ALTER TABLE commerce_order_refund_request
    ADD CONSTRAINT ck_commerce_order_refund_request_purpose
    CHECK (purpose IN ('order_refund', 'membership_seat_shrink'));
ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_seat_shrink_link;
ALTER TABLE commerce_order_refund_request
    ADD CONSTRAINT ck_commerce_order_refund_request_seat_shrink_link
    CHECK (
        (purpose = 'order_refund'
         AND membership_seat_shrink_request_id IS NULL
         AND membership_seat_refund_obligation_id IS NULL)
        OR
        (purpose = 'membership_seat_shrink'
         AND membership_seat_shrink_request_id IS NOT NULL
         AND membership_seat_refund_obligation_id IS NOT NULL)
    );

CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_request
    ON commerce_order_refund_request (tenant_id, membership_seat_shrink_request_id)
    WHERE membership_seat_shrink_request_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_obligation
    ON commerce_order_refund_request (tenant_id, membership_seat_refund_obligation_id)
    WHERE membership_seat_refund_obligation_id IS NOT NULL;

ALTER TABLE commerce_membership_seat_refund_quote
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_quote_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_quote
    ADD CONSTRAINT ck_commerce_membership_seat_refund_quote_payment_snapshot
    CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor = paid_amount_minor
         AND captured_currency_code = currency_code)
    );

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_payment_snapshot
    CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL
         AND psp_idempotency_key IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor >= amount_minor
         AND captured_currency_code = currency_code
         AND psp_idempotency_key IS NOT NULL)
    );

COMMIT;
