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
    category_id BIGINT NOT NULL DEFAULT 0,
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
    updated_at TEXT NOT NULL,
    seat_credit_monthly_amount NUMERIC(20,0),
    seat_credit_policy_version TEXT
);

ALTER TABLE membership_package
    ADD COLUMN IF NOT EXISTS audience TEXT NOT NULL DEFAULT 'personal';
ALTER TABLE membership_package
    ADD COLUMN IF NOT EXISTS seat_credit_monthly_amount NUMERIC(20,0);
ALTER TABLE membership_package
    ADD COLUMN IF NOT EXISTS seat_credit_policy_version TEXT;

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
    id, tenant_id, organization_id, category_id, spu_no, name, title, sales_status, status, created_at, updated_at
) VALUES (
    710001, '100001', '0', 0, 'membership-catalog', 'Membership Catalog', 'Membership Catalog', 'active', 'active', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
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

-- Payment app/merchant binding columns consumed by the current owner-order
-- checkout and compensation repository code. Keep this lightweight fixture in
-- sync with the production baseline for tables the order integration tests use.
ALTER TABLE commerce_payment_attempt
    ADD COLUMN IF NOT EXISTS app_identity_id TEXT,
    ADD COLUMN IF NOT EXISTS provider_app_id TEXT,
    ADD COLUMN IF NOT EXISTS merchant_id TEXT,
    ADD COLUMN IF NOT EXISTS provider_account_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_product TEXT;

ALTER TABLE commerce_payment_provider_account
    ADD COLUMN IF NOT EXISTS account_no TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS account_name TEXT,
    ADD COLUMN IF NOT EXISTS account_name_i18n JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS account_mode TEXT NOT NULL DEFAULT 'direct',
    ADD COLUMN IF NOT EXISTS settlement_currency TEXT NOT NULL DEFAULT 'CNY',
    ADD COLUMN IF NOT EXISTS country_code TEXT,
    ADD COLUMN IF NOT EXISTS partner_provider_account_id TEXT,
    ADD COLUMN IF NOT EXISTS certificate_expires_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS last_test_status TEXT,
    ADD COLUMN IF NOT EXISTS last_tested_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS version BIGINT NOT NULL DEFAULT 0;

ALTER TABLE commerce_payment_channel
    ADD COLUMN IF NOT EXISTS channel_name TEXT,
    ADD COLUMN IF NOT EXISTS channel_name_i18n JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS method_id TEXT,
    ADD COLUMN IF NOT EXISTS scene_code TEXT NOT NULL DEFAULT 'app',
    ADD COLUMN IF NOT EXISTS currency_code TEXT NOT NULL DEFAULT 'CNY',
    ADD COLUMN IF NOT EXISTS country_code TEXT,
    ADD COLUMN IF NOT EXISTS priority INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS sort_order INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS version BIGINT NOT NULL DEFAULT 0;

ALTER TABLE commerce_payment_method
    ADD COLUMN IF NOT EXISTS display_name_i18n JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS country_code TEXT;

ALTER TABLE commerce_payment_notify_domain
    ADD COLUMN IF NOT EXISTS version BIGINT NOT NULL DEFAULT 0;

ALTER TABLE commerce_payment_webhook_event
    ADD COLUMN IF NOT EXISTS retries INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS commerce_order_late_payment (
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    out_trade_no TEXT,
    payment_status TEXT NOT NULL,
    order_status TEXT NOT NULL,
    collected_amount NUMERIC(20, 0) CHECK (collected_amount >= 0),
    currency_code TEXT,
    settlement_amount_source TEXT NOT NULL DEFAULT 'unresolved'
        CHECK (settlement_amount_source IN ('order_total', 'payment_attempt', 'unresolved')),
    CHECK ((settlement_amount_source = 'unresolved') = (collected_amount IS NULL)),
    CHECK ((collected_amount IS NULL) = (currency_code IS NULL)),
    disposition TEXT NOT NULL DEFAULT 'pending'
        CHECK (disposition IN ('pending', 'refund_required', 'fulfillment_required', 'resolved', 'abandoned')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    leased_until TIMESTAMPTZ,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_action TEXT,
    resolution_evidence JSONB NOT NULL DEFAULT '{}'::jsonb
        CHECK (jsonb_typeof(resolution_evidence) = 'object'),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (tenant_id, organization_id, order_id)
);


-- sdkwork:migration
-- id: 0039_membership_seat_shrink_requests
-- engine: postgres
-- module: sdkwork-order
-- purpose: Persist dedicated paid-team seat-shrink requests, frozen partial
--   refund quotes, and refund obligations separate from full purchase refunds.
-- reversible: true
-- rollback: down-migration - already committed membership shrinks and paid
--   refunds remain external evidence and are not reversed.
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: none.


CREATE TABLE IF NOT EXISTS commerce_membership_seat_shrink_request (
    id                         TEXT NOT NULL,
    tenant_id                  TEXT NOT NULL,
    organization_id            TEXT NOT NULL DEFAULT '0',
    owner_user_id              TEXT NOT NULL,
    subscription_id            TEXT NOT NULL,
    expected_version           BIGINT NOT NULL,
    target_seats               INTEGER NOT NULL,
    idempotency_key            TEXT NOT NULL,
    request_fingerprint        TEXT NOT NULL,
    requested_at               TIMESTAMPTZ NOT NULL,
    status                     TEXT NOT NULL,
    membership_shrink_id       TEXT,
    membership_receipt_json    JSONB,
    previous_seats             INTEGER,
    occupied_seats             INTEGER,
    floor_seats                INTEGER,
    subscription_version_after BIGINT,
    last_error                 TEXT,
    created_at                 TIMESTAMPTZ NOT NULL,
    updated_at                 TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_shrink_request PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_shrink_idempotency
        UNIQUE (tenant_id, organization_id, owner_user_id, idempotency_key),
    CONSTRAINT ck_commerce_membership_seat_shrink_target CHECK (target_seats >= 1),
    CONSTRAINT ck_commerce_membership_seat_shrink_version CHECK (expected_version >= 0),
    CONSTRAINT ck_commerce_membership_seat_shrink_status CHECK (status IN (
        'quoted', 'membership_failed', 'membership_committing', 'membership_committed',
        'no_refund', 'refund_obligation_pending', 'refunded', 'no_op'
    ))
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_shrink_subscription
    ON commerce_membership_seat_shrink_request (
        tenant_id, organization_id, subscription_id, requested_at DESC
    );

CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_quote (
    request_id                TEXT NOT NULL,
    tenant_id                 TEXT NOT NULL,
    organization_id           TEXT NOT NULL DEFAULT '0',
    owner_user_id             TEXT NOT NULL,
    source_order_id           TEXT NOT NULL,
    currency_code             VARCHAR(3) NOT NULL,
    paid_amount_minor         BIGINT NOT NULL,
    prior_refunds_minor       BIGINT NOT NULL,
    refundable_before_minor   BIGINT NOT NULL,
    previous_seats            INTEGER NOT NULL,
    target_seats              INTEGER NOT NULL,
    removed_seats             INTEGER NOT NULL,
    period_starts_at          TIMESTAMPTZ NOT NULL,
    period_ends_at            TIMESTAMPTZ NOT NULL,
    period_micros             BIGINT NOT NULL,
    remaining_micros          BIGINT NOT NULL,
    policy_version            TEXT NOT NULL,
    quoted_refund_minor       BIGINT NOT NULL,
    created_at                TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_refund_quote PRIMARY KEY (request_id),
    CONSTRAINT fk_commerce_membership_seat_refund_quote_request
        FOREIGN KEY (request_id) REFERENCES commerce_membership_seat_shrink_request(id)
        ON DELETE RESTRICT,
    CONSTRAINT ck_commerce_membership_seat_refund_quote_amounts CHECK (
        paid_amount_minor >= 0 AND prior_refunds_minor >= 0
        AND refundable_before_minor >= 0
        AND refundable_before_minor = paid_amount_minor - prior_refunds_minor
        AND removed_seats > 0
        AND quoted_refund_minor >= 0
        AND quoted_refund_minor <= refundable_before_minor
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_window CHECK (
        period_starts_at < period_ends_at
        AND period_micros > 0
        AND remaining_micros > 0
        AND remaining_micros <= period_micros
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_currency CHECK (
        currency_code ~ '^[A-Z]{3}$'
    )
);

CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_obligation (
    id                    TEXT NOT NULL,
    tenant_id             TEXT NOT NULL,
    organization_id       TEXT NOT NULL DEFAULT '0',
    owner_user_id         TEXT NOT NULL,
    request_id            TEXT NOT NULL,
    source_order_id       TEXT NOT NULL,
    amount_minor          BIGINT NOT NULL,
    currency_code         VARCHAR(3) NOT NULL,
    purpose               TEXT NOT NULL DEFAULT 'membership_seat_shrink',
    status                TEXT NOT NULL,
    psp_request_id        TEXT,
    psp_refund_reference  TEXT,
    idempotency_key       TEXT NOT NULL,
    attempts              INTEGER NOT NULL DEFAULT 0,
    last_error            TEXT,
    created_at            TIMESTAMPTZ NOT NULL,
    updated_at            TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_refund_obligation PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_refund_obligation_request
        UNIQUE (tenant_id, request_id),
    CONSTRAINT uk_commerce_membership_seat_refund_obligation_idem
        UNIQUE (tenant_id, idempotency_key),
    CONSTRAINT ck_commerce_membership_seat_refund_obligation_purpose
        CHECK (purpose = 'membership_seat_shrink'),
    CONSTRAINT ck_commerce_membership_seat_refund_obligation_status
        CHECK (status IN ('pending_psp_unwired', 'submitted', 'completed', 'failed')),
    CONSTRAINT ck_commerce_membership_seat_refund_obligation_amount CHECK (amount_minor > 0),
    CONSTRAINT fk_commerce_membership_seat_refund_obligation_request
        FOREIGN KEY (request_id) REFERENCES commerce_membership_seat_shrink_request(id)
        ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_order
    ON commerce_membership_seat_refund_obligation (
        tenant_id, source_order_id, status
    );

-- sdkwork:migration
-- id: 0040_membership_seat_shrink_refund_execution
-- engine: postgres
-- module: sdkwork-order
-- purpose: Link the dedicated team-seat-shrink partial refund request to the
--   frozen quote/obligation and persist the captured payment evidence needed to
--   submit exactly one PSP partial refund with a stable idempotency key.
-- reversible: true
-- rollback: down-migration - a completed PSP refund remains external evidence
--   and is not reversed.
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: pending_psp_unwired -> pending_psp. Existing quote rows without a
--   payment snapshot stay nullable and fail closed at execution.


ALTER TABLE commerce_membership_seat_refund_quote
    ADD COLUMN IF NOT EXISTS payment_attempt_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_method TEXT,
    ADD COLUMN IF NOT EXISTS provider_code TEXT,
    ADD COLUMN IF NOT EXISTS captured_amount_minor BIGINT,
    ADD COLUMN IF NOT EXISTS captured_currency_code VARCHAR(3);

ALTER TABLE commerce_membership_seat_refund_obligation
    ADD COLUMN IF NOT EXISTS payment_attempt_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_method TEXT,
    ADD COLUMN IF NOT EXISTS provider_code TEXT,
    ADD COLUMN IF NOT EXISTS captured_amount_minor BIGINT,
    ADD COLUMN IF NOT EXISTS captured_currency_code VARCHAR(3),
    ADD COLUMN IF NOT EXISTS psp_idempotency_key TEXT;

ALTER TABLE commerce_order_refund_request
    ADD COLUMN IF NOT EXISTS purpose TEXT NOT NULL DEFAULT 'order_refund',
    ADD COLUMN IF NOT EXISTS membership_seat_shrink_request_id TEXT,
    ADD COLUMN IF NOT EXISTS membership_seat_refund_obligation_id TEXT;

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_status;
UPDATE commerce_membership_seat_refund_obligation
   SET status = 'pending_psp'
 WHERE status = 'pending_psp_unwired';
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_status
    CHECK (status IN ('pending_psp', 'submitted', 'completed', 'failed'));

ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_purpose;
ALTER TABLE commerce_order_refund_request
    ADD CONSTRAINT ck_commerce_order_refund_request_purpose
    CHECK (purpose IN ('order_refund', 'membership_seat_shrink'));
ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_seat_shrink_link;
ALTER TABLE commerce_order_refund_request
    ADD CONSTRAINT ck_commerce_order_refund_request_seat_shrink_link
    CHECK (
        (purpose = 'order_refund'
         AND membership_seat_shrink_request_id IS NULL
         AND membership_seat_refund_obligation_id IS NULL)
        OR
        (purpose = 'membership_seat_shrink'
         AND membership_seat_shrink_request_id IS NOT NULL
         AND membership_seat_refund_obligation_id IS NOT NULL)
    );

CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_request
    ON commerce_order_refund_request (tenant_id, membership_seat_shrink_request_id)
    WHERE membership_seat_shrink_request_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_obligation
    ON commerce_order_refund_request (tenant_id, membership_seat_refund_obligation_id)
    WHERE membership_seat_refund_obligation_id IS NOT NULL;

ALTER TABLE commerce_membership_seat_refund_quote
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_quote_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_quote
    ADD CONSTRAINT ck_commerce_membership_seat_refund_quote_payment_snapshot
    CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor = paid_amount_minor
         AND captured_currency_code = currency_code)
    );

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_payment_snapshot
    CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL
         AND psp_idempotency_key IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor >= amount_minor
         AND captured_currency_code = currency_code
         AND psp_idempotency_key IS NOT NULL)
    );

-- sdkwork:migration
-- id: 0041_membership_seat_shrink_multi_period
-- engine: postgres
-- module: sdkwork-order
-- purpose: Extend the dedicated team seat-shrink refund from one paid order to
--   every paid coverage period (purchase, renewal, add_seats) with frozen
--   per-order allocations, per-line obligations and per-line refund requests.
-- reversible: true
-- rollback: down-migration
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: one line per existing frozen single-order quote so in-flight
--   obligations keep resolving through the same frozen amount.


CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_quote_line (
    id                       TEXT NOT NULL,
    request_id               TEXT NOT NULL,
    line_no                  INTEGER NOT NULL,
    tenant_id                TEXT NOT NULL,
    organization_id          TEXT NOT NULL DEFAULT '0',
    owner_user_id            TEXT NOT NULL,
    period_id                TEXT NOT NULL,
    period_kind              TEXT NOT NULL,
    period_starts_at         TIMESTAMPTZ NOT NULL,
    period_ends_at           TIMESTAMPTZ NOT NULL,
    source_order_id          TEXT NOT NULL,
    source_order_item_id     TEXT,
    source_action            TEXT NOT NULL,
    seats_basis              BIGINT NOT NULL,
    paid_amount_minor        BIGINT NOT NULL,
    prior_refunds_minor      BIGINT NOT NULL,
    refundable_before_minor  BIGINT NOT NULL,
    removed_seats_applied    BIGINT NOT NULL,
    coverage_starts_at       TIMESTAMPTZ NOT NULL,
    coverage_ends_at         TIMESTAMPTZ NOT NULL,
    coverage_micros          BIGINT NOT NULL,
    remaining_micros         BIGINT NOT NULL,
    currency_code            VARCHAR(3) NOT NULL,
    payment_attempt_id       TEXT,
    payment_method           TEXT,
    provider_code            TEXT,
    captured_amount_minor    BIGINT,
    captured_currency_code   VARCHAR(3),
    quoted_refund_minor      BIGINT NOT NULL,
    policy_version           TEXT NOT NULL,
    created_at               TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_refund_quote_line PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_refund_quote_line_no
        UNIQUE (tenant_id, request_id, line_no),
    CONSTRAINT uk_commerce_membership_seat_refund_quote_line_order
        UNIQUE (tenant_id, request_id, source_order_id),
    CONSTRAINT fk_commerce_membership_seat_refund_quote_line_request
        FOREIGN KEY (request_id)
        REFERENCES commerce_membership_seat_shrink_request(id)
        ON DELETE RESTRICT,
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_period_kind
        CHECK (period_kind IN ('current', 'future')),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_action
        CHECK (source_action IN ('purchase', 'renew', 'add_seats')),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_amounts CHECK (
        line_no >= 0
        AND seats_basis > 0
        AND paid_amount_minor > 0
        AND prior_refunds_minor >= 0
        AND refundable_before_minor >= 0
        AND refundable_before_minor = paid_amount_minor - prior_refunds_minor
        AND removed_seats_applied >= 0
        AND removed_seats_applied <= seats_basis
        AND quoted_refund_minor >= 0
        AND quoted_refund_minor <= refundable_before_minor
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_window CHECK (
        period_starts_at < period_ends_at
        AND coverage_starts_at >= period_starts_at
        AND coverage_ends_at <= period_ends_at
        AND coverage_starts_at < coverage_ends_at
        AND coverage_micros > 0
        AND remaining_micros > 0
        AND remaining_micros <= coverage_micros
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_currency CHECK (
        currency_code ~ '^[A-Z]{3}$'
        AND (captured_currency_code IS NULL OR captured_currency_code ~ '^[A-Z]{3}$')
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_payment_snapshot CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor = paid_amount_minor
         AND captured_currency_code = currency_code)
    )
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_period
    ON commerce_membership_seat_refund_quote_line (
        tenant_id, request_id, period_starts_at, line_no
    );
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_order
    ON commerce_membership_seat_refund_quote_line (
        tenant_id, source_order_id, created_at DESC
    );

-- Backfill one frozen line for every pre-existing single-order quote. The
-- original quote remains the summary row; the line is the operational unit.
INSERT INTO commerce_membership_seat_refund_quote_line
    (id, request_id, line_no, tenant_id, organization_id, owner_user_id,
     period_id, period_kind, period_starts_at, period_ends_at, source_order_id,
     source_action, seats_basis, paid_amount_minor, prior_refunds_minor,
     refundable_before_minor, removed_seats_applied, coverage_starts_at,
     coverage_ends_at, coverage_micros, remaining_micros, currency_code,
     payment_attempt_id, payment_method, provider_code, captured_amount_minor,
     captured_currency_code, quoted_refund_minor, policy_version, created_at)
SELECT
    'membership-seat-refund-line-' || q.request_id || '-0',
    q.request_id,
    0,
    q.tenant_id,
    q.organization_id,
    q.owner_user_id,
    '',
    'current',
    q.period_starts_at,
    q.period_ends_at,
    q.source_order_id,
    'purchase',
    q.previous_seats,
    q.paid_amount_minor,
    q.prior_refunds_minor,
    q.refundable_before_minor,
    q.removed_seats,
    q.period_starts_at,
    q.period_ends_at,
    q.period_micros,
    q.remaining_micros,
    q.currency_code,
    q.payment_attempt_id,
    q.payment_method,
    q.provider_code,
    q.captured_amount_minor,
    q.captured_currency_code,
    q.quoted_refund_minor,
    q.policy_version,
    q.created_at
FROM commerce_membership_seat_refund_quote q
JOIN commerce_membership_seat_shrink_request r
  ON r.tenant_id = q.tenant_id AND r.id = q.request_id
WHERE NOT EXISTS (
    SELECT 1
    FROM commerce_membership_seat_refund_quote_line l
    WHERE l.tenant_id = q.tenant_id AND l.request_id = q.request_id
)
ON CONFLICT (tenant_id, request_id, line_no) DO NOTHING;

ALTER TABLE commerce_membership_seat_refund_obligation
    ADD COLUMN IF NOT EXISTS quote_line_id TEXT,
    ADD COLUMN IF NOT EXISTS period_id TEXT;

UPDATE commerce_membership_seat_refund_obligation o
SET quote_line_id = l.id,
    period_id = l.period_id
FROM commerce_membership_seat_refund_quote_line l
WHERE l.tenant_id = o.tenant_id
  AND l.request_id = o.request_id
  AND l.line_no = 0
  AND (o.quote_line_id IS NULL OR o.period_id IS NULL);

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS uk_commerce_membership_seat_refund_obligation_request;

CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_obligation_line
    ON commerce_membership_seat_refund_obligation (tenant_id, quote_line_id)
    WHERE quote_line_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_period
    ON commerce_membership_seat_refund_obligation (tenant_id, request_id, period_id);

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_quote_line;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_quote_line
    FOREIGN KEY (quote_line_id)
    REFERENCES commerce_membership_seat_refund_quote_line (id)
    ON DELETE RESTRICT;

-- One dedicated refund request now exists per frozen order line. Uniqueness is
-- by obligation link; the old request-wide unique index would cap a shrink at
-- one order and is replaced.
DROP INDEX IF EXISTS uk_order_refund_request_seat_shrink_request;
