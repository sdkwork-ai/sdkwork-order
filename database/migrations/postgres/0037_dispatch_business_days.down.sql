BEGIN;

ALTER TABLE commerce_dispatch_stage_template_item
    DROP COLUMN IF EXISTS duration_is_business_days;

ALTER TABLE commerce_dispatch_task_stage
    DROP COLUMN IF EXISTS duration_is_business_days;

COMMIT;
