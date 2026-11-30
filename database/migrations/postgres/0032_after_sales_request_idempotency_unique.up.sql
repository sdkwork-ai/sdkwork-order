-- sdkwork:migration
-- id: 0032_after_sales_request_idempotency_unique
-- engine: postgres
-- module: sdkwork-order
-- purpose: Make the after-sales idempotency boundary unique. Two concurrent
--   identical submissions both passed the read-before-insert replay check and
--   created duplicate cases because the (tenant_id, order_id, idempotency_key)
--   index was non-unique. The database must own this invariant, not only the
--   service. `idempotency_key` is NOT NULL today; the partial predicate keeps
--   the index valid for any legacy row that arrives with a NULL key.
-- reversible: false
-- rollback: forward-fix (dropping the unique index would reopen duplicate
--   after-sales cases; keep the constraint and repair data forward)
-- transactional: true
-- lock: DROP INDEX takes ACCESS EXCLUSIVE on the index briefly; CREATE UNIQUE
--   INDEX takes SHARE UPDATE EXCLUSIVE on commerce_after_sales_request and
--   blocks writes for the duration of the build (rollback on failure restores
--   the superseded index).
-- lock_timeout: 2s
-- statement_timeout: 30s
-- rewrite: none; index build only
-- write_impact: writes to commerce_after_sales_request are briefly blocked
--   while the unique index builds.
-- replication_impact: index DDL is replicated as catalog change only.
-- backfill: none. The build fails closed if pre-existing duplicate
--   (tenant_id, order_id, idempotency_key) groups exist; resolve those rows
--   with an explicit data repair before re-running. Preflight:
--     SELECT tenant_id, order_id, idempotency_key, COUNT(*)
--     FROM commerce_after_sales_request
--     GROUP BY tenant_id, order_id, idempotency_key
--     HAVING COUNT(*) > 1;
-- observability: watch pg_locks, pg_stat_progress_create_index, and
--   pg_index.indisvalid.
-- cancellation: an interrupted build rolls back the transaction, so either the
--   old non-unique index or the new unique index is present, never invalid.
-- recovery: rerun this idempotent migration after resolving the duplicate
--   groups; the CREATE ... IF NOT EXISTS guard is safe to repeat.

BEGIN;

DROP INDEX IF EXISTS idx_after_sales_request_idempotency;

CREATE UNIQUE INDEX IF NOT EXISTS uk_after_sales_request_idempotency
    ON commerce_after_sales_request(tenant_id, order_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

COMMIT;
