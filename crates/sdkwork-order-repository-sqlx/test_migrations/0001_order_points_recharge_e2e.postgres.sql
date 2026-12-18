-- sdkwork:migration
-- id: 0001_order_points_recharge_e2e
-- engine: postgres
-- module: order
-- purpose: Minimal commerce order + payment tables for points-recharge store E2E tests
-- reversible: true
-- transactional: true

CREATE TABLE IF NOT EXISTS commerce_order (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    owner_user_id TEXT NOT NULL,
    order_no TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending_payment',
    subject TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'CNY',
    merchant_organization_id TEXT,
    shop_id TEXT,
    shipping_address_snapshot_json TEXT,
    shop_snapshot_json TEXT,
    payment_status TEXT,
    fulfillment_status TEXT,
    fulfillment_failure_reason TEXT,
    fulfillment_failed_at TIMESTAMPTZ,
    fulfillment_credit_attempt BIGINT NOT NULL DEFAULT 0,
    fulfillment_credit_request_no TEXT,
    fulfillment_credit_idempotency_key TEXT,
    fulfillment_recovery_fencing_key TEXT,
    refund_status TEXT,
    request_no TEXT,
    idempotency_key TEXT,
    request_fingerprint TEXT,
    purchase_intent_key TEXT,
    membership_action TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    paid_at TIMESTAMPTZ,
    cancelled_at TIMESTAMPTZ,
    expired_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL
);

ALTER TABLE commerce_order
    ADD COLUMN IF NOT EXISTS fulfillment_failure_reason TEXT,
    ADD COLUMN IF NOT EXISTS fulfillment_failed_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS fulfillment_credit_attempt BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS fulfillment_credit_request_no TEXT,
    ADD COLUMN IF NOT EXISTS fulfillment_credit_idempotency_key TEXT,
    ADD COLUMN IF NOT EXISTS fulfillment_recovery_fencing_key TEXT,
    ADD COLUMN IF NOT EXISTS scene_code TEXT NOT NULL DEFAULT 'default',
    ADD COLUMN IF NOT EXISTS tags JSONB NOT NULL DEFAULT '[]'::jsonb,
    ADD COLUMN IF NOT EXISTS remark TEXT;

-- Mirror production: `tags` must be a JSON array, not an arbitrary TEXT value.
-- The fixture previously declared `scene_code`/`tags` nullable, so inserts that
-- omitted them passed here and failed only in production.
ALTER TABLE commerce_order
    DROP CONSTRAINT IF EXISTS ck_commerce_order_tags_json;

ALTER TABLE commerce_order
    ADD CONSTRAINT ck_commerce_order_tags_json
    CHECK (jsonb_typeof(tags) = 'array');

CREATE INDEX IF NOT EXISTS idx_order_stale_account_value_credit
    ON commerce_order (updated_at, id)
    WHERE fulfillment_status IN ('credit_started', 'compensating');

CREATE UNIQUE INDEX IF NOT EXISTS uk_membership_order_active_purchase_intent
    ON commerce_order(
        tenant_id,
        COALESCE(organization_id, '0'),
        owner_user_id,
        subject,
        purchase_intent_key
    )
    WHERE purchase_intent_key IS NOT NULL
      AND status IN ('draft', 'pending', 'pending_payment', 'unpaid', 'wait_pay', 'created');

