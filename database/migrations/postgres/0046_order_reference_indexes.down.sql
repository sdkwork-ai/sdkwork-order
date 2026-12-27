-- sdkwork:migration
-- id: 0046_order_reference_indexes
-- engine: postgres
-- module: order
-- purpose: Revert the reference/tenant supporting indexes.
-- reversible: true
-- rollback: down-migration
-- transactional: false
-- lock: share-update-exclusive (DROP INDEX CONCURRENTLY does not block reads/writes)
-- lock_timeout: 5s
-- statement_timeout: 60min

SET lock_timeout = '5s';
SET statement_timeout = '60min';

DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_after_sales_request_item_tenant_scope;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_after_sales_event_after_sales_id;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_after_sales_return_shipment_after_sales_id;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_shipment_tracking_event_tenant_scope;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_cart_item_tenant_scope;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_membership_seat_refund_quote_tenant_scope;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_membership_seat_refund_obligation_request_id;
DROP INDEX CONCURRENTLY IF EXISTS idx_commerce_membership_seat_refund_quote_line_request_id;
