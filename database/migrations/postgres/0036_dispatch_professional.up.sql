-- sdkwork:migration
-- id: 0036_dispatch_professional
-- engine: postgres
-- module: sdkwork-order
-- purpose: Professional-track sub-model for dispatch (PLAN-2026-1209 v3 §3.7):
--   versioned stage templates per service type, per-task stage instances
--   snapshotted at creation, bidirectional material flow, and worker credential
--   registration/review. Earnings gain stage_id for per-stage tranches (Q14):
--   instant-track rows keep stage_id NULL. Depends on 0035 (same release window,
--   applied in numeric order).
-- reversible: false
-- rollback: forward-fix (stage instances, materials and credentials are
--   fulfillment evidence for paid professional orders)
-- transactional: true
-- lock: lightweight (new tables plus one nullable column on the 0035 earning table)
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: none

BEGIN;

CREATE TABLE IF NOT EXISTS commerce_dispatch_stage_template (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    service_type TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'draft',
    created_by TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_stage_template_status
        CHECK (status IN ('draft', 'active', 'retired')),
    CONSTRAINT ck_dispatch_stage_template_version_positive
        CHECK (version >= 1)
);

-- At most one active template version per (tenant, org, service_type).
CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_stage_template_active
    ON commerce_dispatch_stage_template(tenant_id, organization_id, service_type)
    WHERE status = 'active';

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_stage_template_version
    ON commerce_dispatch_stage_template(tenant_id, organization_id, service_type, version);

CREATE TABLE IF NOT EXISTS commerce_dispatch_stage_template_item (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    template_id TEXT NOT NULL,
    stage_code TEXT NOT NULL,
    name TEXT NOT NULL,
    seq INTEGER NOT NULL,
    description TEXT,
    default_duration_days INTEGER NOT NULL DEFAULT 1,
    deliverable_required BOOLEAN NOT NULL DEFAULT true,
    client_confirm_required BOOLEAN NOT NULL DEFAULT true,
    auto_confirm_days INTEGER,
    earning_weight_bp INTEGER NOT NULL DEFAULT 0,
    required_material_codes TEXT NOT NULL DEFAULT '[]',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_stage_item_seq_positive
        CHECK (seq >= 1),
    CONSTRAINT ck_dispatch_stage_item_duration_positive
        CHECK (default_duration_days >= 1),
    CONSTRAINT ck_dispatch_stage_item_weight_range
        CHECK (earning_weight_bp >= 0 AND earning_weight_bp <= 10000),
    CONSTRAINT ck_dispatch_stage_item_auto_confirm_positive
        CHECK (auto_confirm_days IS NULL OR auto_confirm_days >= 1)
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_stage_item_code
    ON commerce_dispatch_stage_template_item(tenant_id, template_id, stage_code);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_stage_item_seq
    ON commerce_dispatch_stage_template_item(tenant_id, template_id, seq);

CREATE TABLE IF NOT EXISTS commerce_dispatch_task_stage (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    worker_id TEXT,
    template_version INTEGER,
    stage_code TEXT NOT NULL,
    name TEXT NOT NULL,
    seq INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    due_at TIMESTAMPTZ,
    started_at TIMESTAMPTZ,
    submitted_at TIMESTAMPTZ,
    confirmed_at TIMESTAMPTZ,
    deliverable_note TEXT,
    deliverable_attachment_urls TEXT NOT NULL DEFAULT '[]',
    rework_count INTEGER NOT NULL DEFAULT 0,
    last_reject_reason TEXT,
    earning_weight_bp INTEGER NOT NULL DEFAULT 0,
    required_material_codes TEXT NOT NULL DEFAULT '[]',
    version BIGINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_task_stage_status
        CHECK (status IN ('pending', 'active', 'blocked', 'submitted', 'confirmed', 'skipped')),
    CONSTRAINT ck_dispatch_task_stage_seq_positive
        CHECK (seq >= 1),
    CONSTRAINT ck_dispatch_task_stage_rework_non_negative
        CHECK (rework_count >= 0)
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_task_stage_seq
    ON commerce_dispatch_task_stage(tenant_id, task_id, seq);

-- Worker console: my stages by status and due date.
CREATE INDEX IF NOT EXISTS idx_dispatch_task_stage_worker
    ON commerce_dispatch_task_stage(tenant_id, worker_id, status, due_at, id);

-- Operator overdue queue: only live rows are indexed.
CREATE INDEX IF NOT EXISTS idx_dispatch_task_stage_overdue
    ON commerce_dispatch_task_stage(tenant_id, due_at, id)
    WHERE status IN ('active', 'blocked', 'submitted');

CREATE INDEX IF NOT EXISTS idx_dispatch_task_stage_task
    ON commerce_dispatch_task_stage(tenant_id, task_id, seq, id);

CREATE TABLE IF NOT EXISTS commerce_dispatch_material (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    stage_id TEXT,
    material_code TEXT NOT NULL,
    name TEXT NOT NULL,
    required BOOLEAN NOT NULL DEFAULT true,
    source TEXT NOT NULL DEFAULT 'requester',
    status TEXT NOT NULL DEFAULT 'pending',
    attachment_urls TEXT NOT NULL DEFAULT '[]',
    submitted_by TEXT,
    submitted_at TIMESTAMPTZ,
    submit_count INTEGER NOT NULL DEFAULT 0,
    reviewed_by TEXT,
    reviewed_at TIMESTAMPTZ,
    review_note TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_material_status
        CHECK (status IN ('pending', 'submitted', 'accepted', 'rejected', 'waived')),
    CONSTRAINT ck_dispatch_material_source
        CHECK (source IN ('requester', 'worker')),
    CONSTRAINT ck_dispatch_material_submit_count_non_negative
        CHECK (submit_count >= 0)
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_material_task_code
    ON commerce_dispatch_material(tenant_id, task_id, material_code);

CREATE INDEX IF NOT EXISTS idx_dispatch_material_task_status
    ON commerce_dispatch_material(tenant_id, task_id, status, id);

CREATE TABLE IF NOT EXISTS commerce_dispatch_worker_credential (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    worker_id TEXT NOT NULL,
    credential_type TEXT NOT NULL,
    cert_no TEXT NOT NULL,
    issuing_authority TEXT,
    issued_at TIMESTAMPTZ,
    expires_at TIMESTAMPTZ,
    status TEXT NOT NULL DEFAULT 'pending',
    attachment_urls TEXT NOT NULL DEFAULT '[]',
    verified_by TEXT,
    verified_at TIMESTAMPTZ,
    reject_reason TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_credential_status
        CHECK (status IN ('pending', 'verified', 'rejected', 'expired'))
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_credential_cert
    ON commerce_dispatch_worker_credential(tenant_id, worker_id, credential_type, cert_no);

-- Matching recheck reads verified credentials only.
CREATE INDEX IF NOT EXISTS idx_dispatch_credential_valid
    ON commerce_dispatch_worker_credential(tenant_id, worker_id, credential_type, expires_at)
    WHERE status = 'verified';

CREATE INDEX IF NOT EXISTS idx_dispatch_credential_review_queue
    ON commerce_dispatch_worker_credential(tenant_id, status, created_at ASC, id ASC);

-- Per-stage earning tranches (professional track); instant rows keep NULL.
ALTER TABLE commerce_dispatch_earning ADD COLUMN IF NOT EXISTS stage_id TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_earning_task_stage
    ON commerce_dispatch_earning(tenant_id, task_id, COALESCE(stage_id, ''));

COMMIT;
