-- sdkwork:migration
-- id: 0052_order_late_payment_baseline_contract
-- engine: postgres
-- module: order
-- purpose: Repair existing installations missing the durable late-payment
--   disposition queue used by the order compensation worker, and keep the
--   repaired fresh-install baseline contract aligned.
-- reversible: false
-- rollback: forward-fix (pending financial dispositions must remain durable)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

CREATE TABLE IF NOT EXISTS commerce_order_late_payment (
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    out_trade_no TEXT,
    payment_status TEXT NOT NULL,
    order_status TEXT NOT NULL,
    collected_amount NUMERIC(20, 0) CHECK (collected_amount >= 0),
    currency_code TEXT,
    settlement_amount_source TEXT NOT NULL DEFAULT 'unresolved'
        CHECK (settlement_amount_source IN ('order_total', 'payment_attempt', 'unresolved')),
    CHECK ((settlement_amount_source = 'unresolved') = (collected_amount IS NULL)),
    CHECK ((collected_amount IS NULL) = (currency_code IS NULL)),
    disposition TEXT NOT NULL DEFAULT 'pending'
        CHECK (disposition IN ('pending', 'refund_required', 'fulfillment_required', 'resolved', 'abandoned')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    leased_until TIMESTAMPTZ,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_action TEXT,
    resolution_evidence JSONB NOT NULL DEFAULT '{}'::jsonb
        CHECK (jsonb_typeof(resolution_evidence) = 'object'),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (tenant_id, organization_id, order_id)
);

CREATE INDEX IF NOT EXISTS idx_order_late_payment_due
    ON commerce_order_late_payment (next_attempt_at, tenant_id, organization_id, order_id)
    WHERE disposition IN ('pending', 'refund_required', 'fulfillment_required');

CREATE INDEX IF NOT EXISTS idx_order_late_payment_owner
    ON commerce_order_late_payment (tenant_id, organization_id, owner_user_id, created_at DESC, order_id);

COMMENT ON TABLE commerce_order_late_payment IS
    'Durable disposition queue for payments confirmed after the order reached a negative terminal state.';
COMMENT ON COLUMN commerce_order_late_payment.collected_amount IS
    'Collected amount in integer minor units, copied from the succeeded payment attempt.';

COMMIT;
