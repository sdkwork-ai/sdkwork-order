use std::collections::BTreeMap;

use sdkwork_contract_service::{CommerceMoney, CommercePaymentStatus, CommerceServiceError};
use sdkwork_order_service::{
    AccountValueAssetCode, AccountValueCreditCompensationClaim, AccountValueCreditIntent,
    AccountValueCreditRecovery, AccountValueFulfillmentContext, AccountValueFulfillmentStore,
    AccountValueOrderSubject, AccountValueRechargePricing, CheckoutStatusQuery,
    CheckoutStatusSnapshot, CouponRedemptionBenefit, CouponSubscriptionPeriod,
    CreatePointsRechargeOrderCommand, CreatePointsRechargeOrderOutcome,
    FulfillAccountValueOrderCommand, FulfillAccountValueOrderOutcome,
    FulfillPointsRechargeOrderCommand, FulfillPointsRechargeOrderOutcome,
    MarkPointsRechargePaymentSucceededCommand, PointsRechargeFulfillmentContext,
    PointsRechargeFulfillmentStore, RechargeGrantPreview, RechargePackageItem,
    RechargePackageListPage, RechargePackageListQuery, RechargeSettingsQuery,
    RechargeSettingsSnapshot,
};
use sdkwork_utils_rust::decimal_math::{decimal_add, DecimalRounding};
use sdkwork_utils_rust::{build_commerce_cashier_url_with_base, commerce_cashier_scene};
use sqlx::{PgPool, Postgres, Row, Transaction};

use crate::concrete_organization_scope;
use crate::order_lifecycle::{insert_order_event_postgres, OrderLifecycleAuditInput};
use crate::recharge_order_identity::{
    ensure_optional_request_fingerprint_matches, points_recharge_request_fingerprint,
};
use crate::recharge_platform_catalog::materialize_platform_catalog_sql;

const DEFAULT_BASE_CURRENCY_CODE: &str = "CNY";
const DEFAULT_BASE_POINTS_PER_CNY: &str = "10";
const DEFAULT_USD_TO_CNY_RATE: &str = "7";
const RECHARGE_RULE_NO: &str = "CASH_TO_POINTS";
const RECHARGE_SETTINGS_PROJECTION: &str = "commerce_exchange_rule";
const PLATFORM_ORGANIZATION_SCOPE_SENTINEL: &str = "0";
const PAYMENT_SUCCEEDED_EVENT_TYPE: &str = "payment_succeeded";
const ORDER_FULFILLED_EVENT_TYPE: &str = "fulfilled";
const COUPON_SETTLED_EVENT_TYPE: &str = "coupon_settled";

fn normalize_organization_scope(organization_id: Option<&str>) -> String {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(PLATFORM_ORGANIZATION_SCOPE_SENTINEL)
        .to_owned()
}

fn catalog_sql(template: &'static str) -> String {
    materialize_platform_catalog_sql(template)
}

const LIST_RECHARGE_PACKAGES_PAGINATED: &str = r#"
WITH scoped_packages AS (
    SELECT
        CAST(p.id AS TEXT) AS id,
        CAST(p.price_amount AS TEXT) AS price_amount,
        COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
        CAST(COALESCE(p.bonus_points, 0) AS TEXT) AS bonus_points,
        CASE
            WHEN p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = CAST($2 AS TEXT) THEN 0
            WHEN p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = '0' THEN 1
            ELSE 2
        END AS scope_rank,
        COALESCE(p.sort_weight, 0) AS sort_weight
    FROM commerce_recharge_package p
    WHERE (
            (p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = CAST($2 AS TEXT))
            OR (
                p.tenant_id = CAST($1 AS TEXT)
                AND p.organization_id = '0'
                AND CAST($2 AS TEXT) <> '0'
                AND NOT EXISTS (
                    SELECT 1
                    FROM commerce_recharge_package org_package
                    WHERE org_package.tenant_id = CAST($1 AS TEXT)
                      AND org_package.organization_id = CAST($2 AS TEXT)
                )
            )
          )
      AND p.status = 'active'
      AND (p.valid_from IS NULL OR p.valid_from <= $3)
      AND (p.valid_to IS NULL OR p.valid_to >= $3)
),
public_packages AS (
    SELECT
        CAST(p.id AS TEXT) AS id,
        CAST(p.price_amount AS TEXT) AS price_amount,
        COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
        CAST(COALESCE(p.bonus_points, 0) AS TEXT) AS bonus_points,
        0 AS scope_rank,
        COALESCE(p.sort_weight, 0) AS sort_weight
    FROM commerce_recharge_package p
    WHERE p.tenant_id = '__PLATFORM_TENANT__'
      AND (p.organization_id = '0' OR p.organization_id = '0')
      AND p.status = 'active'
      AND (p.valid_from IS NULL OR p.valid_from <= $3)
      AND (p.valid_to IS NULL OR p.valid_to >= $3)
),
effective_packages AS (
    SELECT id, price_amount, currency_code, bonus_points, scope_rank, sort_weight
    FROM scoped_packages
    UNION ALL
    SELECT id, price_amount, currency_code, bonus_points, scope_rank, sort_weight
    FROM public_packages
    WHERE NOT EXISTS (SELECT 1 FROM scoped_packages)
      AND NOT EXISTS (
          SELECT 1
          FROM commerce_recharge_package configured
          WHERE configured.tenant_id = CAST($1 AS TEXT)
            AND configured.organization_id IN (CAST($2 AS TEXT), '0')
      )
)
SELECT
    id,
    price_amount,
    currency_code,
    bonus_points,
    COUNT(*) OVER() AS total_count
FROM effective_packages
ORDER BY scope_rank ASC, sort_weight ASC, currency_code ASC, price_amount ASC, id ASC
LIMIT $4 OFFSET $5
"#;

const LOAD_RECHARGE_SETTINGS_SCOPED: &str = r#"
SELECT
    CAST(rule.rate AS TEXT) AS rate,
    rule.base_currency_code AS base_currency_code,
    COALESCE(
        jsonb_object_agg(rate_row.currency_code, rate_row.rate)
            FILTER (WHERE rate_row.currency_code IS NOT NULL),
        '{}'::jsonb
    ) AS currency_rates
FROM commerce_exchange_rule rule
LEFT JOIN commerce_exchange_currency_rate rate_row
    ON rate_row.rule_id = rule.id
   AND rate_row.tenant_id = rule.tenant_id
   AND rate_row.organization_id = rule.organization_id
WHERE (
        (rule.tenant_id = CAST($1 AS TEXT) AND rule.organization_id = CAST($2 AS TEXT))
        OR (
            rule.tenant_id = CAST($1 AS TEXT)
            AND rule.organization_id = '0'
            AND CAST($2 AS TEXT) <> '0'
            AND NOT EXISTS (
                SELECT 1
                FROM commerce_exchange_rule org_rule
                WHERE org_rule.tenant_id = CAST($1 AS TEXT)
                  AND org_rule.organization_id = CAST($2 AS TEXT)
                  AND LOWER(org_rule.source_asset_type) = 'cash'
                  AND LOWER(org_rule.target_asset_type) = 'points'
            )
        )
      )
  AND LOWER(rule.source_asset_type) = 'cash'
  AND LOWER(rule.target_asset_type) = 'points'
  AND rule.status = 'active'
GROUP BY rule.id
ORDER BY
    CASE
        WHEN rule.tenant_id = CAST($1 AS TEXT) AND rule.organization_id = CAST($2 AS TEXT) THEN 0
        WHEN rule.tenant_id = CAST($1 AS TEXT) AND rule.organization_id = '0' THEN 1
        ELSE 2
    END ASC,
    CASE
        WHEN rule.rule_no = $3 THEN 0
        ELSE 1
    END ASC,
    rule.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_SETTINGS_PUBLIC: &str = r#"
SELECT
    CAST(rule.rate AS TEXT) AS rate,
    rule.base_currency_code AS base_currency_code,
    COALESCE(
        jsonb_object_agg(rate_row.currency_code, rate_row.rate)
            FILTER (WHERE rate_row.currency_code IS NOT NULL),
        '{}'::jsonb
    ) AS currency_rates
FROM commerce_exchange_rule rule
LEFT JOIN commerce_exchange_currency_rate rate_row
    ON rate_row.rule_id = rule.id
   AND rate_row.tenant_id = rule.tenant_id
   AND rate_row.organization_id = rule.organization_id
WHERE LOWER(rule.source_asset_type) = 'cash'
  AND rule.tenant_id = '__PLATFORM_TENANT__'
  AND (rule.organization_id = '0' OR rule.organization_id = '0')
  AND LOWER(rule.target_asset_type) = 'points'
  AND rule.status = 'active'
GROUP BY rule.id
ORDER BY
    CASE
        WHEN rule.rule_no = $1 THEN 0
        ELSE 1
    END ASC,
    rule.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_PACK_BY_ID: &str = r#"
SELECT
    CAST(p.id AS TEXT) AS package_id,
    COALESCE(NULLIF(p.name, ''), 'Points recharge package') AS name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(COALESCE(p.bonus_points, 0) AS TEXT) AS bonus_points,
    CAST(p.sku_id AS TEXT) AS sku_id
FROM commerce_recharge_package p
WHERE (
        (p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = CAST($2 AS TEXT))
        OR (
            p.tenant_id = CAST($1 AS TEXT)
            AND p.organization_id = '0'
            AND CAST($2 AS TEXT) <> '0'
            AND NOT EXISTS (
                SELECT 1
                FROM commerce_recharge_package org_package
                WHERE org_package.tenant_id = CAST($1 AS TEXT)
                  AND org_package.organization_id = CAST($2 AS TEXT)
            )
        )
      )
  AND p.status = 'active'
  AND p.id = $3
  AND (p.valid_from IS NULL OR p.valid_from <= $4)
  AND (p.valid_to IS NULL OR p.valid_to >= $4)
ORDER BY
    CASE
        WHEN p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = CAST($2 AS TEXT) THEN 0
        WHEN p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = '0' THEN 1
        ELSE 2
    END ASC,
    COALESCE(p.sort_weight, 0) ASC,
    p.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_PACK_BY_ID_PUBLIC: &str = r#"
SELECT
    CAST(p.id AS TEXT) AS package_id,
    COALESCE(NULLIF(p.name, ''), 'Points recharge package') AS name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(COALESCE(p.bonus_points, 0) AS TEXT) AS bonus_points,
    CAST(p.sku_id AS TEXT) AS sku_id
FROM commerce_recharge_package p
WHERE p.tenant_id = '__PLATFORM_TENANT__'
  AND (p.organization_id = '0' OR p.organization_id = '0')
  AND p.status = 'active'
  AND p.id = $1
  AND (p.valid_from IS NULL OR p.valid_from <= $2)
  AND (p.valid_to IS NULL OR p.valid_to >= $2)
ORDER BY COALESCE(p.sort_weight, 0) ASC, p.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_PACK_FOR_AMOUNT: &str = r#"
SELECT
    CAST(p.id AS TEXT) AS package_id,
    COALESCE(NULLIF(p.name, ''), 'Points recharge package') AS name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(COALESCE(p.bonus_points, 0) AS TEXT) AS bonus_points,
    CAST(p.sku_id AS TEXT) AS sku_id
FROM commerce_recharge_package p
WHERE (
        (p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = CAST($2 AS TEXT))
        OR (
            p.tenant_id = CAST($1 AS TEXT)
            AND p.organization_id = '0'
            AND CAST($2 AS TEXT) <> '0'
            AND NOT EXISTS (
                SELECT 1
                FROM commerce_recharge_package org_package
                WHERE org_package.tenant_id = CAST($1 AS TEXT)
                  AND org_package.organization_id = CAST($2 AS TEXT)
            )
        )
      )
  AND p.status = 'active'
  AND COALESCE(NULLIF(p.currency_code, ''), 'CNY') = $3
  AND CAST(p.price_amount AS TEXT) IN ($4, $5, $6, $7)
  AND (p.valid_from IS NULL OR p.valid_from <= $8)
  AND (p.valid_to IS NULL OR p.valid_to >= $8)
ORDER BY
    CASE
        WHEN p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = CAST($2 AS TEXT) THEN 0
        WHEN p.tenant_id = CAST($1 AS TEXT) AND p.organization_id = '0' THEN 1
        ELSE 2
    END ASC,
    COALESCE(p.sort_weight, 0) ASC,
    p.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_PACK_FOR_AMOUNT_PUBLIC: &str = r#"
SELECT
    CAST(p.id AS TEXT) AS package_id,
    COALESCE(NULLIF(p.name, ''), 'Points recharge package') AS name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(COALESCE(p.bonus_points, 0) AS TEXT) AS bonus_points,
    CAST(p.sku_id AS TEXT) AS sku_id
FROM commerce_recharge_package p
WHERE p.tenant_id = '__PLATFORM_TENANT__'
  AND (p.organization_id = '0' OR p.organization_id = '0')
  AND p.status = 'active'
  AND COALESCE(NULLIF(p.currency_code, ''), 'CNY') = $1
  AND CAST(p.price_amount AS TEXT) IN ($2, $3, $4, $5)
  AND (p.valid_from IS NULL OR p.valid_from <= $6)
  AND (p.valid_to IS NULL OR p.valid_to >= $6)
ORDER BY COALESCE(p.sort_weight, 0) ASC, p.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_METHOD: &str = r#"
SELECT method_key, provider_code
FROM commerce_payment_method
WHERE (
        (tenant_id = CAST($1 AS TEXT) AND organization_id = CAST($2 AS TEXT))
        OR (
            tenant_id = CAST($1 AS TEXT)
            AND organization_id = '0'
            AND CAST($2 AS TEXT) <> '0'
            AND NOT EXISTS (
                SELECT 1
                FROM commerce_payment_method org_method
                WHERE org_method.tenant_id = CAST($1 AS TEXT)
                  AND org_method.organization_id = CAST($2 AS TEXT)
                  AND LOWER(org_method.method_key) = $3
                  AND org_method.deleted_at IS NULL
            )
        )
        OR (
            tenant_id = '__PLATFORM_TENANT__'
            AND organization_id = '0'
            AND NOT EXISTS (
                SELECT 1
                FROM commerce_payment_method configured
                WHERE configured.tenant_id = CAST($1 AS TEXT)
                  AND configured.organization_id IN (CAST($2 AS TEXT), '0')
                  AND LOWER(configured.method_key) = $3
                  AND configured.deleted_at IS NULL
            )
        )
      )
  AND status = 'active'
  AND LOWER(method_key) = $3
ORDER BY
    CASE
        WHEN tenant_id = CAST($1 AS TEXT) AND organization_id = CAST($2 AS TEXT) THEN 0
        WHEN tenant_id = CAST($1 AS TEXT) AND organization_id = '0' THEN 1
        ELSE 2
    END ASC,
    COALESCE(sort_order, 0) ASC,
    id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_PRODUCT_SKU_FOR_AMOUNT: &str = r#"
SELECT
    CAST(s.id AS TEXT) AS sku_id,
    COALESCE(NULLIF(s.name, ''), NULLIF(s.title, ''), NULLIF(pr.title, ''), 'Points recharge') AS product_name
FROM commerce_product_sku s
JOIN commerce_product_spu pr ON pr.id = s.spu_id
WHERE (
        (
            s.tenant_id = CAST($1 AS BIGINT)
            AND (s.organization_id = CAST($2 AS BIGINT) OR s.organization_id = 0)
            AND pr.tenant_id = CAST($1 AS BIGINT)
            AND (pr.organization_id = CAST($2 AS BIGINT) OR pr.organization_id = 0)
        )
      )
  AND COALESCE(NULLIF(s.currency_code, ''), 'CNY') = $3
  AND s.sales_status = 'active'
  AND pr.sales_status = 'active'
ORDER BY
    CASE WHEN CAST(s.sale_price_minor AS TEXT) IN ($4, $5, $6) THEN 0 ELSE 1 END,
    CASE
        WHEN s.tenant_id = CAST($1 AS BIGINT) AND s.organization_id = CAST($2 AS BIGINT) THEN 0
        WHEN s.tenant_id = CAST($1 AS BIGINT) AND s.organization_id = 0 THEN 1
        ELSE 2
    END ASC,
    pr.id ASC,
    s.id ASC
LIMIT 1
"#;

const LOAD_RECHARGE_PRODUCT_SKU_FOR_AMOUNT_PUBLIC: &str = r#"
SELECT
    CAST(s.id AS TEXT) AS sku_id,
    COALESCE(NULLIF(s.name, ''), NULLIF(s.title, ''), NULLIF(pr.title, ''), 'Points recharge') AS product_name
FROM commerce_product_sku s
JOIN commerce_product_spu pr ON pr.id = s.spu_id
WHERE s.tenant_id = '__PLATFORM_TENANT__'
  AND (s.organization_id = 0 OR s.organization_id = 0)
  AND pr.tenant_id = '__PLATFORM_TENANT__'
  AND (pr.organization_id = 0 OR pr.organization_id = 0)
  AND COALESCE(NULLIF(s.currency_code, ''), 'CNY') = $1
  AND s.sales_status = 'active'
  AND pr.sales_status = 'active'
ORDER BY
    CASE WHEN CAST(s.sale_price_minor AS TEXT) IN ($2, $3, $4) THEN 0 ELSE 1 END,
    pr.id ASC,
    s.id ASC
LIMIT 1
"#;

const LOAD_CHECKOUT_STATUS: &str = r#"
SELECT
    o.id AS order_id,
    pi.id AS payment_id,
    pa.id AS payment_attempt_id,
    COALESCE(NULLIF(o.order_no, ''), NULLIF(pa.out_trade_no, ''), '-') AS order_no,
    COALESCE(NULLIF(pa.out_trade_no, ''), NULLIF(o.order_no, ''), '-') AS out_trade_no,
    CAST(
        CAST(
            COALESCE(NULLIF(CAST(pa.amount AS TEXT), ''), NULLIF(CAST(pi.amount AS TEXT), ''), '0')
            AS NUMERIC
        ) AS BIGINT
    )::TEXT AS amount,
    COALESCE(NULLIF(pa.currency_code, ''), NULLIF(pi.currency_code, ''), NULLIF(o.currency_code, ''), 'CNY') AS currency_code,
    CAST(COALESCE(
        NULLIF(pa.callback_payload::jsonb ->> 'points', ''),
        '0'
    ) AS TEXT) AS points_value,
    COALESCE(NULLIF(pa.payment_method, ''), NULLIF(pi.payment_method, ''), '-') AS payment_method,
    COALESCE(NULLIF(pa.provider_code, ''), NULLIF(pi.provider_code, ''), '-') AS provider_code,
    o.status AS order_status,
    pi.status AS payment_status,
    pa.status AS payment_attempt_status,
    CAST(o.created_at AS TEXT) AS created_at,
    COALESCE(CAST(o.expired_at AS TEXT), '') AS expires_at,
    COALESCE(CAST(pa.paid_at AS TEXT), CAST(o.paid_at AS TEXT), '') AS paid_at
FROM commerce_order o
LEFT JOIN commerce_payment_intent pi
    ON pi.tenant_id = o.tenant_id
   AND (pi.organization_id = o.organization_id)
   AND pi.order_id = o.id
