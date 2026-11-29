-- Durable, per-refund asset reversal reservations. The row is committed before
-- the ledger call so concurrent partial refunds serialize their cumulative
-- calculation and a crash leaves an exactly replayable pending reversal.
CREATE TABLE IF NOT EXISTS commerce_order_asset_refund_reversal (
    refund_id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    payment_attempt_id TEXT NOT NULL,
    asset_amount NUMERIC(38, 0) NOT NULL CHECK (asset_amount >= 0),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'applied')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    applied_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_order_asset_refund_reversal_order
    ON commerce_order_asset_refund_reversal (tenant_id, organization_id, order_id, status);
