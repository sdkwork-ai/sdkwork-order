-- sdkwork:migration
-- id: 0046_order_reference_indexes
-- engine: postgres
-- module: order
-- purpose: Add leading supporting indexes for reference/foreign-key columns
--   and tenant-leading indexes for tenant-scoped tables without one
--   (DATABASE_SPEC.md sections 10.1 and 10.2, DB180).
-- reversible: true
-- rollback: down-migration
-- transactional: false
-- lock: share-update-exclusive (concurrent builds; does not block reads/writes)
-- lock_timeout: 5s
-- statement_timeout: 60min
--
-- Run each statement outside a transaction (CREATE INDEX CONCURRENTLY is
-- rejected inside one). An interrupted build may leave an invalid index; drop
-- that exact invalid index and rerun.

SET lock_timeout = '5s';
SET statement_timeout = '60min';

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_after_sales_request_item_tenant_scope
    ON commerce_after_sales_request_item (tenant_id, id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_after_sales_event_after_sales_id
    ON commerce_after_sales_event (after_sales_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_after_sales_return_shipment_after_sales_id
    ON commerce_after_sales_return_shipment (after_sales_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_shipment_tracking_event_tenant_scope
    ON commerce_shipment_tracking_event (tenant_id, id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_cart_item_tenant_scope
    ON commerce_cart_item (tenant_id, id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_membership_seat_refund_quote_tenant_scope
    ON commerce_membership_seat_refund_quote (tenant_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_request_id
    ON commerce_membership_seat_refund_obligation (request_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_request_id
    ON commerce_membership_seat_refund_quote_line (request_id);
