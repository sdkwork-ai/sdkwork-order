ALTER TABLE commerce_order_promotion_settlement_retry
    ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'retrying'
    CHECK (status IN ('retrying', 'failed'));
