-- sdkwork:migration
-- id: 0038_membership_team_term_quote
-- engine: postgres
-- module: sdkwork-order
-- purpose: Reverse the additive request-time and seat-quote schema.
-- reversible: true
-- rollback: up-migration
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s

BEGIN;

DROP TABLE IF EXISTS commerce_membership_seat_quote;

ALTER TABLE commerce_order
    DROP COLUMN IF EXISTS requested_at_provenance;
ALTER TABLE commerce_order
    DROP COLUMN IF EXISTS requested_at;

COMMIT;