LEFT JOIN commerce_payment_attempt pa
    ON pa.tenant_id = o.tenant_id
   AND (pa.organization_id = o.organization_id)
   AND pa.order_id = o.id
WHERE o.tenant_id = CAST($1 AS TEXT)
  AND o.organization_id = CAST($2 AS TEXT)
  AND o.owner_user_id = CAST($3 AS TEXT)
  AND (
        o.id = $4
        OR o.order_no = $4
        OR pa.out_trade_no = $4
   )
ORDER BY COALESCE(CAST(pa.created_at AS TEXT), CAST(pi.created_at AS TEXT), CAST(o.created_at AS TEXT)) DESC NULLS LAST, o.id DESC
LIMIT 1
"#;

const LOAD_POINTS_RECHARGE_FULFILLMENT_CONTEXT: &str = r#"
SELECT
    o.id AS order_id,
    COALESCE(NULLIF(o.order_no, ''), '-') AS order_no,
    COALESCE(o.status, '') AS order_status,
    COALESCE(o.fulfillment_status, '') AS fulfillment_status,
    COALESCE(pi.status, '') AS payment_status,
    COALESCE(pa.status, '') AS payment_attempt_status,
    CAST(COALESCE(
        NULLIF(pa.callback_payload::jsonb ->> 'points', ''),
        NULLIF(oi.sku_snapshot_json::jsonb ->> 'points', ''),
        '0'
    ) AS TEXT) AS points_value,
    CAST(
        CAST(
            COALESCE(NULLIF(CAST(pa.amount AS TEXT), ''), NULLIF(CAST(pi.amount AS TEXT), ''), '0')
            AS NUMERIC
        ) AS BIGINT
    )::TEXT AS amount,
    COALESCE(NULLIF(pa.currency_code, ''), NULLIF(pi.currency_code, ''), NULLIF(o.currency_code, ''), 'CNY') AS currency_code
FROM commerce_order o
LEFT JOIN commerce_order_item oi
    ON oi.tenant_id = o.tenant_id
   AND oi.organization_id = o.organization_id
   AND oi.order_id = o.id
LEFT JOIN commerce_payment_intent pi
    ON pi.tenant_id = o.tenant_id
   AND (pi.organization_id = o.organization_id)
   AND pi.order_id = o.id
LEFT JOIN commerce_payment_attempt pa
    ON pa.tenant_id = o.tenant_id
   AND (pa.organization_id = o.organization_id)
   AND pa.order_id = o.id
WHERE o.tenant_id = CAST($1 AS TEXT)
  AND o.organization_id = CAST($2 AS TEXT)
  AND o.owner_user_id = CAST($3 AS TEXT)
  AND o.id = CAST($4 AS TEXT)
  AND o.subject = 'points_recharge'
ORDER BY COALESCE(CAST(pa.created_at AS TEXT), CAST(pi.created_at AS TEXT), CAST(o.created_at AS TEXT)) DESC NULLS LAST, o.id DESC
LIMIT 1
"#;

const LOAD_ACCOUNT_VALUE_FULFILLMENT_CONTEXT: &str = r#"
SELECT
    o.id AS order_id,
    COALESCE(NULLIF(o.order_no, ''), '-') AS order_no,
    COALESCE(o.subject, '') AS subject,
    COALESCE(
      NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'targetAsset', ''),
      NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'assetCode', ''),
      NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'targetAsset', ''),
      NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'assetCode', ''),
      CASE
        WHEN o.subject IN ('token_bank_recharge', 'token_bank_plan_purchase', 'token_bank_plan_renewal') THEN 'token_bank'
        ELSE ''
      END
    ) AS target_asset,
    COALESCE(o.status, '') AS order_status,
    COALESCE(o.fulfillment_status, '') AS fulfillment_status,
    CAST(COALESCE(o.fulfillment_credit_attempt, 0) AS TEXT) AS fulfillment_credit_attempt,
    o.fulfillment_credit_request_no,
    o.fulfillment_credit_idempotency_key,
    o.fulfillment_recovery_fencing_key,
    COALESCE(pi.status, '') AS payment_status,
    COALESCE(pa.status, '') AS payment_attempt_status,
    CAST(COALESCE(
      NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'grantAmount', ''),
      NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'tokenBankAmount', ''),
      NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'points', ''),
      NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'grantAmount', ''),
      NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'tokenBankAmount', ''),
      NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'points', ''),
      '0'
    ) AS TEXT) AS grant_amount,
    COALESCE(
      NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'assetUnitCode', ''),
      NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'assetUnitCode', ''),
      CASE
        WHEN o.subject IN ('token_bank_recharge', 'token_bank_plan_purchase', 'token_bank_plan_renewal') THEN 'TOKEN_BANK'
        WHEN COALESCE(
          NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'targetAsset', ''),
          NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'assetCode', ''),
          NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'targetAsset', ''),
          NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'assetCode', ''),
          ''
        ) = 'points' THEN 'POINT'
        WHEN COALESCE(
          NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'targetAsset', ''),
          NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'assetCode', ''),
          NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'targetAsset', ''),
          NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'assetCode', ''),
          ''
        ) = 'cash' THEN COALESCE(NULLIF(o.currency_code, ''), 'CNY')
        ELSE ''
      END
    ) AS asset_unit_code,
    NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'couponCode', '') AS coupon_code,
    NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'cityCode', '') AS city_code,
    COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}') AS coupon_snapshot_json
FROM commerce_order o
LEFT JOIN commerce_order_item oi
    ON oi.tenant_id = o.tenant_id
   AND oi.organization_id = o.organization_id
   AND oi.order_id = o.id
LEFT JOIN commerce_payment_intent pi
    ON pi.tenant_id = o.tenant_id
   AND (pi.organization_id = o.organization_id)
   AND pi.order_id = o.id
LEFT JOIN commerce_payment_attempt pa
    ON pa.tenant_id = o.tenant_id
   AND (pa.organization_id = o.organization_id)
   AND pa.order_id = o.id
WHERE o.tenant_id = CAST($1 AS TEXT)
  AND o.organization_id = CAST($2 AS TEXT)
  AND o.owner_user_id = CAST($3 AS TEXT)
  AND o.id = CAST($4 AS TEXT)
  AND o.subject IN (
    'token_bank_recharge',
    'token_bank_plan_purchase',
    'token_bank_plan_renewal',
    'account_recharge_package',
    'coupon_recharge'
  )
ORDER BY COALESCE(CAST(pa.created_at AS TEXT), CAST(pi.created_at AS TEXT), CAST(o.created_at AS TEXT)) DESC, o.id DESC
LIMIT 1
"#;

const MARK_ACCOUNT_VALUE_CREDIT_STARTED: &str = r#"
UPDATE commerce_order
SET fulfillment_status = 'credit_started',
    fulfillment_credit_attempt = $6,
    fulfillment_credit_request_no = $7,
    fulfillment_credit_idempotency_key = $8,
    fulfillment_recovery_fencing_key = $9,
    updated_at = CAST($1 AS TIMESTAMPTZ)
WHERE tenant_id = CAST($2 AS TEXT)
  AND organization_id = CAST($3 AS TEXT)
  AND owner_user_id = CAST($4 AS TEXT)
  AND id = CAST($5 AS TEXT)
  AND LOWER(COALESCE(fulfillment_status, '')) = 'processing'
  AND (
      fulfillment_credit_attempt = $6 - 1
      OR (
          fulfillment_credit_attempt = $6
          AND fulfillment_credit_request_no = $7
          AND fulfillment_credit_idempotency_key = $8
          AND fulfillment_recovery_fencing_key = $9
      )
  )
"#;

/// Failure evidence for a coupon-redemption fulfilment attempt. Only stages
/// without an active account-ledger intent may become retryable `failed` rows.
const MARK_COUPON_REDEMPTION_FULFILLMENT_FAILED: &str = r#"
UPDATE commerce_order
SET fulfillment_status = 'failed',
    fulfillment_failure_reason = LEFT($1, 512),
    fulfillment_failed_at = CAST($2 AS TIMESTAMPTZ),
    updated_at = CAST($2 AS TIMESTAMPTZ)
WHERE tenant_id = CAST($3 AS TEXT)
  AND organization_id = CAST($4 AS TEXT)
  AND owner_user_id = CAST($5 AS TEXT)
  AND id = CAST($6 AS TEXT)
  AND subject = 'coupon_recharge'
  AND LOWER(COALESCE(fulfillment_status, '')) IN (
      'unfulfilled', 'failed', 'processing_membership_granted'
  )
"#;

const LOAD_REUSABLE_RECHARGE_CHECKOUT: &str = r#"
SELECT
    o.id AS order_id,
    pi.id AS payment_id,
    pa.id AS payment_attempt_id,
    COALESCE(NULLIF(o.order_no, ''), NULLIF(pa.out_trade_no, ''), '-') AS order_no,
    COALESCE(NULLIF(pa.out_trade_no, ''), NULLIF(o.order_no, ''), '-') AS out_trade_no,
    CAST(
        CAST(
            COALESCE(NULLIF(CAST(pa.amount AS TEXT), ''), NULLIF(CAST(pi.amount AS TEXT), ''), '0')
            AS NUMERIC
        ) AS BIGINT
    )::TEXT AS amount,
    COALESCE(NULLIF(pa.currency_code, ''), NULLIF(pi.currency_code, ''), NULLIF(o.currency_code, ''), 'CNY') AS currency_code,
    CAST(COALESCE(
        NULLIF(pa.callback_payload::jsonb ->> 'points', ''),
        '0'
    ) AS TEXT) AS points_value,
    COALESCE(NULLIF(pa.payment_method, ''), NULLIF(pi.payment_method, ''), '-') AS payment_method,
    COALESCE(NULLIF(pa.provider_code, ''), NULLIF(pi.provider_code, ''), '-') AS provider_code,
    o.status AS order_status,
    pi.status AS payment_status,
    pa.status AS payment_attempt_status,
    CAST(o.created_at AS TEXT) AS created_at,
    COALESCE(CAST(o.expired_at AS TEXT), '') AS expires_at,
    COALESCE(CAST(pa.paid_at AS TEXT), CAST(o.paid_at AS TEXT), '') AS paid_at
FROM commerce_order o
JOIN commerce_payment_intent pi
    ON pi.tenant_id = o.tenant_id
   AND (pi.organization_id = o.organization_id)
   AND pi.order_id = o.id
JOIN commerce_payment_attempt pa
    ON pa.tenant_id = o.tenant_id
   AND (pa.organization_id = o.organization_id)
   AND pa.order_id = o.id
WHERE o.tenant_id = CAST($1 AS TEXT)
  AND o.organization_id = CAST($2 AS TEXT)
  AND o.owner_user_id = CAST($3 AS TEXT)
  AND o.subject = 'points_recharge'
  AND CAST(COALESCE(NULLIF(CAST(pa.amount AS TEXT), ''), NULLIF(CAST(pi.amount AS TEXT), ''), '0') AS BIGINT)::TEXT IN ($4, $5, $6)
  AND COALESCE(NULLIF(pa.currency_code, ''), NULLIF(pi.currency_code, ''), NULLIF(o.currency_code, ''), 'CNY') = $7
  AND CAST(COALESCE(
        NULLIF(pa.callback_payload::jsonb ->> 'points', ''),
        '0'
      ) AS BIGINT) = $8
  AND COALESCE(NULLIF(pa.callback_payload::jsonb ->> 'packageId', ''), '') = COALESCE(CAST($9 AS TEXT), '')
  AND LOWER(COALESCE(NULLIF(o.status, ''), 'pending_payment')) IN ('draft', 'pending', 'pending_payment')
  AND LOWER(COALESCE(NULLIF(pi.status, ''), 'pending')) IN ('created', 'pending', 'processing')
  AND LOWER(COALESCE(NULLIF(pa.status, ''), 'pending')) IN ('created', 'pending', 'processing')
  AND o.expired_at > $10::timestamptz
ORDER BY COALESCE(CAST(pa.created_at AS TEXT), CAST(pi.created_at AS TEXT), CAST(o.created_at AS TEXT)) DESC NULLS LAST, o.id DESC
LIMIT 1
"#;

#[derive(Debug, Clone)]
pub struct PostgresCommerceRechargeStore {
    pool: PgPool,
}

#[derive(Debug, Clone)]
struct RechargeMethod {
    method_key: String,
    provider_code: String,
    payment_product: String,
}

#[derive(Debug, Clone)]
struct RechargePack {
    id: String,
    name: String,
    price_amount: CommerceMoney,
    currency_code: String,
    bonus_points: i64,
    sku_id: String,
}

#[derive(Debug, Clone)]
struct RechargeProductSku {
    sku_id: String,
    product_name: String,
}

#[derive(Debug, Clone)]
struct RechargeSettingsModel {
    base_currency_code: String,
    base_points_per_cny: String,
    currency_to_cny_rates: BTreeMap<String, String>,
}

impl PostgresCommerceRechargeStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn list_recharge_packages(
        &self,
        query: RechargePackageListQuery,
    ) -> Result<RechargePackageListPage, CommerceServiceError> {
        if query.tenant_id.trim().is_empty() {
            return Ok(RechargePackageListPage::empty_for(&query));
        }

        let settings = self
            .load_recharge_settings_model(
                &query.tenant_id,
                Some(normalize_organization_scope(query.organization_id.as_deref()).as_str()),
            )
            .await?;
        let organization_id = normalize_organization_scope(query.organization_id.as_deref());
        let rows = sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LIST_RECHARGE_PACKAGES_PAGINATED,
        )))
        .bind(&query.tenant_id)
        .bind(&organization_id)
        .bind(current_query_timestamp())
        .bind(query.limit())
        .bind(query.offset())
        .fetch_all(&self.pool)
        .await
        .map_err(|error| store_error("failed to list recharge packages", error))?;

        let total = rows
            .first()
            .and_then(|row| row.try_get::<i64, _>("total_count").ok())
            .unwrap_or(0);
        let items = rows
            .iter()
            .map(|row| map_package_row(row, &settings))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(RechargePackageListPage {
            items,
            page: query.page,
            page_size: query.page_size,
            total,
        })
    }

    pub async fn load_recharge_settings(
        &self,
        query: RechargeSettingsQuery,
    ) -> Result<RechargeSettingsSnapshot, CommerceServiceError> {
        let settings = self
            .load_recharge_settings_model(&query.tenant_id, query.organization_id.as_deref())
            .await?;
        let preview_examples = build_recharge_preview_examples(&settings)?;

        RechargeSettingsSnapshot::new(
            &settings.base_currency_code,
            &settings.base_points_per_cny,
            settings.currency_to_cny_rates,
            preview_examples,
        )
    }

    /// Server-side pricing for account-value recharge subjects.
    ///
    /// The client must never decide how many credits a Token Bank purchase
    /// grants: a tampered `grantAmount` would mint balance. Pricing mirrors the
    /// points recharge path:
    ///
    /// - plan subjects price from the immutable Token Bank plan catalog
    ///   (`grant_amount + bonus_amount`, stored in micro-credits);
    /// - `token_bank_recharge` prices from the exchange rule
    ///   (`base_points_per_cny × currency rate × amount`) plus the package
    ///   bonus, and is returned in micro-credits (1 credit = 1e6 micro) so it
    ///   matches the account ledger scale.
    pub async fn resolve_account_value_grant_amount(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        subject: &str,
        amount: &CommerceMoney,
        currency_code: &str,
        package_id: Option<&str>,
        plan_code: Option<&str>,
    ) -> Result<AccountValueRechargePricing, CommerceServiceError> {
        match subject.trim().to_ascii_lowercase().as_str() {
            "token_bank_plan_purchase" | "token_bank_plan_renewal" => {
                let plan_code = plan_code
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        CommerceServiceError::validation(
                            "Token Bank plan purchase requires planCode",
                        )
                    })?;
                let plan = self
                    .load_token_bank_plan_by_code(tenant_id, organization_id, plan_code)
                    .await?
                    .ok_or_else(|| {
                        CommerceServiceError::conflict("Token Bank plan is unavailable")
                    })?;
                let total = decimal_add(
                    plan.grant_amount.as_str(),
                    plan.bonus_amount.as_str(),
                    6,
                    DecimalRounding::Floor,
                )
                .map_err(|_| CommerceServiceError::storage("Token Bank plan grant overflow"))?;
                let grant_amount = CommerceMoney::new(&total)
                    .map_err(|error| CommerceServiceError::storage(error.to_string()))?;
                Ok(AccountValueRechargePricing {
                    grant_amount,
                    payable_amount: Some(plan.price_amount.clone()),
                    payable_currency_code: Some(plan.currency_code.clone()),
                    target_asset: None,
                })
            }
            "token_bank_recharge" => {
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .map_err(|error| store_error("failed to begin recharge pricing", error))?;
                let settings =
                    load_recharge_settings_for_transaction(&mut tx, tenant_id, organization_id)
                        .await?;
                let pack = match package_id.map(str::trim).filter(|value| !value.is_empty()) {
                    Some(package_id) => Some(
                        load_recharge_package_for_pricing(
                            &mut tx,
                            tenant_id,
                            organization_id,
                            package_id,
                        )
                        .await?,
                    ),
                    None => None,
                };
                if let Some(pack) = pack.as_ref() {
                    // Same rule as the points path: a package purchase must pay
                    // the catalog price in the catalog currency, otherwise the
                    // fixed package bonus could be claimed on a cheaper amount.
                    if pack.currency_code != currency_code {
                        return Err(CommerceServiceError::validation(
                            "recharge currency code does not match package currency",
                        ));
                    }
                    if &pack.price_amount != amount {
                        return Err(CommerceServiceError::validation(
                            "recharge amount does not match package amount",
                        ));
                    }
                }
                tx.rollback()
                    .await
                    .map_err(|error| store_error("failed to rollback recharge pricing", error))?;
                let amount_major = minor_units_to_major_decimal(amount.as_str())?;
                let bonus_points = pack.map(|item| item.bonus_points).unwrap_or(0);
                let credited_micro =
                    compute_grant_amount(&amount_major, currency_code, bonus_points, &settings)?;
                let grant_amount = CommerceMoney::new(&credited_micro.to_string())
                    .map_err(|error| CommerceServiceError::storage(error.to_string()))?;
                Ok(AccountValueRechargePricing {
                    grant_amount,
                    payable_amount: None,
                    payable_currency_code: None,
                    target_asset: None,
                })
            }
            "account_recharge_package" => {
                // Operator-defined value package: the package row owns the grant,
                // the price, and the target asset. This arm exists so the app-api
                // can never fall back to client-supplied values, which previously
                // let a caller mint an arbitrary amount of any asset for a
                // one-cent payment.
                let package_id = package_id
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        CommerceServiceError::validation(
                            "account recharge package requires packageId",
                        )
                    })?;
                let package = self
                    .load_account_value_package_by_id_or_code(
                        tenant_id,
                        organization_id,
                        package_id,
                        package_id,
                    )
                    .await?
                    .ok_or_else(|| {
                        CommerceServiceError::conflict("account value package is unavailable")
                    })?;
                if !package.status.trim().eq_ignore_ascii_case("active") {
                    return Err(CommerceServiceError::conflict(
                        "account value package is unavailable",
                    ));
                }
                let total = decimal_add(
                    package.grant_amount.as_str(),
                    package.bonus_amount.as_str(),
                    6,
                    DecimalRounding::Floor,
                )
                .map_err(|_| {
                    CommerceServiceError::storage("account value package grant overflow")
                })?;
                let grant_amount = CommerceMoney::new(&total)
                    .map_err(|error| CommerceServiceError::storage(error.to_string()))?;
                Ok(AccountValueRechargePricing {
                    grant_amount,
                    payable_amount: Some(package.price_amount.clone()),
                    payable_currency_code: Some(package.currency_code.clone()),
                    target_asset: Some(package.target_asset),
                })
            }
            _ => Err(CommerceServiceError::validation(
                "subject does not support server-side account value pricing",
            )),
        }
    }

    pub async fn create_points_recharge_order(
        &self,
        command: CreatePointsRechargeOrderCommand,
    ) -> Result<CreatePointsRechargeOrderOutcome, CommerceServiceError> {
        let request_fingerprint = points_recharge_request_fingerprint(&command);
        if let Some(snapshot) = self
            .load_recharge_checkout_by_idempotency_key(&command)
            .await?
        {
            let persisted_fingerprint = self
                .load_recharge_request_fingerprint_by_idempotency_key(&command)
                .await?;
            ensure_optional_request_fingerprint_matches(
                persisted_fingerprint.as_deref(),
                &request_fingerprint,
            )?;
            return Ok(recharge_outcome_from_checkout_status(snapshot));
        }

        // Resolve the operator-configured H5 payment domain before opening the
        // transaction: the setting lives in the payment capability, and the
        // cashier deep-link / QR payload must follow it when it is configured.
        let cashier_base_url = crate::payment_domain_bridge::resolve_h5_cashier_base_url(
            &self.pool,
            &command.tenant_id,
            command.organization_id.as_deref(),
        )
        .await?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|error| store_error("failed to begin recharge transaction", error))?;
        expire_stale_recharge_orders(&mut tx, &command).await?;
        let settings = load_recharge_settings_for_transaction(
            &mut tx,
            &command.tenant_id,
            command.organization_id.as_deref(),
        )
        .await?;
        let pack = load_recharge_pack(&mut tx, &command).await?;
        let amount_major = minor_units_to_major_decimal(command.amount.as_str())?;
        let credited_points = compute_grant_amount(
            &amount_major,
            &command.currency_code,
            pack.as_ref().map(|item| item.bonus_points).unwrap_or(0),
            &settings,
        )?;
        if let Some(reusable_checkout_status) = load_reusable_recharge_checkout_status(
            &mut tx,
            &command,
            pack.as_ref(),
            credited_points,
            cashier_base_url.as_deref(),
        )
        .await?
        {
            tx.rollback().await.map_err(|error| {
                store_error("failed to rollback reusable recharge transaction", error)
            })?;
            return Ok(recharge_outcome_from_checkout_status(
                reusable_checkout_status,
            ));
        }
        let method = load_recharge_method(&mut tx, &command).await?;
        let product = load_recharge_product_sku(&mut tx, &command, pack.as_ref()).await?;
        let product_name = pack
            .as_ref()
            .map(|item| item.name.clone())
            .unwrap_or_else(|| product.product_name.clone());

        if let Err(error) = insert_order(&mut tx, &command, &request_fingerprint).await {
            if error.kind() == &sdkwork_contract_service::CommerceServiceErrorKind::Conflict {
                // A concurrent request with the same idempotency key won the
                // unique `commerce_order` insert. Roll back this attempt and
                // replay the persisted winner only when its fingerprint proves
                // the business request is identical.
                let _ = tx.rollback().await;
                if let Some(snapshot) = self
                    .load_recharge_checkout_by_idempotency_key(&command)
                    .await?
                {
                    let persisted_fingerprint = self
                        .load_recharge_request_fingerprint_by_idempotency_key(&command)
                        .await?;
                    ensure_optional_request_fingerprint_matches(
                        persisted_fingerprint.as_deref(),
                        &request_fingerprint,
                    )?;
                    return Ok(recharge_outcome_from_checkout_status(snapshot));
                }
            }
            return Err(error);
        }
        insert_order_item(&mut tx, &command, &product, &product_name, credited_points).await?;
        insert_order_amount_breakdown(&mut tx, &command).await?;
        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit recharge transaction", error))?;
        let cashier_url = recharge_cashier_url(
            &command.order_id,
            &command.out_trade_no,
            cashier_base_url.as_deref(),
        );

        Ok(CreatePointsRechargeOrderOutcome {
            success: true,
            order_id: command.order_id,
            order_no: command.order_no,
            out_trade_no: command.out_trade_no,
            amount: command.amount,
            currency_code: command.currency_code,
            points: credited_points,
            provider_code: method.provider_code.clone(),
            payment_method: method.method_key,
            payment_product: method.payment_product.clone(),
            expires_at: command.expire_at,
            status: "pending".to_string(),
            next_action: "scan_qr".to_string(),
            cashier_url: cashier_url.clone(),
            qr_code_payload: cashier_url,
            request_payment_payload: None,
        })
    }

    pub async fn load_checkout_status(
        &self,
        query: CheckoutStatusQuery,
    ) -> Result<Option<CheckoutStatusSnapshot>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(query.organization_id.as_deref());
        let cashier_base_url = crate::payment_domain_bridge::resolve_h5_cashier_base_url(
            &self.pool,
            &query.tenant_id,
            query.organization_id.as_deref(),
        )
        .await?;
        let row = sqlx::query(LOAD_CHECKOUT_STATUS)
            .bind(&query.tenant_id)
            .bind(&organization_id)
            .bind(&query.owner_user_id)
            .bind(&query.order_no)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| store_error("failed to load checkout status", error))?;

        let mut snapshot = row
            .as_ref()
            .map(|row| map_checkout_status(row, cashier_base_url.as_deref()))
            .transpose()?;
        if let Some(snapshot) = snapshot.as_mut() {
            self.fill_account_value_checkout_grant(snapshot, &query)
                .await;
        }
        Ok(snapshot)
    }

    /// Reports the granted account-value amount on a checkout snapshot.
    ///
    /// Token Bank / package / coupon orders carry their grant on the order item
    /// snapshot, while the checkout projection only reads the payment attempt
    /// callback payload (which cashier-created attempts do not set). Without
    /// this fallback a paid Compute Credits order answered `points: 0`, so the
    /// relay Open API and any SDK consumer could not tell how many credits the
    /// paid order granted.
    async fn fill_account_value_checkout_grant(
        &self,
        snapshot: &mut CheckoutStatusSnapshot,
        query: &CheckoutStatusQuery,
    ) {
        if snapshot.points > 0 || snapshot.order_id.trim().is_empty() {
            return;
        }
        let request_no = format!("checkout-status:{}", snapshot.order_id);
        let command = FulfillAccountValueOrderCommand {
            tenant_id: query.tenant_id.clone(),
            organization_id: query.organization_id.clone(),
            owner_user_id: query.owner_user_id.clone(),
            order_id: snapshot.order_id.clone(),
            request_no: request_no.clone(),
            idempotency_key: request_no,
        };
        match self.load_account_value_fulfillment_context(&command).await {
            Ok(Some(context)) => {
                if let Some(grant) = checkout_grant_override(snapshot.points, &context.grant_amount)
                {
                    snapshot.points = grant;
                }
            }
            Ok(None) => {}
            // The grant is a presentation detail of an already-loaded status
            // row; a failed lookup must not turn a status read into an error.
            Err(error) => tracing::warn!(
                target = "order.recharge",
                order_id = %snapshot.order_id,
                ?error,
                "failed to resolve the account value grant for the checkout status"
            ),
        }
    }

    pub async fn load_recharge_checkout_by_idempotency_key(
        &self,
        command: &CreatePointsRechargeOrderCommand,
    ) -> Result<Option<CheckoutStatusSnapshot>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let order_id = sqlx::query_scalar::<_, String>(
            r#"
            SELECT id
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND idempotency_key = CAST($4 AS TEXT)
              AND subject = 'points_recharge'
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.idempotency_key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| store_error("failed to load recharge idempotency replay", error))?;

        let Some(order_id) = order_id else {
            return Ok(None);
        };

        self.load_checkout_status(CheckoutStatusQuery::new(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.owner_user_id,
            &order_id,
        )?)
        .await
    }

    /// Loads the persisted request fingerprint for an idempotency-key replay.
    /// `None` means either no order exists for the key or the row predates the
    /// fingerprint column; both are treated as legacy and replayable.
    pub async fn load_recharge_request_fingerprint_by_idempotency_key(
        &self,
        command: &CreatePointsRechargeOrderCommand,
    ) -> Result<Option<String>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let fingerprint = sqlx::query_scalar::<_, Option<String>>(
            r#"
            SELECT request_fingerprint
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND idempotency_key = CAST($4 AS TEXT)
              AND subject = 'points_recharge'
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.idempotency_key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| store_error("failed to load recharge request fingerprint", error))?;
        Ok(fingerprint.flatten())
    }

    pub async fn load_points_recharge_fulfillment_context(
        &self,
        command: &FulfillPointsRechargeOrderCommand,
    ) -> Result<Option<PointsRechargeFulfillmentContext>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let row = sqlx::query(LOAD_POINTS_RECHARGE_FULFILLMENT_CONTEXT)
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.owner_user_id)
            .bind(&command.order_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| {
                store_error("failed to load points recharge fulfillment context", error)
            })?;

        row.as_ref()
            .map(map_points_recharge_fulfillment_context)
            .transpose()
    }

    pub async fn load_account_value_fulfillment_context(
        &self,
        command: &FulfillAccountValueOrderCommand,
    ) -> Result<Option<AccountValueFulfillmentContext>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let row = sqlx::query(LOAD_ACCOUNT_VALUE_FULFILLMENT_CONTEXT)
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.owner_user_id)
            .bind(&command.order_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| {
                store_error("failed to load account value fulfillment context", error)
            })?;

        row.as_ref()
            .map(map_account_value_fulfillment_context)
            .transpose()
    }

    pub async fn resolve_points_recharge_order_owner(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        order_id: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(organization_id);
        sqlx::query_scalar::<_, String>(
            r#"
            SELECT owner_user_id
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND id = CAST($3 AS TEXT)
              AND subject = 'points_recharge'
            LIMIT 1
            "#,
        )
        .bind(tenant_id)
        .bind(&organization_id)
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| store_error("failed to resolve points recharge order owner", error))
    }

    pub async fn reserve_points_recharge_fulfillment(
        &self,
        command: &FulfillPointsRechargeOrderCommand,
        context: &PointsRechargeFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        if context.already_fulfilled() || context.fulfillment_in_progress() {
            return Ok(());
        }

        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let updated = sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'processing',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject = 'points_recharge'
              AND LOWER(COALESCE(fulfillment_status, '')) NOT IN ('fulfilled', 'completed', 'processing')
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&self.pool)
        .await
        .map_err(|error| store_error("failed to reserve points recharge fulfillment", error))?;

        if updated.rows_affected() == 0 {
            let reloaded = self
                .load_points_recharge_fulfillment_context(command)
                .await?;
            if let Some(reloaded_context) = reloaded {
                if reloaded_context.already_fulfilled()
                    || reloaded_context.fulfillment_in_progress()
                {
                    return Ok(());
                }
            }
            return Err(CommerceServiceError::conflict(
                "points recharge fulfillment reservation could not be claimed",
            ));
        }

        Ok(())
    }

    pub async fn reserve_account_value_fulfillment(
        &self,
        command: &FulfillAccountValueOrderCommand,
        context: &AccountValueFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        if context.already_fulfilled() || context.fulfillment_in_progress() {
            return Ok(());
        }

        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let updated = sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'processing',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject IN (
                'token_bank_recharge',
                'token_bank_plan_purchase',
                'token_bank_plan_renewal',
                'account_recharge_package',
                'coupon_recharge'
              )
              AND LOWER(COALESCE(fulfillment_status, '')) NOT IN ('fulfilled', 'completed', 'processing')
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&self.pool)
        .await
        .map_err(|error| store_error("failed to reserve account value fulfillment", error))?;

        if updated.rows_affected() == 0 {
            let reloaded = self.load_account_value_fulfillment_context(command).await?;
            if let Some(reloaded_context) = reloaded {
                if reloaded_context.already_fulfilled()
                    || reloaded_context.fulfillment_in_progress()
                {
                    return Ok(());
                }
            }
            return Err(CommerceServiceError::conflict(
                "account value fulfillment reservation could not be claimed",
            ));
        }

        Ok(())
    }

    /// Persists failure evidence after a coupon attempt releases its reservation.
    ///
    /// Active `credit_started`/`compensating` intents and live `processing`
    /// reservations are never downgraded, because their remote effect is not
    /// yet proven absent. A `processing_membership_granted` row remains retryable
    /// through the membership module's deterministic idempotency key.
    ///
    /// Returns whether an order row was updated. Terminal orders are untouched,
    /// and `failed`/`unfulfilled` rows remain reservable for a later retry.
    pub async fn mark_coupon_redemption_fulfillment_failed(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        order_id: &str,
        reason: &str,
    ) -> Result<bool, CommerceServiceError> {
        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(organization_id);
        let updated = sqlx::query(MARK_COUPON_REDEMPTION_FULFILLMENT_FAILED)
            .bind(reason)
            .bind(&now)
            .bind(tenant_id)
            .bind(&organization_id)
            .bind(owner_user_id)
            .bind(order_id)
            .execute(&self.pool)
            .await
            .map_err(|error| {
                store_error("failed to mark coupon redemption fulfillment failed", error)
            })?;

        Ok(updated.rows_affected() > 0)
    }

    pub async fn release_points_recharge_fulfillment_reservation(
        &self,
        command: &FulfillPointsRechargeOrderCommand,
        _context: &PointsRechargeFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'unfulfilled',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject = 'points_recharge'
              AND LOWER(COALESCE(fulfillment_status, '')) = 'processing'
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&self.pool)
        .await
        .map_err(|error| {
            store_error(
                "failed to release points recharge fulfillment reservation",
                error,
            )
        })?;
        Ok(())
    }

    pub async fn mark_account_value_credit_started(
        &self,
        command: &FulfillAccountValueOrderCommand,
        context: &AccountValueFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        let intent = context.credit_intent.as_ref().ok_or_else(|| {
            CommerceServiceError::conflict("account value credit intent is missing")
        })?;
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let updated = sqlx::query(MARK_ACCOUNT_VALUE_CREDIT_STARTED)
            .bind(current_query_timestamp())
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.owner_user_id)
            .bind(&command.order_id)
            .bind(intent.attempt)
            .bind(&intent.request_no)
            .bind(&intent.idempotency_key)
            .bind(&intent.fencing_key)
            .execute(&self.pool)
            .await
            .map_err(|error| store_error("failed to persist account value credit intent", error))?;
        if updated.rows_affected() == 0 {
            let current = self
                .load_account_value_fulfillment_context(command)
                .await?
                .ok_or_else(|| {
                    CommerceServiceError::not_found("account value order was not found")
                })?;
            if !(matches!(
                current.fulfillment_status.as_str(),
                "credit_started" | "processing" | "processing_membership_granted"
            )) || current.credit_intent.as_ref() != Some(intent)
            {
                return Err(CommerceServiceError::conflict(
                    "account value credit intent could not be persisted",
                ));
            }
        }
        Ok(())
    }

    pub async fn list_stale_account_value_credit_intents(
        &self,
        older_than: &str,
        limit: i64,
    ) -> Result<Vec<(String, Option<String>, String, String)>, CommerceServiceError> {
        let rows = sqlx::query(
            r#"
            SELECT tenant_id, NULLIF(organization_id, '0') AS organization_id,
                   owner_user_id, id AS order_id
            FROM commerce_order
            WHERE LOWER(COALESCE(fulfillment_status, '')) IN ('credit_started', 'compensating')
              AND subject IN ('token_bank_recharge',
                              'token_bank_plan_purchase', 'token_bank_plan_renewal',
                              'account_recharge_package', 'coupon_recharge')
              AND updated_at < CAST($1 AS TIMESTAMPTZ)
            ORDER BY updated_at, id
            LIMIT $2
            "#,
        )
        .bind(older_than)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|error| {
            store_error("failed to claim stale account value credit intents", error)
        })?;
        rows.into_iter()
            .map(|row| {
                Ok((
                    row.try_get("tenant_id").map_err(|_| {
                        CommerceServiceError::storage("credit intent tenant id is missing")
                    })?,
                    row.try_get("organization_id").map_err(|_| {
                        CommerceServiceError::storage("credit intent organization id is missing")
                    })?,
                    row.try_get("owner_user_id").map_err(|_| {
                        CommerceServiceError::storage("credit intent owner id is missing")
                    })?,
                    row.try_get("order_id").map_err(|_| {
                        CommerceServiceError::storage("credit intent order id is missing")
                    })?,
                ))
            })
            .collect()
    }

    pub async fn claim_account_value_credit_compensation(
        &self,
        command: &FulfillAccountValueOrderCommand,
        _context: &AccountValueFulfillmentContext,
        recovery: Option<&AccountValueCreditRecovery>,
    ) -> Result<AccountValueCreditCompensationClaim, CommerceServiceError> {
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let updated = if let Some(recovery) = recovery {
            sqlx::query(
                r#"
                UPDATE commerce_order
                SET fulfillment_status = 'compensating',
                    fulfillment_recovery_fencing_key = $7,
                    updated_at = CAST($1 AS TIMESTAMPTZ)
                WHERE tenant_id = CAST($2 AS TEXT)
                  AND organization_id = CAST($3 AS TEXT)
                  AND owner_user_id = CAST($4 AS TEXT)
                  AND id = CAST($5 AS TEXT)
                  AND LOWER(COALESCE(fulfillment_status, '')) IN ('credit_started', 'compensating')
                  AND updated_at < CAST($6 AS TIMESTAMPTZ)
                "#,
            )
            .bind(current_query_timestamp())
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.owner_user_id)
            .bind(&command.order_id)
            .bind(&recovery.stale_before)
            .bind(&recovery.fencing_key)
            .execute(&self.pool)
            .await
            .map_err(|error| store_error("failed to claim stale account value compensation", error))?
        } else {
            sqlx::query(
                r#"
                UPDATE commerce_order
                SET fulfillment_status = 'compensating', updated_at = CAST($1 AS TIMESTAMPTZ)
                WHERE tenant_id = CAST($2 AS TEXT)
                  AND organization_id = CAST($3 AS TEXT)
                  AND owner_user_id = CAST($4 AS TEXT)
                  AND id = CAST($5 AS TEXT)
                  AND LOWER(COALESCE(fulfillment_status, '')) IN ('credit_started', 'compensating')
                  AND fulfillment_recovery_fencing_key = $6
                "#,
            )
            .bind(current_query_timestamp())
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.owner_user_id)
            .bind(&command.order_id)
            .bind(
                _context
                    .credit_intent
                    .as_ref()
                    .map(|intent| intent.fencing_key.as_str())
                    .unwrap_or_default(),
            )
            .execute(&self.pool)
            .await
            .map_err(|error| store_error("failed to claim account value compensation", error))?
        };
        if updated.rows_affected() == 1 {
            return Ok(AccountValueCreditCompensationClaim::Claimed);
        }
        let current = self
            .load_account_value_fulfillment_context(command)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("account value order was not found"))?;
        if current.already_fulfilled() {
            Ok(AccountValueCreditCompensationClaim::AlreadyFulfilled)
        } else {
            Ok(AccountValueCreditCompensationClaim::InProgress)
        }
    }

    pub async fn mark_account_value_credit_compensated(
        &self,
        command: &FulfillAccountValueOrderCommand,
        context: &AccountValueFulfillmentContext,
    ) -> Result<AccountValueFulfillmentContext, CommerceServiceError> {
        let intent = context.credit_intent.as_ref().ok_or_else(|| {
            CommerceServiceError::conflict("account value credit intent is missing")
        })?;
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let row = sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'processing',
                fulfillment_credit_attempt = GREATEST(fulfillment_credit_attempt, $7) + 1,
                fulfillment_credit_request_no = COALESCE(
                    NULLIF(fulfillment_credit_request_no, ''),
                    id || ':credit:' || fulfillment_credit_attempt::TEXT
                ) || ':recovery:' || $6,
                fulfillment_credit_idempotency_key =
                    (CASE subject
                        WHEN 'token_bank_recharge' THEN 'token-bank-recharge:fulfill:'
                        WHEN 'token_bank_plan_purchase' THEN 'token-bank-plan:purchase:'
                        WHEN 'token_bank_plan_renewal' THEN 'token-bank-plan:renewal:'
                        WHEN 'account_recharge_package' THEN 'account-package:fulfill:'
                        WHEN 'coupon_recharge' THEN 'coupon-recharge:fulfill:'
                    END) || id || ':credit:' || (GREATEST(fulfillment_credit_attempt, $7) + 1)::TEXT,
                fulfillment_recovery_fencing_key = $6,
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND LOWER(COALESCE(fulfillment_status, '')) = 'compensating'
              AND fulfillment_recovery_fencing_key = $6
            RETURNING fulfillment_credit_attempt,
                      fulfillment_credit_request_no,
                      fulfillment_credit_idempotency_key
            "#,
        )
        .bind(current_query_timestamp())
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .bind(&intent.fencing_key)
        .bind(intent.attempt)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| store_error("failed to persist account value compensation", error))?;
        let Some(row) = row else {
            return Err(CommerceServiceError::conflict(
                "account value compensation completion could not be recorded",
            ));
        };
        let mut recovered_context = context.clone();
        recovered_context.fulfillment_status = "processing".to_owned();
        recovered_context.credit_intent = Some(AccountValueCreditIntent {
            attempt: required_non_negative_integer_cell(&row, "fulfillment_credit_attempt")?,
            request_no: string_cell(&row, "fulfillment_credit_request_no"),
            idempotency_key: string_cell(&row, "fulfillment_credit_idempotency_key"),
            fencing_key: intent.fencing_key.clone(),
        });
        Ok(recovered_context)
    }

    pub async fn mark_coupon_subscription_remote_fulfilled(
        &self,
        command: &FulfillAccountValueOrderCommand,
        _context: &AccountValueFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        let updated = sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'processing_membership_granted',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject = 'coupon_recharge'
              AND LOWER(COALESCE(fulfillment_status, '')) IN (
                  'processing', 'processing_membership_granted'
              )
            "#,
        )
        .bind(current_query_timestamp())
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&self.pool)
        .await
        .map_err(|error| store_error("failed to persist membership grant stage", error))?;
        if updated.rows_affected() != 1 {
            return Err(CommerceServiceError::conflict(
                "coupon subscription membership grant stage could not be recorded",
            ));
        }
        Ok(())
    }

    pub async fn release_account_value_fulfillment_reservation(
        &self,
        command: &FulfillAccountValueOrderCommand,
        _context: &AccountValueFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'unfulfilled',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject IN (
                'token_bank_recharge',
                'token_bank_plan_purchase',
                'token_bank_plan_renewal',
                'account_recharge_package',
                'coupon_recharge'
              )
              AND LOWER(COALESCE(fulfillment_status, '')) = 'processing'
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&self.pool)
        .await
        .map_err(|error| {
            store_error(
                "failed to release account value fulfillment reservation",
                error,
            )
        })?;
        Ok(())
    }

    pub async fn commit_points_recharge_fulfillment(
        &self,
        command: FulfillPointsRechargeOrderCommand,
        context: &PointsRechargeFulfillmentContext,
    ) -> Result<FulfillPointsRechargeOrderOutcome, CommerceServiceError> {
        if context.already_fulfilled() {
            return Ok(FulfillPointsRechargeOrderOutcome::replayed(
                &context.order_id,
                &context.order_no,
                context.points,
            ));
        }

        let now = current_query_timestamp();
        let mut tx = self.pool.begin().await.map_err(|error| {
            store_error(
                "failed to begin points recharge fulfillment transaction",
                error,
            )
        })?;

        let updated = sqlx::query(
            r#"
            UPDATE commerce_order
            SET status = 'paid',
                payment_status = 'success',
                fulfillment_status = 'fulfilled',
                paid_at = COALESCE(paid_at, CAST($1 AS TIMESTAMPTZ)),
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject = 'points_recharge'
              AND LOWER(COALESCE(fulfillment_status, '')) NOT IN ('fulfilled', 'completed')
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(normalize_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark points recharge order fulfilled", error))?;

        if updated.rows_affected() == 0 {
            tx.rollback().await.map_err(|error| {
                store_error(
                    "failed to rollback points recharge fulfillment transaction",
                    error,
                )
            })?;
            let reloaded = self
                .load_points_recharge_fulfillment_context(&command)
                .await?;
            if let Some(reloaded_context) = reloaded {
                if reloaded_context.already_fulfilled() {
                    return Ok(FulfillPointsRechargeOrderOutcome::replayed(
                        &reloaded_context.order_id,
                        &reloaded_context.order_no,
                        reloaded_context.points,
                    ));
                }
            }
            return Err(CommerceServiceError::conflict(
                "points recharge order could not be marked fulfilled; verify payment state and ownership scope",
            ));
        }

        insert_order_event_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                order_id: command.order_id.clone(),
                event_type: ORDER_FULFILLED_EVENT_TYPE,
                from_status: context.fulfillment_status.clone(),
                to_status: "fulfilled",
                actor_type: "system",
                actor_id: Some("points-recharge-fulfillment".to_owned()),
                reason_code: None,
                reason_message: Some("points recharge credited".to_owned()),
                request_no: format!("order-fulfilled-{}", command.order_id),
                idempotency_key: format!("order-fulfilled:{}", command.order_id),
                now: now.clone(),
            },
        )
        .await?;

        tx.commit().await.map_err(|error| {
            store_error(
                "failed to commit points recharge fulfillment transaction",
                error,
            )
        })?;

        Ok(FulfillPointsRechargeOrderOutcome::fulfilled(
            &context.order_id,
            &context.order_no,
            context.points,
        ))
    }

    pub async fn commit_account_value_fulfillment(
        &self,
        command: FulfillAccountValueOrderCommand,
        context: &AccountValueFulfillmentContext,
    ) -> Result<FulfillAccountValueOrderOutcome, CommerceServiceError> {
        if context.already_fulfilled() {
            return Ok(FulfillAccountValueOrderOutcome::replayed(context));
        }
        let intent = context.credit_intent.as_ref().ok_or_else(|| {
            CommerceServiceError::conflict("account value credit intent is missing")
        })?;

        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        let mut tx = self.pool.begin().await.map_err(|error| {
            store_error(
                "failed to begin account value fulfillment transaction",
                error,
            )
        })?;

        let updated = sqlx::query(
            r#"
            UPDATE commerce_order
            SET status = 'paid',
                payment_status = 'success',
                fulfillment_status = 'fulfilled',
                fulfillment_failure_reason = NULL,
                fulfillment_failed_at = NULL,
                paid_at = COALESCE(paid_at, CAST($1 AS TIMESTAMPTZ)),
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject IN (
                'token_bank_recharge',
                'token_bank_plan_purchase',
                'token_bank_plan_renewal',
                'account_recharge_package',
                'coupon_recharge'
              )
              AND LOWER(COALESCE(fulfillment_status, '')) IN (
                  'processing', 'credit_started', 'processing_membership_granted'
              )
              AND fulfillment_credit_attempt = $6
              AND fulfillment_credit_request_no = $7
              AND fulfillment_credit_idempotency_key = $8
              AND fulfillment_recovery_fencing_key = $9
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .bind(intent.attempt)
        .bind(&intent.request_no)
        .bind(&intent.idempotency_key)
        .bind(&intent.fencing_key)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark account value order fulfilled", error))?;

        if updated.rows_affected() == 0 {
            tx.rollback().await.map_err(|error| {
                store_error(
                    "failed to rollback account value fulfillment transaction",
                    error,
                )
            })?;
            let reloaded = self
                .load_account_value_fulfillment_context(&command)
                .await?;
            if let Some(reloaded_context) = reloaded {
                if reloaded_context.already_fulfilled() {
                    return Ok(FulfillAccountValueOrderOutcome::replayed(&reloaded_context));
                }
            }
            return Err(CommerceServiceError::conflict(
                "account value order could not be marked fulfilled; verify payment state and ownership scope",
            ));
        }

        insert_order_event_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                order_id: command.order_id.clone(),
                event_type: PAYMENT_SUCCEEDED_EVENT_TYPE,
                from_status: context.payment_status.clone(),
                to_status: "success",
                actor_type: "payment",
                actor_id: None,
                reason_code: None,
                reason_message: Some("account value payment confirmed".to_owned()),
                request_no: format!("payment-succeeded-{}", command.order_id),
                idempotency_key: format!("order-payment-succeeded:{}", command.order_id),
                now: now.clone(),
            },
        )
        .await?;

        insert_order_event_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                order_id: command.order_id.clone(),
                event_type: ORDER_FULFILLED_EVENT_TYPE,
                from_status: context.fulfillment_status.clone(),
                to_status: "fulfilled",
                actor_type: "system",
                actor_id: Some("account-value-fulfillment".to_owned()),
                reason_code: None,
                reason_message: Some("account value credited".to_owned()),
                request_no: format!("order-fulfilled-{}", command.order_id),
                idempotency_key: format!("order-fulfilled:{}", command.order_id),
                now: now.clone(),
            },
        )
        .await?;

        if context.subject == AccountValueOrderSubject::CouponRecharge {
            insert_order_event_postgres(
                &mut tx,
                &OrderLifecycleAuditInput {
                    tenant_id: command.tenant_id.clone(),
                    organization_id: command.organization_id.clone(),
                    order_id: command.order_id.clone(),
                    event_type: COUPON_SETTLED_EVENT_TYPE,
                    from_status: context.fulfillment_status.clone(),
                    to_status: "fulfilled",
                    actor_type: "system",
                    actor_id: Some("coupon-recharge-settlement".to_owned()),
                    reason_code: None,
                    reason_message: Some(
                        "coupon benefit redeemed and account value credited".to_owned(),
                    ),
                    request_no: format!("coupon-settled-{}", command.order_id),
                    idempotency_key: format!("coupon-settled:{}", command.order_id),
                    now: now.clone(),
                },
            )
            .await?;
        }

        tx.commit().await.map_err(|error| {
            store_error(
                "failed to commit account value fulfillment transaction",
                error,
            )
        })?;

        Ok(FulfillAccountValueOrderOutcome::fulfilled(context))
    }

    pub async fn rollback_points_recharge_fulfillment(
        &self,
        command: &FulfillPointsRechargeOrderCommand,
        context: &PointsRechargeFulfillmentContext,
    ) -> Result<(), CommerceServiceError> {
        let now = current_query_timestamp();
        let organization_id = normalize_organization_scope(command.organization_id.as_deref());
        sqlx::query(
            r#"
            UPDATE commerce_order
            SET status = $1,
                fulfillment_status = 'unfulfilled',
                updated_at = CAST($2 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($3 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND owner_user_id = CAST($5 AS TEXT)
              AND id = CAST($6 AS TEXT)
              AND subject = 'points_recharge'
              AND LOWER(COALESCE(fulfillment_status, '')) = 'fulfilled'
            "#,
        )
        .bind(&context.order_status)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&self.pool)
        .await
        .map_err(|error| store_error("failed to rollback points recharge fulfillment", error))?;
        Ok(())
    }

    pub async fn mark_points_recharge_payment_succeeded(
        &self,
        command: MarkPointsRechargePaymentSucceededCommand,
    ) -> Result<(), CommerceServiceError> {
        let mut tx = self.pool.begin().await.map_err(|error| {
            store_error(
                "failed to begin points recharge payment success transaction",
                error,
            )
        })?;

        sqlx::query(
            r#"
            UPDATE commerce_payment_intent
            SET status = $1, updated_at = CAST($2 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($3 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND owner_user_id = CAST($5 AS TEXT)
              AND order_id = CAST($6 AS TEXT)
              AND LOWER(COALESCE(status, '')) IN ('created', 'pending', 'processing')
            "#,
        )
        .bind(CommercePaymentStatus::Succeeded.as_str())
        .bind(&command.paid_at)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark recharge payment intent succeeded", error))?;

        sqlx::query(
            r#"
            UPDATE commerce_payment_attempt
            SET status = $1,
                paid_at = CAST($2 AS TIMESTAMPTZ),
                updated_at = CAST($2 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($3 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND owner_user_id = CAST($5 AS TEXT)
              AND order_id = CAST($6 AS TEXT)
              AND LOWER(COALESCE(status, '')) IN ('created', 'pending', 'processing')
            "#,
        )
        .bind(CommercePaymentStatus::Succeeded.as_str())
        .bind(&command.paid_at)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark recharge payment attempt succeeded", error))?;

        sqlx::query(
            r#"
            UPDATE commerce_order
            SET payment_status = 'success',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject = 'points_recharge'
            "#,
        )
        .bind(&command.paid_at)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark recharge order payment success", error))?;

        insert_order_event_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                order_id: command.order_id.clone(),
                event_type: PAYMENT_SUCCEEDED_EVENT_TYPE,
                from_status: "pending".to_owned(),
                to_status: "success",
                actor_type: "payment",
                actor_id: None,
                reason_code: None,
                reason_message: Some("points recharge payment confirmed".to_owned()),
                request_no: format!("payment-succeeded-{}", command.order_id),
                idempotency_key: format!("order-payment-succeeded:{}", command.order_id),
                now: command.paid_at.clone(),
            },
        )
        .await?;

        tx.commit().await.map_err(|error| {
            store_error(
                "failed to commit points recharge payment success transaction",
                error,
            )
        })?;
        Ok(())
    }

    async fn load_recharge_settings_model(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
    ) -> Result<RechargeSettingsModel, CommerceServiceError> {
        load_recharge_settings_from_pool(&self.pool, tenant_id, organization_id).await
    }
}

async fn load_recharge_settings_from_pool(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
) -> Result<RechargeSettingsModel, CommerceServiceError> {
    if !recharge_settings_projection_exists(pool).await? {
        return map_settings_row(None);
    }

    let row = if tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_RECHARGE_SETTINGS_PUBLIC,
        )))
        .bind(RECHARGE_RULE_NO)
        .fetch_optional(pool)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_RECHARGE_SETTINGS_SCOPED)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(RECHARGE_RULE_NO)
            .fetch_optional(pool)
            .await
            .map_err(|error| store_error("failed to load recharge settings", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            if recharge_settings_organization_configured_pool(pool, tenant_id, organization_id)
                .await?
            {
                return Err(CommerceServiceError::conflict(
                    "organization recharge settings are configured but not active",
                ));
            }
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_RECHARGE_SETTINGS_PUBLIC,
            )))
            .bind(RECHARGE_RULE_NO)
            .fetch_optional(pool)
            .await
        }
    }
    .map_err(|error| store_error("failed to load recharge settings", error))?;

    map_settings_row(row.as_ref())
}

