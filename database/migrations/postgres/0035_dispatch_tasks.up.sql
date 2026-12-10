-- sdkwork:migration
-- id: 0035_dispatch_tasks
-- engine: postgres
-- module: sdkwork-order
-- purpose: Materialize the dual-track order dispatch capability (PLAN-2026-1209 v3):
--   commerce_dispatch_task is the paid-order fulfillment-assignment aggregate root
--   (one task per order lifecycle). `profile` separates the instant local track
--   (errand/delivery/home service: location, grab, arrival, delivery) from the
--   enterprise professional track (legal, company registration, trademark, patent,
--   software copyright, algorithm filing, address service: qualification matching,
--   material flow, staged delivery) added by 0036. Offers carry assign/grab/auto
--   invitations; the single-winner arbitration is the guarded task-row UPDATE plus
--   the partial unique index on accepted offers. commerce_order gains the read-only
--   projection column dispatch_status (order.status semantics unchanged).
-- reversible: false
-- rollback: forward-fix (tasks, offers and earning rows are canonical commercial
--   evidence; dropping them would destroy fulfillment and settlement history)
-- transactional: true
-- lock: lightweight (new tables only, plus one nullable column and a NOT VALID
--   check constraint on commerce_order; VALIDATE takes SHARE UPDATE EXCLUSIVE)
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: none (existing orders keep dispatch_status NULL)

BEGIN;

CREATE TABLE IF NOT EXISTS commerce_dispatch_task (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    dispatch_no TEXT NOT NULL,
    order_id TEXT NOT NULL,
    order_no TEXT,
    source TEXT NOT NULL DEFAULT 'order',
    profile TEXT NOT NULL,
    service_type TEXT NOT NULL,
    mode TEXT NOT NULL DEFAULT 'grab',
    status TEXT NOT NULL DEFAULT 'pending',
    priority INTEGER NOT NULL DEFAULT 0,
    requester_user_id TEXT NOT NULL,
    requester_org_id TEXT,
    claim_id TEXT,
    stage_template_version INTEGER,
    service_region_code TEXT,
    pickup_address TEXT,
    pickup_contact_name TEXT,
    pickup_contact_phone TEXT,
    pickup_lat NUMERIC(9, 6),
    pickup_lng NUMERIC(9, 6),
    pickup_geohash TEXT,
    dropoff_address TEXT,
    dropoff_lat NUMERIC(9, 6),
    dropoff_lng NUMERIC(9, 6),
    dropoff_geohash TEXT,
    distance_meters INTEGER,
    estimated_duration_minutes INTEGER,
    scheduled_at TIMESTAMPTZ,
    service_deadline_at TIMESTAMPTZ,
    goods_note TEXT,
    amount_minor NUMERIC(20, 0) NOT NULL,
    currency TEXT NOT NULL DEFAULT 'CNY',
    platform_fee_minor NUMERIC(20, 0) NOT NULL DEFAULT 0,
    worker_earning_minor NUMERIC(20, 0) NOT NULL DEFAULT 0,
    commission_rate_bp INTEGER NOT NULL DEFAULT 0,
    policy_snapshot_json TEXT NOT NULL DEFAULT '{}',
    round_no INTEGER NOT NULL DEFAULT 1,
    max_rounds INTEGER NOT NULL DEFAULT 5,
    offer_ttl_seconds INTEGER NOT NULL DEFAULT 300,
    offer_expires_at TIMESTAMPTZ,
    assigned_worker_id TEXT,
    assigned_worker_org_id TEXT,
    assigned_offer_id TEXT,
    accepted_at TIMESTAMPTZ,
    arrived_at TIMESTAMPTZ,
    started_at TIMESTAMPTZ,
    delivered_at TIMESTAMPTZ,
    completed_at TIMESTAMPTZ,
    settled_at TIMESTAMPTZ,
    cancelled_at TIMESTAMPTZ,
    cancel_reason TEXT,
    cancel_actor TEXT,
    delivery_note TEXT,
    delivery_attachment_urls TEXT NOT NULL DEFAULT '[]',
    version BIGINT NOT NULL DEFAULT 1,
    request_no TEXT,
    idempotency_key TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_task_profile
        CHECK (profile IN ('instant', 'professional')),
    CONSTRAINT ck_dispatch_task_status
        CHECK (status IN (
            'pending', 'offering', 'assigned', 'arrived', 'in_service', 'delivered',
            'completed', 'settled', 'reassigning', 'cancelled', 'expired')),
    CONSTRAINT ck_dispatch_task_mode
        CHECK (mode IN ('assign', 'grab', 'auto')),
    CONSTRAINT ck_dispatch_task_amounts_non_negative
        CHECK (amount_minor >= 0 AND platform_fee_minor >= 0 AND worker_earning_minor >= 0),
    CONSTRAINT ck_dispatch_task_commission_range
        CHECK (commission_rate_bp >= 0 AND commission_rate_bp <= 10000),
    CONSTRAINT ck_dispatch_task_rounds
        CHECK (round_no >= 1 AND max_rounds >= 1 AND round_no <= max_rounds)
);

