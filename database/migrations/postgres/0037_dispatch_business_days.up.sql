-- sdkwork:migration
-- id: 0037_dispatch_business_days
-- engine: postgres
-- module: sdkwork-order
-- purpose: Working-day deadline support for dispatch stage templates
--   (PLAN-2026-1209 v3 §3.7, Phase 2): template items and task-stage
--   instances snapshot whether their duration counts business days
--   (Mon-Fri minus configured holidays) instead of calendar days.
-- reversible: true
-- rollback: down-migration drops the two boolean columns; existing rows
--   keep calendar-day semantics afterwards.
-- transactional: true
-- lock: lightweight (two nullable-effect column additions with defaults)
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: none (default false = calendar days, matching prior behaviour)

BEGIN;

ALTER TABLE commerce_dispatch_stage_template_item
    ADD COLUMN IF NOT EXISTS duration_is_business_days BOOLEAN NOT NULL DEFAULT false;

ALTER TABLE commerce_dispatch_task_stage
    ADD COLUMN IF NOT EXISTS duration_is_business_days BOOLEAN NOT NULL DEFAULT false;

COMMIT;