async fn load_recharge_settings_for_transaction(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
) -> Result<RechargeSettingsModel, CommerceServiceError> {
    if !recharge_settings_projection_exists_for_transaction(tx).await? {
        return map_settings_row(None);
    }

    let row = if tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_RECHARGE_SETTINGS_PUBLIC,
        )))
        .bind(RECHARGE_RULE_NO)
        .fetch_optional(&mut **tx)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_RECHARGE_SETTINGS_SCOPED)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(RECHARGE_RULE_NO)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|error| store_error("failed to load recharge settings", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            if recharge_settings_organization_configured_tx(tx, tenant_id, organization_id)
                .await?
            {
                return Err(CommerceServiceError::conflict(
                    "organization recharge settings are configured but not active",
                ));
            }
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_RECHARGE_SETTINGS_PUBLIC,
            )))
            .bind(RECHARGE_RULE_NO)
            .fetch_optional(&mut **tx)
            .await
        }
    }
    .map_err(|error| store_error("failed to load recharge settings", error))?;
    map_settings_row(row.as_ref())
}

async fn recharge_settings_organization_configured_pool(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM commerce_exchange_rule
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND LOWER(source_asset_type) = 'cash'
              AND LOWER(target_asset_type) = 'points'
        )
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .fetch_one(pool)
    .await
    .map_err(|error| store_error("failed to inspect organization recharge settings", error))
}

async fn recharge_settings_organization_configured_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM commerce_exchange_rule
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND LOWER(source_asset_type) = 'cash'
              AND LOWER(target_asset_type) = 'points'
        )
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to inspect organization recharge settings", error))
}

async fn recharge_package_organization_configured_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM commerce_recharge_package
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
        )
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to inspect organization recharge package catalog", error))
}

async fn recharge_method_organization_configured_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
    method_key: &str,
) -> Result<bool, CommerceServiceError> {
    let organization_id = concrete_organization_scope(organization_id);
    sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM commerce_payment_method
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id IN (CAST($2 AS TEXT), '0')
              AND LOWER(method_key) = LOWER(CAST($3 AS TEXT))
              AND deleted_at IS NULL
        )
        "#,
    )
    .bind(tenant_id)
    .bind(organization_id)
    .bind(method_key)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to inspect organization recharge method configuration", error))
}

async fn recharge_settings_projection_exists(pool: &PgPool) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar::<_, bool>("SELECT to_regclass($1) IS NOT NULL")
        .bind(RECHARGE_SETTINGS_PROJECTION)
        .fetch_one(pool)
        .await
        .map_err(|error| store_error("failed to inspect recharge settings projection", error))
}

async fn recharge_settings_projection_exists_for_transaction(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar::<_, bool>("SELECT to_regclass($1) IS NOT NULL")
        .bind(RECHARGE_SETTINGS_PROJECTION)
        .fetch_one(&mut **tx)
        .await
        .map_err(|error| store_error("failed to inspect recharge settings projection", error))
}