-- One order has at most one dispatch task for its whole lifecycle; reopening an
-- expired task reuses the same row.
CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_task_order
    ON commerce_dispatch_task(tenant_id, order_id);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_task_no
    ON commerce_dispatch_task(tenant_id, dispatch_no);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_task_create_idem
    ON commerce_dispatch_task(tenant_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- Grab hall: instant-track offering tasks, rough-filtered by geohash prefix.
CREATE INDEX IF NOT EXISTS idx_dispatch_task_hall
    ON commerce_dispatch_task(tenant_id, profile, service_type, pickup_geohash, offer_expires_at, id)
    WHERE status = 'offering';

CREATE INDEX IF NOT EXISTS idx_dispatch_task_worker
    ON commerce_dispatch_task(tenant_id, assigned_worker_id, status, updated_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_dispatch_task_requester
    ON commerce_dispatch_task(tenant_id, requester_user_id, status, updated_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_dispatch_task_expiry
    ON commerce_dispatch_task(tenant_id, offer_expires_at, id)
    WHERE status = 'offering';

CREATE INDEX IF NOT EXISTS idx_dispatch_task_profile_status
    ON commerce_dispatch_task(tenant_id, profile, service_type, status, updated_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS commerce_dispatch_offer (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    offer_no TEXT NOT NULL,
    round_no INTEGER NOT NULL DEFAULT 1,
    worker_id TEXT NOT NULL,
    worker_org_id TEXT,
    channel TEXT NOT NULL DEFAULT 'push',
    status TEXT NOT NULL DEFAULT 'offered',
    score NUMERIC(6, 2),
    score_breakdown_json TEXT NOT NULL DEFAULT '{}',
    expires_at TIMESTAMPTZ,
    responded_at TIMESTAMPTZ,
    idempotency_key TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_offer_status
        CHECK (status IN ('offered', 'accepted', 'declined', 'expired', 'revoked')),
    CONSTRAINT ck_dispatch_offer_channel
        CHECK (channel IN ('push', 'hall'))
);

-- Single-winner backstop: at most one accepted offer per task.
CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_offer_accepted_task
    ON commerce_dispatch_offer(tenant_id, task_id)
    WHERE status = 'accepted';

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_offer_task_worker_round
    ON commerce_dispatch_offer(tenant_id, task_id, worker_id, round_no);

CREATE INDEX IF NOT EXISTS idx_dispatch_offer_worker
    ON commerce_dispatch_offer(tenant_id, worker_id, status, updated_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS commerce_dispatch_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    event_no TEXT NOT NULL,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    actor_type TEXT NOT NULL,
    actor_id TEXT,
    message TEXT,
    payload_json TEXT NOT NULL DEFAULT '{}',
    request_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_event_idem
    ON commerce_dispatch_event(tenant_id, idempotency_key);

CREATE INDEX IF NOT EXISTS idx_dispatch_event_task
    ON commerce_dispatch_event(tenant_id, task_id, created_at ASC, id ASC);

CREATE INDEX IF NOT EXISTS idx_dispatch_event_tenant_type
    ON commerce_dispatch_event(tenant_id, event_type, created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS commerce_dispatch_worker (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    worker_no TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    service_types TEXT[] NOT NULL DEFAULT '{}',
    service_area_codes TEXT[] NOT NULL DEFAULT '{}',
    rating NUMERIC(3, 2) NOT NULL DEFAULT 0,
    completed_count BIGINT NOT NULL DEFAULT 0,
    cancel_count BIGINT NOT NULL DEFAULT 0,
    decline_count BIGINT NOT NULL DEFAULT 0,
    credit_score INTEGER NOT NULL DEFAULT 100,
    capacity INTEGER NOT NULL DEFAULT 1,
    online_status TEXT NOT NULL DEFAULT 'offline',
    last_lat NUMERIC(9, 6),
    last_lng NUMERIC(9, 6),
    last_geohash TEXT,
    last_heartbeat_at TIMESTAMPTZ,
    verified_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_worker_status
        CHECK (status IN ('pending', 'active', 'suspended')),
    CONSTRAINT ck_dispatch_worker_online
        CHECK (online_status IN ('online', 'offline')),
    CONSTRAINT ck_dispatch_worker_capacity
        CHECK (capacity >= 1),
    CONSTRAINT ck_dispatch_worker_credit
        CHECK (credit_score >= 0 AND credit_score <= 1000)
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_worker_user
    ON commerce_dispatch_worker(tenant_id, user_id);

CREATE INDEX IF NOT EXISTS idx_dispatch_worker_status_area
    ON commerce_dispatch_worker(tenant_id, status, online_status, last_heartbeat_at, id);

CREATE TABLE IF NOT EXISTS commerce_dispatch_policy (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    service_type TEXT NOT NULL,
    profile TEXT NOT NULL,
    default_mode TEXT NOT NULL DEFAULT 'grab',
    radius_meters INTEGER NOT NULL DEFAULT 3000,
    max_rounds INTEGER NOT NULL DEFAULT 5,
    offer_ttl_seconds INTEGER NOT NULL DEFAULT 300,
    assign_ttl_seconds INTEGER NOT NULL DEFAULT 120,
    auto_assign_enabled BOOLEAN NOT NULL DEFAULT false,
    commission_rate_bp INTEGER NOT NULL DEFAULT 1000,
    min_credit_score INTEGER NOT NULL DEFAULT 0,
    max_concurrent_tasks INTEGER NOT NULL DEFAULT 1,
    allow_grab BOOLEAN NOT NULL DEFAULT true,
    required_credential_types TEXT NOT NULL DEFAULT '[]',
    restrict_to_merchant_org BOOLEAN NOT NULL DEFAULT false,
    stage_overdue_warn_hours INTEGER NOT NULL DEFAULT 48,
    cancellation_rule_json TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'active',
    version BIGINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_policy_profile
        CHECK (profile IN ('instant', 'professional')),
    CONSTRAINT ck_dispatch_policy_mode
        CHECK (default_mode IN ('assign', 'grab', 'auto')),
    CONSTRAINT ck_dispatch_policy_commission
        CHECK (commission_rate_bp >= 0 AND commission_rate_bp <= 10000),
    CONSTRAINT ck_dispatch_policy_positive
        CHECK (max_rounds >= 1 AND offer_ttl_seconds >= 1 AND assign_ttl_seconds >= 1
               AND max_concurrent_tasks >= 1 AND radius_meters >= 0)
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_dispatch_policy_scope
    ON commerce_dispatch_policy(tenant_id, organization_id, service_type, profile);

CREATE TABLE IF NOT EXISTS commerce_dispatch_earning (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    worker_id TEXT NOT NULL,
    worker_org_id TEXT,
    gross_amount_minor NUMERIC(20, 0) NOT NULL,
    platform_fee_minor NUMERIC(20, 0) NOT NULL DEFAULT 0,
    net_amount_minor NUMERIC(20, 0) NOT NULL,
    currency TEXT NOT NULL DEFAULT 'CNY',
    status TEXT NOT NULL DEFAULT 'pending',
    available_at TIMESTAMPTZ,
    dispute_deadline_at TIMESTAMPTZ,
    settled_at TIMESTAMPTZ,
    account_entry_id TEXT,
    reversal_entry_id TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT ck_dispatch_earning_status
        CHECK (status IN ('pending', 'available', 'frozen', 'settled', 'reversed')),
    CONSTRAINT ck_dispatch_earning_amounts_non_negative
        CHECK (gross_amount_minor >= 0 AND platform_fee_minor >= 0 AND net_amount_minor >= 0)
);

CREATE INDEX IF NOT EXISTS idx_dispatch_earning_worker
    ON commerce_dispatch_earning(tenant_id, worker_id, status, created_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_dispatch_earning_task
    ON commerce_dispatch_earning(tenant_id, task_id, id);

-- Read-only projection of task status onto the order row. order.status keeps its
-- commercial/financial semantics; dispatch_status is written inside the task
-- transaction and never the other way around.
ALTER TABLE commerce_order ADD COLUMN IF NOT EXISTS dispatch_status TEXT;
ALTER TABLE commerce_order
    DROP CONSTRAINT IF EXISTS ck_commerce_order_dispatch_status;
ALTER TABLE commerce_order
    ADD CONSTRAINT ck_commerce_order_dispatch_status
    CHECK (dispatch_status IS NULL OR dispatch_status IN (
        'pending', 'offering', 'assigned', 'arrived', 'in_service', 'delivered',
        'completed', 'settled', 'reassigning', 'cancelled', 'expired'))
    NOT VALID;
ALTER TABLE commerce_order VALIDATE CONSTRAINT ck_commerce_order_dispatch_status;

CREATE INDEX IF NOT EXISTS idx_order_dispatch_status
    ON commerce_order(tenant_id, dispatch_status, updated_at DESC, id DESC);

COMMIT;
