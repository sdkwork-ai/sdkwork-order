-- sdkwork:migration
-- id: 0039_membership_seat_shrink_requests
-- engine: postgres
-- module: sdkwork-order
-- purpose: Reverse local seat-shrink request/refund obligation schema.
-- reversible: true
-- rollback: up-migration
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DROP TABLE IF EXISTS commerce_membership_seat_refund_obligation;
DROP TABLE IF EXISTS commerce_membership_seat_refund_quote;
DROP TABLE IF EXISTS commerce_membership_seat_shrink_request;

COMMIT;