fn map_settings_row(
    row: Option<&sqlx::postgres::PgRow>,
) -> Result<RechargeSettingsModel, CommerceServiceError> {
    let base_points_per_cny = row
        .map(|row| string_cell(row, "rate"))
        .filter(|value| !value.trim().is_empty())
        .map(|value| normalize_decimal_string(&value))
        .unwrap_or_else(|| DEFAULT_BASE_POINTS_PER_CNY.to_string());
    let mut currency_to_cny_rates = row
        .and_then(|row| jsonb_string_map_cell(row, "currency_rates"))
        .filter(|rates| !rates.is_empty())
        .unwrap_or_else(default_currency_to_cny_rates);
    currency_to_cny_rates
        .entry(DEFAULT_BASE_CURRENCY_CODE.to_string())
        .or_insert_with(|| "1".to_string());
    let base_currency_code = row
        .and_then(|row| optional_string_cell(row, "base_currency_code"))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BASE_CURRENCY_CODE.to_string())
        .trim()
        .to_ascii_uppercase();

    Ok(RechargeSettingsModel {
        base_currency_code,
        base_points_per_cny,
        currency_to_cny_rates,
    })
}

fn default_currency_to_cny_rates() -> BTreeMap<String, String> {
    BTreeMap::from([
        (DEFAULT_BASE_CURRENCY_CODE.to_string(), "1".to_string()),
        ("USD".to_string(), DEFAULT_USD_TO_CNY_RATE.to_string()),
    ])
}

fn build_recharge_preview_examples(
    settings: &RechargeSettingsModel,
) -> Result<BTreeMap<String, BTreeMap<String, RechargeGrantPreview>>, CommerceServiceError> {
    let mut preview_examples = BTreeMap::new();
    for currency_code in settings.currency_to_cny_rates.keys() {
        let mut examples = BTreeMap::new();
        for amount in ["5", "10", "20", "30", "50", "100", "200", "500", "1000"] {
            let grant_amount = compute_grant_amount(amount, currency_code, 0, settings)?;
            examples.insert(amount.to_string(), RechargeGrantPreview { grant_amount });
        }
        preview_examples.insert(currency_code.clone(), examples);
    }
    Ok(preview_examples)
}

fn map_package_row(
    row: &sqlx::postgres::PgRow,
    settings: &RechargeSettingsModel,
) -> Result<RechargePackageItem, CommerceServiceError> {
    let price_amount = commerce_money_cell(row, "price_amount", "recharge package price amount")?;
    let currency_code = string_cell(row, "currency_code")
        .trim()
        .to_ascii_uppercase();
    let bonus_points = required_non_negative_integer_cell(row, "bonus_points")?;
    let grant_amount = compute_grant_amount(
        &minor_units_to_major_decimal(price_amount.as_str())?,
        &currency_code,
        bonus_points,
        settings,
    )?;
    RechargePackageItem::new(
        &string_cell(row, "id"),
        price_amount,
        &currency_code,
        bonus_points,
        grant_amount,
        grant_amount,
    )
}

async fn load_recharge_method(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
) -> Result<RechargeMethod, CommerceServiceError> {
    let requested_method = normalize_method_key(&command.method);
    let row = sqlx::query(sqlx::AssertSqlSafe(catalog_sql(LOAD_RECHARGE_METHOD)))
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&requested_method)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|error| store_error("failed to load recharge method", error))?;
    if row.is_none()
        && recharge_method_organization_configured_tx(
            tx,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &requested_method,
        )
        .await?
    {
        return Err(CommerceServiceError::conflict(
            "organization recharge payment method is configured but not active",
        ));
    }
    let method_key = row
        .as_ref()
        .map(|row| normalize_method_key(&string_cell(row, "method_key")))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| requested_method.clone());
    let provider_code = row
        .as_ref()
        .map(|row| normalize_method_key(&string_cell(row, "provider_code")))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| requested_method.clone());
    let payment_product = recharge_payment_product(&method_key)?.to_string();
    Ok(RechargeMethod {
        method_key,
        provider_code,
        payment_product,
    })
}

/// Reads the catalog package a priced top-up refers to.
///
/// Kept separate from [`load_recharge_pack`] because pricing runs before an
/// order exists: it must not require an order command or the amount-match
/// fallback, and a missing package is a pricing failure, not a discount.
async fn load_recharge_package_for_pricing(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
    package_id: &str,
) -> Result<RechargePack, CommerceServiceError> {
    let requested_at = current_query_timestamp();
    let row = if tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_RECHARGE_PACK_BY_ID_PUBLIC,
        )))
        .bind(package_id)
        .bind(&requested_at)
        .fetch_optional(&mut **tx)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_RECHARGE_PACK_BY_ID)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(package_id)
            .bind(&requested_at)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|error| store_error("failed to load recharge package by id", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            if recharge_package_organization_configured_tx(tx, tenant_id, organization_id).await? {
                return Err(CommerceServiceError::conflict(
                    "organization recharge package catalog is configured but no active package matched",
                ));
            }
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_RECHARGE_PACK_BY_ID_PUBLIC,
            )))
            .bind(package_id)
            .bind(&requested_at)
            .fetch_optional(&mut **tx)
            .await
        }
    }
    .map_err(|error| store_error("failed to load recharge package by id", error))?;
    let Some(row) = row else {
        return Err(CommerceServiceError::conflict(
            "recharge package is unavailable",
        ));
    };
    map_recharge_pack_row(&row)
}

async fn load_recharge_pack(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
) -> Result<Option<RechargePack>, CommerceServiceError> {
    if let Some(package_id) = command.package_id.as_deref() {
        let row = if command.tenant_id.trim().is_empty() {
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_RECHARGE_PACK_BY_ID_PUBLIC,
            )))
            .bind(package_id)
            .bind(&command.requested_at)
            .fetch_optional(&mut **tx)
            .await
        } else {
            let scoped_row = sqlx::query(LOAD_RECHARGE_PACK_BY_ID)
                .bind(&command.tenant_id)
                .bind(concrete_organization_scope(
                    command.organization_id.as_deref(),
                ))
                .bind(package_id)
                .bind(&command.requested_at)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|error| store_error("failed to load recharge package by id", error))?;
            if scoped_row.is_some() {
                Ok(scoped_row)
            } else {
                if recharge_package_organization_configured_tx(
                    tx,
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                )
                .await?
                {
                    return Err(CommerceServiceError::conflict(
                        "organization recharge package catalog is configured but no active package matched",
                    ));
                }
                sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                    LOAD_RECHARGE_PACK_BY_ID_PUBLIC,
                )))
                .bind(package_id)
                .bind(&command.requested_at)
                .fetch_optional(&mut **tx)
                .await
            }
        }
        .map_err(|error| store_error("failed to load recharge package by id", error))?;
        let Some(row) = row else {
            return Err(CommerceServiceError::conflict(
                "recharge package is unavailable",
            ));
        };
        let pack = map_recharge_pack_row(&row)?;
        ensure_command_matches_package(command, &pack)?;
        return Ok(Some(pack));
    }

    let amount_match = decimal_sql_match_keys(command.amount.as_str());
    let row = if command.tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_RECHARGE_PACK_FOR_AMOUNT_PUBLIC,
        )))
        .bind(&command.currency_code)
        .bind(command.amount.as_str())
        .bind(&amount_match.compact)
        .bind(&amount_match.one_decimal)
        .bind(&amount_match.two_decimal)
        .bind(&command.requested_at)
        .fetch_optional(&mut **tx)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_RECHARGE_PACK_FOR_AMOUNT)
            .bind(&command.tenant_id)
            .bind(concrete_organization_scope(
                command.organization_id.as_deref(),
            ))
            .bind(&command.currency_code)
            .bind(command.amount.as_str())
            .bind(&amount_match.compact)
            .bind(&amount_match.one_decimal)
            .bind(&amount_match.two_decimal)
            .bind(&command.requested_at)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|error| store_error("failed to load recharge package", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            if recharge_package_organization_configured_tx(
                tx,
                &command.tenant_id,
                command.organization_id.as_deref(),
            )
            .await?
            {
                return Err(CommerceServiceError::conflict(
                    "organization recharge package catalog is configured but no active package matched",
                ));
            }
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_RECHARGE_PACK_FOR_AMOUNT_PUBLIC,
            )))
            .bind(&command.currency_code)
            .bind(command.amount.as_str())
            .bind(&amount_match.compact)
            .bind(&amount_match.one_decimal)
            .bind(&amount_match.two_decimal)
            .bind(&command.requested_at)
            .fetch_optional(&mut **tx)
            .await
        }
    }
    .map_err(|error| store_error("failed to load recharge package", error))?;

    row.as_ref().map(map_recharge_pack_row).transpose()
}

fn map_recharge_pack_row(
    row: &sqlx::postgres::PgRow,
) -> Result<RechargePack, CommerceServiceError> {
    Ok(RechargePack {
        id: string_cell(row, "package_id"),
        name: string_cell(row, "name"),
        price_amount: commerce_money_cell(row, "price_amount", "recharge package price amount")?,
        currency_code: string_cell(row, "currency_code")
            .trim()
            .to_ascii_uppercase(),
        bonus_points: required_non_negative_integer_cell(row, "bonus_points")?,
        sku_id: string_cell(row, "sku_id"),
    })
}

fn ensure_command_matches_package(
    command: &CreatePointsRechargeOrderCommand,
    pack: &RechargePack,
) -> Result<(), CommerceServiceError> {
    if pack.currency_code != command.currency_code {
        return Err(CommerceServiceError::validation(
            "recharge currency code does not match package currency",
        ));
    }
    if pack.price_amount != command.amount {
        return Err(CommerceServiceError::validation(
            "recharge amount does not match package amount",
        ));
    }
    Ok(())
}

async fn load_recharge_product_sku(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
    pack: Option<&RechargePack>,
) -> Result<RechargeProductSku, CommerceServiceError> {
    if let Some(pack) = pack {
        if pack.sku_id.trim().is_empty() {
            return Err(CommerceServiceError::conflict(
                "recharge package sku reference is unavailable",
            ));
        }
        return Ok(RechargeProductSku {
            sku_id: pack.sku_id.clone(),
            product_name: pack.name.clone(),
        });
    }

    let amount_match = decimal_sql_match_keys(command.amount.as_str());
    let catalog_row = if command.tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_RECHARGE_PRODUCT_SKU_FOR_AMOUNT_PUBLIC,
        )))
        .bind(&command.currency_code)
        .bind(command.amount.as_str())
        .bind(&amount_match.compact)
        .bind(&amount_match.one_decimal)
        .bind(&amount_match.two_decimal)
        .fetch_optional(&mut **tx)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_RECHARGE_PRODUCT_SKU_FOR_AMOUNT)
            .bind(&command.tenant_id)
            .bind(command.organization_id.as_deref())
            .bind(&command.currency_code)
            .bind(command.amount.as_str())
            .bind(&amount_match.compact)
            .bind(&amount_match.one_decimal)
            .bind(&amount_match.two_decimal)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|error| store_error("failed to load recharge product sku", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_RECHARGE_PRODUCT_SKU_FOR_AMOUNT_PUBLIC,
            )))
            .bind(&command.currency_code)
            .bind(command.amount.as_str())
            .bind(&amount_match.compact)
            .bind(&amount_match.one_decimal)
            .bind(&amount_match.two_decimal)
            .fetch_optional(&mut **tx)
            .await
        }
    };

    match catalog_row {
        Ok(Some(row)) => Ok(RechargeProductSku {
            sku_id: string_cell(&row, "sku_id"),
            product_name: string_cell(&row, "product_name"),
        }),
        // A free-amount top-up is an account-value purchase, not a sale of a
        // catalog SKU: an empty catalog must not block the purchase.
        Ok(None) => free_amount_recharge_sku(),
        // A deployment without the catalog capability has no SKU table at all,
        // which is the same "no catalog reference" case for a top-up.
        Err(error) if is_undefined_table(&error) => free_amount_recharge_sku(),
        Err(error) => Err(store_error("failed to load recharge product sku", error)),
    }
}

/// Stable order-item reference for a free-amount points top-up.
const FREE_AMOUNT_RECHARGE_SKU_ID: &str = "points-recharge-custom";
const FREE_AMOUNT_RECHARGE_PRODUCT_NAME: &str = "Points recharge";

fn free_amount_recharge_sku() -> Result<RechargeProductSku, CommerceServiceError> {
    Ok(RechargeProductSku {
        sku_id: FREE_AMOUNT_RECHARGE_SKU_ID.to_string(),
        product_name: FREE_AMOUNT_RECHARGE_PRODUCT_NAME.to_string(),
    })
}

/// Whether a failed statement only proves the catalog tables are absent.
fn is_undefined_table(error: &sqlx::Error) -> bool {
    matches!(
        error,
        sqlx::Error::Database(database) if database.code().is_some_and(|code| code == "42P01")
    )
}

async fn load_reusable_recharge_checkout_status(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
    pack: Option<&RechargePack>,
    credited_points: i64,
    cashier_base_url: Option<&str>,
) -> Result<Option<CheckoutStatusSnapshot>, CommerceServiceError> {
    let amount_match = decimal_sql_match_keys(command.amount.as_str());
    let row = sqlx::query(LOAD_REUSABLE_RECHARGE_CHECKOUT)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(command.amount.as_str())
        .bind(&amount_match.compact)
        .bind(&amount_match.one_decimal)
        .bind(&command.currency_code)
        .bind(credited_points)
        .bind(pack.map(|item| item.id.as_str()))
        .bind(&command.requested_at)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|error| store_error("failed to load reusable recharge checkout", error))?;

    row.as_ref()
        .map(|row| map_checkout_status(row, cashier_base_url))
        .transpose()
}

async fn expire_stale_recharge_orders(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
) -> Result<(), CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    sqlx::query(
        r#"
        UPDATE commerce_order
        SET status = 'expired', updated_at = CAST($4 AS TIMESTAMPTZ)
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($2 AS TEXT)
          AND owner_user_id = CAST($3 AS TEXT)
          AND subject = 'points_recharge'
          AND LOWER(COALESCE(NULLIF(status, ''), 'pending_payment')) IN ('draft', 'pending', 'pending_payment')
          AND expired_at <= $4::timestamptz
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&organization_id)
    .bind(&command.owner_user_id)
    .bind(&command.requested_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to expire stale recharge orders", error))?;
    Ok(())
}

async fn insert_order(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
    request_fingerprint: &str,
) -> Result<(), CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, payment_status, fulfillment_status, refund_status, subject, currency_code, request_no, idempotency_key, request_fingerprint, created_at, paid_at, cancelled_at, expired_at, updated_at)
        VALUES
            ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT), $5, 'pending_payment', 'pending', 'unfulfilled', 'none', 'points_recharge', $6, $7, $8, $9,
             CAST($10 AS TIMESTAMPTZ), NULL, NULL, CAST($11 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ))
        "#,
    )
    .bind(&command.order_id)
    .bind(&command.tenant_id)
    .bind(&organization_id)
    .bind(&command.owner_user_id)
    .bind(&command.order_no)
    .bind(&command.currency_code)
    .bind(&command.order_no)
    .bind(&command.idempotency_key)
    .bind(request_fingerprint)
    .bind(&command.requested_at)
    .bind(&command.expire_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert recharge order", error))?;
    Ok(())
}

async fn insert_order_item(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
    product: &RechargeProductSku,
    product_name: &str,
    credited_points: i64,
) -> Result<(), CommerceServiceError> {
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, order_id, sku_id, sku_snapshot_json, title, quantity, unit_price_amount, total_amount, fulfillment_status, refund_status, created_at, organization_id)
        VALUES
            ($1, CAST($2 AS TEXT), $3, $4, $5, $6, 1, CAST($7 AS NUMERIC), CAST($7 AS NUMERIC), 'unfulfilled', 'none', CAST($8 AS TIMESTAMPTZ), CAST($9 AS TEXT))
        "#,
    )
    .bind(&command.order_item_id)
    .bind(&command.tenant_id)
    .bind(&command.order_id)
    .bind(&product.sku_id)
    .bind(recharge_order_item_snapshot_json(
        product,
        product_name,
        credited_points,
        command,
    ))
    .bind(product_name)
    .bind(command.amount.as_str())
    .bind(&command.requested_at)
    .bind(normalize_organization_scope(command.organization_id.as_deref()))
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert recharge order item", error))?;
    Ok(())
}

async fn insert_order_amount_breakdown(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreatePointsRechargeOrderCommand,
) -> Result<(), CommerceServiceError> {
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, order_id, original_amount, discount_amount, payable_amount, currency_code, created_at, organization_id)
        VALUES
            ($1, CAST($2 AS TEXT), $3, CAST($4 AS NUMERIC), 0, CAST($4 AS NUMERIC), $5, $6::timestamptz, CAST($7 AS TEXT))
        "#,
    )
    .bind(format!("{}-amount", command.order_id))
    .bind(&command.tenant_id)
    .bind(&command.order_id)
    .bind(command.amount.as_str())
    .bind(&command.currency_code)
    .bind(&command.requested_at)
    .bind(normalize_organization_scope(command.organization_id.as_deref()))
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert recharge order amount breakdown", error))?;
    Ok(())
}

fn recharge_order_item_snapshot_json(
    product: &RechargeProductSku,
    product_name: &str,
    credited_points: i64,
    command: &CreatePointsRechargeOrderCommand,
) -> String {
    serde_json::json!({
        "skuId": product.sku_id,
        "productName": product_name,
        "points": credited_points,
        "packageId": command.package_id,
        "clientRequestNo": command.client_request_no,
        "source": command.source,
    })
    .to_string()
}

fn recharge_outcome_from_checkout_status(
    status: CheckoutStatusSnapshot,
) -> CreatePointsRechargeOrderOutcome {
    CreatePointsRechargeOrderOutcome {
        success: true,
        order_id: status.order_id,
        order_no: status.order_no,
        out_trade_no: status.out_trade_no,
        amount: status.amount,
        currency_code: status.currency_code,
        points: status.points,
        provider_code: status.provider_code,
        payment_method: status.payment_method,
        payment_product: status.payment_product,
        expires_at: status.expires_at,
        status: status.status,
        next_action: status.next_action,
        cashier_url: status.cashier_url,
        qr_code_payload: status.qr_code_payload,
        request_payment_payload: status.request_payment_payload,
    }
}

