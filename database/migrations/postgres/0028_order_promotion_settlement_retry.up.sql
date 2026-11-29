-- Durable promotion settlement retry. A unique order task is upserted after a
-- confirmed payment; the compensation worker retries with bounded backoff.
CREATE TABLE IF NOT EXISTS commerce_order_promotion_settlement_retry (
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    out_trade_no TEXT,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TIMESTAMPTZ NOT NULL,
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (tenant_id, organization_id, order_id)
);

CREATE INDEX IF NOT EXISTS idx_order_promotion_retry_due
    ON commerce_order_promotion_settlement_retry (next_attempt_at, tenant_id, organization_id, order_id);
