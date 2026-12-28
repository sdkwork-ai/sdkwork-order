-- sdkwork:migration
-- id: 0050_order_fresh_baseline_contract
-- engine: postgres
-- module: order
-- purpose: Verify that the repaired fresh-install baseline contains the final
--   carrier, cart, and membership seat-refund quote-line objects.
-- reversible: false
-- rollback: forward-fix (the objects are part of the current schema contract)
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DO $$
BEGIN
    IF to_regclass('commerce_carrier') IS NULL
        OR to_regclass('commerce_cart') IS NULL
        OR to_regclass('commerce_membership_seat_refund_quote_line') IS NULL
    THEN
        RAISE EXCEPTION 'order schema is missing objects required by the fresh baseline contract';
    END IF;
END
$$;

COMMIT;