fn map_checkout_status(
    row: &sqlx::postgres::PgRow,
    cashier_base_url: Option<&str>,
) -> Result<CheckoutStatusSnapshot, CommerceServiceError> {
    let order_status_value = required_status_cell(row, "order_status", "order")?;
    let order_status = order_status_label(&order_status_value)?.to_owned();
    let payment_status_value = related_status_cell(row, "payment_id", "payment_status", "payment")?;
    let payment_status = payment_status_label(&payment_status_value)?.to_owned();
    let payment_attempt_status_value = related_status_cell(
        row,
        "payment_attempt_id",
        "payment_attempt_status",
        "payment attempt",
    )?;
    let payment_attempt_status = payment_status_label(&payment_attempt_status_value)?.to_owned();
    let recharge_status =
        checkout_effective_recharge_status(&order_status, &payment_status, &payment_attempt_status);
    let status = checkout_status_label(
        &order_status,
        &payment_status,
        &payment_attempt_status,
        &recharge_status,
    );
    let out_trade_no = string_cell(row, "out_trade_no");

    let payment_method = normalize_method_key(&string_cell(row, "payment_method"));
    let payment_attempt_id = string_cell(row, "payment_attempt_id");
    let payment_product = if payment_attempt_id.trim().is_empty() {
        "mobile_cashier_h5".to_string()
    } else {
        recharge_payment_product(&payment_method)?.to_string()
    };

    Ok(CheckoutStatusSnapshot {
        order_id: string_cell(row, "order_id"),
        order_no: string_cell(row, "order_no"),
        out_trade_no: out_trade_no.clone(),
        amount: commerce_money_cell(row, "amount", "checkout amount")?,
        currency_code: string_cell(row, "currency_code")
            .trim()
            .to_ascii_uppercase(),
        points: checkout_points(&string_cell(row, "points_value"))?,
        provider_code: string_cell(row, "provider_code"),
        payment_method: payment_method.clone(),
        payment_product,
        order_status,
        payment_status: checkout_effective_payment_status(&payment_status, &payment_attempt_status),
        recharge_status,
        status: status.to_string(),
        created_at: string_cell(row, "created_at"),
        expires_at: string_cell(row, "expires_at"),
        paid_at: string_cell(row, "paid_at"),
        next_action: checkout_next_action(status).to_string(),
        cashier_url: recharge_cashier_url(
            &string_cell(row, "order_id"),
            &out_trade_no,
            cashier_base_url,
        ),
        qr_code_payload: recharge_cashier_url(
            &string_cell(row, "order_id"),
            &out_trade_no,
            cashier_base_url,
        ),
        request_payment_payload: None,
    })
}

/// Grant to report on a checkout snapshot whose projection has no granted
/// amount yet.
///
/// The attempt callback payload is authoritative when it carries one (the
/// points path writes it there). Account-value orders carry their grant on the
/// order item snapshot instead, so `0` is replaced by the order's grant. A
/// non-integer grant stays `None` rather than surfacing a truncated amount.
fn checkout_grant_override(current_points: i64, grant: &CommerceMoney) -> Option<i64> {
    if current_points > 0 {
        return None;
    }
    grant.as_str().trim().parse::<i64>().ok()
}

fn checkout_status_label(
    order_status: &str,
    payment_status: &str,
    payment_attempt_status: &str,
    recharge_status: &str,
) -> &'static str {
    if order_status == "refunded" {
        "refunded"
    } else if order_status == "refunding" {
        "refunding"
    } else if recharge_status == "success"
        || payment_attempt_status == "success"
        || payment_status == "success"
        || order_status == "success"
    {
        "success"
    } else if payment_attempt_status == "failed"
        || payment_status == "failed"
        || recharge_status == "failed"
    {
        "failed"
    } else if payment_attempt_status == "expired"
        || payment_status == "expired"
        || order_status == "expired"
    {
        "expired"
    } else {
        "pending"
    }
}

fn checkout_effective_recharge_status(
    order_status: &str,
    payment_status: &str,
    payment_attempt_status: &str,
) -> String {
    if payment_attempt_status == "success"
        || payment_status == "success"
        || order_status == "success"
    {
        "success".to_string()
    } else if payment_attempt_status == "failed"
        || payment_status == "failed"
        || order_status == "failed"
    {
        "failed".to_string()
    } else if payment_attempt_status == "expired"
        || payment_status == "expired"
        || order_status == "expired"
    {
        "expired".to_string()
    } else {
        "pending".to_string()
    }
}

fn checkout_effective_payment_status(payment_status: &str, payment_attempt_status: &str) -> String {
    if payment_attempt_status == "success" {
        "success".to_string()
    } else if payment_attempt_status == "failed" {
        "failed".to_string()
    } else if payment_attempt_status == "expired" {
        "expired".to_string()
    } else if payment_status == "success" {
        "success".to_string()
    } else {
        payment_status.to_string()
    }
}

fn checkout_next_action(status: &str) -> &'static str {
    match status {
        "success" => "completed",
        "failed" | "expired" | "refunding" => "pending",
        "refunded" => "completed",
        _ => "scan_qr",
    }
}

fn recharge_cashier_url(
    order_id: &str,
    out_trade_no: &str,
    cashier_base_url: Option<&str>,
) -> String {
    build_commerce_cashier_url_with_base(
        commerce_cashier_scene(Some("points_recharge")),
        order_id,
        out_trade_no,
        cashier_base_url,
    )
}

fn order_status_label(value: &str) -> Result<&'static str, CommerceServiceError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "draft" | "pending_payment" | "pending" => Ok("pending"),
        "paid" | "fulfilled" | "completed" => Ok("success"),
        "cancelled" | "canceled" => Ok("failed"),
        "expired" => Ok("expired"),
        "refunding" => Ok("refunding"),
        "refunded" => Ok("refunded"),
        status => Err(CommerceServiceError::storage(format!(
            "unsupported checkout order status: {status}"
        ))),
    }
}

fn payment_status_label(value: &str) -> Result<&'static str, CommerceServiceError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" => Ok("pending"),
        status if status == CommercePaymentStatus::Pending.as_str() => Ok("pending"),
        status if status == CommercePaymentStatus::Succeeded.as_str() => Ok("success"),
        status if status == CommercePaymentStatus::Failed.as_str() => Ok("failed"),
        status if status == CommercePaymentStatus::Canceled.as_str() => Ok("expired"),
        status => Err(CommerceServiceError::storage(format!(
            "unsupported checkout payment status: {status}"
        ))),
    }
}

fn checkout_points(value: &str) -> Result<i64, CommerceServiceError> {
    let points = value
        .trim()
        .parse::<i64>()
        .map_err(|_| CommerceServiceError::storage(format!("invalid checkout points: {value}")))?;
    if points < 0 {
        return Err(CommerceServiceError::storage(format!(
            "invalid checkout points: {value}"
        )));
    }
    Ok(points)
}

fn compute_grant_amount(
    amount: &str,
    currency_code: &str,
    bonus_points: i64,
    settings: &RechargeSettingsModel,
) -> Result<i64, CommerceServiceError> {
    let amount_scaled = decimal_to_scaled_i128(amount, 2)?;
    if amount_scaled <= 0 {
        return Err(CommerceServiceError::validation(
            "recharge amount must be greater than zero",
        ));
    }
    let base_points_scaled = decimal_to_scaled_i128(&settings.base_points_per_cny, 6)?;
    let normalized_currency = currency_code.trim().to_ascii_uppercase();
    let currency_rate = settings
        .currency_to_cny_rates
        .get(&normalized_currency)
        .cloned()
        .ok_or_else(|| {
            CommerceServiceError::validation(format!(
                "recharge currency {normalized_currency} has no configured exchange rate"
            ))
        })?;
    let currency_rate_scaled = decimal_to_scaled_i128(&currency_rate, 6)?;
    let numerator = amount_scaled
        .checked_mul(currency_rate_scaled)
        .and_then(|value| value.checked_mul(base_points_scaled))
        .ok_or_else(|| CommerceServiceError::storage("recharge credited points overflow"))?;
    // Awarded points are carried as micro-points on the order (1 point = 1e6
    // micro). amount(*1e2) * (rate*base)(*1e12) carries 1e14 scale; dividing by
    // 1e8 yields amount*rate*base*1e6 micro so a credited balance stays exact to
    // the micro scale and matches the billing-side token_points_for_charge.
    let denominator = 100_i128 * 1_000_000_i128;
    let rounded = round_divide_i128(numerator, denominator);
    let bonus_micro = bonus_points
        .checked_mul(1_000_000)
        .ok_or_else(|| CommerceServiceError::storage("recharge bonus points overflow"))?;
    let credited_points = rounded
        .checked_add(i128::from(bonus_micro))
        .ok_or_else(|| CommerceServiceError::storage("recharge credited points overflow"))?;
    i64::try_from(credited_points)
        .map_err(|_| CommerceServiceError::storage("recharge credited points overflow"))
}

fn round_divide_i128(numerator: i128, denominator: i128) -> i128 {
    if denominator == 0 {
        return 0;
    }
    if numerator >= 0 {
        (numerator + denominator / 2) / denominator
    } else {
        (numerator - denominator / 2) / denominator
    }
}

fn decimal_to_scaled_i128(value: &str, scale: usize) -> Result<i128, CommerceServiceError> {
    let normalized = value.trim();
    if normalized.is_empty() {
        return Err(CommerceServiceError::storage(
            "decimal value must not be empty",
        ));
    }
    let mut parts = normalized.split('.');
    let whole = parts
        .next()
        .unwrap_or_default()
        .parse::<i128>()
        .map_err(|_| CommerceServiceError::storage(format!("invalid decimal value: {value}")))?;
    let fraction = parts.next().unwrap_or_default();
    if parts.next().is_some() || fraction.len() > scale {
        return Err(CommerceServiceError::storage(format!(
            "invalid decimal value: {value}"
        )));
    }
    let mut padded = fraction.to_string();
    while padded.len() < scale {
        padded.push('0');
    }
    let fraction_scaled = if padded.is_empty() {
        0
    } else {
        padded
            .parse::<i128>()
            .map_err(|_| CommerceServiceError::storage(format!("invalid decimal value: {value}")))?
    };
    whole
        .checked_mul(10_i128.pow(scale as u32))
        .and_then(|scaled| scaled.checked_add(fraction_scaled))
        .ok_or_else(|| CommerceServiceError::storage(format!("invalid decimal value: {value}")))
}

fn normalize_decimal_string(value: &str) -> String {
    let trimmed = value.trim();
    if !trimmed.contains('.') {
        return trimmed.to_string();
    }
    let normalized = trimmed.trim_end_matches('0').trim_end_matches('.');
    if normalized.is_empty() {
        "0".to_string()
    } else {
        normalized.to_string()
    }
}

fn money_cents(amount: &str) -> Result<i64, CommerceServiceError> {
    let value = amount.trim();
    let mut parts = value.split('.');
    let whole = parts
        .next()
        .unwrap_or_default()
        .parse::<i64>()
        .map_err(|_| {
            CommerceServiceError::storage(format!("invalid commerce money amount: {value}"))
        })?;
    let fraction = parts.next().unwrap_or_default();
    if parts.next().is_some() || fraction.len() > 2 {
        return Err(CommerceServiceError::storage(format!(
            "invalid commerce money amount: {value}"
        )));
    }
    let mut padded = fraction.to_string();
    while padded.len() < 2 {
        padded.push('0');
    }
    let cents = if padded.is_empty() {
        0
    } else {
        padded.parse::<i64>().map_err(|_| {
            CommerceServiceError::storage(format!("invalid commerce money amount: {value}"))
        })?
    };
    whole
        .checked_mul(100)
        .and_then(|amount| amount.checked_add(cents))
        .ok_or_else(|| {
            CommerceServiceError::storage(format!("invalid commerce money amount: {value}"))
        })
}

fn commerce_money_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
    field_name: &str,
) -> Result<CommerceMoney, CommerceServiceError> {
    let value = string_cell(row, column);
    let normalized = normalize_money_minor_units(&value)
        .map_err(|_| CommerceServiceError::storage(format!("invalid {field_name}: {value}")))?;
    CommerceMoney::new(&normalized)
        .map_err(|message| CommerceServiceError::storage(format!("{message}: {value}")))
}

fn normalize_money_minor_units(amount: &str) -> Result<String, CommerceServiceError> {
    let value = amount.trim();
    if value.contains('.') {
        return money_cents(value).map(|cents| cents.to_string());
    }
    let parsed = value.parse::<i64>().map_err(|_| {
        CommerceServiceError::storage(format!("invalid commerce money amount: {value}"))
    })?;
    if parsed < 0 {
        return Err(CommerceServiceError::storage(format!(
            "invalid commerce money amount: {value}"
        )));
    }
    Ok(parsed.to_string())
}

fn minor_units_to_major_decimal(value: &str) -> Result<String, CommerceServiceError> {
    let cents = value.trim().parse::<i64>().map_err(|_| {
        CommerceServiceError::storage(format!("invalid commerce money minor amount: {value}"))
    })?;
    Ok(format_money_minor(cents))
}

fn format_money_minor(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

fn optional_string_cell(row: &sqlx::postgres::PgRow, column: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(column).ok().flatten()
}

/// Reads a JSON object column (e.g. `jsonb_object_agg`) as a string map.
fn jsonb_string_map_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
) -> Option<BTreeMap<String, String>> {
    let value = row.try_get::<serde_json::Value, _>(column).ok()?;
    let object = value.as_object()?;
    Some(
        object
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_owned()))
            .collect(),
    )
}

fn string_cell(row: &sqlx::postgres::PgRow, column: &str) -> String {
    optional_string_cell(row, column).unwrap_or_default()
}

fn required_status_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
    source: &str,
) -> Result<String, CommerceServiceError> {
    optional_string_cell(row, column)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| missing_checkout_status_error(source))
}

fn related_status_cell(
    row: &sqlx::postgres::PgRow,
    relation_column: &str,
    status_column: &str,
    source: &str,
) -> Result<String, CommerceServiceError> {
    if optional_string_cell(row, relation_column)
        .map(|value| value.trim().is_empty())
        .unwrap_or(true)
    {
        return Ok(String::new());
    }
    required_status_cell(row, status_column, source)
}

fn missing_checkout_status_error(source: &str) -> CommerceServiceError {
    match source {
        "order" => CommerceServiceError::storage("missing checkout order status from database row"),
        "payment" => {
            CommerceServiceError::storage("missing checkout payment status from database row")
        }
        value => CommerceServiceError::storage(format!(
            "missing checkout {value} status from database row"
        )),
    }
}

fn required_non_negative_integer_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
) -> Result<i64, CommerceServiceError> {
    let value = row
        .try_get::<Option<i64>, _>(column)
        .ok()
        .flatten()
        .or_else(|| {
            row.try_get::<Option<i32>, _>(column)
                .ok()
                .flatten()
                .map(i64::from)
        })
        .or_else(|| {
            optional_string_cell(row, column).and_then(|value| value.trim().parse::<i64>().ok())
        })
        .ok_or_else(|| CommerceServiceError::storage(format!("invalid integer column {column}")))?;
    if value < 0 {
        return Err(CommerceServiceError::storage(format!(
            "integer column {column} must not be negative"
        )));
    }
    Ok(value)
}

struct DecimalSqlMatchKeys {
    compact: String,
    one_decimal: String,
    two_decimal: String,
}

fn decimal_sql_match_keys(amount: &str) -> DecimalSqlMatchKeys {
    let amount = if amount.contains('.') {
        amount.to_string()
    } else {
        minor_units_to_major_decimal(amount).unwrap_or_else(|_| amount.to_string())
    };
    let compact = amount
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string();
    let one_decimal = match amount.split_once('.') {
        Some((whole, fraction)) if fraction.len() == 2 && fraction.ends_with('0') => {
            format!("{}.{}", whole, &fraction[..1])
        }
        _ => amount.to_string(),
    };
    let two_decimal = match amount.split_once('.') {
        Some((whole, fraction)) if fraction.len() == 1 => format!("{whole}.{fraction}0"),
        Some((_whole, fraction)) if fraction.len() == 2 => amount.clone(),
        _ => format!("{amount}.00"),
    };
    DecimalSqlMatchKeys {
        compact,
        one_decimal,
        two_decimal,
    }
}

fn normalize_method_key(method: &str) -> String {
    match method.trim().to_ascii_lowercase().as_str() {
        "wechat" => "wechat_pay".to_string(),
        other => other.to_string(),
    }
}

fn recharge_payment_product(method: &str) -> Result<&'static str, CommerceServiceError> {
    match method.trim().to_ascii_lowercase().as_str() {
        "wechat_pay" => Ok("wechat_native"),
        "alipay" => Ok("alipay_native"),
        "paypal" => Ok("paypal_checkout"),
        "card" => Ok("card"),
        "apple_pay" => Ok("apple_pay"),
        "google_pay" => Ok("google_pay"),
        "wallet_balance" => Ok("wallet_balance"),
        _ => Err(CommerceServiceError::conflict(
            "recharge payment method is unavailable",
        )),
    }
}

fn current_query_timestamp() -> String {
    crate::store_clock::now_canonical()
}

fn map_points_recharge_fulfillment_context(
    row: &sqlx::postgres::PgRow,
) -> Result<PointsRechargeFulfillmentContext, CommerceServiceError> {
    let points = string_cell(row, "points_value")
        .parse::<i64>()
        .map_err(|error| CommerceServiceError::storage(format!("invalid points value: {error}")))?;
    Ok(PointsRechargeFulfillmentContext {
        order_id: string_cell(row, "order_id"),
        order_no: string_cell(row, "order_no"),
        order_status: string_cell(row, "order_status"),
        fulfillment_status: string_cell(row, "fulfillment_status"),
        payment_status: string_cell(row, "payment_status"),
        payment_attempt_status: string_cell(row, "payment_attempt_status"),
        points,
        amount: commerce_money_cell(row, "amount", "points recharge amount")?,
        currency_code: string_cell(row, "currency_code"),
        billing_history_status: None,
    })
}

fn map_account_value_fulfillment_context(
    row: &sqlx::postgres::PgRow,
) -> Result<AccountValueFulfillmentContext, CommerceServiceError> {
    let subject = AccountValueOrderSubject::parse(&string_cell(row, "subject"))?;
    let target_asset = AccountValueAssetCode::parse(&string_cell(row, "target_asset"))?;
    Ok(AccountValueFulfillmentContext {
        city_code: optional_string_cell(row, "city_code"),
        order_id: string_cell(row, "order_id"),
        order_no: string_cell(row, "order_no"),
        subject,
        target_asset,
        order_status: string_cell(row, "order_status"),
        fulfillment_status: string_cell(row, "fulfillment_status"),
        payment_status: string_cell(row, "payment_status"),
        payment_attempt_status: string_cell(row, "payment_attempt_status"),
        grant_amount: commerce_money_cell(row, "grant_amount", "account value grant amount")?,
        asset_unit_code: string_cell(row, "asset_unit_code"),
        coupon_code: optional_string_cell(row, "coupon_code"),
        coupon_benefit: parse_coupon_benefit_snapshot(&string_cell(row, "coupon_snapshot_json"))?,
        credit_intent: map_account_value_credit_intent(row)?,
    })
}

fn map_account_value_credit_intent(
    row: &sqlx::postgres::PgRow,
) -> Result<Option<AccountValueCreditIntent>, CommerceServiceError> {
    let Some(idempotency_key) = optional_string_cell(row, "fulfillment_credit_idempotency_key")
    else {
        return Ok(None);
    };
    Ok(Some(AccountValueCreditIntent {
        attempt: required_non_negative_integer_cell(row, "fulfillment_credit_attempt")?,
        request_no: optional_string_cell(row, "fulfillment_credit_request_no").unwrap_or_default(),
        idempotency_key,
        fencing_key: optional_string_cell(row, "fulfillment_recovery_fencing_key")
            .unwrap_or_default(),
    }))
}