CREATE TABLE IF NOT EXISTS commerce_order_item (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    product_id TEXT,
    shop_id TEXT,
    sku_id TEXT,
    sku_snapshot_json TEXT,
    title TEXT,
    quantity BIGINT NOT NULL DEFAULT 1,
    unit_price_amount NUMERIC(20,0),
    discount_amount NUMERIC(20,0),
    tax_amount NUMERIC(20,0),
    total_amount NUMERIC(20,0),
    fulfillment_status TEXT,
    refund_status TEXT,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_recharge_package (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    external_id BIGINT NOT NULL,
    package_no TEXT NOT NULL,
    sku_id TEXT NOT NULL,
    name TEXT NOT NULL,
    price_amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'CNY',
    bonus_points BIGINT NOT NULL DEFAULT 0,
    discount BIGINT NOT NULL DEFAULT 100,
    status TEXT NOT NULL DEFAULT 'active',
    valid_from TEXT,
    valid_to TEXT,
    sort_weight BIGINT NOT NULL DEFAULT 0,
    request_no TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_payment_intent (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    owner_user_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    status TEXT NOT NULL,
    amount NUMERIC(20,0),
    currency_code TEXT,
    payment_method TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_payment_attempt (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    owner_user_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    status TEXT NOT NULL,
    amount NUMERIC(20,0),
    currency_code TEXT,
    payment_method TEXT,
    provider_transaction_id TEXT,
    paid_at TIMESTAMPTZ,
    callback_payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    expires_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- Payment confirmation writes append-only lifecycle events in the same
-- transaction, so the order-side e2e schema must carry the payment-owned table.
CREATE TABLE IF NOT EXISTS commerce_payment_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    payment_intent_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    refund_id TEXT,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    provider_code TEXT,
    provider_transaction_id TEXT,
    out_trade_no TEXT,
    amount NUMERIC(18,2) NOT NULL DEFAULT 0,
    currency_code TEXT NOT NULL DEFAULT 'CNY',
    source TEXT NOT NULL,
    actor_id TEXT,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Refunds are owned by the payment module, but the order compensation pass
-- claims due refunds through the payment repository port, so the e2e schema
-- must carry the authoritative refund columns.
CREATE TABLE IF NOT EXISTS commerce_refund (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    payment_attempt_id TEXT NOT NULL,
    refund_no TEXT NOT NULL,
    amount NUMERIC(20,0) NOT NULL DEFAULT 0,
    currency_code TEXT NOT NULL DEFAULT 'CNY',
    status TEXT NOT NULL,
    refund_purpose TEXT NOT NULL DEFAULT 'order_refund',
    refund_reason_code TEXT,
    requested_by_type TEXT NOT NULL DEFAULT 'buyer',
    requested_by TEXT,
    request_no TEXT,
    idempotency_key TEXT NOT NULL DEFAULT '',
    version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ
);

-- Refund submission resolves the tenant notify domain before calling the PSP;
-- the e2e schema must carry it so compensation refunds reach the provider
-- instead of failing with a missing relation.
CREATE TABLE IF NOT EXISTS commerce_payment_notify_domain (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    protocol TEXT NOT NULL DEFAULT 'https',
    hostname TEXT NOT NULL,
    port INTEGER,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    status TEXT NOT NULL DEFAULT 'active',
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ
);

-- Provider routing/credential tables the compensation pass and refund executor
-- read to resolve the historical account behind an attempt.
CREATE TABLE IF NOT EXISTS commerce_payment_channel (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL DEFAULT '',
    organization_id TEXT NOT NULL DEFAULT '0',
    channel_no TEXT,
    provider_code TEXT NOT NULL DEFAULT '',
    provider_account_id TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS commerce_payment_provider_account (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    provider_code TEXT NOT NULL DEFAULT '',
    merchant_id TEXT,
    environment TEXT NOT NULL DEFAULT 'production',
    secret_ref TEXT NOT NULL DEFAULT '',
    webhook_secret_ref TEXT,
    certificate_ref TEXT,
    status TEXT NOT NULL DEFAULT 'inactive',
    capabilities JSONB NOT NULL DEFAULT '{}'::jsonb,
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ
);

-- The compensation pass re-enters the audited webhook ingestion path, which
-- persists provider events and refund status transitions.
CREATE TABLE IF NOT EXISTS commerce_payment_webhook_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    event_id TEXT NOT NULL,
    event_type TEXT,
    provider_code TEXT NOT NULL DEFAULT '',
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'queued',
    last_error TEXT,
    received_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    processed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tenant_id, event_id)
);

CREATE TABLE IF NOT EXISTS commerce_refund_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    event_no TEXT NOT NULL,
    refund_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    actor_type TEXT NOT NULL,
    actor_id TEXT,
    request_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Payment tables are owned by the payment module in production. The recharge
-- store reads provider/attempt columns the order baseline does not define.
-- Keep the test schema aligned so repository queries are exercised with the
-- production column set (and remain additive for pre-existing test databases).
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS payment_intent_no TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS provider_code TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS provider TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS merchant_order_no TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS subject TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS request_no TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS idempotency_key TEXT;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS version BIGINT NOT NULL DEFAULT 0;
ALTER TABLE commerce_payment_intent ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS payment_intent_id TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS attempt_no TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS provider_code TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS channel_id TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS out_trade_no TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS request_no TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS idempotency_key TEXT;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS version BIGINT NOT NULL DEFAULT 0;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
ALTER TABLE commerce_payment_attempt ADD COLUMN IF NOT EXISTS provider TEXT;

CREATE TABLE IF NOT EXISTS commerce_idempotency_key (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    scope TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    status TEXT NOT NULL,
    response_json TEXT,
    locked_until TEXT,
    expires_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_commerce_idempotency_key_scope
    ON commerce_idempotency_key(tenant_id, scope, idempotency_key);

-- After-sales lifecycle tables (refund / return / exchange)
CREATE TABLE IF NOT EXISTS commerce_after_sales_request (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    after_sales_no TEXT NOT NULL,
    order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    after_sales_type TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'submitted',
    refund_status TEXT NOT NULL DEFAULT 'none',
    return_status TEXT NOT NULL DEFAULT 'none',
    exchange_status TEXT NOT NULL DEFAULT 'none',
    reason_code TEXT NOT NULL,
    description TEXT,
    requested_amount NUMERIC(20,0) NOT NULL,
    approved_amount NUMERIC(20,0) NOT NULL DEFAULT 0,
    refund_request_id TEXT,
    currency_code TEXT NOT NULL,
    requested_by_type TEXT NOT NULL DEFAULT 'buyer',
    requested_by TEXT,
    request_no TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_after_sales_request_tenant_owner
    ON commerce_after_sales_request(tenant_id, owner_user_id, created_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS uk_after_sales_request_idempotency
    ON commerce_after_sales_request(tenant_id, order_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- Additive for pre-existing test databases created before the refund link.
ALTER TABLE commerce_after_sales_request
    ADD COLUMN IF NOT EXISTS refund_request_id TEXT;

CREATE TABLE IF NOT EXISTS commerce_after_sales_request_item (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    after_sales_id TEXT NOT NULL,
    order_item_id TEXT NOT NULL,
    quantity INTEGER NOT NULL,
    requested_amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    FOREIGN KEY (after_sales_id) REFERENCES commerce_after_sales_request(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_after_sales_request_item_request
    ON commerce_after_sales_request_item(after_sales_id);

CREATE TABLE IF NOT EXISTS commerce_after_sales_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    after_sales_id TEXT NOT NULL,
    event_no TEXT NOT NULL,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    actor_type TEXT NOT NULL DEFAULT 'buyer',
    actor_id TEXT,
    request_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    FOREIGN KEY (after_sales_id) REFERENCES commerce_after_sales_request(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_after_sales_event_request
    ON commerce_after_sales_event(tenant_id, after_sales_id, created_at ASC);

CREATE TABLE IF NOT EXISTS commerce_after_sales_return_shipment (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    after_sales_id TEXT NOT NULL,
    return_shipment_no TEXT NOT NULL,
    carrier_code TEXT,
    tracking_no TEXT,
    status TEXT NOT NULL DEFAULT 'submitted',
    request_no TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    FOREIGN KEY (after_sales_id) REFERENCES commerce_after_sales_request(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_after_sales_return_shipment_idempotency
    ON commerce_after_sales_return_shipment(tenant_id, after_sales_id, idempotency_key);

CREATE TABLE IF NOT EXISTS commerce_order_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    event_no TEXT NOT NULL,
    order_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    actor_type TEXT,
    actor_id TEXT,
    reason_code TEXT,
    message TEXT,
    payload_json TEXT NOT NULL DEFAULT '{}',
    request_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_order_cancellation (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    status TEXT NOT NULL,
    reason_code TEXT NOT NULL,
    reason_message TEXT,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_order_amount_breakdown (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    order_item_id TEXT,
    allocation_type TEXT NOT NULL DEFAULT 'order_total',
    original_amount NUMERIC(20,0),
    discount_amount NUMERIC(20,0),
    payable_amount NUMERIC(20,0),
    currency_code TEXT,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_fulfillment_order (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    fulfillment_no TEXT NOT NULL,
    order_id TEXT NOT NULL,
    fulfillment_type TEXT NOT NULL,
    status TEXT NOT NULL,
    warehouse_id TEXT,
    address_snapshot_id TEXT,
    provider_code TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    completed_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_shipment (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    shipment_no TEXT NOT NULL,
    fulfillment_id TEXT NOT NULL,
    carrier_code TEXT NOT NULL,
    tracking_no TEXT,
    status TEXT NOT NULL,
    shipped_at TIMESTAMPTZ,
    delivered_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_commerce_shipment_tenant_created
    ON commerce_shipment(tenant_id, created_at DESC);

CREATE TABLE IF NOT EXISTS commerce_shipment_package (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    shipment_id TEXT NOT NULL,
    package_no TEXT NOT NULL,
    package_type TEXT NOT NULL,
    tracking_no TEXT,
    status TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_commerce_shipment_package_shipment
    ON commerce_shipment_package(tenant_id, shipment_id, created_at ASC);

CREATE TABLE IF NOT EXISTS commerce_shipment_tracking_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    shipment_id TEXT NOT NULL,
    tracking_event_no TEXT NOT NULL,
    event_type TEXT NOT NULL,
    event_status TEXT,
    event_time TEXT NOT NULL,
    location_text TEXT,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_account_value_package (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    package_code TEXT NOT NULL,
    display_name TEXT NOT NULL,
    target_asset TEXT NOT NULL,
    grant_amount NUMERIC(20,0) NOT NULL,
    bonus_amount NUMERIC(20,0) NOT NULL DEFAULT 0,
    price_amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    sort_weight INTEGER NOT NULL DEFAULT 0,
    valid_from TEXT,
    valid_to TEXT,
    request_no TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    retired_at TEXT
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_account_value_package_code
    ON commerce_account_value_package(tenant_id, COALESCE(organization_id, '0'), package_code);

CREATE UNIQUE INDEX IF NOT EXISTS uk_account_value_package_idempotency
    ON commerce_account_value_package(tenant_id, COALESCE(organization_id, '0'), idempotency_key);

CREATE INDEX IF NOT EXISTS idx_account_value_package_list
    ON commerce_account_value_package(tenant_id, organization_id, target_asset, status, sort_weight, id);

CREATE TABLE IF NOT EXISTS commerce_token_bank_plan (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    plan_code TEXT NOT NULL,
    display_name TEXT NOT NULL,
    plan_period TEXT NOT NULL,
    grant_amount NUMERIC(20,0) NOT NULL,
    bonus_amount NUMERIC(20,0) NOT NULL DEFAULT 0,
    price_amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL,
    renewal_policy TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    sort_weight INTEGER NOT NULL DEFAULT 0,
    request_no TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    retired_at TEXT
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_token_bank_plan_code
    ON commerce_token_bank_plan(tenant_id, COALESCE(organization_id, '0'), plan_code);

CREATE UNIQUE INDEX IF NOT EXISTS uk_token_bank_plan_idempotency
    ON commerce_token_bank_plan(tenant_id, COALESCE(organization_id, '0'), idempotency_key);

CREATE INDEX IF NOT EXISTS idx_token_bank_plan_list
    ON commerce_token_bank_plan(tenant_id, organization_id, status, sort_weight, plan_code);

CREATE TABLE IF NOT EXISTS commerce_order_refund_request (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    request_no TEXT NOT NULL,
    original_order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    target_asset TEXT NOT NULL,
    amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL,
    provider_amount NUMERIC(20,0),
    provider_currency_code TEXT,
    status TEXT NOT NULL DEFAULT 'requested',
    reason_code TEXT,
    reason_detail TEXT,
    review_comment TEXT,
    provider_reference_id TEXT,
    account_effect_reference_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_idempotency
    ON commerce_order_refund_request(tenant_id, COALESCE(organization_id, '0'), owner_user_id, idempotency_key);

CREATE INDEX IF NOT EXISTS idx_order_refund_request_owner
    ON commerce_order_refund_request(tenant_id, organization_id, owner_user_id, status, created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS commerce_order_withdrawal_request (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    request_no TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    target_asset TEXT NOT NULL,
    amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL,
    provider_amount NUMERIC(20,0),
    provider_currency_code TEXT,
    status TEXT NOT NULL DEFAULT 'requested',
    payout_method TEXT,
    payout_account_ref TEXT,
    reason_code TEXT,
    review_comment TEXT,
    provider_reference_id TEXT,
    account_effect_reference_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS uk_order_withdrawal_request_idempotency
    ON commerce_order_withdrawal_request(tenant_id, COALESCE(organization_id, '0'), owner_user_id, idempotency_key);

CREATE INDEX IF NOT EXISTS idx_order_withdrawal_request_owner
    ON commerce_order_withdrawal_request(tenant_id, organization_id, owner_user_id, status, created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS commerce_product_spu (
    id BIGINT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    spu_no TEXT NOT NULL,
    name TEXT,
    title TEXT,
    sales_status TEXT NOT NULL DEFAULT 'active',
    status TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_product_sku (
    id BIGINT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    spu_id BIGINT NOT NULL,
    sku_no TEXT NOT NULL,
    name TEXT,
    title TEXT,
    price_amount NUMERIC(20,0),
    currency_code TEXT,
    sales_status TEXT NOT NULL DEFAULT 'active',
    status TEXT,
    spec_json TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS membership_package_group (
    id BIGINT NOT NULL PRIMARY KEY,
    tenant_id TEXT,
    organization_id TEXT NOT NULL DEFAULT '0',
    external_id INTEGER,
    group_no TEXT,
    name TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    sort_weight INTEGER DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Membership-owned plan audience used by the order repository's current-team
-- subscription seat lookup for renew and upgrade.
CREATE TABLE IF NOT EXISTS membership_plan (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    plan_no TEXT NOT NULL,
    name TEXT NOT NULL,
    audience TEXT NOT NULL DEFAULT 'personal',
    rank INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS membership_package (
    id BIGINT NOT NULL PRIMARY KEY,
    tenant_id TEXT,
    organization_id TEXT NOT NULL DEFAULT '0',
    audience TEXT NOT NULL DEFAULT 'personal',
    external_id INTEGER NOT NULL,
    package_no TEXT,
    package_group_id BIGINT NOT NULL,
    sku_id TEXT,
    name TEXT NOT NULL,
    price_amount NUMERIC(20,0) NOT NULL,
    price_unit TEXT NOT NULL DEFAULT 'package',
    seat_min BIGINT,
    seat_max BIGINT,
    plan_id TEXT,
    plan_version_id TEXT,
    currency_code TEXT NOT NULL DEFAULT 'CNY',
    duration_days INTEGER NOT NULL,
    sort_weight INTEGER DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

ALTER TABLE membership_package
    ADD COLUMN IF NOT EXISTS audience TEXT NOT NULL DEFAULT 'personal';

CREATE TABLE IF NOT EXISTS membership_plan_benefit (
    id BIGINT NOT NULL PRIMARY KEY,
    tenant_id TEXT,
    organization_id TEXT NOT NULL DEFAULT '0',
    plan_id TEXT NOT NULL,
    plan_version_id TEXT,
    benefit_code TEXT NOT NULL,
    grant_quantity INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'active',
    sort_weight INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Membership-owned state read by the order repository only for the team
-- renew/upgrade seat lock (`membership_subscription.seats_purchased`). The
-- fixture keeps the columns that query uses; membership remains the owning
-- module.
CREATE TABLE IF NOT EXISTS membership_subscription (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    subscription_no TEXT NOT NULL,
    subject_type TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    plan_id TEXT NOT NULL,
    package_id TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    starts_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    seats_purchased INTEGER NOT NULL DEFAULT 1,
    seats_used INTEGER NOT NULL DEFAULT 0,
    seat_policy TEXT NOT NULL DEFAULT 'strict',
    organization_binding_status TEXT NOT NULL DEFAULT 'bound',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_payment_method (
    id BIGINT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    method_key TEXT NOT NULL,
    display_name TEXT NOT NULL,
    provider_code TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    sort_order INTEGER NOT NULL DEFAULT 0,
    scope TEXT NOT NULL DEFAULT 'tenant',
    currency_code TEXT NOT NULL DEFAULT 'CNY',
    metadata TEXT NOT NULL DEFAULT '{}',
    request_no TEXT,
    idempotency_key TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT
);

INSERT INTO commerce_product_spu (
    id, tenant_id, organization_id, spu_no, name, title, sales_status, status, created_at, updated_at
) VALUES (
    710001, '100001', '0', 'membership-catalog', 'Membership Catalog', 'Membership Catalog', 'active', 'active', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
) ON CONFLICT DO NOTHING;

INSERT INTO commerce_product_sku (
    id, tenant_id, organization_id, spu_id, sku_no, name, title, price_amount, currency_code, sales_status, status, created_at, updated_at
) VALUES (
    710002, '100001', '0', 710001, 'basic-monthly', 'Basic Monthly', 'Basic Monthly', '68.00', 'CNY', 'active', 'active', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
) ON CONFLICT DO NOTHING;

INSERT INTO membership_package_group (
    id, tenant_id, organization_id, external_id, group_no, name, status, sort_weight, created_at, updated_at
) VALUES (
    710003, '100001', '0', 2, 'monthly', '连续包月', 'active', 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
) ON CONFLICT DO NOTHING;

INSERT INTO membership_package (
    id, tenant_id, organization_id, external_id, package_no, package_group_id, sku_id, name, price_amount, price_unit, plan_id, plan_version_id, currency_code, duration_days, sort_weight, status, created_at, updated_at
) VALUES (
    710004, '100001', '0', 201, 'basic-monthly', 710003, 'sku-basic-monthly', '基础会员·月卡', '68.00', 'package', 'basic-monthly', NULL, 'CNY', 30, 1, 'active', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
) ON CONFLICT DO NOTHING;

INSERT INTO membership_plan_benefit (
    id, tenant_id, organization_id, plan_id, plan_version_id, benefit_code, grant_quantity, status, sort_weight, created_at, updated_at
) VALUES (
    710005, '100001', '0', 'basic-monthly', NULL, 'ai_quota', 500, 'active', 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
) ON CONFLICT DO NOTHING;

INSERT INTO commerce_payment_method (
    id, tenant_id, organization_id, method_key, display_name, provider_code, status,
    sort_order, scope, currency_code, metadata, request_no, idempotency_key, version,
    created_at, updated_at
) VALUES (
    710006, '100001', '0', 'wechat_pay', 'WeChat Pay', 'wechat_pay', 'active',
    1, 'tenant', 'CNY', '{}', 'seed-payment-method-wechat-pay',
    'seed-payment-method-wechat-pay', 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
) ON CONFLICT DO NOTHING;

-- Deployments-owned app-template catalog (read by the order center, written only
-- for the install counter). Mirrors the deployments baseline tables the
-- app-template order store and its fulfillment adapter touch.
CREATE TABLE IF NOT EXISTS deploy_app_template_category (
    id BIGINT NOT NULL PRIMARY KEY,
    uuid VARCHAR(36) NOT NULL,
    tenant_id BIGINT NOT NULL,
    organization_id BIGINT NOT NULL DEFAULT 0,
    parent_id BIGINT,
    category_key VARCHAR(64) NOT NULL,
    display_name VARCHAR(128) NOT NULL,
    description VARCHAR(512),
    sort_order INTEGER NOT NULL DEFAULT 0,
    status VARCHAR(16) NOT NULL DEFAULT 'ACTIVE',
    created_by BIGINT,
    updated_by BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version BIGINT NOT NULL DEFAULT 1,
    deleted_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS deploy_app_template (
    id BIGINT NOT NULL PRIMARY KEY,
    uuid VARCHAR(36) NOT NULL,
    tenant_id BIGINT NOT NULL,
    organization_id BIGINT NOT NULL DEFAULT 0,
    category_id BIGINT NOT NULL,
    author_user_id BIGINT NOT NULL,
    app_uuid VARCHAR(36) NOT NULL,
    template_type VARCHAR(16) NOT NULL DEFAULT 'APP',
    template_key VARCHAR(64) NOT NULL,
    display_name VARCHAR(200) NOT NULL,
    summary VARCHAR(512) NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    icon_media_ref VARCHAR(512),
    cover_media_ref VARCHAR(512),
    visibility VARCHAR(16) NOT NULL DEFAULT 'PRIVATE',
    pricing_model VARCHAR(16) NOT NULL DEFAULT 'FREE',
    price_minor BIGINT NOT NULL DEFAULT 0,
    currency VARCHAR(8) NOT NULL DEFAULT 'CNY',
    status VARCHAR(16) NOT NULL DEFAULT 'DRAFT',
    review_note VARCHAR(512),
    is_featured BOOLEAN NOT NULL DEFAULT FALSE,
    install_count BIGINT NOT NULL DEFAULT 0,
    view_count BIGINT NOT NULL DEFAULT 0,
    latest_version_uuid VARCHAR(36),
    metadata JSONB NOT NULL DEFAULT '{}',
    created_by BIGINT,
    updated_by BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version BIGINT NOT NULL DEFAULT 1,
    deleted_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS deploy_app_template_version (
    id BIGINT NOT NULL PRIMARY KEY,
    uuid VARCHAR(36) NOT NULL,
    tenant_id BIGINT NOT NULL,
    organization_id BIGINT NOT NULL DEFAULT 0,
    template_id BIGINT NOT NULL,
    template_version VARCHAR(64) NOT NULL,
    changelog TEXT NOT NULL DEFAULT '',
    artifact_uuid VARCHAR(36),
    source_app_version VARCHAR(64),
    platform_targets_json JSONB NOT NULL DEFAULT '[]',
    package_size_bytes BIGINT NOT NULL DEFAULT 0,
    checksum_sha256 VARCHAR(128),
    status VARCHAR(16) NOT NULL DEFAULT 'DRAFT',
    published_at TIMESTAMPTZ,
    metadata JSONB NOT NULL DEFAULT '{}',
    created_by BIGINT,
    updated_by BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version BIGINT NOT NULL DEFAULT 1,
    deleted_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS commerce_order_asset_refund_reversal (
    refund_id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    payment_attempt_id TEXT NOT NULL,
    refund_amount NUMERIC(20, 0) CHECK (refund_amount > 0),
    asset_amount NUMERIC(38, 0) NOT NULL CHECK (asset_amount >= 0),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'applied')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    applied_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS commerce_order_promotion_settlement_retry (
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    out_trade_no TEXT,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TIMESTAMPTZ NOT NULL,
    status TEXT NOT NULL DEFAULT 'retrying' CHECK (status IN ('retrying', 'failed')),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (tenant_id, organization_id, order_id)
);
