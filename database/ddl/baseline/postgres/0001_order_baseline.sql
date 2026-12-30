--
-- PostgreSQL database dump
--


-- Dumped from database version 18.6 (Debian 18.6-1.pgdg12+2)
-- Dumped by pg_dump version 18.6 (Debian 18.6-1.pgdg12+2)

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: commerce_account_value_package; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_account_value_package (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    package_code text NOT NULL,
    display_name text NOT NULL,
    target_asset text NOT NULL,
    grant_amount numeric(20,0) NOT NULL,
    bonus_amount numeric(20,0) DEFAULT 0 NOT NULL,
    price_amount numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    sort_weight bigint DEFAULT 0 NOT NULL,
    valid_from text,
    valid_to text,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    retired_at timestamp with time zone,
    CONSTRAINT ck_commerce_account_value_package_bonus_amount_non_negative CHECK ((bonus_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_account_value_package_grant_amount_non_negative CHECK ((grant_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_account_value_package_price_amount_non_negative CHECK ((price_amount >= (0)::numeric))
);


--
-- Name: commerce_after_sales_event; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_after_sales_event (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    after_sales_id text NOT NULL,
    event_no text NOT NULL,
    event_type text NOT NULL,
    from_status text,
    to_status text NOT NULL,
    actor_type text DEFAULT 'buyer'::text NOT NULL,
    actor_id text,
    request_id text,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_after_sales_request; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_after_sales_request (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    after_sales_no text NOT NULL,
    order_id text NOT NULL,
    owner_user_id text NOT NULL,
    after_sales_type text NOT NULL,
    status text DEFAULT 'submitted'::text NOT NULL,
    refund_status text DEFAULT 'none'::text NOT NULL,
    return_status text DEFAULT 'none'::text NOT NULL,
    exchange_status text DEFAULT 'none'::text NOT NULL,
    reason_code text NOT NULL,
    description text,
    requested_amount text NOT NULL,
    approved_amount numeric(20,0) DEFAULT 0 NOT NULL,
    refund_request_id text,
    currency_code text NOT NULL,
    requested_by_type text DEFAULT 'buyer'::text NOT NULL,
    requested_by text,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_after_sales_request_approved_amount_non_negative CHECK ((approved_amount >= (0)::numeric))
);


--
-- Name: commerce_after_sales_request_item; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_after_sales_request_item (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    after_sales_id text NOT NULL,
    order_item_id text NOT NULL,
    quantity integer NOT NULL,
    requested_amount numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_after_sales_request_item_requested_amount_non_negat CHECK ((requested_amount >= (0)::numeric))
);


--
-- Name: commerce_after_sales_return_shipment; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_after_sales_return_shipment (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    after_sales_id text NOT NULL,
    return_shipment_no text CONSTRAINT commerce_after_sales_return_shipmen_return_shipment_no_not_null NOT NULL,
    carrier_code text,
    tracking_no text,
    status text DEFAULT 'submitted'::text NOT NULL,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_carrier; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_carrier (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    carrier_code text NOT NULL,
    carrier_name text NOT NULL,
    tracking_url_template text,
    status text DEFAULT 'active'::text NOT NULL,
    sort_order bigint DEFAULT 0 NOT NULL,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: commerce_cart; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_cart (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    owner_user_id text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    currency_code text DEFAULT 'CNY'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_commerce_cart_currency CHECK ((char_length(currency_code) = 3)),
    CONSTRAINT ck_commerce_cart_status CHECK ((status = ANY (ARRAY['active'::text, 'converted'::text, 'abandoned'::text, 'expired'::text])))
);


--
-- Name: commerce_cart_item; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_cart_item (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    cart_id text NOT NULL,
    sku_id text NOT NULL,
    spu_id text,
    quantity bigint NOT NULL,
    selected boolean DEFAULT true NOT NULL,
    product_title text,
    sku_name text,
    image_url text,
    unit_price_minor bigint DEFAULT 0 NOT NULL,
    price_scale smallint DEFAULT 2 NOT NULL,
    currency_code text DEFAULT 'CNY'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_commerce_cart_item_currency CHECK ((char_length(currency_code) = 3)),
    CONSTRAINT ck_commerce_cart_item_price_scale CHECK (((price_scale >= 0) AND (price_scale <= 6))),
    CONSTRAINT ck_commerce_cart_item_quantity CHECK (((quantity >= 1) AND (quantity <= 999))),
    CONSTRAINT ck_commerce_cart_item_unit_price CHECK ((unit_price_minor >= 0))
);


--
-- Name: commerce_checkout_line; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_checkout_line (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    checkout_session_id text NOT NULL,
    product_id text,
    shop_id text,
    sku_id text NOT NULL,
    sku_snapshot_json text NOT NULL,
    selected_options_hash text,
    quantity bigint NOT NULL,
    purchase_type text NOT NULL,
    fulfillment_type text NOT NULL,
    price_amount_snapshot numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    selected smallint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_checkout_line_price_amount_snapshot_non_negative CHECK ((price_amount_snapshot >= (0)::numeric))
);


--
-- Name: commerce_checkout_quote; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_checkout_quote (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    checkout_session_id text NOT NULL,
    quote_no text NOT NULL,
    original_amount numeric(20,0) NOT NULL,
    discount_amount numeric(20,0) NOT NULL,
    payable_amount numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    quote_status text NOT NULL,
    expires_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_checkout_quote_discount_amount_non_negative CHECK ((discount_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_checkout_quote_original_amount_non_negative CHECK ((original_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_checkout_quote_payable_amount_non_negative CHECK ((payable_amount >= (0)::numeric))
);


--
-- Name: commerce_checkout_session; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_checkout_session (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    checkout_session_no text NOT NULL,
    owner_user_id text NOT NULL,
    source_type text NOT NULL,
    status text NOT NULL,
    currency_code text NOT NULL,
    promotion_snapshot_json text DEFAULT '[]'::text NOT NULL,
    request_hash text NOT NULL,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    shop_id text,
    merchant_organization_id text,
    shop_snapshot_json text,
    shipping_address_snapshot_json text,
    expires_at timestamp with time zone,
    submitted_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_demand_claim; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_demand_claim (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    claim_no text NOT NULL,
    demand_id text NOT NULL,
    demand_title text NOT NULL,
    demand_category text,
    demand_type text DEFAULT 'other'::text NOT NULL,
    app_form text,
    app_forms text[] DEFAULT '{}'::text[] NOT NULL,
    budget_text text,
    budget_min text,
    budget_max text,
    bid_deadline timestamp with time zone,
    publisher_user_id text NOT NULL,
    publisher_company_name text,
    bidder_user_id text NOT NULL,
    bidder_company_id text,
    quote_amount_minor numeric(20,0) NOT NULL,
    quote_currency text DEFAULT 'CNY'::text NOT NULL,
    delivery_days integer,
    proposal text NOT NULL,
    status text DEFAULT 'submitted'::text NOT NULL,
    reject_reason text,
    withdraw_reason text,
    cancel_reason text,
    delivery_note text,
    delivery_attachment_urls text DEFAULT '[]'::text NOT NULL,
    order_id text,
    order_no text,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    submitted_at timestamp with time zone NOT NULL,
    accepted_at timestamp with time zone,
    started_at timestamp with time zone,
    delivered_at timestamp with time zone,
    completed_at timestamp with time zone,
    closed_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_demand_claim_delivery_days_positive CHECK (((delivery_days IS NULL) OR (delivery_days > 0))),
    CONSTRAINT ck_commerce_demand_claim_quote_minor_non_negative CHECK ((quote_amount_minor >= (0)::numeric))
);


--
-- Name: commerce_demand_claim_event; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_demand_claim_event (
    id text NOT NULL,
    tenant_id text NOT NULL,
    claim_id text NOT NULL,
    event_no text NOT NULL,
    event_type text NOT NULL,
    from_status text,
    to_status text NOT NULL,
    actor_type text NOT NULL,
    actor_id text,
    message text,
    payload_json text DEFAULT '{}'::text NOT NULL,
    request_id text,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL
);


--
-- Name: commerce_dispatch_earning; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_earning (
    id text NOT NULL,
    tenant_id text NOT NULL,
    task_id text NOT NULL,
    order_id text NOT NULL,
    worker_id text NOT NULL,
    worker_org_id text,
    gross_amount_minor numeric(20,0) NOT NULL,
    platform_fee_minor numeric(20,0) DEFAULT 0 NOT NULL,
    net_amount_minor numeric(20,0) NOT NULL,
    currency text DEFAULT 'CNY'::text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    available_at timestamp with time zone,
    dispute_deadline_at timestamp with time zone,
    settled_at timestamp with time zone,
    account_entry_id text,
    reversal_entry_id text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    stage_id text,
    CONSTRAINT ck_dispatch_earning_amounts_non_negative CHECK (((gross_amount_minor >= (0)::numeric) AND (platform_fee_minor >= (0)::numeric) AND (net_amount_minor >= (0)::numeric))),
    CONSTRAINT ck_dispatch_earning_status CHECK ((status = ANY (ARRAY['pending'::text, 'available'::text, 'frozen'::text, 'settled'::text, 'reversed'::text])))
);


--
-- Name: commerce_dispatch_event; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_event (
    id text NOT NULL,
    tenant_id text NOT NULL,
    task_id text NOT NULL,
    event_no text NOT NULL,
    event_type text NOT NULL,
    from_status text,
    to_status text NOT NULL,
    actor_type text NOT NULL,
    actor_id text,
    message text,
    payload_json text DEFAULT '{}'::text NOT NULL,
    request_id text,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_dispatch_material; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_material (
    id text NOT NULL,
    tenant_id text NOT NULL,
    task_id text NOT NULL,
    stage_id text,
    material_code text NOT NULL,
    name text NOT NULL,
    required boolean DEFAULT true NOT NULL,
    source text DEFAULT 'requester'::text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    attachment_urls text DEFAULT '[]'::text NOT NULL,
    submitted_by text,
    submitted_at timestamp with time zone,
    submit_count integer DEFAULT 0 NOT NULL,
    reviewed_by text,
    reviewed_at timestamp with time zone,
    review_note text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_material_source CHECK ((source = ANY (ARRAY['requester'::text, 'worker'::text]))),
    CONSTRAINT ck_dispatch_material_status CHECK ((status = ANY (ARRAY['pending'::text, 'submitted'::text, 'accepted'::text, 'rejected'::text, 'waived'::text]))),
    CONSTRAINT ck_dispatch_material_submit_count_non_negative CHECK ((submit_count >= 0))
);


--
-- Name: commerce_dispatch_offer; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_offer (
    id text NOT NULL,
    tenant_id text NOT NULL,
    task_id text NOT NULL,
    offer_no text NOT NULL,
    round_no integer DEFAULT 1 NOT NULL,
    worker_id text NOT NULL,
    worker_org_id text,
    channel text DEFAULT 'push'::text NOT NULL,
    status text DEFAULT 'offered'::text NOT NULL,
    score numeric(6,2),
    score_breakdown_json text DEFAULT '{}'::text NOT NULL,
    expires_at timestamp with time zone,
    responded_at timestamp with time zone,
    idempotency_key text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_offer_channel CHECK ((channel = ANY (ARRAY['push'::text, 'hall'::text]))),
    CONSTRAINT ck_dispatch_offer_status CHECK ((status = ANY (ARRAY['offered'::text, 'accepted'::text, 'declined'::text, 'expired'::text, 'revoked'::text])))
);


--
-- Name: commerce_dispatch_policy; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_policy (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    service_type text NOT NULL,
    profile text NOT NULL,
    default_mode text DEFAULT 'grab'::text NOT NULL,
    radius_meters integer DEFAULT 3000 NOT NULL,
    max_rounds integer DEFAULT 5 NOT NULL,
    offer_ttl_seconds integer DEFAULT 300 NOT NULL,
    assign_ttl_seconds integer DEFAULT 120 NOT NULL,
    auto_assign_enabled boolean DEFAULT false NOT NULL,
    commission_rate_bp integer DEFAULT 1000 NOT NULL,
    min_credit_score integer DEFAULT 0 NOT NULL,
    max_concurrent_tasks integer DEFAULT 1 NOT NULL,
    allow_grab boolean DEFAULT true NOT NULL,
    required_credential_types text DEFAULT '[]'::text NOT NULL,
    restrict_to_merchant_org boolean DEFAULT false NOT NULL,
    stage_overdue_warn_hours integer DEFAULT 48 NOT NULL,
    cancellation_rule_json text DEFAULT '{}'::text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    version bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_policy_commission CHECK (((commission_rate_bp >= 0) AND (commission_rate_bp <= 10000))),
    CONSTRAINT ck_dispatch_policy_mode CHECK ((default_mode = ANY (ARRAY['assign'::text, 'grab'::text, 'auto'::text]))),
    CONSTRAINT ck_dispatch_policy_positive CHECK (((max_rounds >= 1) AND (offer_ttl_seconds >= 1) AND (assign_ttl_seconds >= 1) AND (max_concurrent_tasks >= 1) AND (radius_meters >= 0))),
    CONSTRAINT ck_dispatch_policy_profile CHECK ((profile = ANY (ARRAY['instant'::text, 'professional'::text])))
);


--
-- Name: commerce_dispatch_stage_template; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_stage_template (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    service_type text NOT NULL,
    version integer DEFAULT 1 NOT NULL,
    status text DEFAULT 'draft'::text NOT NULL,
    created_by text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_stage_template_status CHECK ((status = ANY (ARRAY['draft'::text, 'active'::text, 'retired'::text]))),
    CONSTRAINT ck_dispatch_stage_template_version_positive CHECK ((version >= 1))
);


--
-- Name: commerce_dispatch_stage_template_item; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_stage_template_item (
    id text NOT NULL,
    tenant_id text NOT NULL,
    template_id text NOT NULL,
    stage_code text NOT NULL,
    name text NOT NULL,
    seq integer NOT NULL,
    description text,
    default_duration_days integer DEFAULT 1 CONSTRAINT commerce_dispatch_stage_template_default_duration_days_not_null NOT NULL,
    deliverable_required boolean DEFAULT true CONSTRAINT commerce_dispatch_stage_template__deliverable_required_not_null NOT NULL,
    client_confirm_required boolean DEFAULT true CONSTRAINT commerce_dispatch_stage_templa_client_confirm_required_not_null NOT NULL,
    auto_confirm_days integer,
    earning_weight_bp integer DEFAULT 0 CONSTRAINT commerce_dispatch_stage_template_ite_earning_weight_bp_not_null NOT NULL,
    required_material_codes text DEFAULT '[]'::text CONSTRAINT commerce_dispatch_stage_templa_required_material_codes_not_null NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    duration_is_business_days boolean DEFAULT false CONSTRAINT commerce_dispatch_stage_temp_duration_is_business_days_not_null NOT NULL,
    CONSTRAINT ck_dispatch_stage_item_auto_confirm_positive CHECK (((auto_confirm_days IS NULL) OR (auto_confirm_days >= 1))),
    CONSTRAINT ck_dispatch_stage_item_duration_positive CHECK ((default_duration_days >= 1)),
    CONSTRAINT ck_dispatch_stage_item_seq_positive CHECK ((seq >= 1)),
    CONSTRAINT ck_dispatch_stage_item_weight_range CHECK (((earning_weight_bp >= 0) AND (earning_weight_bp <= 10000)))
);


--
-- Name: commerce_dispatch_task; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_task (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    dispatch_no text NOT NULL,
    order_id text NOT NULL,
    order_no text,
    source text DEFAULT 'order'::text NOT NULL,
    profile text NOT NULL,
    service_type text NOT NULL,
    mode text DEFAULT 'grab'::text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    priority integer DEFAULT 0 NOT NULL,
    requester_user_id text NOT NULL,
    requester_org_id text,
    claim_id text,
    stage_template_version integer,
    service_region_code text,
    pickup_address text,
    pickup_contact_name text,
    pickup_contact_phone text,
    pickup_lat numeric(9,6),
    pickup_lng numeric(9,6),
    pickup_geohash text,
    dropoff_address text,
    dropoff_lat numeric(9,6),
    dropoff_lng numeric(9,6),
    dropoff_geohash text,
    distance_meters integer,
    estimated_duration_minutes integer,
    scheduled_at timestamp with time zone,
    service_deadline_at timestamp with time zone,
    goods_note text,
    amount_minor numeric(20,0) NOT NULL,
    currency text DEFAULT 'CNY'::text NOT NULL,
    platform_fee_minor numeric(20,0) DEFAULT 0 NOT NULL,
    worker_earning_minor numeric(20,0) DEFAULT 0 NOT NULL,
    commission_rate_bp integer DEFAULT 0 NOT NULL,
    policy_snapshot_json text DEFAULT '{}'::text NOT NULL,
    round_no integer DEFAULT 1 NOT NULL,
    max_rounds integer DEFAULT 5 NOT NULL,
    offer_ttl_seconds integer DEFAULT 300 NOT NULL,
    offer_expires_at timestamp with time zone,
    assigned_worker_id text,
    assigned_worker_org_id text,
    assigned_offer_id text,
    accepted_at timestamp with time zone,
    arrived_at timestamp with time zone,
    started_at timestamp with time zone,
    delivered_at timestamp with time zone,
    completed_at timestamp with time zone,
    settled_at timestamp with time zone,
    cancelled_at timestamp with time zone,
    cancel_reason text,
    cancel_actor text,
    delivery_note text,
    delivery_attachment_urls text DEFAULT '[]'::text NOT NULL,
    version bigint DEFAULT 1 NOT NULL,
    request_no text,
    idempotency_key text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_task_amounts_non_negative CHECK (((amount_minor >= (0)::numeric) AND (platform_fee_minor >= (0)::numeric) AND (worker_earning_minor >= (0)::numeric))),
    CONSTRAINT ck_dispatch_task_commission_range CHECK (((commission_rate_bp >= 0) AND (commission_rate_bp <= 10000))),
    CONSTRAINT ck_dispatch_task_mode CHECK ((mode = ANY (ARRAY['assign'::text, 'grab'::text, 'auto'::text]))),
    CONSTRAINT ck_dispatch_task_profile CHECK ((profile = ANY (ARRAY['instant'::text, 'professional'::text]))),
    CONSTRAINT ck_dispatch_task_rounds CHECK (((round_no >= 1) AND (max_rounds >= 1) AND (round_no <= max_rounds))),
    CONSTRAINT ck_dispatch_task_status CHECK ((status = ANY (ARRAY['pending'::text, 'offering'::text, 'assigned'::text, 'arrived'::text, 'in_service'::text, 'delivered'::text, 'completed'::text, 'settled'::text, 'reassigning'::text, 'cancelled'::text, 'expired'::text])))
);


--
-- Name: commerce_dispatch_task_stage; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_task_stage (
    id text NOT NULL,
    tenant_id text NOT NULL,
    task_id text NOT NULL,
    worker_id text,
    template_version integer,
    stage_code text NOT NULL,
    name text NOT NULL,
    seq integer NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    due_at timestamp with time zone,
    started_at timestamp with time zone,
    submitted_at timestamp with time zone,
    confirmed_at timestamp with time zone,
    deliverable_note text,
    deliverable_attachment_urls text DEFAULT '[]'::text CONSTRAINT commerce_dispatch_task_stag_deliverable_attachment_url_not_null NOT NULL,
    rework_count integer DEFAULT 0 NOT NULL,
    last_reject_reason text,
    earning_weight_bp integer DEFAULT 0 NOT NULL,
    required_material_codes text DEFAULT '[]'::text NOT NULL,
    version bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    duration_is_business_days boolean DEFAULT false NOT NULL,
    CONSTRAINT ck_dispatch_task_stage_rework_non_negative CHECK ((rework_count >= 0)),
    CONSTRAINT ck_dispatch_task_stage_seq_positive CHECK ((seq >= 1)),
    CONSTRAINT ck_dispatch_task_stage_status CHECK ((status = ANY (ARRAY['pending'::text, 'active'::text, 'blocked'::text, 'submitted'::text, 'confirmed'::text, 'skipped'::text])))
);


--
-- Name: commerce_dispatch_worker; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_worker (
    id text NOT NULL,
    tenant_id text NOT NULL,
    user_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    worker_no text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    service_types text[] DEFAULT '{}'::text[] NOT NULL,
    service_area_codes text[] DEFAULT '{}'::text[] NOT NULL,
    rating numeric(3,2) DEFAULT 0 NOT NULL,
    completed_count bigint DEFAULT 0 NOT NULL,
    cancel_count bigint DEFAULT 0 NOT NULL,
    decline_count bigint DEFAULT 0 NOT NULL,
    credit_score integer DEFAULT 100 NOT NULL,
    capacity integer DEFAULT 1 NOT NULL,
    online_status text DEFAULT 'offline'::text NOT NULL,
    last_lat numeric(9,6),
    last_lng numeric(9,6),
    last_geohash text,
    last_heartbeat_at timestamp with time zone,
    verified_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_worker_capacity CHECK ((capacity >= 1)),
    CONSTRAINT ck_dispatch_worker_credit CHECK (((credit_score >= 0) AND (credit_score <= 1000))),
    CONSTRAINT ck_dispatch_worker_online CHECK ((online_status = ANY (ARRAY['online'::text, 'offline'::text]))),
    CONSTRAINT ck_dispatch_worker_status CHECK ((status = ANY (ARRAY['pending'::text, 'active'::text, 'suspended'::text])))
);


--
-- Name: commerce_dispatch_worker_credential; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_dispatch_worker_credential (
    id text NOT NULL,
    tenant_id text NOT NULL,
    worker_id text NOT NULL,
    credential_type text NOT NULL,
    cert_no text NOT NULL,
    issuing_authority text,
    issued_at timestamp with time zone,
    expires_at timestamp with time zone,
    status text DEFAULT 'pending'::text NOT NULL,
    attachment_urls text DEFAULT '[]'::text NOT NULL,
    verified_by text,
    verified_at timestamp with time zone,
    reject_reason text,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_dispatch_credential_status CHECK ((status = ANY (ARRAY['pending'::text, 'verified'::text, 'rejected'::text, 'expired'::text])))
);


--
-- Name: commerce_exchange_currency_rate; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_exchange_currency_rate (
    id text NOT NULL,
    rule_id text NOT NULL,
    currency_code text NOT NULL,
    rate text NOT NULL,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    tenant_id text DEFAULT '0'::text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    CONSTRAINT ck_commerce_exchange_currency_rate_code CHECK ((currency_code ~ '^[A-Z]{3}$'::text)),
    CONSTRAINT ck_commerce_exchange_currency_rate_decimal CHECK (((rate ~ '^[0-9]+(\.[0-9]{1,6})?$'::text) AND ((rate)::numeric > (0)::numeric)))
);


--
-- Name: commerce_exchange_rule; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_exchange_rule (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    rule_no text NOT NULL,
    source_asset_type text NOT NULL,
    target_asset_type text NOT NULL,
    rate text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    base_currency_code text,
    remark text,
    request_no text,
    idempotency_key text,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT ck_commerce_exchange_rule_base_currency_code CHECK (((base_currency_code IS NULL) OR (base_currency_code ~ '^[A-Z]{3}$'::text))),
    CONSTRAINT ck_commerce_exchange_rule_rate_decimal CHECK (((rate ~ '^[0-9]+(\.[0-9]{1,6})?$'::text) AND ((rate)::numeric > (0)::numeric)))
);


--
-- Name: commerce_fulfillment_order; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_fulfillment_order (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    fulfillment_no text NOT NULL,
    order_id text NOT NULL,
    fulfillment_type text NOT NULL,
    status text NOT NULL,
    warehouse_id text,
    address_snapshot_id text,
    provider_code text,
    created_at timestamp with time zone NOT NULL,
    completed_at timestamp with time zone,
    updated_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_idempotency_key; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_idempotency_key (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    scope text NOT NULL,
    idempotency_key text NOT NULL,
    request_hash text NOT NULL,
    status text NOT NULL,
    response_json text,
    locked_until text,
    expires_at text,
    created_at text NOT NULL,
    updated_at text NOT NULL
);


--
-- Name: commerce_order; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    owner_user_id text NOT NULL,
    order_no text NOT NULL,
    status text DEFAULT 'pending_payment'::text NOT NULL,
    subject text NOT NULL,
    currency_code text DEFAULT 'CNY'::text NOT NULL,
    merchant_organization_id text,
    shop_id text,
    shipping_address_snapshot_json text,
    shop_snapshot_json text,
    payment_status text,
    fulfillment_status text,
    fulfillment_credit_attempt bigint DEFAULT 0 NOT NULL,
    fulfillment_credit_request_no text,
    fulfillment_credit_idempotency_key text,
    fulfillment_recovery_fencing_key text,
    refund_status text,
    request_no text,
    idempotency_key text,
    request_fingerprint text,
    purchase_intent_key text,
    membership_action text,
    partner_id text,
    partner_snapshot_json text,
    created_at timestamp with time zone NOT NULL,
    paid_at timestamp with time zone,
    cancelled_at timestamp with time zone,
    expired_at timestamp with time zone,
    updated_at timestamp with time zone NOT NULL,
    fulfillment_failure_reason text,
    fulfillment_failed_at timestamp with time zone,
    scene_code text DEFAULT 'default'::text NOT NULL,
    tags jsonb DEFAULT '[]'::jsonb NOT NULL,
    remark text,
    dispatch_status text,
    requested_at timestamp with time zone,
    requested_at_provenance text,
    CONSTRAINT ck_commerce_order_dispatch_status CHECK (((dispatch_status IS NULL) OR (dispatch_status = ANY (ARRAY['pending'::text, 'offering'::text, 'assigned'::text, 'arrived'::text, 'in_service'::text, 'delivered'::text, 'completed'::text, 'settled'::text, 'reassigning'::text, 'cancelled'::text, 'expired'::text])))),
    CONSTRAINT ck_commerce_order_fulfillment_status CHECK (((fulfillment_status IS NULL) OR (fulfillment_status = ANY (ARRAY['unfulfilled'::text, 'inventory_reserved'::text, 'awaiting_shipment'::text, 'shipped'::text, 'delivered'::text, 'fulfilled'::text, 'inventory_failed'::text, 'failed'::text, 'credit_started'::text, 'processing'::text, 'processing_membership_granted'::text, 'compensating'::text, 'released'::text])))),
    CONSTRAINT ck_commerce_order_payment_status CHECK (((payment_status IS NULL) OR (payment_status = ANY (ARRAY['pending'::text, 'processing'::text, 'success'::text, 'succeeded'::text, 'paid'::text, 'failed'::text, 'closed'::text, 'expired'::text, 'cancelled'::text, 'canceled'::text, 'refunded'::text, 'partially_refunded'::text])))),
    CONSTRAINT ck_commerce_order_refund_status CHECK (((refund_status IS NULL) OR (refund_status = ANY (ARRAY['none'::text, 'requested'::text, 'processing'::text, 'provider_refund_processing'::text, 'refunded'::text, 'failed'::text, 'rejected'::text, 'reconciliation_required'::text])))),
    CONSTRAINT ck_commerce_order_status CHECK ((status = ANY (ARRAY['draft'::text, 'pending'::text, 'pending_payment'::text, 'unpaid'::text, 'wait_pay'::text, 'pending_inventory'::text, 'inventory_reserved'::text, 'inventory_failed'::text, 'paid'::text, 'fulfilled'::text, 'completed'::text, 'finished'::text, 'shipped'::text, 'cancelled'::text, 'canceled'::text, 'closed'::text, 'expired'::text, 'refunding'::text, 'refunded'::text]))),
    CONSTRAINT ck_commerce_order_tags_json CHECK ((jsonb_typeof(tags) = 'array'::text))
);


--
-- Name: COLUMN commerce_order.scene_code; Type: COMMENT; Schema: sdkwork_ai_prod; Owner: -
--

COMMENT ON COLUMN sdkwork_ai_prod.commerce_order.scene_code IS 'Commerce scenario the order was placed in (checkout entry surface / business scenario).';


--
-- Name: COLUMN commerce_order.tags; Type: COMMENT; Schema: sdkwork_ai_prod; Owner: -
--

COMMENT ON COLUMN sdkwork_ai_prod.commerce_order.tags IS 'Canonical lowercase order label set for operator cohorts, risk flags, and campaign attribution.';


--
-- Name: COLUMN commerce_order.remark; Type: COMMENT; Schema: sdkwork_ai_prod; Owner: -
--

COMMENT ON COLUMN sdkwork_ai_prod.commerce_order.remark IS 'Operator note captured alongside the tag/classification decision.';


--
-- Name: commerce_order_amount_breakdown; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_amount_breakdown (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    order_id text NOT NULL,
    order_item_id text,
    allocation_type text DEFAULT 'order_total'::text NOT NULL,
    original_amount numeric(20,0) DEFAULT 0 NOT NULL,
    discount_amount numeric(20,0) DEFAULT 0 NOT NULL,
    payable_amount numeric(20,0) DEFAULT 0 NOT NULL,
    currency_code text,
    created_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_order_amount_breakdown_discount_amount_non_negative CHECK ((discount_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_amount_breakdown_original_amount_non_negative CHECK ((original_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_amount_breakdown_payable_amount_non_negative CHECK ((payable_amount >= (0)::numeric))
);


--
-- Name: commerce_order_asset_refund_reversal; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_asset_refund_reversal (
    refund_id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    order_id text NOT NULL,
    payment_attempt_id text CONSTRAINT commerce_order_asset_refund_reversa_payment_attempt_id_not_null NOT NULL,
    asset_amount numeric(38,0) NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    applied_at timestamp with time zone,
    refund_amount numeric(20,0),
    CONSTRAINT ck_order_asset_refund_reversal_refund_amount CHECK (((refund_amount IS NULL) OR (refund_amount > (0)::numeric))),
    CONSTRAINT commerce_order_asset_refund_reversal_asset_amount_check CHECK ((asset_amount >= (0)::numeric)),
    CONSTRAINT commerce_order_asset_refund_reversal_status_check CHECK ((status = ANY (ARRAY['pending'::text, 'applied'::text])))
);


--
-- Name: commerce_order_cancellation; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_cancellation (
    id text NOT NULL,
    tenant_id text NOT NULL,
    order_id text NOT NULL,
    status text NOT NULL,
    reason_code text NOT NULL,
    reason_message text,
    created_at timestamp with time zone NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL
);


--
-- Name: commerce_order_event; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_event (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    event_no text NOT NULL,
    order_id text NOT NULL,
    event_type text NOT NULL,
    from_status text,
    to_status text NOT NULL,
    actor_type text,
    actor_id text,
    reason_code text,
    message text,
    payload_json text DEFAULT '{}'::text NOT NULL,
    request_id text,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_order_item; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_item (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    order_id text NOT NULL,
    product_id text,
    shop_id text,
    sku_id text,
    sku_snapshot_json text,
    title text,
    quantity bigint DEFAULT 1 NOT NULL,
    unit_price_amount numeric(20,0),
    discount_amount numeric(20,0),
    tax_amount numeric(20,0),
    total_amount numeric(20,0),
    fulfillment_status text,
    refund_status text,
    created_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_order_item_discount_amount_non_negative CHECK ((discount_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_item_tax_amount_non_negative CHECK ((tax_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_item_total_amount_non_negative CHECK ((total_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_item_unit_price_amount_non_negative CHECK ((unit_price_amount >= (0)::numeric))
);


--
-- Name: commerce_order_late_payment; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_late_payment (
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    order_id text NOT NULL,
    owner_user_id text NOT NULL,
    payment_attempt_id text,
    out_trade_no text,
    payment_status text NOT NULL,
    order_status text NOT NULL,
    collected_amount numeric(20,0),
    currency_code text,
    settlement_amount_source text DEFAULT 'unresolved'::text NOT NULL,
    disposition text DEFAULT 'pending'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    leased_until timestamp with time zone,
    next_attempt_at timestamp with time zone DEFAULT now() NOT NULL,
    resolved_action text,
    resolution_evidence jsonb DEFAULT '{}'::jsonb NOT NULL,
    last_error text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT commerce_order_late_payment_attempts_check CHECK ((attempts >= 0)),
    CONSTRAINT commerce_order_late_payment_check CHECK (((settlement_amount_source = 'unresolved'::text) = (collected_amount IS NULL))),
    CONSTRAINT commerce_order_late_payment_check1 CHECK (((collected_amount IS NULL) = (currency_code IS NULL))),
    CONSTRAINT commerce_order_late_payment_collected_amount_check CHECK ((collected_amount >= (0)::numeric)),
    CONSTRAINT commerce_order_late_payment_disposition_check CHECK ((disposition = ANY (ARRAY['pending'::text, 'refund_required'::text, 'fulfillment_required'::text, 'resolved'::text, 'abandoned'::text]))),
    CONSTRAINT commerce_order_late_payment_resolution_evidence_check CHECK ((jsonb_typeof(resolution_evidence) = 'object'::text)),
    CONSTRAINT commerce_order_late_payment_settlement_amount_source_check CHECK ((settlement_amount_source = ANY (ARRAY['order_total'::text, 'payment_attempt'::text, 'unresolved'::text])))
);


--
-- Name: TABLE commerce_order_late_payment; Type: COMMENT; Schema: sdkwork_ai_prod; Owner: -
--

COMMENT ON TABLE sdkwork_ai_prod.commerce_order_late_payment IS 'Durable disposition queue for payments confirmed after the order reached a negative terminal state.';


--
-- Name: COLUMN commerce_order_late_payment.collected_amount; Type: COMMENT; Schema: sdkwork_ai_prod; Owner: -
--

COMMENT ON COLUMN sdkwork_ai_prod.commerce_order_late_payment.collected_amount IS 'Collected amount in integer minor units, copied from the succeeded payment attempt.';


--
-- Name: commerce_order_promotion_settlement_retry; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_promotion_settlement_retry (
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text CONSTRAINT commerce_order_promotion_settlement_re_organization_id_not_null NOT NULL,
    order_id text NOT NULL,
    owner_user_id text CONSTRAINT commerce_order_promotion_settlement_retr_owner_user_id_not_null NOT NULL,
    payment_attempt_id text,
    out_trade_no text,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt_at timestamp with time zone CONSTRAINT commerce_order_promotion_settlement_re_next_attempt_at_not_null NOT NULL,
    last_error text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    status text DEFAULT 'retrying'::text NOT NULL,
    CONSTRAINT commerce_order_promotion_settlement_retry_attempts_check CHECK ((attempts >= 0)),
    CONSTRAINT commerce_order_promotion_settlement_retry_status_check CHECK ((status = ANY (ARRAY['retrying'::text, 'failed'::text])))
);


--
-- Name: commerce_order_refund_request; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_refund_request (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    request_no text NOT NULL,
    original_order_id text NOT NULL,
    owner_user_id text NOT NULL,
    target_asset text NOT NULL,
    amount numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    provider_amount numeric(20,0),
    provider_currency_code text,
    status text DEFAULT 'requested'::text NOT NULL,
    reason_code text,
    reason_detail text,
    review_comment text,
    provider_reference_id text,
    account_effect_reference_id text,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    purpose text DEFAULT 'order_refund'::text NOT NULL,
    membership_seat_shrink_request_id text,
    membership_seat_refund_obligation_id text,
    CONSTRAINT ck_commerce_order_refund_request_amount_non_negative CHECK ((amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_refund_request_provider_amount_non_negative CHECK ((provider_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_refund_request_purpose CHECK ((purpose = ANY (ARRAY['order_refund'::text, 'membership_seat_shrink'::text]))),
    CONSTRAINT ck_commerce_order_refund_request_seat_shrink_link CHECK ((((purpose = 'order_refund'::text) AND (membership_seat_shrink_request_id IS NULL) AND (membership_seat_refund_obligation_id IS NULL)) OR ((purpose = 'membership_seat_shrink'::text) AND (membership_seat_shrink_request_id IS NOT NULL) AND (membership_seat_refund_obligation_id IS NOT NULL))))
);


--
-- Name: commerce_order_withdrawal_request; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_order_withdrawal_request (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    request_no text NOT NULL,
    owner_user_id text NOT NULL,
    target_asset text NOT NULL,
    amount numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    provider_amount numeric(20,0),
    provider_currency_code text,
    status text DEFAULT 'requested'::text NOT NULL,
    payout_method text,
    payout_account_ref text,
    reason_code text,
    review_comment text,
    provider_reference_id text,
    account_effect_reference_id text,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_order_withdrawal_request_amount_non_negative CHECK ((amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_order_withdrawal_request_provider_amount_non_negati CHECK ((provider_amount >= (0)::numeric))
);


--
-- Name: commerce_recharge_package; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_recharge_package (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    external_id bigint NOT NULL,
    package_no text NOT NULL,
    sku_id text NOT NULL,
    name text NOT NULL,
    price_amount numeric(20,0) NOT NULL,
    currency_code text DEFAULT 'CNY'::text NOT NULL,
    bonus_points bigint DEFAULT 0 NOT NULL,
    discount bigint DEFAULT 100 NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    valid_from text,
    valid_to text,
    sort_weight bigint DEFAULT 0 NOT NULL,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT ck_commerce_recharge_package_price_amount_non_negative CHECK ((price_amount >= (0)::numeric)),
    CONSTRAINT ck_recharge_package_discount_range CHECK (((discount >= 1) AND (discount <= 100)))
);


--
-- Name: commerce_shipment; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_shipment (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    shipment_no text NOT NULL,
    fulfillment_id text NOT NULL,
    carrier_code text NOT NULL,
    tracking_no text,
    status text NOT NULL,
    shipped_at timestamp with time zone,
    delivered_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_shipment_package; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_shipment_package (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    shipment_id text NOT NULL,
    package_no text NOT NULL,
    package_type text NOT NULL,
    tracking_no text,
    status text NOT NULL,
    created_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_shipment_tracking_event; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_shipment_tracking_event (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    shipment_id text NOT NULL,
    tracking_event_no text NOT NULL,
    event_type text NOT NULL,
    event_status text,
    event_time text NOT NULL,
    location_text text,
    created_at timestamp with time zone NOT NULL
);


--
-- Name: commerce_token_bank_plan; Type: TABLE; Schema: sdkwork_ai_prod; Owner: -
--

CREATE TABLE sdkwork_ai_prod.commerce_token_bank_plan (
    id text NOT NULL,
    tenant_id text NOT NULL,
    organization_id text DEFAULT '0'::text NOT NULL,
    plan_code text NOT NULL,
    display_name text NOT NULL,
    plan_period text NOT NULL,
    grant_amount numeric(20,0) NOT NULL,
    bonus_amount numeric(20,0) DEFAULT 0 NOT NULL,
    price_amount numeric(20,0) NOT NULL,
    currency_code text NOT NULL,
    renewal_policy text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    sort_weight bigint DEFAULT 0 NOT NULL,
    request_no text NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    retired_at timestamp with time zone,
    CONSTRAINT ck_commerce_token_bank_plan_bonus_amount_non_negative CHECK ((bonus_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_token_bank_plan_grant_amount_non_negative CHECK ((grant_amount >= (0)::numeric)),
    CONSTRAINT ck_commerce_token_bank_plan_price_amount_non_negative CHECK ((price_amount >= (0)::numeric))
);


--
-- Name: commerce_account_value_package commerce_account_value_package_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_account_value_package
    ADD CONSTRAINT commerce_account_value_package_pkey PRIMARY KEY (id);


--
-- Name: commerce_after_sales_event commerce_after_sales_event_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_event
    ADD CONSTRAINT commerce_after_sales_event_pkey PRIMARY KEY (id);


--
-- Name: commerce_after_sales_request_item commerce_after_sales_request_item_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_request_item
    ADD CONSTRAINT commerce_after_sales_request_item_pkey PRIMARY KEY (id);


--
-- Name: commerce_after_sales_request commerce_after_sales_request_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_request
    ADD CONSTRAINT commerce_after_sales_request_pkey PRIMARY KEY (id);


--
-- Name: commerce_after_sales_return_shipment commerce_after_sales_return_shipment_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_return_shipment
    ADD CONSTRAINT commerce_after_sales_return_shipment_pkey PRIMARY KEY (id);


--
-- Name: commerce_carrier commerce_carrier_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_carrier
    ADD CONSTRAINT commerce_carrier_pkey PRIMARY KEY (id);


--
-- Name: commerce_cart_item commerce_cart_item_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_cart_item
    ADD CONSTRAINT commerce_cart_item_pkey PRIMARY KEY (id);


--
-- Name: commerce_cart commerce_cart_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_cart
    ADD CONSTRAINT commerce_cart_pkey PRIMARY KEY (id);


--
-- Name: commerce_checkout_line commerce_checkout_line_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_checkout_line
    ADD CONSTRAINT commerce_checkout_line_pkey PRIMARY KEY (id);


--
-- Name: commerce_checkout_quote commerce_checkout_quote_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_checkout_quote
    ADD CONSTRAINT commerce_checkout_quote_pkey PRIMARY KEY (id);


--
-- Name: commerce_checkout_session commerce_checkout_session_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_checkout_session
    ADD CONSTRAINT commerce_checkout_session_pkey PRIMARY KEY (id);


--
-- Name: commerce_demand_claim_event commerce_demand_claim_event_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_demand_claim_event
    ADD CONSTRAINT commerce_demand_claim_event_pkey PRIMARY KEY (id);


--
-- Name: commerce_demand_claim commerce_demand_claim_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_demand_claim
    ADD CONSTRAINT commerce_demand_claim_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_earning commerce_dispatch_earning_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_earning
    ADD CONSTRAINT commerce_dispatch_earning_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_event commerce_dispatch_event_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_event
    ADD CONSTRAINT commerce_dispatch_event_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_material commerce_dispatch_material_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_material
    ADD CONSTRAINT commerce_dispatch_material_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_offer commerce_dispatch_offer_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_offer
    ADD CONSTRAINT commerce_dispatch_offer_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_policy commerce_dispatch_policy_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_policy
    ADD CONSTRAINT commerce_dispatch_policy_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_stage_template_item commerce_dispatch_stage_template_item_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_stage_template_item
    ADD CONSTRAINT commerce_dispatch_stage_template_item_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_stage_template commerce_dispatch_stage_template_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_stage_template
    ADD CONSTRAINT commerce_dispatch_stage_template_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_task commerce_dispatch_task_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_task
    ADD CONSTRAINT commerce_dispatch_task_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_task_stage commerce_dispatch_task_stage_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_task_stage
    ADD CONSTRAINT commerce_dispatch_task_stage_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_worker_credential commerce_dispatch_worker_credential_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_worker_credential
    ADD CONSTRAINT commerce_dispatch_worker_credential_pkey PRIMARY KEY (id);


--
-- Name: commerce_dispatch_worker commerce_dispatch_worker_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_dispatch_worker
    ADD CONSTRAINT commerce_dispatch_worker_pkey PRIMARY KEY (id);


--
-- Name: commerce_exchange_currency_rate commerce_exchange_currency_rate_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_exchange_currency_rate
    ADD CONSTRAINT commerce_exchange_currency_rate_pkey PRIMARY KEY (id);


--
-- Name: commerce_exchange_rule commerce_exchange_rule_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_exchange_rule
    ADD CONSTRAINT commerce_exchange_rule_pkey PRIMARY KEY (id);


--
-- Name: commerce_fulfillment_order commerce_fulfillment_order_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_fulfillment_order
    ADD CONSTRAINT commerce_fulfillment_order_pkey PRIMARY KEY (id);


--
-- Name: commerce_idempotency_key commerce_idempotency_key_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_idempotency_key
    ADD CONSTRAINT commerce_idempotency_key_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_amount_breakdown commerce_order_amount_breakdown_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_amount_breakdown
    ADD CONSTRAINT commerce_order_amount_breakdown_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_asset_refund_reversal commerce_order_asset_refund_reversal_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_asset_refund_reversal
    ADD CONSTRAINT commerce_order_asset_refund_reversal_pkey PRIMARY KEY (refund_id);


--
-- Name: commerce_order_cancellation commerce_order_cancellation_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_cancellation
    ADD CONSTRAINT commerce_order_cancellation_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_event commerce_order_event_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_event
    ADD CONSTRAINT commerce_order_event_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_item commerce_order_item_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_item
    ADD CONSTRAINT commerce_order_item_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_late_payment commerce_order_late_payment_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_late_payment
    ADD CONSTRAINT commerce_order_late_payment_pkey PRIMARY KEY (tenant_id, organization_id, order_id);


--
-- Name: commerce_order commerce_order_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order
    ADD CONSTRAINT commerce_order_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_promotion_settlement_retry commerce_order_promotion_settlement_retry_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_promotion_settlement_retry
    ADD CONSTRAINT commerce_order_promotion_settlement_retry_pkey PRIMARY KEY (tenant_id, organization_id, order_id);


--
-- Name: commerce_order_refund_request commerce_order_refund_request_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_refund_request
    ADD CONSTRAINT commerce_order_refund_request_pkey PRIMARY KEY (id);


--
-- Name: commerce_order_withdrawal_request commerce_order_withdrawal_request_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_order_withdrawal_request
    ADD CONSTRAINT commerce_order_withdrawal_request_pkey PRIMARY KEY (id);


--
-- Name: commerce_recharge_package commerce_recharge_package_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_recharge_package
    ADD CONSTRAINT commerce_recharge_package_pkey PRIMARY KEY (id);


--
-- Name: commerce_shipment_package commerce_shipment_package_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_shipment_package
    ADD CONSTRAINT commerce_shipment_package_pkey PRIMARY KEY (id);


--
-- Name: commerce_shipment commerce_shipment_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_shipment
    ADD CONSTRAINT commerce_shipment_pkey PRIMARY KEY (id);


--
-- Name: commerce_shipment_tracking_event commerce_shipment_tracking_event_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_shipment_tracking_event
    ADD CONSTRAINT commerce_shipment_tracking_event_pkey PRIMARY KEY (id);


--
-- Name: commerce_token_bank_plan commerce_token_bank_plan_pkey; Type: CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_token_bank_plan
    ADD CONSTRAINT commerce_token_bank_plan_pkey PRIMARY KEY (id);


--
-- Name: idx_account_value_package_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_account_value_package_list ON sdkwork_ai_prod.commerce_account_value_package USING btree (tenant_id, organization_id, target_asset, status, sort_weight, id);


--
-- Name: idx_after_sales_event_request; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_after_sales_event_request ON sdkwork_ai_prod.commerce_after_sales_event USING btree (tenant_id, after_sales_id, created_at);


--
-- Name: idx_after_sales_request_item_request; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_after_sales_request_item_request ON sdkwork_ai_prod.commerce_after_sales_request_item USING btree (after_sales_id);


--
-- Name: idx_after_sales_request_refund_request; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_after_sales_request_refund_request ON sdkwork_ai_prod.commerce_after_sales_request USING btree (tenant_id, refund_request_id);


--
-- Name: idx_after_sales_request_tenant_owner; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_after_sales_request_tenant_owner ON sdkwork_ai_prod.commerce_after_sales_request USING btree (tenant_id, owner_user_id, created_at DESC);


--
-- Name: idx_checkout_line_session; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_checkout_line_session ON sdkwork_ai_prod.commerce_checkout_line USING btree (tenant_id, checkout_session_id, created_at, id);


--
-- Name: idx_checkout_quote_session; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_checkout_quote_session ON sdkwork_ai_prod.commerce_checkout_quote USING btree (tenant_id, checkout_session_id, created_at DESC, id DESC);


--
-- Name: idx_commerce_after_sales_event_after_sales_id; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_after_sales_event_after_sales_id ON sdkwork_ai_prod.commerce_after_sales_event USING btree (after_sales_id);


--
-- Name: idx_commerce_after_sales_request_item_tenant_scope; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_after_sales_request_item_tenant_scope ON sdkwork_ai_prod.commerce_after_sales_request_item USING btree (tenant_id, id);


--
-- Name: idx_commerce_after_sales_return_shipment_after_sales_id; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_after_sales_return_shipment_after_sales_id ON sdkwork_ai_prod.commerce_after_sales_return_shipment USING btree (after_sales_id);


--
-- Name: idx_commerce_carrier_tenant_status; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_carrier_tenant_status ON sdkwork_ai_prod.commerce_carrier USING btree (tenant_id, status, sort_order);


--
-- Name: idx_commerce_cart_item_cart; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_cart_item_cart ON sdkwork_ai_prod.commerce_cart_item USING btree (cart_id, created_at, id);


--
-- Name: idx_commerce_cart_item_tenant_scope; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_cart_item_tenant_scope ON sdkwork_ai_prod.commerce_cart_item USING btree (tenant_id, id);


--
-- Name: idx_commerce_cart_status_updated; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_cart_status_updated ON sdkwork_ai_prod.commerce_cart USING btree (status, updated_at);


--
-- Name: idx_commerce_demand_claim_app_forms; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_demand_claim_app_forms ON sdkwork_ai_prod.commerce_demand_claim USING gin (app_forms);


--
-- Name: idx_commerce_demand_claim_bidder_status; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_demand_claim_bidder_status ON sdkwork_ai_prod.commerce_demand_claim USING btree (tenant_id, bidder_user_id, status, updated_at DESC, id DESC);


--
-- Name: idx_commerce_demand_claim_demand; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_demand_claim_demand ON sdkwork_ai_prod.commerce_demand_claim USING btree (tenant_id, demand_id, created_at DESC, id DESC);


--
-- Name: idx_commerce_demand_claim_event_claim; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_demand_claim_event_claim ON sdkwork_ai_prod.commerce_demand_claim_event USING btree (tenant_id, organization_id, claim_id, created_at, id);


--
-- Name: idx_commerce_demand_claim_event_tenant_type; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_demand_claim_event_tenant_type ON sdkwork_ai_prod.commerce_demand_claim_event USING btree (tenant_id, organization_id, event_type, created_at DESC, id DESC);


--
-- Name: idx_commerce_demand_claim_publisher_status; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_demand_claim_publisher_status ON sdkwork_ai_prod.commerce_demand_claim USING btree (tenant_id, publisher_user_id, status, updated_at DESC, id DESC);


--
-- Name: idx_commerce_idempotency_key_scope; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX idx_commerce_idempotency_key_scope ON sdkwork_ai_prod.commerce_idempotency_key USING btree (tenant_id, organization_id, scope, idempotency_key);


--
-- Name: idx_commerce_order_failed_fulfillment; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_order_failed_fulfillment ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, subject, fulfillment_failed_at DESC) WHERE (fulfillment_status = 'failed'::text);


--
-- Name: idx_commerce_order_scene_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_order_scene_list ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, scene_code, created_at DESC, id DESC);


--
-- Name: idx_commerce_order_scene_status_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_order_scene_status_list ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, scene_code, status, created_at DESC, id DESC);


--
-- Name: idx_commerce_order_tags_gin; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_order_tags_gin ON sdkwork_ai_prod.commerce_order USING gin (tags jsonb_path_ops);


--
-- Name: idx_commerce_shipment_package_shipment; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_shipment_package_shipment ON sdkwork_ai_prod.commerce_shipment_package USING btree (tenant_id, shipment_id, created_at);


--
-- Name: idx_commerce_shipment_tenant_created; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_shipment_tenant_created ON sdkwork_ai_prod.commerce_shipment USING btree (tenant_id, created_at DESC);


--
-- Name: idx_commerce_shipment_tracking_event_tenant_scope; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_commerce_shipment_tracking_event_tenant_scope ON sdkwork_ai_prod.commerce_shipment_tracking_event USING btree (tenant_id, id);


--
-- Name: idx_dispatch_credential_review_queue; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_credential_review_queue ON sdkwork_ai_prod.commerce_dispatch_worker_credential USING btree (tenant_id, status, created_at, id);


--
-- Name: idx_dispatch_credential_valid; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_credential_valid ON sdkwork_ai_prod.commerce_dispatch_worker_credential USING btree (tenant_id, worker_id, credential_type, expires_at) WHERE (status = 'verified'::text);


--
-- Name: idx_dispatch_earning_task; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_earning_task ON sdkwork_ai_prod.commerce_dispatch_earning USING btree (tenant_id, task_id, id);


--
-- Name: idx_dispatch_earning_worker; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_earning_worker ON sdkwork_ai_prod.commerce_dispatch_earning USING btree (tenant_id, worker_id, status, created_at DESC, id DESC);


--
-- Name: idx_dispatch_event_task; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_event_task ON sdkwork_ai_prod.commerce_dispatch_event USING btree (tenant_id, task_id, created_at, id);


--
-- Name: idx_dispatch_event_tenant_type; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_event_tenant_type ON sdkwork_ai_prod.commerce_dispatch_event USING btree (tenant_id, event_type, created_at DESC, id DESC);


--
-- Name: idx_dispatch_material_task_status; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_material_task_status ON sdkwork_ai_prod.commerce_dispatch_material USING btree (tenant_id, task_id, status, id);


--
-- Name: idx_dispatch_offer_worker; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_offer_worker ON sdkwork_ai_prod.commerce_dispatch_offer USING btree (tenant_id, worker_id, status, updated_at DESC, id DESC);


--
-- Name: idx_dispatch_task_expiry; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_expiry ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, offer_expires_at, id) WHERE (status = 'offering'::text);


--
-- Name: idx_dispatch_task_hall; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_hall ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, profile, service_type, pickup_geohash, offer_expires_at, id) WHERE (status = 'offering'::text);


--
-- Name: idx_dispatch_task_profile_status; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_profile_status ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, profile, service_type, status, updated_at DESC, id DESC);


--
-- Name: idx_dispatch_task_requester; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_requester ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, requester_user_id, status, updated_at DESC, id DESC);


--
-- Name: idx_dispatch_task_stage_overdue; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_stage_overdue ON sdkwork_ai_prod.commerce_dispatch_task_stage USING btree (tenant_id, due_at, id) WHERE (status = ANY (ARRAY['active'::text, 'blocked'::text, 'submitted'::text]));


--
-- Name: idx_dispatch_task_stage_task; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_stage_task ON sdkwork_ai_prod.commerce_dispatch_task_stage USING btree (tenant_id, task_id, seq, id);


--
-- Name: idx_dispatch_task_stage_worker; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_stage_worker ON sdkwork_ai_prod.commerce_dispatch_task_stage USING btree (tenant_id, worker_id, status, due_at, id);


--
-- Name: idx_dispatch_task_worker; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_task_worker ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, assigned_worker_id, status, updated_at DESC, id DESC);


--
-- Name: idx_dispatch_worker_status_area; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_dispatch_worker_status_area ON sdkwork_ai_prod.commerce_dispatch_worker USING btree (tenant_id, status, online_status, last_heartbeat_at, id);


--
-- Name: idx_exchange_currency_rate_rule; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_exchange_currency_rate_rule ON sdkwork_ai_prod.commerce_exchange_currency_rate USING btree (tenant_id, organization_id, rule_id);


--
-- Name: idx_exchange_rule_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_exchange_rule_list ON sdkwork_ai_prod.commerce_exchange_rule USING btree (tenant_id, organization_id, status, updated_at, id);


--
-- Name: idx_order_amount_breakdown_order; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_amount_breakdown_order ON sdkwork_ai_prod.commerce_order_amount_breakdown USING btree (tenant_id, order_id, allocation_type, id);


--
-- Name: idx_order_asset_refund_reversal_order; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_asset_refund_reversal_order ON sdkwork_ai_prod.commerce_order_asset_refund_reversal USING btree (tenant_id, organization_id, order_id, status);


--
-- Name: idx_order_cancellation_order; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_cancellation_order ON sdkwork_ai_prod.commerce_order_cancellation USING btree (tenant_id, organization_id, order_id, status, created_at DESC, id DESC);


--
-- Name: idx_order_dispatch_status; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_dispatch_status ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, dispatch_status, updated_at DESC, id DESC);


--
-- Name: idx_order_event_order; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_event_order ON sdkwork_ai_prod.commerce_order_event USING btree (tenant_id, order_id, event_type, created_at DESC, id DESC);


--
-- Name: idx_order_event_tenant_type; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_event_tenant_type ON sdkwork_ai_prod.commerce_order_event USING btree (tenant_id, event_type, created_at DESC, id DESC);


--
-- Name: idx_order_expiration_due; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_expiration_due ON sdkwork_ai_prod.commerce_order USING btree (expired_at, id) WHERE (lower(COALESCE(status, ''::text)) = ANY (ARRAY['draft'::text, 'pending'::text, 'pending_payment'::text, 'unpaid'::text, 'wait_pay'::text]));


--
-- Name: idx_order_item_order; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_item_order ON sdkwork_ai_prod.commerce_order_item USING btree (tenant_id, order_id, created_at, id);


--
-- Name: idx_order_late_payment_due; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_late_payment_due ON sdkwork_ai_prod.commerce_order_late_payment USING btree (next_attempt_at, tenant_id, organization_id, order_id) WHERE (disposition = ANY (ARRAY['pending'::text, 'refund_required'::text, 'fulfillment_required'::text]));


--
-- Name: idx_order_late_payment_owner; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_late_payment_owner ON sdkwork_ai_prod.commerce_order_late_payment USING btree (tenant_id, organization_id, owner_user_id, created_at DESC, order_id);


--
-- Name: idx_order_management_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_management_list ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, created_at DESC, id DESC);


--
-- Name: idx_order_owner_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_owner_list ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, owner_user_id, created_at DESC, id DESC);


--
-- Name: idx_order_owner_scene_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_owner_scene_list ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, owner_user_id, scene_code, created_at DESC, id DESC);


--
-- Name: idx_order_partner_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_partner_list ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, partner_id, created_at DESC, id DESC);


--
-- Name: idx_order_promotion_retry_due; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_promotion_retry_due ON sdkwork_ai_prod.commerce_order_promotion_settlement_retry USING btree (next_attempt_at, tenant_id, organization_id, order_id);


--
-- Name: idx_order_refund_request_original; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_refund_request_original ON sdkwork_ai_prod.commerce_order_refund_request USING btree (tenant_id, original_order_id, status);


--
-- Name: idx_order_refund_request_owner; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_refund_request_owner ON sdkwork_ai_prod.commerce_order_refund_request USING btree (tenant_id, organization_id, owner_user_id, status, created_at DESC, id DESC);


--
-- Name: idx_order_stale_account_value_credit; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_stale_account_value_credit ON sdkwork_ai_prod.commerce_order USING btree (updated_at, id) WHERE (fulfillment_status = ANY (ARRAY['credit_started'::text, 'compensating'::text]));


--
-- Name: idx_order_withdrawal_request_owner; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_order_withdrawal_request_owner ON sdkwork_ai_prod.commerce_order_withdrawal_request USING btree (tenant_id, organization_id, owner_user_id, status, created_at DESC, id DESC);


--
-- Name: idx_recharge_package_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_recharge_package_list ON sdkwork_ai_prod.commerce_recharge_package USING btree (tenant_id, organization_id, status, sort_weight, id);


--
-- Name: idx_recharge_package_sku; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_recharge_package_sku ON sdkwork_ai_prod.commerce_recharge_package USING btree (tenant_id, sku_id);


--
-- Name: idx_token_bank_plan_list; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE INDEX idx_token_bank_plan_list ON sdkwork_ai_prod.commerce_token_bank_plan USING btree (tenant_id, organization_id, status, sort_weight, plan_code);


--
-- Name: uk_account_value_package_code; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_account_value_package_code ON sdkwork_ai_prod.commerce_account_value_package USING btree (tenant_id, organization_id, package_code);


--
-- Name: uk_account_value_package_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_account_value_package_idempotency ON sdkwork_ai_prod.commerce_account_value_package USING btree (tenant_id, organization_id, idempotency_key);


--
-- Name: uk_after_sales_request_scope_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_after_sales_request_scope_idempotency ON sdkwork_ai_prod.commerce_after_sales_request USING btree (tenant_id, organization_id, order_id, idempotency_key) WHERE (idempotency_key IS NOT NULL);


--
-- Name: uk_after_sales_return_shipment_scope_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_after_sales_return_shipment_scope_idempotency ON sdkwork_ai_prod.commerce_after_sales_return_shipment USING btree (tenant_id, organization_id, after_sales_id, idempotency_key);


--
-- Name: uk_checkout_session_scope_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_checkout_session_scope_idempotency ON sdkwork_ai_prod.commerce_checkout_session USING btree (tenant_id, organization_id, owner_user_id, idempotency_key);


--
-- Name: uk_commerce_carrier_code; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_commerce_carrier_code ON sdkwork_ai_prod.commerce_carrier USING btree (tenant_id, organization_id, carrier_code);


--
-- Name: uk_commerce_cart_item_cart_sku; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_commerce_cart_item_cart_sku ON sdkwork_ai_prod.commerce_cart_item USING btree (tenant_id, organization_id, cart_id, sku_id);


--
-- Name: uk_commerce_cart_owner_scope_active; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_commerce_cart_owner_scope_active ON sdkwork_ai_prod.commerce_cart USING btree (tenant_id, organization_id, owner_user_id) WHERE (status = 'active'::text);


--
-- Name: uk_commerce_cart_scope_id; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_commerce_cart_scope_id ON sdkwork_ai_prod.commerce_cart USING btree (tenant_id, organization_id, id);


--
-- Name: uk_dispatch_credential_cert; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_credential_cert ON sdkwork_ai_prod.commerce_dispatch_worker_credential USING btree (tenant_id, worker_id, credential_type, cert_no);


--
-- Name: uk_dispatch_earning_task_stage; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_earning_task_stage ON sdkwork_ai_prod.commerce_dispatch_earning USING btree (tenant_id, task_id, COALESCE(stage_id, ''::text));


--
-- Name: uk_dispatch_event_idem; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_event_idem ON sdkwork_ai_prod.commerce_dispatch_event USING btree (tenant_id, idempotency_key);


--
-- Name: uk_dispatch_material_task_code; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_material_task_code ON sdkwork_ai_prod.commerce_dispatch_material USING btree (tenant_id, task_id, material_code);


--
-- Name: uk_dispatch_offer_accepted_task; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_offer_accepted_task ON sdkwork_ai_prod.commerce_dispatch_offer USING btree (tenant_id, task_id) WHERE (status = 'accepted'::text);


--
-- Name: uk_dispatch_offer_task_worker_round; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_offer_task_worker_round ON sdkwork_ai_prod.commerce_dispatch_offer USING btree (tenant_id, task_id, worker_id, round_no);


--
-- Name: uk_dispatch_policy_scope; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_policy_scope ON sdkwork_ai_prod.commerce_dispatch_policy USING btree (tenant_id, organization_id, service_type, profile);


--
-- Name: uk_dispatch_stage_item_code; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_stage_item_code ON sdkwork_ai_prod.commerce_dispatch_stage_template_item USING btree (tenant_id, template_id, stage_code);


--
-- Name: uk_dispatch_stage_item_seq; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_stage_item_seq ON sdkwork_ai_prod.commerce_dispatch_stage_template_item USING btree (tenant_id, template_id, seq);


--
-- Name: uk_dispatch_stage_template_active; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_stage_template_active ON sdkwork_ai_prod.commerce_dispatch_stage_template USING btree (tenant_id, organization_id, service_type) WHERE (status = 'active'::text);


--
-- Name: uk_dispatch_stage_template_version; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_stage_template_version ON sdkwork_ai_prod.commerce_dispatch_stage_template USING btree (tenant_id, organization_id, service_type, version);


--
-- Name: uk_dispatch_task_create_idem; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_task_create_idem ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, idempotency_key) WHERE (idempotency_key IS NOT NULL);


--
-- Name: uk_dispatch_task_no; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_task_no ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, dispatch_no);


--
-- Name: uk_dispatch_task_order; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_task_order ON sdkwork_ai_prod.commerce_dispatch_task USING btree (tenant_id, order_id);


--
-- Name: uk_dispatch_task_stage_seq; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_task_stage_seq ON sdkwork_ai_prod.commerce_dispatch_task_stage USING btree (tenant_id, task_id, seq);


--
-- Name: uk_dispatch_worker_user; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_dispatch_worker_user ON sdkwork_ai_prod.commerce_dispatch_worker USING btree (tenant_id, user_id);


--
-- Name: uk_exchange_currency_rate_pair; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_exchange_currency_rate_pair ON sdkwork_ai_prod.commerce_exchange_currency_rate USING btree (tenant_id, organization_id, rule_id, currency_code);


--
-- Name: uk_exchange_rule_pair; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_exchange_rule_pair ON sdkwork_ai_prod.commerce_exchange_rule USING btree (tenant_id, organization_id, source_asset_type, target_asset_type);


--
-- Name: uk_fulfillment_order_type; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_fulfillment_order_type ON sdkwork_ai_prod.commerce_fulfillment_order USING btree (tenant_id, organization_id, order_id, fulfillment_type);


--
-- Name: uk_membership_order_active_purchase_intent; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_membership_order_active_purchase_intent ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, owner_user_id, subject, purchase_intent_key) WHERE ((purchase_intent_key IS NOT NULL) AND (status = ANY (ARRAY['draft'::text, 'pending'::text, 'pending_payment'::text, 'unpaid'::text, 'wait_pay'::text, 'created'::text])));


--
-- Name: uk_order_owner_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_order_owner_idempotency ON sdkwork_ai_prod.commerce_order USING btree (tenant_id, organization_id, owner_user_id, idempotency_key) WHERE (idempotency_key IS NOT NULL);


--
-- Name: uk_order_refund_request_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_order_refund_request_idempotency ON sdkwork_ai_prod.commerce_order_refund_request USING btree (tenant_id, organization_id, owner_user_id, idempotency_key);


--
-- Name: uk_order_refund_request_seat_shrink_obligation; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_order_refund_request_seat_shrink_obligation ON sdkwork_ai_prod.commerce_order_refund_request USING btree (tenant_id, organization_id, membership_seat_refund_obligation_id) WHERE (membership_seat_refund_obligation_id IS NOT NULL);


--
-- Name: uk_order_withdrawal_request_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_order_withdrawal_request_idempotency ON sdkwork_ai_prod.commerce_order_withdrawal_request USING btree (tenant_id, organization_id, owner_user_id, idempotency_key);


--
-- Name: uk_recharge_package_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_recharge_package_idempotency ON sdkwork_ai_prod.commerce_recharge_package USING btree (tenant_id, organization_id, idempotency_key);


--
-- Name: uk_recharge_package_no; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_recharge_package_no ON sdkwork_ai_prod.commerce_recharge_package USING btree (tenant_id, organization_id, package_no);


--
-- Name: uk_token_bank_plan_code; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_token_bank_plan_code ON sdkwork_ai_prod.commerce_token_bank_plan USING btree (tenant_id, organization_id, plan_code);


--
-- Name: uk_token_bank_plan_idempotency; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uk_token_bank_plan_idempotency ON sdkwork_ai_prod.commerce_token_bank_plan USING btree (tenant_id, organization_id, idempotency_key);


--
-- Name: uq_commerce_demand_claim_awarded_demand; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uq_commerce_demand_claim_awarded_demand ON sdkwork_ai_prod.commerce_demand_claim USING btree (tenant_id, organization_id, demand_id) WHERE (status = ANY (ARRAY['accepted'::text, 'in_delivery'::text, 'delivered'::text, 'completed'::text]));


--
-- Name: uq_commerce_demand_claim_bidder_demand; Type: INDEX; Schema: sdkwork_ai_prod; Owner: -
--

CREATE UNIQUE INDEX uq_commerce_demand_claim_bidder_demand ON sdkwork_ai_prod.commerce_demand_claim USING btree (tenant_id, organization_id, demand_id, bidder_user_id);


--
-- Name: commerce_after_sales_event commerce_after_sales_event_after_sales_id_fkey; Type: FK CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_event
    ADD CONSTRAINT commerce_after_sales_event_after_sales_id_fkey FOREIGN KEY (after_sales_id) REFERENCES sdkwork_ai_prod.commerce_after_sales_request(id) ON DELETE CASCADE;


--
-- Name: commerce_after_sales_request_item commerce_after_sales_request_item_after_sales_id_fkey; Type: FK CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_request_item
    ADD CONSTRAINT commerce_after_sales_request_item_after_sales_id_fkey FOREIGN KEY (after_sales_id) REFERENCES sdkwork_ai_prod.commerce_after_sales_request(id) ON DELETE CASCADE;


--
-- Name: commerce_after_sales_return_shipment commerce_after_sales_return_shipment_after_sales_id_fkey; Type: FK CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_after_sales_return_shipment
    ADD CONSTRAINT commerce_after_sales_return_shipment_after_sales_id_fkey FOREIGN KEY (after_sales_id) REFERENCES sdkwork_ai_prod.commerce_after_sales_request(id) ON DELETE CASCADE;


--
-- Name: commerce_exchange_currency_rate commerce_exchange_currency_rate_rule_id_fkey; Type: FK CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_exchange_currency_rate
    ADD CONSTRAINT commerce_exchange_currency_rate_rule_id_fkey FOREIGN KEY (rule_id) REFERENCES sdkwork_ai_prod.commerce_exchange_rule(id) ON DELETE CASCADE;


--
-- Name: commerce_cart_item fk_commerce_cart_item_cart; Type: FK CONSTRAINT; Schema: sdkwork_ai_prod; Owner: -
--

ALTER TABLE ONLY sdkwork_ai_prod.commerce_cart_item
    ADD CONSTRAINT fk_commerce_cart_item_cart FOREIGN KEY (tenant_id, organization_id, cart_id) REFERENCES sdkwork_ai_prod.commerce_cart(tenant_id, organization_id, id) ON DELETE CASCADE;


--
-- PostgreSQL database dump complete
--

-- folded migration: migrations/postgres/0053_order_baseline_reconcile.up.sql
ALTER TABLE commerce_order
    ADD COLUMN IF NOT EXISTS requested_at TIMESTAMPTZ;
ALTER TABLE commerce_order
    ADD COLUMN IF NOT EXISTS requested_at_provenance TEXT;

UPDATE commerce_order
SET requested_at = created_at,
    requested_at_provenance = 'legacy_created_at'
WHERE subject = 'membership'
  AND requested_at IS NULL
  AND created_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS commerce_membership_seat_quote (
    id                         TEXT NOT NULL,
    tenant_id                  TEXT NOT NULL,
    organization_id            TEXT NOT NULL DEFAULT '0',
    owner_user_id              TEXT NOT NULL,
    order_id                   TEXT NOT NULL,
    order_item_id              TEXT NOT NULL,
    subscription_id            TEXT NOT NULL,
    period_id                  TEXT NOT NULL,
    subscription_version       BIGINT NOT NULL,
    term_version               BIGINT NOT NULL,
    period_starts_at           TIMESTAMPTZ NOT NULL,
    period_ends_at             TIMESTAMPTZ NOT NULL,
    requested_at               TIMESTAMPTZ NOT NULL,
    term_unit_price_minor      BIGINT NOT NULL,
    currency_code              VARCHAR(3) NOT NULL,
    added_seats                BIGINT NOT NULL,
    total_time_micros          BIGINT NOT NULL,
    remaining_time_micros      BIGINT NOT NULL,
    formula_version            TEXT NOT NULL,
    quoted_amount_minor        BIGINT NOT NULL,
    valid_until                TIMESTAMPTZ NOT NULL,
    created_at                 TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_quote PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_quote_order UNIQUE (tenant_id, order_id),
    CONSTRAINT uk_commerce_membership_seat_quote_item UNIQUE (tenant_id, order_item_id),
    CONSTRAINT ck_commerce_membership_seat_quote_amounts CHECK (
        term_unit_price_minor >= 0
        AND added_seats >= 1
        AND total_time_micros > 0
        AND remaining_time_micros > 0
        AND remaining_time_micros <= total_time_micros
        AND quoted_amount_minor >= 0
    ),
    CONSTRAINT ck_commerce_membership_seat_quote_window CHECK (
        period_starts_at < period_ends_at
        AND requested_at >= period_starts_at
        AND valid_until <= period_ends_at
        AND valid_until > requested_at
    ),
    CONSTRAINT ck_commerce_membership_seat_quote_currency CHECK (
        currency_code ~ '^[A-Z]{3}$'
    )
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_quote_subscription
    ON commerce_membership_seat_quote (
        tenant_id, organization_id, subscription_id, requested_at DESC
    );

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

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_tenant_scope
    ON commerce_membership_seat_refund_quote (tenant_id);
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_request_id
    ON commerce_membership_seat_refund_obligation (request_id);
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_request_id
    ON commerce_membership_seat_refund_quote_line (request_id);
DROP INDEX IF EXISTS uk_commerce_membership_seat_refund_obligation_line;
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_obligation_line
    ON commerce_membership_seat_refund_obligation (tenant_id, organization_id, quote_line_id)
    WHERE quote_line_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_cart_scope_id
    ON commerce_cart (tenant_id, organization_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_shrink_request_scope_id
    ON commerce_membership_seat_shrink_request (tenant_id, organization_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_quote_line_scope_id
    ON commerce_membership_seat_refund_quote_line (tenant_id, organization_id, id);

ALTER TABLE commerce_cart_item DROP CONSTRAINT IF EXISTS fk_commerce_cart_item_cart;
ALTER TABLE commerce_cart_item
    ADD CONSTRAINT fk_commerce_cart_item_cart
    FOREIGN KEY (tenant_id, organization_id, cart_id)
    REFERENCES commerce_cart (tenant_id, organization_id, id) ON DELETE CASCADE;

ALTER TABLE commerce_membership_seat_refund_quote DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_quote_request;
ALTER TABLE commerce_membership_seat_refund_quote
    ADD CONSTRAINT fk_commerce_membership_seat_refund_quote_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_quote_line DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_quote_line_request;
ALTER TABLE commerce_membership_seat_refund_quote_line
    ADD CONSTRAINT fk_commerce_membership_seat_refund_quote_line_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_obligation DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_request;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_obligation DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_quote_line;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_quote_line
    FOREIGN KEY (tenant_id, organization_id, quote_line_id)
    REFERENCES commerce_membership_seat_refund_quote_line (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

DO $con$
BEGIN
    ALTER TABLE commerce_order_withdrawal_request
        ADD CONSTRAINT ck_commerce_order_withdrawal_request_provider_amount_non_negative
        CHECK (provider_amount >= 0);
EXCEPTION
    WHEN duplicate_object THEN NULL;
    WHEN undefined_table THEN NULL;
END $con$;
DO $con$
BEGIN
    ALTER TABLE commerce_after_sales_request_item
        ADD CONSTRAINT ck_commerce_after_sales_request_item_requested_amount_non_negative
        CHECK (requested_amount >= 0);
EXCEPTION
    WHEN duplicate_object THEN NULL;
    WHEN undefined_table THEN NULL;
END $con$;