fn parse_coupon_benefit_snapshot(
    snapshot_json: &str,
) -> Result<Option<CouponRedemptionBenefit>, CommerceServiceError> {
    let snapshot: serde_json::Value = serde_json::from_str(snapshot_json).map_err(|error| {
        CommerceServiceError::storage(format!("invalid coupon order snapshot: {error}"))
    })?;
    let Some(benefit) = snapshot.get("couponBenefit") else {
        return Ok(None);
    };
    let kind = benefit
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    match kind {
        "token_bank_credit" => Ok(Some(CouponRedemptionBenefit::TokenBankCredit {
            grant_amount: CommerceMoney::new(&required_json_text(benefit, "grantAmount")?)
                .map_err(CommerceServiceError::storage)?,
        })),
        "points_credit" => Ok(Some(CouponRedemptionBenefit::PointsCredit {
            grant_amount: CommerceMoney::new(&required_json_text(benefit, "grantPoints")?)
                .map_err(CommerceServiceError::storage)?,
        })),
        "cash_credit" => Ok(Some(CouponRedemptionBenefit::CashCredit {
            grant_amount: CommerceMoney::new(&required_json_text(benefit, "grantAmount")?)
                .map_err(CommerceServiceError::storage)?,
            // Legacy coupon snapshots predate the currency column; they were
            // always credited as CNY, so keep that behaviour for old rows while
            // every new row carries the offer's ISO currency.
            currency_code: optional_json_text(benefit, "currencyCode")
                .unwrap_or_else(|| "CNY".to_owned()),
        })),
        "subscription" => Ok(Some(CouponRedemptionBenefit::Subscription {
            product_id: required_json_text(benefit, "productId")?,
            sku_id: required_json_text(benefit, "skuId")?,
            package_id: required_json_integer(benefit, "packageId")?,
            period: CouponSubscriptionPeriod::parse(&required_json_text(benefit, "period")?)?,
            duration_days: required_json_integer(benefit, "durationDays")?,
            daily_quota: required_json_integer(benefit, "dailyQuota")?,
            total_quota: required_json_integer(benefit, "totalQuota")?,
        })),
        _ => Err(CommerceServiceError::storage(
            "coupon order snapshot has an unsupported benefit kind",
        )),
    }
}

fn required_json_text(
    value: &serde_json::Value,
    field: &str,
) -> Result<String, CommerceServiceError> {
    value
        .get(field)
        .and_then(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .or_else(|| value.as_i64().map(|value| value.to_string()))
        })
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            CommerceServiceError::storage(format!("coupon order snapshot {field} is missing"))
        })
}

fn optional_json_text(value: &serde_json::Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn required_json_integer(
    value: &serde_json::Value,
    field: &str,
) -> Result<i64, CommerceServiceError> {
    required_json_text(value, field)?
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            CommerceServiceError::storage(format!("coupon order snapshot {field} is invalid"))
        })
}

impl PointsRechargeFulfillmentStore for PostgresCommerceRechargeStore {
    fn load_points_recharge_fulfillment_context<'a>(
        &'a self,
        command: &'a FulfillPointsRechargeOrderCommand,
    ) -> sdkwork_order_service::PointsRechargeFulfillmentFuture<
        'a,
        Option<PointsRechargeFulfillmentContext>,
    > {
        Box::pin(async move { self.load_points_recharge_fulfillment_context(command).await })
    }

    fn reserve_points_recharge_fulfillment<'a>(
        &'a self,
        command: &'a FulfillPointsRechargeOrderCommand,
        context: &'a PointsRechargeFulfillmentContext,
    ) -> sdkwork_order_service::PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            self.reserve_points_recharge_fulfillment(command, context)
                .await
        })
    }

    fn release_points_recharge_fulfillment_reservation<'a>(
        &'a self,
        command: &'a FulfillPointsRechargeOrderCommand,
        context: &'a PointsRechargeFulfillmentContext,
    ) -> sdkwork_order_service::PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            self.release_points_recharge_fulfillment_reservation(command, context)
                .await
        })
    }

    fn commit_points_recharge_fulfillment<'a>(
        &'a self,
        command: FulfillPointsRechargeOrderCommand,
        context: &'a PointsRechargeFulfillmentContext,
    ) -> sdkwork_order_service::PointsRechargeFulfillmentFuture<'a, FulfillPointsRechargeOrderOutcome>
    {
        Box::pin(async move {
            self.commit_points_recharge_fulfillment(command, context)
                .await
        })
    }

    fn rollback_points_recharge_fulfillment<'a>(
        &'a self,
        command: &'a FulfillPointsRechargeOrderCommand,
        context: &'a PointsRechargeFulfillmentContext,
    ) -> sdkwork_order_service::PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            self.rollback_points_recharge_fulfillment(command, context)
                .await
        })
    }

    fn mark_points_recharge_payment_succeeded<'a>(
        &'a self,
        command: MarkPointsRechargePaymentSucceededCommand,
    ) -> sdkwork_order_service::PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async move { self.mark_points_recharge_payment_succeeded(command).await })
    }
}

impl AccountValueFulfillmentStore for PostgresCommerceRechargeStore {
    fn load_account_value_fulfillment_context<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
        'a,
        Option<AccountValueFulfillmentContext>,
    > {
        Box::pin(async move { self.load_account_value_fulfillment_context(command).await })
    }

    fn reserve_account_value_fulfillment<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            self.reserve_account_value_fulfillment(command, context)
                .await
        })
    }

    fn mark_account_value_credit_started<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            PostgresCommerceRechargeStore::mark_account_value_credit_started(self, command, context)
                .await
        })
    }

    fn claim_account_value_credit_compensation<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
        recovery: Option<&'a AccountValueCreditRecovery>,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, AccountValueCreditCompensationClaim>
    {
        Box::pin(async move {
            PostgresCommerceRechargeStore::claim_account_value_credit_compensation(
                self, command, context, recovery,
            )
            .await
        })
    }

    fn mark_account_value_credit_compensated<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, AccountValueFulfillmentContext>
    {
        Box::pin(async move {
            PostgresCommerceRechargeStore::mark_account_value_credit_compensated(
                self, command, context,
            )
            .await
        })
    }

    fn mark_coupon_redemption_fulfillment_failed<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        owner_user_id: &'a str,
        order_id: &'a str,
        reason: &'a str,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, bool> {
        Box::pin(async move {
            PostgresCommerceRechargeStore::mark_coupon_redemption_fulfillment_failed(
                self,
                tenant_id,
                organization_id,
                owner_user_id,
                order_id,
                reason,
            )
            .await
        })
    }

    fn mark_coupon_subscription_remote_fulfilled<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            self.mark_coupon_subscription_remote_fulfilled(command, context)
                .await
        })
    }

    fn release_account_value_fulfillment_reservation<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            self.release_account_value_fulfillment_reservation(command, context)
                .await
        })
    }

    fn commit_account_value_fulfillment<'a>(
        &'a self,
        command: FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, FulfillAccountValueOrderOutcome>
    {
        Box::pin(async move {
            self.commit_account_value_fulfillment(command, context)
                .await
        })
    }
}

/// PostgreSQL adapter for refund reversal of paid points, cash, Token Bank and
/// membership entitlement grants.
pub struct PostgresRefundAssetReversalStore {
    pool: PgPool,
    ledger: std::sync::Arc<dyn sdkwork_order_service::AccountValueLedgerPort>,
    membership_refund:
        Option<std::sync::Arc<dyn sdkwork_order_service::MembershipPurchaseRefundPort>>,
}

impl PostgresRefundAssetReversalStore {
    pub fn new(
        pool: PgPool,
        ledger: std::sync::Arc<dyn sdkwork_order_service::AccountValueLedgerPort>,
    ) -> Self {
        Self {
            pool,
            ledger,
            membership_refund: None,
        }
    }

    pub fn with_membership_refund(
        pool: PgPool,
        ledger: std::sync::Arc<dyn sdkwork_order_service::AccountValueLedgerPort>,
        membership_refund: std::sync::Arc<dyn sdkwork_order_service::MembershipPurchaseRefundPort>,
    ) -> Self {
        Self {
            pool,
            ledger,
            membership_refund: Some(membership_refund),
        }
    }
}

impl sdkwork_order_service::RefundAssetReversalPort for PostgresRefundAssetReversalStore {
    fn reverse_paid_order_assets<'a>(
        &'a self,
        ctx: &'a sdkwork_order_service::RefundNotifyContext,
        attempt: &'a sdkwork_order_service::PaymentNotifyAttemptContext,
    ) -> sdkwork_order_service::RefundNotifyHandlerFuture<'a> {
        Box::pin(async move {
            use sdkwork_order_service::{
                AccountValueLedgerCommand, FulfillAccountValueOrderCommand,
                FulfillPointsRechargeOrderCommand,
            };
            let fulfillment_store = PostgresCommerceRechargeStore::new(self.pool.clone());
            let organization_id = normalize_organization_scope(attempt.organization_id.as_deref());
            let row = sqlx::query(
                r#"
                SELECT o.subject, COALESCE(o.fulfillment_status, '') AS fulfillment_status
                FROM commerce_order o
                WHERE o.tenant_id = $1 AND o.organization_id = $2
                  AND o.owner_user_id = $3 AND o.id = $4
                  AND EXISTS (
                      SELECT 1 FROM commerce_payment_attempt pa
                      WHERE pa.tenant_id = o.tenant_id
                        AND pa.organization_id = o.organization_id
                        AND pa.order_id = o.id AND pa.id = $5
                  )
                "#,
            )
            .bind(&attempt.tenant_id)
            .bind(&organization_id)
            .bind(&attempt.owner_user_id)
            .bind(&attempt.order_id)
            .bind(&attempt.payment_attempt_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| store_error("failed to load refund grant context", error))?
            .ok_or_else(|| CommerceServiceError::not_found("refunded order was not found"))?;
            let subject = row.try_get::<String, _>("subject").unwrap_or_default();
            let fulfillment_status = row
                .try_get::<String, _>("fulfillment_status")
                .unwrap_or_default();
            if matches!(subject.as_str(), "membership" | "subscription") {
                let membership_refund = self.membership_refund.as_ref().ok_or_else(|| {
                    CommerceServiceError::unsupported_capability(
                        "membership refund compensation port is not configured",
                    )
                })?;
                let orders = crate::PostgresCommerceOrderStore::new(self.pool.clone());
                let context = orders
                    .load_order_payment_settlement_context(
                        &attempt.tenant_id,
                        attempt.organization_id.as_deref(),
                        &attempt.order_id,
                    )
                    .await?
                    .ok_or_else(|| {
                        CommerceServiceError::not_found("refunded membership order was not found")
                    })?;
                let snapshot = context.membership_purchase.ok_or_else(|| {
                    CommerceServiceError::invalid_state(
                        "membership refund requires the paid order settlement snapshot",
                    )
                })?;
                let refund_amount = parse_refund_minor_amount(&ctx.amount)?;
                if refund_amount <= 0 {
                    return Err(CommerceServiceError::validation(
                        "refund amount must be positive",
                    ));
                }
                if refund_amount != i128::from(snapshot.paid_amount) {
                    return Err(CommerceServiceError::conflict(
                        "membership refund must equal the discounted paid order amount",
                    ));
                }
                let (_, already_applied) = self
                    .reserve_refund_reversal(
                        ctx,
                        attempt,
                        &organization_id,
                        i128::from(snapshot.paid_amount),
                        refund_amount,
                    )
                    .await?;
                if already_applied {
                    return Ok(());
                }
                let outcome = membership_refund
                    .compensate_paid_purchase(
                        sdkwork_order_service::MembershipPurchaseRefundCommand {
                            subject: sdkwork_order_service::MembershipPurchaseRefundSubject {
                                tenant_id: attempt.tenant_id.clone(),
                                organization_id: attempt.organization_id.clone(),
                                owner_user_id: attempt.owner_user_id.clone(),
                            },
                            refund_id: ctx.refund_id.clone(),
                            refund_no: ctx.refund_no.clone(),
                            order_id: attempt.order_id.clone(),
                            amount: snapshot.paid_amount,
                            currency_code: snapshot.currency_code,
                            request_no: ctx.refund_no.clone(),
                            idempotency_key: format!("membership-refund:{}", ctx.refund_id),
                        },
                    )
                    .await?;
                if !outcome.accepted {
                    return Err(CommerceServiceError::invalid_state(
                        "membership refund compensation was not accepted",
                    ));
                }
                let applied = sqlx::query(
                    "UPDATE commerce_order_asset_refund_reversal SET status = 'applied', applied_at = NOW() WHERE refund_id = $1 AND tenant_id = $2 AND organization_id = $3 AND status = 'pending'",
                )
                .bind(&ctx.refund_id)
                .bind(&attempt.tenant_id)
                .bind(&organization_id)
                .execute(&self.pool)
                .await
                .map_err(|error| store_error("failed to mark membership refund reversal applied", error))?;
                if applied.rows_affected() != 1 {
                    return Err(CommerceServiceError::conflict(
                        "membership refund reversal state changed during settlement",
                    ));
                }
                return Ok(());
            }
            if !matches!(fulfillment_status.as_str(), "fulfilled" | "completed") {
                return Err(CommerceServiceError::conflict(
                    "refunded order has no committed asset grant to reverse",
                ));
            }
            let refund_amount = parse_refund_minor_amount(&ctx.amount)?;
            if refund_amount <= 0 {
                return Err(CommerceServiceError::validation(
                    "refund amount must be positive",
                ));
            }
            let (asset, grant, currency_code) = if subject == "points_recharge" {
                let command = FulfillPointsRechargeOrderCommand {
                    tenant_id: attempt.tenant_id.clone(),
                    organization_id: attempt.organization_id.clone(),
                    owner_user_id: attempt.owner_user_id.clone(),
                    order_id: attempt.order_id.clone(),
                    request_no: ctx.refund_no.clone(),
                    idempotency_key: format!("refund:{}", ctx.refund_id),
                };
                let context = fulfillment_store
                    .load_points_recharge_fulfillment_context(&command)
                    .await?
                    .ok_or_else(|| CommerceServiceError::not_found("points grant was not found"))?;
                (
                    AccountValueAssetCode::Points,
                    i128::from(context.points),
                    context.currency_code,
                )
            } else {
                let command = FulfillAccountValueOrderCommand {
                    tenant_id: attempt.tenant_id.clone(),
                    organization_id: attempt.organization_id.clone(),
                    owner_user_id: attempt.owner_user_id.clone(),
                    order_id: attempt.order_id.clone(),
                    request_no: ctx.refund_no.clone(),
                    idempotency_key: format!("refund:{}", ctx.refund_id),
                };
                let context = fulfillment_store
                    .load_account_value_fulfillment_context(&command)
                    .await?
                    .ok_or_else(|| {
                        CommerceServiceError::not_found("order asset grant was not found")
                    })?;
                if context.target_asset == AccountValueAssetCode::Subscription {
                    return Err(CommerceServiceError::unsupported_capability(
                        "coupon subscription refund reversal requires a membership-domain revoke command",
                    ));
                }
                (
                    context.target_asset,
                    parse_refund_minor_amount(context.grant_amount.as_str())?,
                    context.asset_unit_code,
                )
            };
            let (reversal_amount, already_applied) = self
                .reserve_refund_reversal(ctx, attempt, &organization_id, grant, refund_amount)
                .await?;
            if already_applied || reversal_amount == 0 {
                return Ok(());
            }
            let currency_code = if currency_code.trim().is_empty() {
                "CNY"
            } else {
                &currency_code
            };
            let business_type = match asset {
                AccountValueAssetCode::Points => "points_clawback",
                AccountValueAssetCode::TokenBank => "token_bank_reversal",
                AccountValueAssetCode::Cash => "cash_adjustment",
                AccountValueAssetCode::Subscription => unreachable!("subscription rejected above"),
            };
            self.ledger
                .apply_account_value_ledger_command(AccountValueLedgerCommand::reversal(
                    &attempt.tenant_id,
                    attempt.organization_id.as_deref(),
                    &attempt.owner_user_id,
                    asset,
                    CommerceMoney::new(&reversal_amount.to_string())
                        .map_err(CommerceServiceError::storage)?,
                    currency_code,
                    business_type,
                    &attempt.order_id,
                    &ctx.refund_no,
                    &format!("order-refund-asset-reversal:{}", ctx.refund_id),
                )?)
                .await?;
            sqlx::query(
                "UPDATE commerce_order_asset_refund_reversal SET status = 'applied', applied_at = NOW() WHERE refund_id = $1 AND status = 'pending'",
            )
            .bind(&ctx.refund_id)
            .execute(&self.pool)
            .await
            .map_err(|error| store_error("failed to mark refund asset reversal applied", error))?;
            Ok(())
        })
    }
}

