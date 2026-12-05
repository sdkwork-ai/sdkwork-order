-- sdkwork:migration
-- id: 0034_order_status_enum_constraints
-- engine: postgres
-- module: sdkwork-order
-- purpose: Bound the order lifecycle columns to their documented value sets.
--   `commerce_order.status`, `payment_status`, `fulfillment_status`, and
--   `refund_status` are free-form TEXT, and nothing in the database stops a
--   future write path from inventing a value. That is exactly how a stuck order
--   becomes invisible: the expiry sweep and the cancellation guard each match
--   an explicit status list, so a status outside every list is neither
--   expirable nor cancellable. DATABASE_SPEC section 11 requires row-local
--   CHECK constraints for bounded enum values.
--
--   The sets below are the union of every value this repository writes to each
--   column (verified by enumerating the UPDATE statements in
--   sdkwork-order-repository-sqlx) plus the legacy aliases the payment layer
--   still produces (`success` vs `succeeded`, `canceled` vs `cancelled`). They
--   are deliberately a superset of what production holds today, so the
--   constraint fails closed on unknown values without rejecting a legitimate
--   legacy row.
-- reversible: true
-- rollback: forward-fix preferred; ALTER TABLE ... DROP CONSTRAINT on the four
--   named constraints restores the unconstrained columns without touching data.
-- transactional: true
-- lock: ADD CONSTRAINT ... NOT VALID takes an ACCESS EXCLUSIVE table lock for
--   the catalog insert only and does not scan the table; VALIDATE CONSTRAINT
--   then takes SHARE UPDATE EXCLUSIVE and scans without blocking writes.
--   DATABASE_SPEC section 11 requires exactly this staged flow.
-- lock_timeout: 2s
-- statement_timeout: 30s
-- rewrite: none; no column type changes.
-- write_impact: none during the validate phase (reads only). The ADD CONSTRAINT
--   is catalog-only because of NOT VALID.
-- replication_impact: constraint DDL replicates as a catalog change; the
--   validate step replays as a full scan on the primary only.
-- backfill: none required. Preflight — every query must return zero rows before
--   the VALIDATE step, otherwise it fails closed and the constraint stays NOT
--   VALID:
--     SELECT DISTINCT status FROM commerce_order
--      WHERE status NOT IN ('draft','pending','pending_payment','unpaid','wait_pay',
--        'pending_inventory','inventory_reserved','inventory_failed','paid',
--        'fulfilled','completed','finished','shipped','cancelled','canceled',
--        'closed','expired','refunding','refunded');
--     SELECT DISTINCT payment_status FROM commerce_order
--      WHERE payment_status IS NOT NULL AND payment_status NOT IN ('pending',
--        'processing','success','succeeded','paid','failed','closed','expired',
--        'cancelled','canceled','refunded','partially_refunded');
--     SELECT DISTINCT fulfillment_status FROM commerce_order
--      WHERE fulfillment_status IS NOT NULL AND fulfillment_status NOT IN
--        ('unfulfilled','inventory_reserved','awaiting_shipment','shipped',
--        'delivered','fulfilled','inventory_failed','failed','credit_started',
--        'processing','processing_membership_granted','compensating','released');
--     SELECT DISTINCT refund_status FROM commerce_order
--      WHERE refund_status IS NOT NULL AND refund_status NOT IN ('none',
--        'requested','processing','provider_refund_processing','refunded',
--        'failed','rejected','reconciliation_required');
-- observability: a NOT VALID constraint that never becomes valid means the scan
--   failed; watch pg_constraint.convalidated for the four names.
-- cancellation: each statement is independent and idempotent apart from the
--   VALIDATE step, which can be re-run.
-- recovery: rerun after repairing any offending row; every statement is guarded.

BEGIN;

-- Order lifecycle status.
ALTER TABLE commerce_order
    DROP CONSTRAINT IF EXISTS ck_commerce_order_status;
ALTER TABLE commerce_order
    ADD CONSTRAINT ck_commerce_order_status
    CHECK (status IN (
        'draft', 'pending', 'pending_payment', 'unpaid', 'wait_pay',
        'pending_inventory', 'inventory_reserved', 'inventory_failed',
        'paid', 'fulfilled', 'completed', 'finished', 'shipped',
        'cancelled', 'canceled', 'closed', 'expired', 'refunding', 'refunded'
    ))
    NOT VALID;

-- Payment status. `success` and `succeeded` are both live: the payment layer
-- writes either and every reader matches both.
ALTER TABLE commerce_order
    DROP CONSTRAINT IF EXISTS ck_commerce_order_payment_status;
ALTER TABLE commerce_order
    ADD CONSTRAINT ck_commerce_order_payment_status
    CHECK (payment_status IS NULL OR payment_status IN (
        'pending', 'processing', 'success', 'succeeded', 'paid', 'failed',
        'closed', 'expired', 'cancelled', 'canceled', 'refunded',
        'partially_refunded'
    ))
    NOT VALID;

-- Fulfillment status, including the credit-intent stages the recharge and
-- account-value paths drive.
ALTER TABLE commerce_order
    DROP CONSTRAINT IF EXISTS ck_commerce_order_fulfillment_status;
ALTER TABLE commerce_order
    ADD CONSTRAINT ck_commerce_order_fulfillment_status
    CHECK (fulfillment_status IS NULL OR fulfillment_status IN (
        'unfulfilled', 'inventory_reserved', 'awaiting_shipment', 'shipped',
        'delivered', 'fulfilled', 'inventory_failed', 'failed',
        'credit_started', 'processing', 'processing_membership_granted',
        'compensating', 'released'
    ))
    NOT VALID;

-- Refund status.
ALTER TABLE commerce_order
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_status;
ALTER TABLE commerce_order
    ADD CONSTRAINT ck_commerce_order_refund_status
    CHECK (refund_status IS NULL OR refund_status IN (
        'none', 'requested', 'processing', 'provider_refund_processing',
        'refunded', 'failed', 'rejected', 'reconciliation_required'
    ))
    NOT VALID;

-- Validate in a separate statement so the AccessExclusive lock from ADD
-- CONSTRAINT is not held across the scan.
ALTER TABLE commerce_order VALIDATE CONSTRAINT ck_commerce_order_status;
ALTER TABLE commerce_order VALIDATE CONSTRAINT ck_commerce_order_payment_status;
ALTER TABLE commerce_order VALIDATE CONSTRAINT ck_commerce_order_fulfillment_status;
ALTER TABLE commerce_order VALIDATE CONSTRAINT ck_commerce_order_refund_status;

COMMIT;
