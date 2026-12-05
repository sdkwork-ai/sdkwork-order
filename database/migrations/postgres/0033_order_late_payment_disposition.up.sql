-- sdkwork:migration
-- id: 0033_order_late_payment_disposition
-- engine: postgres
-- module: sdkwork-order
-- purpose: Give a late payment a durable owner.
--   A payment can be confirmed after its order already reached a negative
--   terminal state (cancelled / closed / expired). Today the order keeps its
--   terminal status, fulfillment is suppressed, and one audit event is written
--   as `payment_succeeded_after_terminal`. Nothing then owns the collected
--   money: the compensation claim selects candidates by
--   `order.payment_status <> 'success'`, which that order has just stopped
--   satisfying, so no worker can ever pick it up again. The funds sit outside
--   any reconciliation loop until a human notices.
--   This table is the durable disposition queue for exactly those orders. A
--   row is inserted in the same transaction that confirms the late payment, so
--   the queue can never disagree with the order state. A claimer leases a row
--   with `FOR UPDATE SKIP LOCKED`, a worker resolves it (`refund_required` or
--   `fulfillment_required`), and the row reaches a terminal `resolved` /
--   `abandoned` state only with evidence recorded on the row.
-- reversible: true
-- rollback: forward-fix preferred. Restoring the pre-0033 behaviour means
--   dropping commerce_order_late_payment, which touches no order or payment row
--   (the table is a side ledger keyed by an order that still carries its own
--   terminal status), but it reopens the silent gap in which late payments have
--   no owner. Export the queue first:
--     COPY (SELECT * FROM commerce_order_late_payment) TO '/dev/stdout' CSV HEADER;
--   then DROP TABLE commerce_order_late_payment; only after operations accepts
--   that late payments need no automated escalation again.
-- transactional: true
-- lock: CREATE TABLE and CREATE INDEX take no lock on commerce_order; the new
--   table is empty at creation.
-- lock_timeout: 2s
-- statement_timeout: 30s
-- rewrite: none; new table only.
-- write_impact: one extra INSERT in the payment-settlement transaction for the
--   rare late-payment case only; normal settlement is unaffected.
-- replication_impact: ordinary table DDL.
-- backfill: none. Existing exposure is verified separately:
--     SELECT COUNT(*) FROM commerce_order
--     WHERE LOWER(COALESCE(status,'')) IN ('cancelled','canceled','closed','expired')
--       AND LOWER(COALESCE(payment_status,'')) IN ('success','succeeded','paid');
--   a non-zero result must be reconciled by hand before relying on the queue.
-- observability: alert on any non-terminal row older than one hour, and on any
--   growth of `commerce_order_event.event_type = 'payment_succeeded_after_terminal'`.
-- cancellation: the migration is a single transaction; an interrupted run leaves
--   no partial table.
-- recovery: rerun this idempotent migration (all statements are guarded).

BEGIN;

CREATE TABLE IF NOT EXISTS commerce_order_late_payment (
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    out_trade_no TEXT,
    payment_status TEXT NOT NULL,
    -- Status the order held when the late payment arrived.
    order_status TEXT NOT NULL,
    -- Collected amount in integer minor units, together with its currency.
    -- `settlement_amount_source` states where that pair came from, because the
    -- presence of a value is a data fact, not a guess:
    --   `order_total`    - the order's captured `order_total` breakdown, the
    --                      amount the order was priced at;
    --   `payment_attempt`- the succeeded payment attempt after database repair
    --                      (see `recovery` below);
    --   `unresolved`     - neither is available yet, so the disposition cannot
    --                      name a disbursement amount and a worker must resolve
    --                      it before acting. The row is still queued, never
    --                      silently dropped.
    collected_amount NUMERIC(20, 0) CHECK (collected_amount >= 0),
    currency_code TEXT,
    settlement_amount_source TEXT NOT NULL DEFAULT 'unresolved'
        CHECK (settlement_amount_source IN ('order_total', 'payment_attempt', 'unresolved')),
    -- Amount, currency, and provenance move together or not at all.
    CHECK ((settlement_amount_source = 'unresolved') = (collected_amount IS NULL)),
    CHECK ((collected_amount IS NULL) = (currency_code IS NULL)),
    disposition TEXT NOT NULL DEFAULT 'pending'
        CHECK (disposition IN ('pending', 'refund_required', 'fulfillment_required', 'resolved', 'abandoned')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    -- Lease expiry. A claimer sets this into the future; the row becomes
    -- claimable again once the lease lapses, so a crashed worker cannot strand
    -- a disposition.
    leased_until TIMESTAMPTZ,
    -- Fairness and backoff: a failing row is pushed into the future instead of
    -- being retried in a hot loop.
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_action TEXT,
    resolution_evidence JSONB NOT NULL DEFAULT '{}'::jsonb
        CHECK (jsonb_typeof(resolution_evidence) = 'object'),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- One disposition per order: the insert is idempotent on replay.
    PRIMARY KEY (tenant_id, organization_id, order_id)
);

-- Claim query: due, unleased rows, oldest first. Serves
-- `FOR UPDATE SKIP LOCKED` scans by the worker only.
CREATE INDEX IF NOT EXISTS idx_order_late_payment_due
    ON commerce_order_late_payment (next_attempt_at, tenant_id, organization_id, order_id)
    WHERE disposition IN ('pending', 'refund_required', 'fulfillment_required');

-- Owner/operations read path: "late payments for this buyer".
CREATE INDEX IF NOT EXISTS idx_order_late_payment_owner
    ON commerce_order_late_payment (tenant_id, organization_id, owner_user_id, created_at DESC, order_id);

COMMENT ON TABLE commerce_order_late_payment IS
    'Durable disposition queue for payments confirmed after the order reached a negative terminal state.';
COMMENT ON COLUMN commerce_order_late_payment.collected_amount IS
    'Collected amount in integer minor units, copied from the succeeded payment attempt.';

COMMIT;