impl PostgresRefundAssetReversalStore {
    pub async fn retry_pending_refund_asset_reversals(
        &self,
        limit: i64,
    ) -> Result<usize, CommerceServiceError> {
        use sdkwork_order_service::{
            PaymentNotifyAttemptContext, RefundAssetReversalPort, RefundNotifyContext,
        };
        let rows = sqlx::query(
            r#"
            WITH due AS (
                SELECT tenant_id, organization_id, refund_id
                FROM commerce_order_asset_refund_reversal
                WHERE status = 'pending'
                ORDER BY created_at, refund_id
                LIMIT $1
                FOR UPDATE SKIP LOCKED
            )
            SELECT r.id AS refund_id, r.refund_no, r.order_id, r.tenant_id,
                   r.organization_id, r.status, CAST(r.amount AS TEXT) AS amount,
                   pa.id AS payment_attempt_id, pa.out_trade_no, o.owner_user_id
            FROM due
            JOIN commerce_order_asset_refund_reversal reversal
              ON reversal.tenant_id = due.tenant_id
             AND reversal.organization_id = due.organization_id
             AND reversal.refund_id = due.refund_id
            JOIN commerce_refund r
              ON r.id = reversal.refund_id AND r.tenant_id = reversal.tenant_id
             AND r.organization_id = reversal.organization_id
            JOIN commerce_payment_attempt pa
              ON pa.id = r.payment_attempt_id AND pa.tenant_id = r.tenant_id
             AND pa.organization_id = r.organization_id
            JOIN commerce_order o
              ON o.id = r.order_id AND o.tenant_id = r.tenant_id
             AND o.organization_id = r.organization_id
            WHERE reversal.status = 'pending' AND r.status = 'succeeded'
            ORDER BY reversal.created_at, reversal.refund_id
            "#,
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|error| store_error("failed to claim pending refund asset reversals", error))?;
        let mut completed = 0;
        let mut first_error = None;
        for row in rows {
            let refund = RefundNotifyContext {
                refund_id: row.try_get("refund_id").map_err(|_| {
                    CommerceServiceError::storage("refund reversal refund id is missing")
                })?,
                refund_no: row.try_get("refund_no").map_err(|_| {
                    CommerceServiceError::storage("refund reversal refund number is missing")
                })?,
                order_id: row.try_get("order_id").map_err(|_| {
                    CommerceServiceError::storage("refund reversal order id is missing")
                })?,
                tenant_id: row.try_get("tenant_id").map_err(|_| {
                    CommerceServiceError::storage("refund reversal tenant id is missing")
                })?,
                organization_id: Some(row.try_get("organization_id").map_err(|_| {
                    CommerceServiceError::storage("refund reversal organization id is missing")
                })?),
                status: "succeeded".to_owned(),
                amount: row.try_get("amount").map_err(|_| {
                    CommerceServiceError::storage("refund reversal amount is missing")
                })?,
                business_type: sdkwork_order_service::REFUND_NOTIFY_BUSINESS_REFUND.to_owned(),
            };
            let attempt = PaymentNotifyAttemptContext {
                payment_attempt_id: row.try_get("payment_attempt_id").map_err(|_| {
                    CommerceServiceError::storage("refund reversal payment attempt id is missing")
                })?,
                out_trade_no: row.try_get("out_trade_no").map_err(|_| {
                    CommerceServiceError::storage("refund reversal trade number is missing")
                })?,
                tenant_id: refund.tenant_id.clone(),
                organization_id: refund.organization_id.clone(),
                owner_user_id: row.try_get("owner_user_id").map_err(|_| {
                    CommerceServiceError::storage("refund reversal owner id is missing")
                })?,
                order_id: refund.order_id.clone(),
            };
            match self.reverse_paid_order_assets(&refund, &attempt).await {
                Ok(()) => completed += 1,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(completed),
        }
    }

    async fn reserve_refund_reversal(
        &self,
        ctx: &sdkwork_order_service::RefundNotifyContext,
        attempt: &sdkwork_order_service::PaymentNotifyAttemptContext,
        organization_id: &str,
        grant: i128,
        refund_amount: i128,
    ) -> Result<(i128, bool), CommerceServiceError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|error| store_error("failed to begin refund reversal", error))?;
        let locked_order = sqlx::query(
            "SELECT id FROM commerce_order WHERE tenant_id = $1 AND organization_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.order_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| store_error("failed to lock order for refund reversal", error))?;
        if locked_order.is_none() {
            return Err(CommerceServiceError::not_found(
                "refunded order was not found",
            ));
        }
        let paid_amount = parse_refund_minor_amount(
            &sqlx::query_scalar::<_, String>(
                "SELECT COALESCE(SUM(amount), 0)::TEXT FROM commerce_payment_attempt WHERE tenant_id = $1 AND organization_id = $2 AND order_id = $3 AND status = 'succeeded'",
            )
            .bind(&attempt.tenant_id)
            .bind(organization_id)
            .bind(&attempt.order_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|error| store_error("failed to total successful order payments", error))?,
        )?;
        let inserted = sqlx::query(
            r#"
            INSERT INTO commerce_order_asset_refund_reversal
                (refund_id, tenant_id, organization_id, order_id, payment_attempt_id, refund_amount, asset_amount)
            VALUES ($1, $2, $3, $4, $5, $6, 0)
            ON CONFLICT (refund_id) DO NOTHING
            "#,
        )
        .bind(&ctx.refund_id)
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.order_id)
        .bind(&attempt.payment_attempt_id)
        .bind(refund_amount.to_string())
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to reserve refund reversal", error))?;
        if inserted.rows_affected() == 0 {
            let row = sqlx::query(
                "SELECT CAST(asset_amount AS TEXT) AS amount, CAST(refund_amount AS TEXT) AS refund_amount, status FROM commerce_order_asset_refund_reversal WHERE refund_id = $1 AND tenant_id = $2 AND organization_id = $3 AND order_id = $4",
            )
            .bind(&ctx.refund_id)
            .bind(&attempt.tenant_id)
            .bind(organization_id)
            .bind(&attempt.order_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|error| store_error("failed to load reserved refund reversal", error))?;
            let amount =
                parse_refund_minor_amount(&row.try_get::<String, _>("amount").unwrap_or_default())?;
            let reserved_refund = parse_refund_minor_amount(
                &row.try_get::<String, _>("refund_amount")
                    .unwrap_or_default(),
            )?;
            if reserved_refund != refund_amount {
                return Err(CommerceServiceError::conflict(
                    "refund id was reused with a different amount",
                ));
            }
            let applied = row.try_get::<String, _>("status").unwrap_or_default() == "applied";
            tx.commit()
                .await
                .map_err(|error| store_error("failed to commit refund reversal replay", error))?;
            return Ok((amount, applied));
        }
        let previous = sqlx::query(
            r#"
            SELECT
                COALESCE(SUM(refund_amount), 0)::TEXT AS refund_amount,
                COALESCE(SUM(asset_amount), 0)::TEXT AS asset_amount,
                COUNT(*) FILTER (WHERE refund_amount IS NULL) AS legacy_count
            FROM commerce_order_asset_refund_reversal
            WHERE tenant_id = $1 AND organization_id = $2 AND order_id = $3 AND refund_id <> $4
            "#,
        )
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.order_id)
        .bind(&ctx.refund_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| store_error("failed to total prior refund reversals", error))?;
        if previous
            .try_get::<i64, _>("legacy_count")
            .unwrap_or_default()
            > 0
        {
            return Err(CommerceServiceError::storage(
                "legacy refund reversal has no refund amount and cannot be safely accumulated",
            ));
        }
        let previous_refunded = parse_refund_minor_amount(
            &previous
                .try_get::<String, _>("refund_amount")
                .unwrap_or_default(),
        )?;
        let previous_reversed = parse_refund_minor_amount(
            &previous
                .try_get::<String, _>("asset_amount")
                .unwrap_or_default(),
        )?;
        let delta = refund_reversal_delta(
            grant,
            paid_amount,
            previous_refunded,
            previous_reversed,
            refund_amount,
        )?;
        sqlx::query("UPDATE commerce_order_asset_refund_reversal SET asset_amount = $1 WHERE refund_id = $2")
            .bind(delta.to_string())
            .bind(&ctx.refund_id)
            .execute(&mut *tx)
            .await
            .map_err(|error| store_error("failed to persist refund reversal amount", error))?;
        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit refund reversal reservation", error))?;
        Ok((delta, false))
    }
}

fn refund_reversal_delta(
    grant: i128,
    paid_amount: i128,
    previous_refunded: i128,
    previous_reversed: i128,
    refund_amount: i128,
) -> Result<i128, CommerceServiceError> {
    if paid_amount <= 0 || refund_amount <= 0 || previous_refunded < 0 || previous_reversed < 0 {
        return Err(CommerceServiceError::validation(
            "refund and payment amounts must be positive",
        ));
    }
    let cumulative = previous_refunded
        .checked_add(refund_amount)
        .ok_or_else(|| CommerceServiceError::storage("cumulative refund overflow"))?;
    if cumulative > paid_amount {
        return Err(CommerceServiceError::conflict(
            "cumulative refund exceeds paid amount",
        ));
    }
    let target = grant
        .checked_mul(cumulative)
        .ok_or_else(|| CommerceServiceError::storage("refund reversal overflow"))?
        .checked_div(paid_amount)
        .ok_or_else(|| CommerceServiceError::storage("refund reversal division failed"))?;
    target
        .checked_sub(previous_reversed)
        .ok_or_else(|| CommerceServiceError::conflict("cumulative asset reversal decreased"))
}

fn parse_refund_minor_amount(value: &str) -> Result<i128, CommerceServiceError> {
    let value = value.trim();
    let normalized = value.strip_suffix(".00").unwrap_or(value);
    if normalized.is_empty() || !normalized.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CommerceServiceError::storage(
            "refund amount is not an integer minor-unit amount",
        ));
    }
    normalized
        .parse::<i128>()
        .map_err(|_| CommerceServiceError::storage("refund amount is out of range"))
}

fn store_error(context: &str, error: sqlx::Error) -> CommerceServiceError {
    crate::sql_store_error::map_sqlx_store_error(context, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refund_reversal_is_proportional_and_cumulative() {
        // 1000 points for 100 minor units: 25%, then the remaining 75%.
        assert_eq!(
            refund_reversal_delta(1000, 100, 0, 0, 25).expect("partial"),
            250
        );
        assert_eq!(
            refund_reversal_delta(1000, 100, 25, 250, 75).expect("remainder"),
            750
        );
        assert!(refund_reversal_delta(1000, 100, 25, 250, 76).is_err());
    }

    #[test]
    fn refund_reversal_rounding_conserves_the_full_grant() {
        assert_eq!(refund_reversal_delta(3, 3, 0, 0, 1).expect("first"), 1);
        assert_eq!(refund_reversal_delta(3, 3, 1, 1, 1).expect("second"), 1);
        assert_eq!(refund_reversal_delta(3, 3, 2, 2, 1).expect("last"), 1);
    }

    #[test]
    fn coupon_snapshot_preserves_cash_currency_and_defaults_legacy_rows_to_cny() {
        let usd = parse_coupon_benefit_snapshot(
            r#"{"couponBenefit":{"kind":"cash_credit","grantAmount":"1250","currencyCode":"USD"}}"#,
        )
        .expect("cash snapshot")
        .expect("cash benefit");
        assert_eq!(
            usd,
            CouponRedemptionBenefit::CashCredit {
                grant_amount: CommerceMoney::new("1250").expect("amount"),
                currency_code: "USD".to_owned(),
            }
        );

        // Rows written before the currency field existed were always CNY.
        let legacy = parse_coupon_benefit_snapshot(
            r#"{"couponBenefit":{"kind":"cash_credit","grantAmount":"1250"}}"#,
        )
        .expect("legacy cash snapshot")
        .expect("legacy cash benefit");
        assert_eq!(
            legacy,
            CouponRedemptionBenefit::CashCredit {
                grant_amount: CommerceMoney::new("1250").expect("amount"),
                currency_code: "CNY".to_owned(),
            }
        );
    }

    #[test]
    fn postgres_recharge_points_math_uses_currency_rate_and_bonus() {
        let settings = RechargeSettingsModel {
            base_currency_code: "CNY".to_string(),
            base_points_per_cny: "10".to_string(),
            currency_to_cny_rates: BTreeMap::from([
                ("CNY".to_string(), "1".to_string()),
                ("USD".to_string(), "7.5".to_string()),
            ]),
        };

        assert_eq!(
            compute_grant_amount("12.00", "CNY", 30, &settings).unwrap(),
            150_000_000
        );
        assert_eq!(
            compute_grant_amount("20.00", "USD", 50, &settings).unwrap(),
            1_550_000_000
        );
    }

    #[test]
    fn postgres_recharge_rejects_a_currency_without_an_exchange_rate() {
        let settings = RechargeSettingsModel {
            base_currency_code: "USD".to_string(),
            base_points_per_cny: "10".to_string(),
            currency_to_cny_rates: BTreeMap::from([("CNY".to_string(), "1".to_string())]),
        };

        // A missing rate must surface as a configuration error, never silently
        // borrow CNY's 1:1 rate (which would misprice EUR/USD packages).
        for currency in ["EUR", "USD"] {
            let error = compute_grant_amount("20.00", currency, 0, &settings)
                .expect_err("missing currency rate must fail closed");
            assert!(
                error
                    .message()
                    .contains(&format!("recharge currency {currency} has no configured exchange rate")),
                "unexpected error: {}",
                error.message()
            );
        }
    }

    #[test]
    fn postgres_free_amount_recharge_sku_is_stable_off_catalog() {
        // A free-amount top-up must resolve an order-item SKU without a catalog
        // row; the reference is stable so order history and retries agree.
        let sku = free_amount_recharge_sku().expect("free amount sku");
        assert_eq!(sku.sku_id, "points-recharge-custom");
        assert_eq!(sku.product_name, "Points recharge");
    }

    #[test]
    fn postgres_recharge_seed_is_ten_points_per_cny_without_bonus() {
        // The seeded catalog is a product rule, not demo data: every tier must
        // credit exactly ten points per CNY, carry no bonus, and the superseded
        // tiers must stay retired.
        let seed = include_str!("../../../database/seeds/common/001_bootstrap.sql");
        let mut tiers: Vec<(i64, i64)> = Vec::new();
        for line in seed.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("('recharge-") {
                continue;
            }
            let tuple = trimmed
                .trim_start_matches('(')
                .split(')')
                .next()
                .expect("catalog tuple");
            let fields: Vec<&str> = tuple.split(',').map(str::trim).collect();
            let id = fields[0].trim_matches('\'');
            let points: i64 = fields[3].parse().expect("seeded points");
            let price_minor: i64 = fields[7].trim_matches('\'').parse().expect("seeded price");
            let bonus: i64 = fields[9].parse().expect("seeded bonus");
            assert_eq!(bonus, 0, "{id} must not carry promotional bonus points");
            assert_eq!(
                points * 100,
                price_minor * 10,
                "{id} must credit ten points per CNY"
            );
            tiers.push((price_minor, points));
        }
        tiers.sort_unstable();
        assert_eq!(
            tiers,
            vec![
                (1_000, 100),
                (5_000, 500),
                (10_000, 1_000),
                (20_000, 2_000),
                (30_000, 3_000),
                (50_000, 5_000),
                (100_000, 10_000),
                (500_000, 50_000),
            ]
        );

        // Every superseded tier stays retired on an upgraded installation.
        for legacy in [
            "recharge-750",
            "recharge-1500",
            "recharge-2250",
            "recharge-4500",
            "recharge-9000",
        ] {
            assert!(
                seed.contains(&format!("'{legacy}'")),
                "{legacy} must remain in the retirement list"
            );
            assert!(
                !seed.contains(&format!("('{legacy}',")),
                "{legacy} must not be inserted as an active package"
            );
        }
    }

    #[test]
    fn postgres_recharge_money_helpers_keep_minor_unit_contract() {
        assert_eq!(normalize_money_minor_units("12.00").unwrap(), "1200");
        assert_eq!(normalize_money_minor_units("1200").unwrap(), "1200");
        assert_eq!(minor_units_to_major_decimal("1200").unwrap(), "12.00");

        let keys = decimal_sql_match_keys("1200");
        assert_eq!(keys.compact, "12");
        assert_eq!(keys.one_decimal, "12.0");
    }

    #[test]
    fn checkout_grant_override_reports_the_account_value_grant_only_when_missing() {
        let grant = CommerceMoney::new("110000000").expect("grant");

        // Regression: a paid Token Bank order reported `points: 0` because the
        // checkout projection only reads the attempt callback payload, which the
        // cashier flow never writes. The order's grant fills that gap.
        assert_eq!(checkout_grant_override(0, &grant), Some(110_000_000));
        // A payload that already carries a granted amount stays authoritative.
        assert_eq!(checkout_grant_override(5, &grant), None);
        // A non-integer grant never surfaces a truncated amount.
        let fractional = CommerceMoney::new("1.5").expect("fractional");
        assert_eq!(checkout_grant_override(0, &fractional), None);
    }

    #[test]
    fn postgres_checkout_queries_project_payment_amounts_as_minor_unit_text() {
        for query in [
            LOAD_CHECKOUT_STATUS,
            LOAD_POINTS_RECHARGE_FULFILLMENT_CONTEXT,
            LOAD_REUSABLE_RECHARGE_CHECKOUT,
        ] {
            let normalized = query.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(normalized.contains(
                "CAST( CAST( COALESCE(NULLIF(CAST(pa.amount AS TEXT), ''), NULLIF(CAST(pi.amount AS TEXT), ''), '0') AS NUMERIC ) AS BIGINT )::TEXT AS amount"
            ));
        }
    }

    #[test]
    fn postgres_recharge_integer_cells_never_parse_through_f64() {
        let source = include_str!("postgres_recharge.rs");
        let forbidden = ["parse", "::<", "f64"].join("");

        assert!(!source.contains(&forbidden));
        assert!(source.contains("required_non_negative_integer_cell"));
    }

    #[test]
    fn postgres_account_value_credit_started_accepts_only_next_or_identical_intent() {
        let statement = MARK_ACCOUNT_VALUE_CREDIT_STARTED
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        assert!(statement.contains("fulfillment_credit_attempt = $6 - 1"));
        assert!(statement.contains("fulfillment_credit_attempt = $6"));
        for field in [
            "fulfillment_credit_request_no = $7",
            "fulfillment_credit_idempotency_key = $8",
            "fulfillment_recovery_fencing_key = $9",
        ] {
            assert!(
                statement.contains(field),
                "same-intent retry must match {field}"
            );
        }
        assert!(statement.contains("LOWER(COALESCE(fulfillment_status, '')) = 'processing'"));
    }

    #[test]
    fn postgres_coupon_fulfillment_failure_marker_sets_evidence_and_stays_retryable() {
        let statement = MARK_COUPON_REDEMPTION_FULFILLMENT_FAILED
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        assert!(statement.contains("SET fulfillment_status = 'failed',"));
        assert!(statement.contains("fulfillment_failure_reason = LEFT($1, 512)"));
        assert!(statement.contains("fulfillment_failed_at = CAST($2 AS TIMESTAMPTZ)"));
        assert!(statement.contains("updated_at = CAST($2 AS TIMESTAMPTZ)"));
        for scope in [
            "tenant_id = CAST($3 AS TEXT)",
            "organization_id = CAST($4 AS TEXT)",
            "owner_user_id = CAST($5 AS TEXT)",
            "id = CAST($6 AS TEXT)",
            "subject = 'coupon_recharge'",
        ] {
            assert!(
                statement.contains(scope),
                "failure marker must stay scoped by {scope}"
            );
        }
        assert!(
            statement.contains("IN ( 'unfulfilled', 'failed', 'processing_membership_granted' )")
        );
        for protected_state in ["'processing'", "'credit_started'", "'compensating'"] {
            assert!(
                !statement.contains(protected_state),
                "failure marker must not downgrade {protected_state}"
            );
        }
    }

    #[test]
    fn postgres_account_value_commit_clears_coupon_failure_evidence() {
        let source = include_str!("postgres_recharge.rs");
        let commit = source
            .split("pub async fn commit_account_value_fulfillment")
            .nth(1)
            .expect("account value fulfillment commit");
        let statement_end = commit
            .find("if updated.rows_affected() == 0")
            .expect("commit rows-affected guard");
        let statement = &commit[..statement_end];

        assert!(statement.contains("fulfillment_status = 'fulfilled'"));
        assert!(statement.contains("fulfillment_failure_reason = NULL"));
        assert!(statement.contains("fulfillment_failed_at = NULL"));
        assert!(statement.contains("LOWER(COALESCE(fulfillment_status, '')) IN ("));
        for state in [
            "'processing'",
            "'credit_started'",
            "'processing_membership_granted'",
        ] {
            assert!(statement.contains(state), "commit must allow {state}");
        }
        assert!(!statement.contains("'compensating'"));
        for field in [
            "fulfillment_credit_attempt = $6",
            "fulfillment_credit_request_no = $7",
            "fulfillment_credit_idempotency_key = $8",
            "fulfillment_recovery_fencing_key = $9",
        ] {
            assert!(
                statement.contains(field),
                "commit must match the persisted credit intent field {field}"
            );
        }
    }
}
