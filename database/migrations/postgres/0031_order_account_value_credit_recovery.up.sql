-- sdkwork:migration
-- id: 0031_order_account_value_credit_recovery
-- engine: postgres
-- module: sdkwork-order
-- purpose: Persist each account-value credit attempt and recovery fence so a
--   stale worker can compensate exactly once and redeliver with fresh identity.
--   Columns are additive; existing rows start at attempt 0 with no intent.
-- reversible: false
-- rollback: forward-fix or point-in-time restore before cutover; never drop
--   populated recovery evidence with a generic down migration.
-- transactional: true
--   CONCURRENTLY is deliberately not used: the SDKWork migration runner executes
--   every migration inside a transaction and PostgreSQL rejects CREATE INDEX
--   CONCURRENTLY there. commerce_order is small at upgrade time, so the
--   transactional index build is brief.
-- lock: ALTER TABLE takes ACCESS EXCLUSIVE briefly; the index build holds
--   SHARE on commerce_order for the duration of the build.
-- lock_timeout: 2s per statement
-- statement_timeout: 0 for the bounded index build; application transactions
--   continue under their existing timeouts.
-- rewrite: PostgreSQL 11+ stores the constant BIGINT default without rewriting
--   existing rows; nullable TEXT additions are catalog-only. Verify this on the
--   actual minimum supported server version before production execution.
-- write_impact: one brief catalog lock plus index-build write amplification.
-- replication_impact: logical consumers must tolerate nullable additive fields;
--   no backfill or row updates are emitted for existing records.
-- backfill: none; the host worker discovers stale credit_started/compensating
--   rows incrementally in updated_at/id order.
-- observability: watch pg_stat_activity, pg_locks, pg_stat_progress_create_index,
--   pg_index.indisvalid, index size, replication lag, and recovery-worker counts.
-- cancellation: an interrupted concurrent build may leave an INVALID index;
--   it is never used and a retry must first replace that exact invalid index.
-- recovery: rerun this idempotent migration after resolving lock/resource
--   pressure; retain populated columns and restore from PITR for rollback.

ALTER TABLE commerce_order
    ADD COLUMN IF NOT EXISTS fulfillment_credit_attempt BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS fulfillment_credit_request_no TEXT,
    ADD COLUMN IF NOT EXISTS fulfillment_credit_idempotency_key TEXT,
    ADD COLUMN IF NOT EXISTS fulfillment_recovery_fencing_key TEXT;

CREATE INDEX IF NOT EXISTS idx_order_stale_account_value_credit
    ON commerce_order (updated_at, id)
    WHERE fulfillment_status IN ('credit_started', 'compensating');
