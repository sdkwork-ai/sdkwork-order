-- Platform points recharge catalog. The advertised exchange rate is exactly
-- 1 CNY = 10 compute points, with no promotional bonus and no per-tier
-- discount: each package credits ten times its price, so `bonus_points` stays 0
-- and `discount` keeps the schema default of 100 (no discount). Any other
-- amount is bought through the custom-amount path, which the server prices from
-- the `CASH_TO_POINTS` exchange rule below.
--
-- `price_amount` holds the currency's **minor** unit (fen): the app read model
-- converts it to a major-unit decimal before computing the grant, so `'5000'`
-- is ¥50.00 and credits 500 points.
--
-- Retire the legacy demo catalog that was previously bootstrapped outside Order
-- ownership, plus the superseded tiers this seed used to publish; an upgraded
-- installation must stop selling them.
UPDATE commerce_recharge_package
SET status = 'inactive', updated_at = CURRENT_TIMESTAMP
WHERE tenant_id = '100001'
  AND (organization_id = '0' OR organization_id IS NULL)
  AND (
    id LIKE 'bootstrap-admin-recharge-package-%'
    OR id IN (
      'recharge-750',
      'recharge-1500',
      'recharge-2250',
      'recharge-4500',
      'recharge-9000'
    )
  );

INSERT INTO commerce_recharge_package (
    id, tenant_id, organization_id, external_id, package_no, sku_id, name,
    price_amount, currency_code, bonus_points, status, valid_from, valid_to,
    sort_weight, request_no, idempotency_key, created_at, updated_at
) VALUES
    ('recharge-100', '100001', '0', 100, 'points-100', 'recharge-sku-100', '100 算力积分', '1000', 'CNY', 0, 'active', NULL, NULL, 10, 'seed-recharge-100', 'seed-recharge-100', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-500', '100001', '0', 500, 'points-500', 'recharge-sku-500', '500 算力积分', '5000', 'CNY', 0, 'active', NULL, NULL, 20, 'seed-recharge-500', 'seed-recharge-500', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-1000', '100001', '0', 1000, 'points-1000', 'recharge-sku-1000', '1000 算力积分', '10000', 'CNY', 0, 'active', NULL, NULL, 30, 'seed-recharge-1000', 'seed-recharge-1000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-2000', '100001', '0', 2000, 'points-2000', 'recharge-sku-2000', '2000 算力积分', '20000', 'CNY', 0, 'active', NULL, NULL, 40, 'seed-recharge-2000', 'seed-recharge-2000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-3000', '100001', '0', 3000, 'points-3000', 'recharge-sku-3000', '3000 算力积分', '30000', 'CNY', 0, 'active', NULL, NULL, 50, 'seed-recharge-3000', 'seed-recharge-3000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-5000', '100001', '0', 5000, 'points-5000', 'recharge-sku-5000', '5000 算力积分', '50000', 'CNY', 0, 'active', NULL, NULL, 60, 'seed-recharge-5000', 'seed-recharge-5000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-10000', '100001', '0', 10000, 'points-10000', 'recharge-sku-10000', '10000 算力积分', '100000', 'CNY', 0, 'active', NULL, NULL, 70, 'seed-recharge-10000', 'seed-recharge-10000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('recharge-50000', '100001', '0', 50000, 'points-50000', 'recharge-sku-50000', '50000 算力积分', '500000', 'CNY', 0, 'active', NULL, NULL, 80, 'seed-recharge-50000', 'seed-recharge-50000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
ON CONFLICT (id) DO UPDATE SET
    tenant_id = EXCLUDED.tenant_id,
    organization_id = EXCLUDED.organization_id,
    external_id = EXCLUDED.external_id,
    package_no = EXCLUDED.package_no,
    sku_id = EXCLUDED.sku_id,
    name = EXCLUDED.name,
    price_amount = EXCLUDED.price_amount,
    currency_code = EXCLUDED.currency_code,
    bonus_points = EXCLUDED.bonus_points,
    status = EXCLUDED.status,
    valid_from = EXCLUDED.valid_from,
    valid_to = EXCLUDED.valid_to,
    sort_weight = EXCLUDED.sort_weight,
    request_no = EXCLUDED.request_no,
    idempotency_key = EXCLUDED.idempotency_key,
    updated_at = EXCLUDED.updated_at;

-- Platform cash-to-points exchange rule. `rate` is the base points per base
-- currency unit; `base_currency_code` and the `commerce_exchange_currency_rate`
-- child rows carry the structured recharge settings shared by the order read
-- store and the Cloud Router admin store. `remark` is a plain free-text note.
INSERT INTO commerce_exchange_rule (
    id, tenant_id, organization_id, rule_no, source_asset_type, target_asset_type,
    rate, status, base_currency_code, remark, request_no, idempotency_key, created_at, updated_at
) VALUES
    ('platform-exchange-rule-cash-points', '100001', '0', 'CASH_TO_POINTS', 'cash', 'points', '10', 'active',
     'CNY', NULL,
     'seed-exchange-rule-1', 'seed-exchange-rule-1', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
ON CONFLICT (id) DO UPDATE SET
    rule_no = EXCLUDED.rule_no,
    source_asset_type = EXCLUDED.source_asset_type,
    target_asset_type = EXCLUDED.target_asset_type,
    rate = EXCLUDED.rate,
    status = EXCLUDED.status,
    base_currency_code = EXCLUDED.base_currency_code,
    remark = EXCLUDED.remark,
    request_no = EXCLUDED.request_no,
    idempotency_key = EXCLUDED.idempotency_key,
    updated_at = EXCLUDED.updated_at;

INSERT INTO commerce_exchange_currency_rate (
    id, tenant_id, organization_id, rule_id, currency_code, rate, created_at, updated_at
) VALUES
    ('platform-rate-cash-points-CNY', '100001', '0',
     'platform-exchange-rule-cash-points', 'CNY', '1',
     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('platform-rate-cash-points-USD', '100001', '0',
     'platform-exchange-rule-cash-points', 'USD', '7',
     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
ON CONFLICT (id) DO UPDATE SET
    tenant_id = EXCLUDED.tenant_id,
    organization_id = EXCLUDED.organization_id,
    rate = EXCLUDED.rate,
    updated_at = EXCLUDED.updated_at;

-- Token Bank recharge plans. Amounts are stored as major-unit decimals.
-- These are the standard compute-credit tiers offered by the H5 Token Bank
-- cashier (`GET /app/v3/api/recharges/plans`); the plan codes are stable
-- references used by the recharge order flow.
INSERT INTO commerce_token_bank_plan (
    id, tenant_id, organization_id, plan_code, display_name, plan_period,
    grant_amount, bonus_amount, price_amount, currency_code, renewal_policy,
    status, sort_weight, request_no, idempotency_key, created_at, updated_at
) VALUES
    ('token-bank-100', '100001', '0', 'tb-100', '100 T 算力包', 'monthly', '100', '0', '10.00', 'CNY', 'non_renewable', 'active', 10, 'seed-token-bank-100', 'seed-token-bank-100', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('token-bank-500', '100001', '0', 'tb-500', '500 T 算力包', 'monthly', '500', '50', '48.00', 'CNY', 'non_renewable', 'active', 20, 'seed-token-bank-500', 'seed-token-bank-500', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('token-bank-1000', '100001', '0', 'tb-1000', '1000 T 算力包', 'monthly', '1000', '120', '95.00', 'CNY', 'non_renewable', 'active', 30, 'seed-token-bank-1000', 'seed-token-bank-1000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
    ('token-bank-5000', '100001', '0', 'tb-5000', '5000 T 算力包', 'monthly', '5000', '800', '45000', 'CNY', 'non_renewable', 'active', 40, 'seed-token-bank-5000', 'seed-token-bank-5000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
ON CONFLICT (id) DO UPDATE SET
    tenant_id = EXCLUDED.tenant_id,
    organization_id = EXCLUDED.organization_id,
    plan_code = EXCLUDED.plan_code,
    display_name = EXCLUDED.display_name,
    plan_period = EXCLUDED.plan_period,
    grant_amount = EXCLUDED.grant_amount,
    bonus_amount = EXCLUDED.bonus_amount,
    price_amount = EXCLUDED.price_amount,
    currency_code = EXCLUDED.currency_code,
    renewal_policy = EXCLUDED.renewal_policy,
    status = EXCLUDED.status,
    sort_weight = EXCLUDED.sort_weight,
    request_no = EXCLUDED.request_no,
    idempotency_key = EXCLUDED.idempotency_key,
    updated_at = EXCLUDED.updated_at;
