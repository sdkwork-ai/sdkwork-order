ALTER TABLE commerce_order_asset_refund_reversal
    ADD COLUMN IF NOT EXISTS refund_amount NUMERIC(20, 0);

ALTER TABLE commerce_order_asset_refund_reversal
    ADD CONSTRAINT ck_order_asset_refund_reversal_refund_amount
    CHECK (refund_amount IS NULL OR refund_amount > 0);
