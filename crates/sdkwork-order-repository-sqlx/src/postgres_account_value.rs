use chrono::{SecondsFormat, Utc};
use sdkwork_contract_service::{CommerceMoney, CommerceServiceError};
use sdkwork_order_service::{
    AccountValueAssetCode, AccountValueCatalogListQuery, AccountValueFuture,
    AccountValueOrderSubject, AccountValuePackageItem, AccountValuePackageListPage,
    AccountValueRequestDetailQuery, AccountValueRequestExecutionStore, AccountValueRequestListPage,
    AccountValueRequestListQuery, AccountValueRequestStatusCommand, AccountValueRequestView,
    CouponEntitlementRefundReversal, CouponRedemptionBenefit, CreateAccountRechargeOrderCommand,
    CreateAccountRechargeOrderOutcome, CreateCashWithdrawalRequestCommand,
    CreateCouponRechargeOrderCommand, CreateOrderRefundRequestCommand, EntitlementRefundBasis,
    EntitlementRefundProgressCommand, EntitlementRefundSettlementCommand, OriginalOrderRefundBasis,
    RetireAccountValuePackageCommand, RetireTokenBankPlanCommand, ReviewAccountValueRequestCommand,
    TokenBankPlanItem, TokenBankPlanListPage, TokenBankPlanPeriod,
    UpsertAccountValuePackageCommand, UpsertTokenBankPlanCommand,
};
use sdkwork_utils_rust::{build_commerce_cashier_url_with_base, commerce_cashier_scene};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::{
    concrete_organization_scope,
    order_lifecycle::{
        insert_order_event_postgres, insert_order_event_with_payload_postgres,
        OrderLifecycleAuditInput,
    },
    order_payment_settlement::{
        load_order_entitlement_refund_facts, load_order_entitlement_refund_facts_postgres,
        mark_owner_order_refund_status_postgres, OrderEntitlementRefundFacts,
    },
    postgres_recharge::PostgresCommerceRechargeStore,
    recharge_order_identity::{
        account_value_recharge_request_fingerprint, coupon_recharge_request_fingerprint,
        ensure_optional_request_fingerprint_matches,
    },
};

const LIST_ACCOUNT_VALUE_PACKAGES: &str = r#"
SELECT
    id,
    package_code,
    display_name,
    target_asset,
    CAST(grant_amount AS TEXT) AS grant_amount,
    CAST(COALESCE(bonus_amount, '0') AS TEXT) AS bonus_amount,
    CAST(price_amount AS TEXT) AS price_amount,
    currency_code,
    status,
    COUNT(*) OVER() AS total_count
FROM commerce_account_value_package
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (CAST($3 AS TEXT) IS NULL OR target_asset = CAST($3 AS TEXT))
  AND (CAST($4 AS TEXT) IS NULL OR status = CAST($4 AS TEXT))
ORDER BY sort_weight ASC, id ASC
LIMIT $5 OFFSET $6
"#;

const LOAD_ACCOUNT_VALUE_PACKAGE_BY_IDEMPOTENCY: &str = r#"
SELECT
    id,
    package_code,
    display_name,
    target_asset,
    CAST(grant_amount AS TEXT) AS grant_amount,
    CAST(COALESCE(bonus_amount, '0') AS TEXT) AS bonus_amount,
    CAST(price_amount AS TEXT) AS price_amount,
    currency_code,
    status
FROM commerce_account_value_package
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND idempotency_key = CAST($3 AS TEXT)
LIMIT 1
"#;

const LOAD_ACCOUNT_VALUE_PACKAGE_BY_ID_OR_CODE: &str = r#"
SELECT
    id,
    package_code,
    display_name,
    target_asset,
    CAST(grant_amount AS TEXT) AS grant_amount,
    CAST(COALESCE(bonus_amount, '0') AS TEXT) AS bonus_amount,
    CAST(price_amount AS TEXT) AS price_amount,
    currency_code,
    status
FROM commerce_account_value_package
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (id = CAST($3 AS TEXT) OR package_code = CAST($4 AS TEXT))
ORDER BY CASE WHEN id = CAST($3 AS TEXT) THEN 0 ELSE 1 END ASC
LIMIT 1
"#;

const LIST_TOKEN_BANK_PLANS: &str = r#"
SELECT
    plan_code,
    display_name,
    plan_period,
    CAST(grant_amount AS TEXT) AS grant_amount,
    CAST(COALESCE(bonus_amount, '0') AS TEXT) AS bonus_amount,
    CAST(price_amount AS TEXT) AS price_amount,
    currency_code,
    renewal_policy,
    status,
    COUNT(*) OVER() AS total_count
FROM commerce_token_bank_plan
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (CAST($3 AS TEXT) IS NULL OR status = CAST($3 AS TEXT))
ORDER BY sort_weight ASC, plan_code ASC
LIMIT $4 OFFSET $5
"#;

const LOAD_TOKEN_BANK_PLAN_BY_IDEMPOTENCY: &str = r#"
SELECT
    plan_code,
    display_name,
    plan_period,
    CAST(grant_amount AS TEXT) AS grant_amount,
    CAST(COALESCE(bonus_amount, '0') AS TEXT) AS bonus_amount,
    CAST(price_amount AS TEXT) AS price_amount,
    currency_code,
    renewal_policy,
    status
FROM commerce_token_bank_plan
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND idempotency_key = CAST($3 AS TEXT)
LIMIT 1
"#;

const LOAD_TOKEN_BANK_PLAN_BY_CODE: &str = r#"
SELECT
    plan_code,
    display_name,
    plan_period,
    CAST(grant_amount AS TEXT) AS grant_amount,
    CAST(COALESCE(bonus_amount, '0') AS TEXT) AS bonus_amount,
    CAST(price_amount AS TEXT) AS price_amount,
    currency_code,
    renewal_policy,
    status
FROM commerce_token_bank_plan
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND plan_code = CAST($3 AS TEXT)
LIMIT 1
"#;

const LOAD_REFUND_REQUEST_BY_IDEMPOTENCY: &str = r#"
SELECT
    id,
    request_no,
    original_order_id,
    owner_user_id,
    target_asset,
    CAST(amount AS TEXT) AS amount,
    currency_code,
    CAST(provider_amount AS TEXT) AS provider_amount,
    provider_currency_code,
    status,
    provider_reference_id,
    account_effect_reference_id,
    TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at,
    TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at
FROM commerce_order_refund_request
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND owner_user_id = CAST($3 AS TEXT)
  AND idempotency_key = CAST($4 AS TEXT)
LIMIT 1
"#;

const LOAD_WITHDRAWAL_REQUEST_BY_IDEMPOTENCY: &str = r#"
SELECT
    id,
    request_no,
    owner_user_id,
    target_asset,
    CAST(amount AS TEXT) AS amount,
    currency_code,
    CAST(provider_amount AS TEXT) AS provider_amount,
    provider_currency_code,
    status,
    provider_reference_id,
    account_effect_reference_id,
    TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at,
    TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at
FROM commerce_order_withdrawal_request
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND owner_user_id = CAST($3 AS TEXT)
  AND idempotency_key = CAST($4 AS TEXT)
LIMIT 1
"#;

const LIST_REFUND_REQUESTS: &str = r#"
SELECT
    id,
    request_no,
    original_order_id,
    owner_user_id,
    target_asset,
    CAST(amount AS TEXT) AS amount,
    currency_code,
    CAST(provider_amount AS TEXT) AS provider_amount,
    provider_currency_code,
    status,
    provider_reference_id,
    account_effect_reference_id,
    TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at,
    TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at,
    COUNT(*) OVER() AS total_count
FROM commerce_order_refund_request
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (CAST($3 AS TEXT) IS NULL OR owner_user_id = CAST($3 AS TEXT))
  AND (CAST($4 AS TEXT) IS NULL OR status = CAST($4 AS TEXT))
ORDER BY created_at DESC, id DESC
LIMIT $5 OFFSET $6
"#;

const LIST_WITHDRAWAL_REQUESTS: &str = r#"
SELECT
    id,
    request_no,
    owner_user_id,
    target_asset,
    CAST(amount AS TEXT) AS amount,
    currency_code,
    CAST(provider_amount AS TEXT) AS provider_amount,
    provider_currency_code,
    status,
    provider_reference_id,
    account_effect_reference_id,
    TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at,
    TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at,
    COUNT(*) OVER() AS total_count
FROM commerce_order_withdrawal_request
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (CAST($3 AS TEXT) IS NULL OR owner_user_id = CAST($3 AS TEXT))
  AND (CAST($4 AS TEXT) IS NULL OR status = CAST($4 AS TEXT))
ORDER BY created_at DESC, id DESC
LIMIT $5 OFFSET $6
"#;

const LOAD_REFUND_REQUEST_BY_ID: &str = r#"
SELECT
    id,
    request_no,
    original_order_id,
    owner_user_id,
    target_asset,
    CAST(amount AS TEXT) AS amount,
    currency_code,
    CAST(provider_amount AS TEXT) AS provider_amount,
    provider_currency_code,
    status,
    provider_reference_id,
    account_effect_reference_id,
    TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at,
    TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at
FROM commerce_order_refund_request
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (CAST($3 AS TEXT) IS NULL OR owner_user_id = CAST($3 AS TEXT))
  AND id = CAST($4 AS TEXT)
LIMIT 1
"#;

const LOAD_WITHDRAWAL_REQUEST_BY_ID: &str = r#"
SELECT
    id,
    request_no,
    owner_user_id,
    target_asset,
    CAST(amount AS TEXT) AS amount,
    currency_code,
    CAST(provider_amount AS TEXT) AS provider_amount,
    provider_currency_code,
    status,
    provider_reference_id,
    account_effect_reference_id,
    TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at,
    TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at
FROM commerce_order_withdrawal_request
WHERE tenant_id = CAST($1 AS TEXT)
  AND organization_id = CAST($2 AS TEXT)
  AND (CAST($3 AS TEXT) IS NULL OR owner_user_id = CAST($3 AS TEXT))
  AND id = CAST($4 AS TEXT)
LIMIT 1
"#;

impl PostgresCommerceRechargeStore {
    pub async fn list_account_value_packages(
        &self,
        query: AccountValueCatalogListQuery,
    ) -> Result<AccountValuePackageListPage, CommerceServiceError> {
        let target_asset = query.target_asset.map(|value| value.as_str().to_string());
        let rows = sqlx::query(LIST_ACCOUNT_VALUE_PACKAGES)
            .bind(&query.tenant_id)
            .bind(concrete_organization_scope(
            query.organization_id.as_deref(),
        ))
            .bind(target_asset.as_deref())
            .bind(query.status.as_deref())
            .bind(query.limit())
            .bind(query.offset())
            .fetch_all(self.pool())
            .await
            .map_err(|error| store_error("failed to list account value packages", error))?;
        let total = rows.first().map(total_count_cell).unwrap_or(0);
        let items = rows
            .iter()
            .map(map_account_value_package)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AccountValuePackageListPage {
            items,
            page: query.page,
            page_size: query.page_size,
            total,
        })
    }

    pub async fn upsert_account_value_package(
        &self,
        command: UpsertAccountValuePackageCommand,
    ) -> Result<AccountValuePackageItem, CommerceServiceError> {
        if let Some(item) = self
            .load_account_value_package_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.idempotency_key,
            )
            .await?
        {
            return Ok(item);
        }

        let package_id = command
            .package_id
            .clone()
            .unwrap_or_else(crate::entity_identity::next_snowflake_id);
        let now = current_command_timestamp();
        let mut tx =
            self.pool().begin().await.map_err(|error| {
                store_error("failed to begin account value package upsert", error)
            })?;
        let updated = sqlx::query(
            r#"
            UPDATE commerce_account_value_package
            SET display_name = $1,
                target_asset = $2,
                grant_amount = CAST($3 AS NUMERIC),
                bonus_amount = CAST($4 AS NUMERIC),
                price_amount = CAST($5 AS NUMERIC),
                currency_code = $6,
                status = $7,
                sort_weight = $8,
                valid_from = $9,
                valid_to = $10,
                request_no = $11,
                idempotency_key = $12,
                updated_at = CAST($13 AS TIMESTAMPTZ),
                retired_at = CASE WHEN $14 = 'retired' THEN COALESCE(retired_at, CAST($15 AS TIMESTAMPTZ)) ELSE NULL END
            WHERE tenant_id = CAST($16 AS TEXT)
              AND organization_id = CAST($17 AS TEXT)
              AND (id = CAST($18 AS TEXT) OR package_code = CAST($19 AS TEXT))
            "#,
        )
        .bind(&command.display_name)
        .bind(command.target_asset.as_str())
        .bind(command.grant_amount.as_str())
        .bind(command.bonus_amount.as_str())
        .bind(command.price_amount.as_str())
        .bind(&command.currency_code)
        .bind(&command.status)
        .bind(command.sort_weight)
        .bind(command.valid_from.as_deref())
        .bind(command.valid_to.as_deref())
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&command.status)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&package_id)
        .bind(&command.package_code)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to update account value package", error))?
        .rows_affected();

        if updated == 0 {
            sqlx::query(
                r#"
                INSERT INTO commerce_account_value_package
                    (id, tenant_id, organization_id, package_code, display_name, target_asset,
                     grant_amount, bonus_amount, price_amount, currency_code, status, sort_weight,
                     valid_from, valid_to, request_no, idempotency_key, created_at, updated_at,
                     retired_at)
                VALUES
                    ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), $4, $5, $6, CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), CAST($9 AS NUMERIC), $10, $11,
                     $12, $13, $14, $15, $16, CAST($17 AS TIMESTAMPTZ), CAST($18 AS TIMESTAMPTZ),
                     CASE WHEN $19 = 'retired' THEN CAST($20 AS TIMESTAMPTZ) ELSE NULL END)
                "#,
            )
            .bind(&package_id)
            .bind(&command.tenant_id)
            .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
            .bind(&command.package_code)
            .bind(&command.display_name)
            .bind(command.target_asset.as_str())
            .bind(command.grant_amount.as_str())
            .bind(command.bonus_amount.as_str())
            .bind(command.price_amount.as_str())
            .bind(&command.currency_code)
            .bind(&command.status)
            .bind(command.sort_weight)
            .bind(command.valid_from.as_deref())
            .bind(command.valid_to.as_deref())
            .bind(&command.request_no)
            .bind(&command.idempotency_key)
            .bind(&now)
            .bind(&now)
            .bind(&command.status)
            .bind(&now)
            .execute(&mut *tx)
            .await
            .map_err(|error| store_error("failed to insert account value package", error))?;
        }

        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit account value package upsert", error))?;
        self.load_account_value_package_by_id_or_code(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &package_id,
            &command.package_code,
        )
        .await?
        .ok_or_else(|| CommerceServiceError::storage("account value package was not persisted"))
    }

    pub async fn retire_account_value_package(
        &self,
        command: RetireAccountValuePackageCommand,
    ) -> Result<(), CommerceServiceError> {
        if self
            .load_account_value_package_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.idempotency_key,
            )
            .await?
            .is_some()
        {
            return Ok(());
        }
        let now = current_command_timestamp();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_account_value_package
            SET status = 'retired',
                request_no = $1,
                idempotency_key = $2,
                retired_at = COALESCE(retired_at, CAST($3 AS TIMESTAMPTZ)),
                updated_at = CAST($4 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($5 AS TEXT)
              AND organization_id = CAST($6 AS TEXT)
              AND id = CAST($7 AS TEXT)
            "#,
        )
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.package_id)
        .execute(self.pool())
        .await
        .map_err(|error| store_error("failed to retire account value package", error))?
        .rows_affected();
        if updated == 0 {
            return Err(CommerceServiceError::not_found(
                "account value package was not found",
            ));
        }
        Ok(())
    }

    pub async fn list_token_bank_plans(
        &self,
        query: AccountValueCatalogListQuery,
    ) -> Result<TokenBankPlanListPage, CommerceServiceError> {
        let status = query.status.as_deref().or(Some("active"));
        let rows = sqlx::query(LIST_TOKEN_BANK_PLANS)
            .bind(&query.tenant_id)
            .bind(concrete_organization_scope(
            query.organization_id.as_deref(),
        ))
            .bind(status)
            .bind(query.limit())
            .bind(query.offset())
            .fetch_all(self.pool())
            .await
            .map_err(|error| store_error("failed to list Token Bank plans", error))?;
        let total = rows.first().map(total_count_cell).unwrap_or(0);
        let items = rows
            .iter()
            .map(map_token_bank_plan)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(TokenBankPlanListPage {
            items,
            page: query.page,
            page_size: query.page_size,
            total,
        })
    }

    pub async fn upsert_token_bank_plan(
        &self,
        command: UpsertTokenBankPlanCommand,
    ) -> Result<TokenBankPlanItem, CommerceServiceError> {
        if let Some(item) = self
            .load_token_bank_plan_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.idempotency_key,
            )
            .await?
        {
            return Ok(item);
        }
        let now = current_command_timestamp();
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|error| store_error("failed to begin Token Bank plan upsert", error))?;
        let updated = sqlx::query(
            r#"
            UPDATE commerce_token_bank_plan
            SET display_name = $1,
                plan_period = $2,
                grant_amount = CAST($3 AS NUMERIC),
                bonus_amount = CAST($4 AS NUMERIC),
                price_amount = CAST($5 AS NUMERIC),
                currency_code = $6,
                renewal_policy = $7,
                status = $8,
                sort_weight = $9,
                request_no = $10,
                idempotency_key = $11,
                updated_at = CAST($12 AS TIMESTAMPTZ),
                retired_at = CASE WHEN $13 = 'retired' THEN COALESCE(retired_at, CAST($14 AS TIMESTAMPTZ)) ELSE NULL END
            WHERE tenant_id = CAST($15 AS TEXT)
              AND organization_id = CAST($16 AS TEXT)
              AND plan_code = CAST($17 AS TEXT)
            "#,
        )
        .bind(&command.display_name)
        .bind(command.plan_period.as_str())
        .bind(command.grant_amount.as_str())
        .bind(command.bonus_amount.as_str())
        .bind(command.price_amount.as_str())
        .bind(&command.currency_code)
        .bind(&command.renewal_policy)
        .bind(&command.status)
        .bind(command.sort_weight)
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&command.status)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.plan_code)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to update Token Bank plan", error))?
        .rows_affected();

        if updated == 0 {
            sqlx::query(
                r#"
                INSERT INTO commerce_token_bank_plan
                    (id, tenant_id, organization_id, plan_code, display_name, plan_period,
                     grant_amount, bonus_amount, price_amount, currency_code, renewal_policy,
                     status, sort_weight, request_no, idempotency_key, created_at, updated_at,
                     retired_at)
                VALUES
                    ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), $4, $5, $6, CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), CAST($9 AS NUMERIC), $10, $11,
                     $12, $13, $14, $15, CAST($16 AS TIMESTAMPTZ), CAST($17 AS TIMESTAMPTZ), CASE WHEN $18 = 'retired' THEN CAST($19 AS TIMESTAMPTZ) ELSE NULL END)
                "#,
            )
            .bind(crate::entity_identity::next_snowflake_id())
            .bind(&command.tenant_id)
            .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
            .bind(&command.plan_code)
            .bind(&command.display_name)
            .bind(command.plan_period.as_str())
            .bind(command.grant_amount.as_str())
            .bind(command.bonus_amount.as_str())
            .bind(command.price_amount.as_str())
            .bind(&command.currency_code)
            .bind(&command.renewal_policy)
            .bind(&command.status)
            .bind(command.sort_weight)
            .bind(&command.request_no)
            .bind(&command.idempotency_key)
            .bind(&now)
            .bind(&now)
            .bind(&command.status)
            .bind(&now)
            .execute(&mut *tx)
            .await
            .map_err(|error| store_error("failed to insert Token Bank plan", error))?;
        }

        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit Token Bank plan upsert", error))?;
        self.load_token_bank_plan_by_code(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.plan_code,
        )
        .await?
        .ok_or_else(|| CommerceServiceError::storage("Token Bank plan was not persisted"))
    }

    pub async fn retire_token_bank_plan(
        &self,
        command: RetireTokenBankPlanCommand,
    ) -> Result<(), CommerceServiceError> {
        if self
            .load_token_bank_plan_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.idempotency_key,
            )
            .await?
            .is_some()
        {
            return Ok(());
        }
        let now = current_command_timestamp();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_token_bank_plan
            SET status = 'retired',
                request_no = $1,
                idempotency_key = $2,
                retired_at = COALESCE(retired_at, CAST($3 AS TIMESTAMPTZ)),
                updated_at = CAST($4 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($5 AS TEXT)
              AND organization_id = CAST($6 AS TEXT)
              AND plan_code = CAST($7 AS TEXT)
            "#,
        )
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.plan_code)
        .execute(self.pool())
        .await
        .map_err(|error| store_error("failed to retire Token Bank plan", error))?
        .rows_affected();
        if updated == 0 {
            return Err(CommerceServiceError::not_found(
                "Token Bank plan was not found",
            ));
        }
        Ok(())
    }

    /// Owner-surface refund request creation.
    ///
    /// 退款申请仅对已支付订单开放（行业订单中心一致性：未支付/已取消/
    /// 已关闭/已过期的订单不可发起资金退款）。资金安全与管理侧同一条
    /// 原子路径：订单维度 advisory 锁 + `INSERT ... SELECT` 内联
    /// 已支付与累计退款上限谓词，创建侧即完成超付预约。
    pub async fn create_order_refund_request(
        &self,
        command: CreateOrderRefundRequestCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        self.create_refund_request_within_bounds(command).await
    }

    /// Single atomic money-safety path for refund request creation.
    ///
    /// The per-order advisory transaction lock serializes concurrent creators
    /// (the `CREATE`/`RETRY` free status words book the in-flight amount back
    /// into the bound when a request ends `rejected`/`provider_refund_failed`),
    /// and the `INSERT ... SELECT` evaluates the paid-order and
    /// `payable >= in-flight + this refund` predicates in the same statement,
    /// so no interleaving can commit an over-refund reservation.
    async fn create_refund_request_within_bounds(
        &self,
        command: CreateOrderRefundRequestCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        if let Some(view) = self
            .load_refund_request_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.owner_user_id,
                &command.idempotency_key,
            )
            .await?
        {
            self.validate_refund_request_replay(&command, &view).await?;
            return Ok(view);
        }

        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|error| store_error("failed to begin refund request creation", error))?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!(
                "refund-bounds:{}:{}",
                command.tenant_id, command.original_order_id
            ))
            .execute(&mut *tx)
            .await
            .map_err(|error| store_error("failed to lock refund bounds", error))?;
        ensure_refund_request_matches_original_order(
            &mut tx,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.original_order_id,
            command.target_asset,
            &command.amount,
            &command.currency_code,
        )
        .await?;

        let now = current_command_timestamp();
        let inserted = sqlx::query(
            r#"
            INSERT INTO commerce_order_refund_request
                (id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
                 target_asset, amount, currency_code, provider_amount, provider_currency_code,
                 status, reason_code, reason_detail, review_comment, provider_reference_id,
                 account_effect_reference_id, idempotency_key, created_at, updated_at)
            SELECT
                $1, CAST($2 AS TEXT), CAST($3 AS TEXT), $4, $5, CAST($6 AS TEXT), $7,
                CAST($8 AS NUMERIC), $9, CAST($10 AS NUMERIC), $11, 'requested', $12, $13,
                NULL, NULL, NULL, CAST($14 AS TEXT), CAST($15 AS TIMESTAMPTZ), CAST($16 AS TIMESTAMPTZ)
            FROM commerce_order o
            WHERE o.tenant_id = CAST($2 AS TEXT)
              AND o.organization_id = CAST($3 AS TEXT)
              AND o.owner_user_id = CAST($6 AS TEXT)
              AND o.id = CAST($5 AS TEXT)
              AND LOWER(COALESCE(o.payment_status, '')) IN ('success', 'succeeded', 'paid')
              AND COALESCE((
                    SELECT b.payable_amount FROM commerce_order_amount_breakdown b
                    WHERE b.tenant_id = o.tenant_id
                      AND b.organization_id = o.organization_id
                      AND b.order_id = o.id
                      AND b.allocation_type = 'order_total'
                    LIMIT 1
                  ), '0')::NUMERIC
                  >= COALESCE((
                    SELECT SUM(CAST(r.amount AS NUMERIC)) FROM commerce_order_refund_request r
                    WHERE r.tenant_id = o.tenant_id
                      AND r.organization_id = o.organization_id
                      AND r.original_order_id = o.id
                      AND r.status NOT IN ('rejected', 'provider_refund_failed')
                  ), 0) + CAST($8 AS NUMERIC)
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(&command.refund_request_id)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_no)
        .bind(&command.original_order_id)
        .bind(&command.owner_user_id)
        .bind(command.target_asset.as_str())
        .bind(command.amount.as_str())
        .bind(&command.currency_code)
        .bind(command.provider_amount.as_ref().map(CommerceMoney::as_str))
        .bind(command.provider_currency_code.as_deref())
        .bind(command.reason_code.as_deref())
        .bind(command.reason_detail.as_deref())
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to create refund request", error))?
        .rows_affected();

        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit refund request creation", error))?;

        if inserted == 0 {
            // Zero rows means exactly one of: idempotency replay, order not
            // found, order not paid, or the cumulative bound was exceeded.
            // Disambiguate with the same messages the pre-checks produced.
            if let Some(view) = self
                .load_refund_request_by_idempotency(
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &command.owner_user_id,
                    &command.idempotency_key,
                )
                .await?
            {
                self.validate_refund_request_replay(&command, &view).await?;
                return Ok(view);
            }
            return Err(self.classify_refund_request_rejection(&command).await);
        }

        self.retrieve_order_refund_request(AccountValueRequestDetailQuery {
            tenant_id: command.tenant_id,
            organization_id: command.organization_id,
            owner_user_id: Some(command.owner_user_id),
            subject: Some(AccountValueOrderSubject::RefundRequest),
            request_id: command.refund_request_id,
        })
        .await?
        .ok_or_else(|| CommerceServiceError::storage("refund request was not persisted"))
    }

    /// Explains a rejected refund creation with the same precision as the
    /// legacy pre-checks: order existence, payment state, then bounds.
    async fn classify_refund_request_rejection(
        &self,
        command: &CreateOrderRefundRequestCommand,
    ) -> CommerceServiceError {
        let row = sqlx::query(
            r#"
            SELECT
                COALESCE(NULLIF(o.payment_status, ''), 'none') AS payment_status,
                COALESCE((
                    SELECT b.payable_amount FROM commerce_order_amount_breakdown b
                    WHERE b.tenant_id = o.tenant_id
                      AND b.organization_id = o.organization_id
                      AND b.order_id = o.id
                      AND b.allocation_type = 'order_total'
                    LIMIT 1
                ), '0')::NUMERIC
                >= COALESCE((
                    SELECT SUM(CAST(r.amount AS NUMERIC)) FROM commerce_order_refund_request r
                    WHERE r.tenant_id = o.tenant_id
                      AND r.organization_id = o.organization_id
                      AND r.original_order_id = o.id
                      AND r.status NOT IN ('rejected', 'provider_refund_failed')
                ), 0) + CAST($4 AS NUMERIC) AS within_refund_bounds
            FROM commerce_order o
            WHERE o.tenant_id = CAST($1 AS TEXT)
              AND o.organization_id = CAST($2 AS TEXT)
              AND o.id = CAST($3 AS TEXT)
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.original_order_id)
        .bind(command.amount.as_str())
        .fetch_optional(self.pool())
        .await;

        let Ok(Some(row)) = row else {
            return CommerceServiceError::not_found("order was not found for refund request");
        };
        let payment_status = row.get::<String, _>("payment_status");
        if !matches!(
            payment_status.trim().to_ascii_lowercase().as_str(),
            "success" | "succeeded" | "paid"
        ) {
            return CommerceServiceError::conflict(
                "order is not paid; refund requests require a paid order",
            );
        }
        if !row.get::<bool, _>("within_refund_bounds") {
            return CommerceServiceError::conflict(
                "refund amount exceeds the remaining refundable amount of the order",
            );
        }
        CommerceServiceError::storage(
            "refund request was not created; concurrent state changed during creation",
        )
    }

    /// Admin-surface refund request creation.
    ///
    /// Safety contract against duplicate and over-refunds:
    /// 1. Replaying the same Idempotency-Key returns the persisted request
    ///    (idempotent replay validation first).
    /// 2. Creation runs inside one transaction guarded by a per-order
    ///    advisory lock, so concurrent creators cannot interleave between the
    ///    cumulative-in-flight bound check and the insert.
    /// 3. The order must be paid and `paid >= in-flight refunds + this
    ///    refund` is evaluated in the same atomic `INSERT ... SELECT`.
    /// 4. `ON CONFLICT DO NOTHING` keeps the idempotency key unique at the
    ///    database level.
    pub async fn create_admin_order_refund_request(
        &self,
        command: CreateOrderRefundRequestCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        self.create_refund_request_within_bounds(command).await
    }

    pub async fn list_order_refund_requests(
        &self,
        query: AccountValueRequestListQuery,
    ) -> Result<AccountValueRequestListPage, CommerceServiceError> {
        let rows = sqlx::query(LIST_REFUND_REQUESTS)
            .bind(&query.tenant_id)
            .bind(concrete_organization_scope(
            query.organization_id.as_deref(),
        ))
            .bind(query.owner_user_id.as_deref())
            .bind(query.status.as_deref())
            .bind(query.limit())
            .bind(query.offset())
            .fetch_all(self.pool())
            .await
            .map_err(|error| store_error("failed to list refund requests", error))?;
        let total = rows.first().map(total_count_cell).unwrap_or(0);
        let items = rows
            .iter()
            .map(map_refund_request)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AccountValueRequestListPage {
            items,
            page: query.page,
            page_size: query.page_size,
            total,
        })
    }

    pub async fn retrieve_order_refund_request(
        &self,
        query: AccountValueRequestDetailQuery,
    ) -> Result<Option<AccountValueRequestView>, CommerceServiceError> {
        let row = sqlx::query(LOAD_REFUND_REQUEST_BY_ID)
            .bind(&query.tenant_id)
            .bind(concrete_organization_scope(
            query.organization_id.as_deref(),
        ))
            .bind(query.owner_user_id.as_deref())
            .bind(&query.request_id)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to retrieve refund request", error))?;
        row.as_ref().map(map_refund_request).transpose()
    }

    pub async fn create_cash_withdrawal_request(
        &self,
        command: CreateCashWithdrawalRequestCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        if let Some(view) = self
            .load_withdrawal_request_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.owner_user_id,
                &command.idempotency_key,
            )
            .await?
        {
            self.validate_withdrawal_request_replay(&command, &view)
                .await?;
            return Ok(view);
        }
        let now = current_command_timestamp();
        let inserted = sqlx::query(
            r#"
            INSERT INTO commerce_order_withdrawal_request
                (id, tenant_id, organization_id, request_no, owner_user_id, target_asset, amount,
                 currency_code, provider_amount, provider_currency_code, status, payout_method,
                 payout_account_ref, reason_code, review_comment, provider_reference_id,
                 account_effect_reference_id, idempotency_key, created_at, updated_at)
            VALUES
                ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), $4, CAST($5 AS TEXT), $6,
                 CAST($7 AS NUMERIC), $8, CAST($9 AS NUMERIC), $10, 'requested', $11, $12, $13,
                 NULL, NULL, NULL, $14,
                 CAST($15 AS TIMESTAMPTZ), CAST($16 AS TIMESTAMPTZ))
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(&command.withdrawal_request_id)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_no)
        .bind(&command.owner_user_id)
        .bind(command.asset.as_str())
        .bind(command.amount.as_str())
        .bind(&command.currency_code)
        .bind(command.provider_amount.as_ref().map(CommerceMoney::as_str))
        .bind(command.provider_currency_code.as_deref())
        .bind(command.payout_method.as_deref())
        .bind(command.payout_account_ref.as_deref())
        .bind(command.reason_code.as_deref())
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&now)
        .execute(self.pool())
        .await
        .map_err(|error| store_error("failed to create withdrawal request", error))?
        .rows_affected();
        if inserted == 0 {
            let view = self
                .load_withdrawal_request_by_idempotency(
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &command.owner_user_id,
                    &command.idempotency_key,
                )
                .await?
                .ok_or_else(|| {
                    CommerceServiceError::storage(
                        "withdrawal request idempotency conflict has no persisted request",
                    )
                })?;
            self.validate_withdrawal_request_replay(&command, &view)
                .await?;
            return Ok(view);
        }
        self.retrieve_cash_withdrawal_request(AccountValueRequestDetailQuery {
            tenant_id: command.tenant_id,
            organization_id: command.organization_id,
            owner_user_id: Some(command.owner_user_id),
            subject: Some(AccountValueOrderSubject::CashWithdrawal),
            request_id: command.withdrawal_request_id,
        })
        .await?
        .ok_or_else(|| CommerceServiceError::storage("withdrawal request was not persisted"))
    }

    pub async fn list_cash_withdrawal_requests(
        &self,
        query: AccountValueRequestListQuery,
    ) -> Result<AccountValueRequestListPage, CommerceServiceError> {
        let rows = sqlx::query(LIST_WITHDRAWAL_REQUESTS)
            .bind(&query.tenant_id)
            .bind(concrete_organization_scope(
            query.organization_id.as_deref(),
        ))
            .bind(query.owner_user_id.as_deref())
            .bind(query.status.as_deref())
            .bind(query.limit())
            .bind(query.offset())
            .fetch_all(self.pool())
            .await
            .map_err(|error| store_error("failed to list withdrawal requests", error))?;
        let total = rows.first().map(total_count_cell).unwrap_or(0);
        let items = rows
            .iter()
            .map(map_withdrawal_request)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AccountValueRequestListPage {
            items,
            page: query.page,
            page_size: query.page_size,
            total,
        })
    }

    pub async fn retrieve_cash_withdrawal_request(
        &self,
        query: AccountValueRequestDetailQuery,
    ) -> Result<Option<AccountValueRequestView>, CommerceServiceError> {
        let row = sqlx::query(LOAD_WITHDRAWAL_REQUEST_BY_ID)
            .bind(&query.tenant_id)
            .bind(concrete_organization_scope(
            query.organization_id.as_deref(),
        ))
            .bind(query.owner_user_id.as_deref())
            .bind(&query.request_id)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to retrieve withdrawal request", error))?;
        row.as_ref().map(map_withdrawal_request).transpose()
    }

    async fn update_account_value_request_status(
        &self,
        command: AccountValueRequestStatusCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        match command.subject {
            AccountValueOrderSubject::RefundRequest => {
                self.update_refund_request_status(command).await
            }
            AccountValueOrderSubject::CashWithdrawal => {
                self.update_withdrawal_request_status(command).await
            }
            _ => Err(CommerceServiceError::validation(
                "unsupported account value request subject",
            )),
        }
    }

    pub async fn create_account_recharge_order(
        &self,
        command: CreateAccountRechargeOrderCommand,
    ) -> Result<CreateAccountRechargeOrderOutcome, CommerceServiceError> {
        let request_fingerprint = account_value_recharge_request_fingerprint(&command);
        // Resolve the operator-configured H5 payment domain before any database
        // work so a masked/misconfigured setting fails before an order exists.
        let cashier_base_url = crate::payment_domain_bridge::resolve_h5_cashier_base_url(
            &self.pool(),
            &command.tenant_id,
            command.organization_id.as_deref(),
        )
        .await?;
        if let Some(outcome) = self
            .load_account_value_order_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.owner_user_id,
                &command.idempotency_key,
            )
            .await?
        {
            let persisted_fingerprint = self
                .load_account_value_order_fingerprint_by_idempotency_key(
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &command.owner_user_id,
                    &command.idempotency_key,
                )
                .await?;
            ensure_optional_request_fingerprint_matches(
                persisted_fingerprint.as_deref(),
                &request_fingerprint,
            )?;
            return Ok(with_account_value_cashier_deep_link(
                outcome,
                cashier_base_url.as_deref(),
            ));
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|error| store_error("failed to begin account recharge order", error))?;
        if let Err(error) =
            insert_account_value_order(&mut tx, &command, false, None, &request_fingerprint).await
        {
            if error.kind() == &sdkwork_contract_service::CommerceServiceErrorKind::Conflict {
                // A concurrent request with the same idempotency key won the
                // unique `commerce_order` insert. Replay the persisted winner
                // only when its fingerprint proves the request is identical.
                let _ = tx.rollback().await;
                if let Some(outcome) = self
                    .load_account_value_order_by_idempotency(
                        &command.tenant_id,
                        command.organization_id.as_deref(),
                        &command.owner_user_id,
                        &command.idempotency_key,
                    )
                    .await?
                {
                    let persisted_fingerprint = self
                        .load_account_value_order_fingerprint_by_idempotency_key(
                            &command.tenant_id,
                            command.organization_id.as_deref(),
                            &command.owner_user_id,
                            &command.idempotency_key,
                        )
                        .await?;
                    ensure_optional_request_fingerprint_matches(
                        persisted_fingerprint.as_deref(),
                        &request_fingerprint,
                    )?;
                    return Ok(with_account_value_cashier_deep_link(
                        outcome,
                        cashier_base_url.as_deref(),
                    ));
                }
            }
            return Err(error);
        }
        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit account recharge order", error))?;
        Ok(with_account_value_cashier_deep_link(
            account_value_order_outcome_from_command(&command),
            cashier_base_url.as_deref(),
        ))
    }

    pub async fn create_coupon_recharge_order(
        &self,
        command: CreateCouponRechargeOrderCommand,
    ) -> Result<CreateAccountRechargeOrderOutcome, CommerceServiceError> {
        let request_fingerprint = coupon_recharge_request_fingerprint(&command);
        if let Some(outcome) = self
            .load_account_value_order_by_idempotency(
                &command.tenant_id,
                command.organization_id.as_deref(),
                &command.owner_user_id,
                &command.idempotency_key,
            )
            .await?
        {
            let persisted_fingerprint = self
                .load_account_value_order_fingerprint_by_idempotency_key(
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &command.owner_user_id,
                    &command.idempotency_key,
                )
                .await?;
            ensure_optional_request_fingerprint_matches(
                persisted_fingerprint.as_deref(),
                &request_fingerprint,
            )?;
            return Ok(outcome);
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|error| store_error("failed to begin coupon recharge order", error))?;
        match insert_coupon_recharge_order(&mut tx, &command, &request_fingerprint).await {
            Ok(()) => {}
            Err(error)
                if error.kind()
                    == &sdkwork_contract_service::CommerceServiceErrorKind::Conflict =>
            {
                // A concurrent request with the same idempotency key won the
                // unique `commerce_order` insert. Roll back this attempt and
                // return the persisted winner instead of failing the replay:
                // fulfilment then targets that order, whose coupon redemption
                // idempotency key is the order id, so no second coupon can be
                // consumed.
                let _ = tx.rollback().await;
                if let Some(outcome) = self
                    .load_account_value_order_by_idempotency(
                        &command.tenant_id,
                        command.organization_id.as_deref(),
                        &command.owner_user_id,
                        &command.idempotency_key,
                    )
                    .await?
                {
                    let persisted_fingerprint = self
                        .load_account_value_order_fingerprint_by_idempotency_key(
                            &command.tenant_id,
                            command.organization_id.as_deref(),
                            &command.owner_user_id,
                            &command.idempotency_key,
                        )
                        .await?;
                    ensure_optional_request_fingerprint_matches(
                        persisted_fingerprint.as_deref(),
                        &request_fingerprint,
                    )?;
                    return Ok(outcome);
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        }
        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit coupon recharge order", error))?;
        Ok(coupon_order_outcome_from_command(&command))
    }

    async fn load_account_value_package_by_idempotency(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Option<AccountValuePackageItem>, CommerceServiceError> {
        let row = sqlx::query(LOAD_ACCOUNT_VALUE_PACKAGE_BY_IDEMPOTENCY)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(idempotency_key)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| {
                store_error("failed to load account value package idempotency", error)
            })?;
        row.as_ref().map(map_account_value_package).transpose()
    }

    pub(crate) async fn load_account_value_package_by_id_or_code(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        package_id: &str,
        package_code: &str,
    ) -> Result<Option<AccountValuePackageItem>, CommerceServiceError> {
        let row = sqlx::query(LOAD_ACCOUNT_VALUE_PACKAGE_BY_ID_OR_CODE)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(package_id)
            .bind(package_code)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to load account value package", error))?;
        row.as_ref().map(map_account_value_package).transpose()
    }

    async fn load_token_bank_plan_by_idempotency(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Option<TokenBankPlanItem>, CommerceServiceError> {
        let row = sqlx::query(LOAD_TOKEN_BANK_PLAN_BY_IDEMPOTENCY)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(idempotency_key)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to load Token Bank plan idempotency", error))?;
        row.as_ref().map(map_token_bank_plan).transpose()
    }

    pub(crate) async fn load_token_bank_plan_by_code(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        plan_code: &str,
    ) -> Result<Option<TokenBankPlanItem>, CommerceServiceError> {
        let row = sqlx::query(LOAD_TOKEN_BANK_PLAN_BY_CODE)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(plan_code)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to load Token Bank plan", error))?;
        row.as_ref().map(map_token_bank_plan).transpose()
    }

    async fn load_refund_request_by_idempotency(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        idempotency_key: &str,
    ) -> Result<Option<AccountValueRequestView>, CommerceServiceError> {
        let row = sqlx::query(LOAD_REFUND_REQUEST_BY_IDEMPOTENCY)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(owner_user_id)
            .bind(idempotency_key)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to load refund request idempotency", error))?;
        row.as_ref().map(map_refund_request).transpose()
    }

    async fn validate_refund_request_replay(
        &self,
        command: &CreateOrderRefundRequestCommand,
        view: &AccountValueRequestView,
    ) -> Result<(), CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT reason_code, reason_detail
            FROM commerce_order_refund_request
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND id = CAST($4 AS TEXT)
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&view.request_id)
        .fetch_optional(self.pool())
        .await
        .map_err(|error| store_error("failed to validate refund idempotency replay", error))?
        .ok_or_else(|| CommerceServiceError::storage("refund idempotency replay was not found"))?;
        let matches = view.request_id == command.refund_request_id
            && view.original_order_id.as_deref() == Some(command.original_order_id.as_str())
            && view.owner_user_id == command.owner_user_id
            && view.target_asset == command.target_asset
            && view.amount == command.amount
            && view.currency_code == command.currency_code
            && view.provider_amount == command.provider_amount
            && view.provider_currency_code == command.provider_currency_code
            && row
                .try_get::<Option<String>, _>("reason_code")
                .ok()
                .flatten()
                == command.reason_code
            && row
                .try_get::<Option<String>, _>("reason_detail")
                .ok()
                .flatten()
                == command.reason_detail;
        if !matches {
            return Err(CommerceServiceError::conflict(
                "idempotency key was used with a different refund request",
            ));
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|error| store_error("failed to begin refund replay validation", error))?;
        ensure_refund_request_matches_original_order(
            &mut tx,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.original_order_id,
            command.target_asset,
            &command.amount,
            &command.currency_code,
        )
        .await?;
        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit refund replay validation", error))?;
        Ok(())
    }

    async fn load_withdrawal_request_by_idempotency(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        idempotency_key: &str,
    ) -> Result<Option<AccountValueRequestView>, CommerceServiceError> {
        let row = sqlx::query(LOAD_WITHDRAWAL_REQUEST_BY_IDEMPOTENCY)
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(owner_user_id)
            .bind(idempotency_key)
            .fetch_optional(self.pool())
            .await
            .map_err(|error| store_error("failed to load withdrawal request idempotency", error))?;
        row.as_ref().map(map_withdrawal_request).transpose()
    }

    async fn validate_withdrawal_request_replay(
        &self,
        command: &CreateCashWithdrawalRequestCommand,
        view: &AccountValueRequestView,
    ) -> Result<(), CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT payout_method, payout_account_ref, reason_code
            FROM commerce_order_withdrawal_request
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND id = CAST($4 AS TEXT)
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&view.request_id)
        .fetch_optional(self.pool())
        .await
        .map_err(|error| store_error("failed to validate withdrawal idempotency replay", error))?
        .ok_or_else(|| {
            CommerceServiceError::storage("withdrawal idempotency replay was not found")
        })?;
        let matches = view.request_id == command.withdrawal_request_id
            && view.owner_user_id == command.owner_user_id
            && view.target_asset == command.asset
            && view.amount == command.amount
            && view.currency_code == command.currency_code
            && view.provider_amount == command.provider_amount
            && view.provider_currency_code == command.provider_currency_code
            && row
                .try_get::<Option<String>, _>("payout_method")
                .ok()
                .flatten()
                == command.payout_method
            && row
                .try_get::<Option<String>, _>("payout_account_ref")
                .ok()
                .flatten()
                == command.payout_account_ref
            && row
                .try_get::<Option<String>, _>("reason_code")
                .ok()
                .flatten()
                == command.reason_code;
        if !matches {
            return Err(CommerceServiceError::conflict(
                "idempotency key was used with a different withdrawal request",
            ));
        }
        Ok(())
    }

    /// Terminal refund request states: money movement completed or the
    /// request was cancelled. Store-enforced so no caller (review action,
    /// execution retry, compensation replay) can re-transition them.
    const REFUND_REQUEST_TERMINAL_STATUSES: [&str; 2] = ["refunded", "rejected"];

    async fn update_refund_request_status(
        &self,
        command: AccountValueRequestStatusCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        let now = current_command_timestamp();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_order_refund_request
            SET status = $1,
                reason_code = COALESCE($2, reason_code),
                review_comment = COALESCE($3, review_comment),
                provider_reference_id = COALESCE($4, provider_reference_id),
                account_effect_reference_id = COALESCE($5, account_effect_reference_id),
                request_no = $6,
                idempotency_key = $7,
                updated_at = CAST($8 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($9 AS TEXT)
              AND organization_id = CAST($10 AS TEXT)
              AND id = CAST($11 AS TEXT)
              AND status <> ALL($12)
            "#,
        )
        .bind(&command.status)
        .bind(command.reason_code.as_deref())
        .bind(command.review_comment.as_deref())
        .bind(command.provider_reference_id.as_deref())
        .bind(command.account_effect_reference_id.as_deref())
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_id)
        .bind(
            Self::REFUND_REQUEST_TERMINAL_STATUSES
                .iter()
                .map(|status| status.to_string())
                .collect::<Vec<String>>(),
        )
        .execute(self.pool())
        .await
        .map_err(|error| store_error("failed to update refund request status", error))?
        .rows_affected();
        if updated == 0 {
            self.classify_refund_status_rejection(&command).await?;
        }
        self.retrieve_order_refund_request(AccountValueRequestDetailQuery {
            tenant_id: command.tenant_id,
            organization_id: command.organization_id,
            owner_user_id: None,
            subject: Some(AccountValueOrderSubject::RefundRequest),
            request_id: command.request_id,
        })
        .await?
        .ok_or_else(|| {
            CommerceServiceError::storage("refund request was not persisted after status update")
        })
    }

    /// Zero updated rows for a refund status transition means either the
    /// request does not exist (`not_found`) or it sits in a terminal state
    /// that must not be re-transitioned (`invalid_state`).
    async fn classify_refund_status_rejection(
        &self,
        command: &AccountValueRequestStatusCommand,
    ) -> Result<(), CommerceServiceError> {
        let current = sqlx::query_scalar::<_, String>(
            r#"
            SELECT COALESCE(status, '')
            FROM commerce_order_refund_request
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND id = CAST($3 AS TEXT)
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_id)
        .fetch_optional(self.pool())
        .await
        .map_err(|error| store_error("failed to load refund request status", error))?;
        match current {
            None => Err(CommerceServiceError::not_found(
                "refund request was not found",
            )),
            Some(status) if Self::REFUND_REQUEST_TERMINAL_STATUSES.contains(&status.as_str()) => {
                Err(CommerceServiceError::invalid_state(format!(
                    "refund request already reached terminal status {status}; it cannot be re-transitioned"
                )))
            }
            Some(_) => Err(CommerceServiceError::storage(
                "refund request status transition did not apply",
            )),
        }
    }

    /// Terminal withdrawal request states: payout completed or cancelled.
    const WITHDRAWAL_REQUEST_TERMINAL_STATUSES: [&str; 2] = ["paid_out", "rejected"];

    async fn update_withdrawal_request_status(
        &self,
        command: AccountValueRequestStatusCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        let now = current_command_timestamp();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_order_withdrawal_request
            SET status = $1,
                reason_code = COALESCE($2, reason_code),
                review_comment = COALESCE($3, review_comment),
                provider_reference_id = COALESCE($4, provider_reference_id),
                account_effect_reference_id = COALESCE($5, account_effect_reference_id),
                request_no = $6,
                idempotency_key = $7,
                updated_at = CAST($8 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($9 AS TEXT)
              AND organization_id = CAST($10 AS TEXT)
              AND id = CAST($11 AS TEXT)
              AND status <> ALL($12)
            "#,
        )
        .bind(&command.status)
        .bind(command.reason_code.as_deref())
        .bind(command.review_comment.as_deref())
        .bind(command.provider_reference_id.as_deref())
        .bind(command.account_effect_reference_id.as_deref())
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_id)
        .bind(
            Self::WITHDRAWAL_REQUEST_TERMINAL_STATUSES
                .iter()
                .map(|status| status.to_string())
                .collect::<Vec<String>>(),
        )
        .execute(self.pool())
        .await
        .map_err(|error| store_error("failed to update withdrawal request status", error))?
        .rows_affected();
        if updated == 0 {
            self.classify_withdrawal_status_rejection(&command).await?;
        }
        self.retrieve_cash_withdrawal_request(AccountValueRequestDetailQuery {
            tenant_id: command.tenant_id,
            organization_id: command.organization_id,
            owner_user_id: None,
            subject: Some(AccountValueOrderSubject::CashWithdrawal),
            request_id: command.request_id,
        })
        .await?
        .ok_or_else(|| {
            CommerceServiceError::storage(
                "withdrawal request was not persisted after status update",
            )
        })
    }

    async fn classify_withdrawal_status_rejection(
        &self,
        command: &AccountValueRequestStatusCommand,
    ) -> Result<(), CommerceServiceError> {
        let current = sqlx::query_scalar::<_, String>(
            r#"
            SELECT COALESCE(status, '')
            FROM commerce_order_withdrawal_request
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND id = CAST($3 AS TEXT)
            LIMIT 1
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_id)
        .fetch_optional(self.pool())
        .await
        .map_err(|error| store_error("failed to load withdrawal request status", error))?;
        match current {
            None => Err(CommerceServiceError::not_found(
                "withdrawal request was not found",
            )),
            Some(status)
                if Self::WITHDRAWAL_REQUEST_TERMINAL_STATUSES.contains(&status.as_str()) =>
            {
                Err(CommerceServiceError::invalid_state(format!(
                    "withdrawal request already reached terminal status {status}; it cannot be re-transitioned"
                )))
            }
            Some(_) => Err(CommerceServiceError::storage(
                "withdrawal request status transition did not apply",
            )),
        }
    }

    pub async fn load_account_value_order_by_idempotency(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        idempotency_key: &str,
    ) -> Result<Option<CreateAccountRechargeOrderOutcome>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(organization_id);
        let row = sqlx::query(
            r#"
            SELECT
                o.id AS order_id,
                o.order_no,
                COALESCE(NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'outTradeNo', ''), o.order_no) AS out_trade_no,
                o.subject,
                COALESCE(NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'targetAsset', ''), '') AS target_asset,
                CAST(COALESCE(b.payable_amount, '0') AS TEXT) AS amount,
                CAST(COALESCE(NULLIF(COALESCE(NULLIF(oi.sku_snapshot_json, ''), '{}')::jsonb ->> 'grantAmount', ''), '0') AS TEXT) AS grant_amount,
                o.currency_code,
                o.status
            FROM commerce_order o
            LEFT JOIN commerce_order_item oi
                ON oi.tenant_id = o.tenant_id
               AND oi.organization_id = o.organization_id
               AND oi.order_id = o.id
            LEFT JOIN commerce_order_amount_breakdown b
                ON b.tenant_id = o.tenant_id
               AND b.organization_id = o.organization_id
               AND b.order_id = o.id
               AND b.allocation_type = 'order_total'
            WHERE o.tenant_id = CAST($1 AS TEXT)
              AND o.organization_id = CAST($2 AS TEXT)
              AND o.owner_user_id = CAST($3 AS TEXT)
              AND o.idempotency_key = CAST($4 AS TEXT)
              AND o.subject IN ('token_bank_recharge', 'token_bank_plan_purchase', 'token_bank_plan_renewal', 'account_recharge_package', 'coupon_recharge')
            ORDER BY o.created_at DESC, o.id DESC
            LIMIT 1
            "#,
        )
        .bind(tenant_id)
        .bind(&organization_id)
        .bind(owner_user_id)
        .bind(idempotency_key)
        .fetch_optional(self.pool())
        .await
        .map_err(|error| store_error("failed to load account value order idempotency", error))?;
        row.as_ref()
            .map(map_account_value_order_outcome)
            .transpose()
    }

    /// Loads the persisted request fingerprint for an account-value
    /// idempotency-key replay. `None` means no order exists for the key or the
    /// row predates the fingerprint column; both replay for compatibility.
    async fn load_account_value_order_fingerprint_by_idempotency_key(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        idempotency_key: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let organization_id = normalize_organization_scope(organization_id);
        let fingerprint = sqlx::query_scalar::<_, Option<String>>(
            r#"
            SELECT request_fingerprint
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND idempotency_key = CAST($4 AS TEXT)
              AND subject IN ('token_bank_recharge', 'token_bank_plan_purchase', 'token_bank_plan_renewal', 'account_recharge_package', 'coupon_recharge')
            ORDER BY created_at DESC, id DESC
            LIMIT 1
            "#,
        )
        .bind(tenant_id)
        .bind(&organization_id)
        .bind(owner_user_id)
        .bind(idempotency_key)
        .fetch_optional(self.pool())
        .await
        .map_err(|error| {
            store_error(
                "failed to load account value order request fingerprint",
                error,
            )
        })?;
        Ok(fingerprint.flatten())
    }
}

impl AccountValueRequestExecutionStore for PostgresCommerceRechargeStore {
    fn load_original_order_refund_basis<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> AccountValueFuture<'a, OriginalOrderRefundBasis> {
        let pool = self.pool().clone();
        Box::pin(async move {
            let Some(facts) = load_order_entitlement_refund_facts_postgres(
                &pool,
                tenant_id,
                organization_id,
                order_id,
            )
            .await?
            else {
                return Ok(OriginalOrderRefundBasis::None);
            };
            entitlement_refund_basis(facts)
        })
    }

    fn load_linked_refund_number<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        request_id: &'a str,
    ) -> AccountValueFuture<'a, String> {
        let pool = self.pool().clone();
        Box::pin(async move {
            sqlx::query_scalar::<_, String>(
                r#"
                SELECT c.refund_no
                FROM commerce_refund c
                WHERE c.tenant_id = CAST($1 AS TEXT)
                  AND c.organization_id = CAST($2 AS TEXT)
                  AND c.idempotency_key = 'refund-request:payment-refund:' || CAST($3 AS TEXT)
                  AND c.deleted_at IS NULL
                ORDER BY c.created_at DESC, c.id DESC
                LIMIT 1
                "#,
            )
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(request_id)
            .fetch_optional(&pool)
            .await
            .map_err(|error| store_error("failed to load linked provider refund number", error))?
            .ok_or_else(|| {
                CommerceServiceError::storage(
                "linked provider refund was not found for the settled refund request",
                )
            })
        })
    }

    fn load_original_order_request_no<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> AccountValueFuture<'a, Option<String>> {
        let pool = self.pool().clone();
        Box::pin(async move {
            let request_no = sqlx::query_scalar::<_, Option<String>>(
                r#"
                SELECT request_no
                FROM commerce_order
                WHERE tenant_id = CAST($1 AS TEXT)
                  AND organization_id = CAST($2 AS TEXT)
                  AND id = CAST($3 AS TEXT)
                LIMIT 1
                "#,
            )
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(order_id)
            .fetch_optional(&pool)
            .await
            .map_err(|error| store_error("failed to load original order request number", error))?
            .flatten()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
            Ok(request_no)
        })
    }

    fn load_account_value_request_for_execution<'a>(
        &'a self,
        command: &'a ReviewAccountValueRequestCommand,
    ) -> AccountValueFuture<'a, Option<AccountValueRequestView>> {
        Box::pin(async move {
            match command.subject {
                AccountValueOrderSubject::RefundRequest => {
                    self.retrieve_order_refund_request(AccountValueRequestDetailQuery {
                        tenant_id: command.tenant_id.clone(),
                        organization_id: command.organization_id.clone(),
                        owner_user_id: None,
                        subject: Some(AccountValueOrderSubject::RefundRequest),
                        request_id: command.request_id.clone(),
                    })
                    .await
                }
                AccountValueOrderSubject::CashWithdrawal => {
                    self.retrieve_cash_withdrawal_request(AccountValueRequestDetailQuery {
                        tenant_id: command.tenant_id.clone(),
                        organization_id: command.organization_id.clone(),
                        owner_user_id: None,
                        subject: Some(AccountValueOrderSubject::CashWithdrawal),
                        request_id: command.request_id.clone(),
                    })
                    .await
                }
                _ => Err(CommerceServiceError::validation(
                    "unsupported account value request subject",
                )),
            }
        })
    }

    fn mark_account_value_request_status<'a>(
        &'a self,
        command: AccountValueRequestStatusCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        Box::pin(async move { self.update_account_value_request_status(command).await })
    }

    fn mark_owner_order_refunded<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        owner_user_id: &'a str,
        order_id: &'a str,
        refund_status: &'a str,
    ) -> AccountValueFuture<'a, ()> {
        let pool = self.pool().clone();
        Box::pin(async move {
            mark_owner_order_refund_status_postgres(
                &pool,
                tenant_id,
                organization_id,
                owner_user_id,
                order_id,
                refund_status,
            )
            .await?;
            Ok(())
        })
    }

    fn settle_entitlement_refund<'a>(
        &'a self,
        command: EntitlementRefundSettlementCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        Box::pin(async move { self.settle_order_entitlement_refund(command).await })
    }

    fn record_entitlement_refund_progress<'a>(
        &'a self,
        command: EntitlementRefundProgressCommand,
    ) -> AccountValueFuture<'a, ()> {
        Box::pin(async move { self.record_order_entitlement_refund_progress(command).await })
    }

    fn load_membership_seat_shrink_refund_basis<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        request_id: &'a str,
    ) -> AccountValueFuture<'a, Option<sdkwork_order_service::MembershipSeatShrinkRefundBasis>>
    {
        let pool = self.pool().clone();
        Box::pin(async move {
            crate::membership_seat_shrink::load_membership_seat_shrink_refund_basis(
                &pool,
                tenant_id,
                organization_id,
                request_id,
            )
            .await
        })
    }

    fn begin_membership_seat_shrink_refund_execution<'a>(
        &'a self,
        command: sdkwork_order_service::MembershipSeatShrinkRefundBeginCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        let pool = self.pool().clone();
        Box::pin(async move {
            crate::membership_seat_shrink::begin_membership_seat_shrink_refund_execution(
                &pool, command,
            )
            .await
        })
    }

    fn record_membership_seat_shrink_refund_outcome<'a>(
        &'a self,
        command: sdkwork_order_service::MembershipSeatShrinkRefundOutcomeCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        let pool = self.pool().clone();
        Box::pin(async move {
            crate::membership_seat_shrink::record_membership_seat_shrink_refund_outcome(
                &pool, command,
            )
            .await
        })
    }

    fn settle_membership_seat_shrink_refund<'a>(
        &'a self,
        command: sdkwork_order_service::MembershipSeatShrinkRefundSettlementCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        let pool = self.pool().clone();
        Box::pin(async move {
            crate::membership_seat_shrink::settle_membership_seat_shrink_refund(&pool, command)
                .await
        })
    }
}

const ENTITLEMENT_REFUND_SUCCEEDED_EVENT_TYPE: &str = "entitlement_refund_succeeded";
const ENTITLEMENT_REFUND_PROGRESS_EVENT_TYPE: &str = "entitlement_refund_progress";
const ORDER_REFUND_SUCCEEDED_EVENT_TYPE: &str = "refund_succeeded";

impl PostgresCommerceRechargeStore {
    /// Terminalizes a membership entitlement refund in one transaction.
    ///
    /// The refund request must still be in-flight
    /// (`provider_refund_processing`); an already `refunded` request replays the
    /// persisted view. The transition and the refund/entitlement audit events
    /// commit together, so an observer can never see a refunded order whose
    /// entitlement reversal was not recorded (or the inverse).
    pub async fn settle_order_entitlement_refund(
        &self,
        command: EntitlementRefundSettlementCommand,
    ) -> Result<AccountValueRequestView, CommerceServiceError> {
        let mut tx =
            self.pool().begin().await.map_err(|error| {
                store_error("failed to begin entitlement refund settlement", error)
            })?;
        let current_request_status = sqlx::query_scalar::<_, String>(
            r#"
            SELECT status
            FROM commerce_order_refund_request
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND id = CAST($3 AS TEXT)
            LIMIT 1
            FOR UPDATE
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to lock refund request for entitlement settlement",
                error,
            )
        })?
        .ok_or_else(|| CommerceServiceError::not_found("refund request was not found"))?;
        if current_request_status == "refunded" {
            tx.rollback()
                .await
                .map_err(|error| store_error("failed to close entitlement refund replay", error))?;
            return self
                .retrieve_order_refund_request(AccountValueRequestDetailQuery {
                    tenant_id: command.tenant_id,
                    organization_id: command.organization_id,
                    owner_user_id: None,
                    subject: Some(AccountValueOrderSubject::RefundRequest),
                    request_id: command.request_id,
                })
                .await?
                .ok_or_else(|| {
                    CommerceServiceError::storage("entitlement refund replay was not persisted")
                });
        }
        if current_request_status != "provider_refund_processing" {
            return Err(CommerceServiceError::invalid_state(format!(
                "refund request status {current_request_status} cannot be settled as refunded"
            )));
        }
        let current_order_refund_status = sqlx::query_scalar::<_, Option<String>>(
            r#"
            SELECT refund_status
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND id = CAST($4 AS TEXT)
            LIMIT 1
            FOR UPDATE
            "#,
        )
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.original_order_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to lock owner order for entitlement settlement",
                error,
            )
        })?
        .ok_or_else(|| {
            CommerceServiceError::not_found("owner order was not found for entitlement refund")
        })?
        .unwrap_or_else(|| "none".to_owned());

        let now = current_command_timestamp();
        let request_updated = sqlx::query(
            r#"
            UPDATE commerce_order_refund_request
            SET status = 'refunded',
                provider_reference_id = CAST($1 AS TEXT),
                review_comment = COALESCE(CAST($2 AS TEXT), review_comment),
                request_no = $3,
                idempotency_key = $4,
                updated_at = CAST($5 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($6 AS TEXT)
              AND organization_id = CAST($7 AS TEXT)
              AND id = CAST($8 AS TEXT)
              AND status = 'provider_refund_processing'
            "#,
        )
        .bind(&command.provider_reference_id)
        .bind(command.review_comment.as_deref())
        .bind(&command.request_no)
        .bind(&command.idempotency_key)
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.request_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark refund request refunded", error))?
        .rows_affected();
        if request_updated != 1 {
            return Err(CommerceServiceError::storage(
                "refund request terminal update did not affect exactly one row",
            ));
        }
        let order_updated = sqlx::query(
            r#"
            UPDATE commerce_order
            SET refund_status = 'refunded',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
            "#,
        )
        .bind(&now)
        .bind(&command.tenant_id)
        .bind(concrete_organization_scope(
            command.organization_id.as_deref(),
        ))
        .bind(&command.owner_user_id)
        .bind(&command.original_order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to mark owner order refunded", error))?
        .rows_affected();
        if order_updated != 1 {
            return Err(CommerceServiceError::storage(
                "owner order refund update did not affect exactly one row",
            ));
        }

        // The canonical refund event keeps the same stable identity the refund
        // notify path writes, so either path produces exactly one row.
        insert_order_event_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: Some(
                    concrete_organization_scope(command.organization_id.as_deref()).to_owned(),
                ),
                order_id: command.original_order_id.clone(),
                event_type: ORDER_REFUND_SUCCEEDED_EVENT_TYPE,
                from_status: current_order_refund_status.clone(),
                to_status: "refunded",
                actor_type: "payment",
                actor_id: None,
                reason_code: None,
                reason_message: Some("provider refund succeeded".to_owned()),
                request_no: format!("order-refund-succeeded-{}", command.original_order_id),
                idempotency_key: format!("order-refund-succeeded:{}", command.original_order_id),
                now: now.clone(),
            },
        )
        .await?;
        let (entitlement_message, entitlement_payload) =
            entitlement_refund_event_evidence(&command);
        insert_order_event_with_payload_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: Some(
                    concrete_organization_scope(command.organization_id.as_deref()).to_owned(),
                ),
                order_id: command.original_order_id.clone(),
                event_type: ENTITLEMENT_REFUND_SUCCEEDED_EVENT_TYPE,
                from_status: current_order_refund_status,
                to_status: "refunded",
                actor_type: "system",
                actor_id: None,
                reason_code: command.reason_code.clone(),
                reason_message: Some(entitlement_message),
                request_no: format!("entitlement-refund-succeeded-{}", command.request_id),
                idempotency_key: format!("entitlement-refund-succeeded:{}", command.request_id),
                now,
            },
            &entitlement_payload,
        )
        .await?;

        tx.commit().await.map_err(|error| {
            store_error("failed to commit entitlement refund settlement", error)
        })?;
        self.retrieve_order_refund_request(AccountValueRequestDetailQuery {
            tenant_id: command.tenant_id,
            organization_id: command.organization_id,
            owner_user_id: None,
            subject: Some(AccountValueOrderSubject::RefundRequest),
            request_id: command.request_id,
        })
        .await?
        .ok_or_else(|| {
            CommerceServiceError::storage("entitlement refund settlement was not persisted")
        })
    }

    /// Records coupon-refund partial progress without terminalizing the refund.
    ///
    /// The refund request and owner order stay in-flight; the audit event
    /// carries the coupon facts already applied and the stage that failed, so a
    /// retry resumes the remaining idempotent owning-module calls.
    pub async fn record_order_entitlement_refund_progress(
        &self,
        command: EntitlementRefundProgressCommand,
    ) -> Result<(), CommerceServiceError> {
        let now = current_command_timestamp();
        let mut tx = self.pool().begin().await.map_err(|error| {
            store_error("failed to begin entitlement refund progress audit", error)
        })?;
        insert_order_event_with_payload_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                order_id: command.original_order_id.clone(),
                event_type: ENTITLEMENT_REFUND_PROGRESS_EVENT_TYPE,
                from_status: "provider_refund_processing".to_owned(),
                to_status: "provider_refund_processing",
                actor_type: "system",
                actor_id: None,
                reason_code: Some(command.stage.clone()),
                reason_message: command.failure_message.clone(),
                request_no: format!("entitlement-refund-progress-{}", command.request_id),
                idempotency_key: format!(
                    "entitlement-refund-progress:{}:{}",
                    command.request_id, command.stage
                ),
                now,
            },
            &coupon_refund_progress_payload(&command),
        )
        .await?;
        tx.commit().await.map_err(|error| {
            store_error("failed to commit entitlement refund progress audit", error)
        })?;
        Ok(())
    }
}

/// Summary message and JSON payload of the `entitlement_refund_succeeded` event.
fn entitlement_refund_event_evidence(
    command: &EntitlementRefundSettlementCommand,
) -> (String, String) {
    match command.coupon_reversal.as_ref() {
        Some(reversal) => (
            "coupon redemption reversed and coupon-granted membership subscription revoked"
                .to_owned(),
            serde_json::json!({
                "refundKind": "coupon_granted_subscription",
                "couponReversal": coupon_reversal_payload(reversal),
            })
            .to_string(),
        ),
        None => (
            "membership entitlement compensated through the membership refund port".to_owned(),
            "{}".to_owned(),
        ),
    }
}

fn coupon_refund_progress_payload(command: &EntitlementRefundProgressCommand) -> String {
    serde_json::json!({
        "refundKind": "coupon_granted_subscription",
        "stage": command.stage,
        "failure": command.failure_message,
        "couponReversal": command
            .coupon_reversal
            .as_ref()
            .map(coupon_reversal_payload),
    })
    .to_string()
}

fn coupon_reversal_payload(reversal: &CouponEntitlementRefundReversal) -> serde_json::Value {
    serde_json::json!({
        "userCouponId": reversal.user_coupon_id,
        "couponCode": reversal.coupon_code,
        "restoredStatus": reversal.restored_status,
        "restoredQuantity": reversal.restored_quantity,
        "reversalReplayed": reversal.reversal_replayed,
        "assetReversed": reversal.asset_reversed,
        "subscriptionId": reversal.subscription_id,
        "revokedGrantCount": reversal.revoked_grant_count,
        "revokeReplayed": reversal.revoke_replayed,
    })
}

fn entitlement_refund_basis(
    facts: OrderEntitlementRefundFacts,
) -> Result<OriginalOrderRefundBasis, CommerceServiceError> {
    if !facts.membership_entitlement {
        return Ok(OriginalOrderRefundBasis::None);
    }
    let paid_amount = facts.paid_amount.ok_or_else(|| {
        CommerceServiceError::invalid_state(
            "membership refund requires exactly one captured order_total amount",
        )
    })?;
    let currency_code = facts.currency_code.ok_or_else(|| {
        CommerceServiceError::invalid_state(
            "membership refund requires the captured order currency",
        )
    })?;
    if facts.coupon_granted {
        // A coupon redemption order normally captures zero money (the coupon
        // grants the subscription itself); a future mixed coupon/payment order
        // may capture a positive amount. Both are reversed through the coupon
        // reversal + membership revoke path once the provider refund (if any)
        // succeeds, so the exact captured amount is carried for validation.
        if paid_amount < 0 {
            return Err(CommerceServiceError::invalid_state(
                "coupon-granted subscription refund requires a non-negative captured amount",
            ));
        }
        return Ok(OriginalOrderRefundBasis::CouponGrantedSubscription(
            EntitlementRefundBasis {
                paid_amount,
                currency_code,
                membership_action: None,
                seat_quantity: None,
            },
        ));
    }
    if paid_amount <= 0 {
        return Err(CommerceServiceError::invalid_state(
            "membership refund requires a positive captured order amount",
        ));
    }
    Ok(OriginalOrderRefundBasis::PaidMembership(
        EntitlementRefundBasis {
            paid_amount,
            currency_code,
            membership_action: facts.membership_action,
            seat_quantity: facts.seat_quantity,
        },
    ))
}

/// Refund-request creation and replay validation.
///
/// A membership/subscription order is refundable only for its exact captured
/// amount, with the `subscription` target asset (there is no account-value
/// asset to hold), and only when the entitlement can actually be withdrawn.
/// Any other order must not claim a subscription target.
async fn ensure_refund_request_matches_original_order(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
    order_id: &str,
    target_asset: AccountValueAssetCode,
    amount: &CommerceMoney,
    currency_code: &str,
) -> Result<(), CommerceServiceError> {
    let Some(facts) =
        load_order_entitlement_refund_facts(tx, tenant_id, organization_id, order_id).await?
    else {
        // Refund-request creation already proves the order is paid through its
        // `INSERT ... SELECT`; a missing order is reported by that statement.
        return Ok(());
    };
    let basis = entitlement_refund_basis(facts)?;
    match basis {
        OriginalOrderRefundBasis::None => {
            if target_asset == AccountValueAssetCode::Subscription {
                return Err(CommerceServiceError::validation(
                    "a subscription refund request requires a membership/subscription order",
                ));
            }
            Ok(())
        }
        OriginalOrderRefundBasis::CouponGrantedSubscription(entitlement) => {
            if target_asset != AccountValueAssetCode::Subscription {
                return Err(CommerceServiceError::validation(
                    "coupon-granted subscription refunds must target the subscription asset",
                ));
            }
            if amount.as_str() != entitlement.paid_amount.to_string() {
                return Err(CommerceServiceError::conflict(
                    "coupon-granted subscription refund must equal the captured order amount",
                ));
            }
            if !currency_code.eq_ignore_ascii_case(&entitlement.currency_code) {
                return Err(CommerceServiceError::conflict(
                    "coupon-granted subscription refund currency must match the captured order currency",
                ));
            }
            Ok(())
        }
        OriginalOrderRefundBasis::PaidMembership(entitlement) => {
            if target_asset != AccountValueAssetCode::Subscription {
                return Err(CommerceServiceError::validation(
                    "membership refund requests must target the subscription asset",
                ));
            }
            if amount.as_str() != entitlement.paid_amount.to_string() {
                return Err(CommerceServiceError::conflict(
                    "membership refund must equal the captured paid order amount",
                ));
            }
            if !currency_code.eq_ignore_ascii_case(&entitlement.currency_code) {
                return Err(CommerceServiceError::conflict(
                    "membership refund currency must match the captured paid order currency",
                ));
            }
            Ok(())
        }
    }
}

async fn insert_account_value_order(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateAccountRechargeOrderCommand,
    coupon: bool,
    coupon_code: Option<&str>,
    request_fingerprint: &str,
) -> Result<(), CommerceServiceError> {
    let title = account_value_order_title(command.subject);
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, payment_status,
             fulfillment_status, refund_status, subject, currency_code, request_no,
             idempotency_key, request_fingerprint, created_at, paid_at, cancelled_at,
             expired_at, updated_at)
        VALUES
            ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT), $5, 'pending_payment',
             'pending', 'unfulfilled', 'none', $6, $7, $8, $9, $10, CAST($11 AS TIMESTAMPTZ),
             NULL, NULL, CAST($12 AS TIMESTAMPTZ), CAST($13 AS TIMESTAMPTZ))
        "#,
    )
    .bind(&command.order_id)
    .bind(&command.tenant_id)
    .bind(&organization_id)
    .bind(&command.owner_user_id)
    .bind(&command.order_no)
    .bind(command.subject.as_str())
    .bind(&command.currency_code)
    .bind(&command.order_no)
    .bind(&command.idempotency_key)
    .bind(request_fingerprint)
    .bind(&command.requested_at)
    .bind(&command.expire_at)
    .bind(&command.requested_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert account value order", error))?;

    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, order_id, sku_id, sku_snapshot_json, title, quantity, unit_price_amount,
             total_amount, fulfillment_status, refund_status, created_at, organization_id)
        VALUES
            ($1, CAST($2 AS TEXT), $3, $4, $5, $6, 1, CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), 'unfulfilled', 'none', CAST($9 AS TIMESTAMPTZ), $10)
        "#,
    )
    .bind(&command.order_item_id)
    .bind(&command.tenant_id)
    .bind(&command.order_id)
    .bind(account_value_sku_id(command, coupon_code))
    .bind(account_value_order_item_snapshot_json(
        command,
        coupon,
        coupon_code,
    ))
    .bind(title)
    .bind(command.amount.as_str())
    .bind(command.amount.as_str())
    .bind(&command.requested_at)
    .bind(&organization_id)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert account value order item", error))?;

    insert_account_value_amount_breakdown(
        tx,
        &command.tenant_id,
        Some(&organization_id),
        &command.order_id,
        command.amount.as_str(),
        &command.currency_code,
        &command.requested_at,
    )
    .await
}

async fn insert_coupon_recharge_order(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateCouponRechargeOrderCommand,
    request_fingerprint: &str,
) -> Result<(), CommerceServiceError> {
    let now = rfc3339_command_timestamp();
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    let expires_at = if command.payment_required {
        Some(rfc3339_after_payment_window(&now))
    } else {
        None
    };
    let order_status = if command.payment_required {
        "pending_payment"
    } else {
        "paid"
    };
    let payment_status = if command.payment_required {
        "pending"
    } else {
        "succeeded"
    };
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, payment_status,
             fulfillment_status, refund_status, subject, currency_code, request_no,
             idempotency_key, request_fingerprint, created_at, paid_at, cancelled_at,
             expired_at, updated_at)
        VALUES
            ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT), $5, $6, $7, 'unfulfilled',
             'none', 'coupon_recharge', $8, $9, $10, $11, CAST($12 AS TIMESTAMPTZ),
             NULL, NULL, CAST($13 AS TIMESTAMPTZ), CAST($14 AS TIMESTAMPTZ))
        "#,
    )
    .bind(&command.order_id)
    .bind(&command.tenant_id)
    .bind(&organization_id)
    .bind(&command.owner_user_id)
    .bind(&command.order_no)
    .bind(order_status)
    .bind(payment_status)
    .bind(&command.currency_code)
    .bind(&command.order_no)
    .bind(&command.idempotency_key)
    .bind(request_fingerprint)
    .bind(&now)
    .bind(expires_at.as_deref())
    .bind(&now)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert coupon recharge order", error))?;

    let title = account_value_order_title(command.subject);
    // The cash wallet's ledger unit is its ISO currency; the asset enum has no
    // intrinsic unit for cash, and an empty unit code made every cash coupon
    // fail at `ledger_unit_code` *after* the coupon had been consumed.
    let asset_unit_code = match command.target_asset {
        AccountValueAssetCode::Cash => command.currency_code.as_str(),
        other => other.default_unit_code(),
    };
    let snapshot = serde_json::json!({
        "subject": command.subject.as_str(),
        "targetAsset": command.target_asset.as_str(),
        "assetCode": command.target_asset.as_str(),
        "assetUnitCode": asset_unit_code,
        "grantAmount": command.grant_amount.as_str(),
        "bonusAmount": "0",
        "couponCode": command.coupon_code,
        "cityCode": command.city_code,
        "couponBenefit": coupon_benefit_snapshot(&command.benefit),
        "paymentRequired": command.payment_required,
        "outTradeNo": command.out_trade_no,
    })
    .to_string();
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, order_id, sku_id, sku_snapshot_json, title, quantity, unit_price_amount,
             total_amount, fulfillment_status, refund_status, created_at, organization_id)
        VALUES
            ($1, CAST($2 AS TEXT), $3, $4, $5, $6, 1, CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), 'unfulfilled', 'none', CAST($9 AS TIMESTAMPTZ), $10)
        "#,
    )
    .bind(&command.order_item_id)
    .bind(&command.tenant_id)
    .bind(&command.order_id)
    .bind(format!("coupon-{}", command.coupon_code))
    .bind(snapshot)
    .bind(title)
    .bind(command.amount.as_str())
    .bind(command.amount.as_str())
    .bind(&now)
    .bind(&organization_id)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert coupon recharge order item", error))?;

    insert_account_value_amount_breakdown(
        tx,
        &command.tenant_id,
        Some(&organization_id),
        &command.order_id,
        command.amount.as_str(),
        &command.currency_code,
        &now,
    )
    .await
}

fn coupon_benefit_snapshot(benefit: &CouponRedemptionBenefit) -> serde_json::Value {
    match benefit {
        CouponRedemptionBenefit::TokenBankCredit { grant_amount } => serde_json::json!({
            "kind": "token_bank_credit",
            "targetAsset": "token_bank",
            "grantAmount": grant_amount.as_str(),
        }),
        CouponRedemptionBenefit::PointsCredit { grant_amount } => serde_json::json!({
            "kind": "points_credit",
            "grantPoints": grant_amount.as_str(),
        }),
        CouponRedemptionBenefit::CashCredit {
            grant_amount,
            currency_code,
        } => serde_json::json!({
            "kind": "cash_credit",
            "grantAmount": grant_amount.as_str(),
            "currencyCode": currency_code,
        }),
        CouponRedemptionBenefit::Subscription {
            product_id,
            sku_id,
            package_id,
            period,
            duration_days,
            daily_quota,
            total_quota,
        } => serde_json::json!({
            "kind": "subscription",
            "productId": product_id,
            "skuId": sku_id,
            "packageId": package_id.to_string(),
            "period": period.as_str(),
            "durationDays": duration_days,
            "dailyQuota": daily_quota.to_string(),
            "totalQuota": total_quota.to_string(),
        }),
    }
}

async fn insert_account_value_amount_breakdown(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
    order_id: &str,
    amount: &str,
    currency_code: &str,
    created_at: &str,
) -> Result<(), CommerceServiceError> {
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, order_item_id, allocation_type,
             original_amount, discount_amount, payable_amount, currency_code, created_at)
        VALUES
            ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), $4, NULL, 'order_total', CAST($5 AS NUMERIC), 0, CAST($6 AS NUMERIC), $7, CAST($8 AS timestamptz))
        "#,
    )
    .bind(format!("{order_id}-amount"))
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(order_id)
    .bind(amount)
    .bind(amount)
    .bind(currency_code)
    .bind(created_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert account value amount breakdown", error))?;
    Ok(())
}

fn account_value_order_item_snapshot_json(
    command: &CreateAccountRechargeOrderCommand,
    coupon: bool,
    coupon_code: Option<&str>,
) -> String {
    serde_json::json!({
        "subject": command.subject.as_str(),
        "targetAsset": command.target_asset.as_str(),
        "assetCode": command.target_asset.as_str(),
        "assetUnitCode": command.target_asset.default_unit_code(),
        "grantAmount": command.grant_amount.as_str(),
        "bonusAmount": "0",
        "packageId": command.package_id,
        "planCode": command.plan_code,
        "planPeriod": command.plan_period.map(TokenBankPlanPeriod::as_str),
        "clientRequestNo": command.client_request_no,
        "coupon": coupon,
        "couponCode": coupon_code,
        "outTradeNo": command.out_trade_no,
    })
    .to_string()
}

fn account_value_sku_id(
    command: &CreateAccountRechargeOrderCommand,
    coupon_code: Option<&str>,
) -> String {
    command
        .package_id
        .clone()
        .or_else(|| command.plan_code.clone())
        .or_else(|| coupon_code.map(str::to_owned))
        .unwrap_or_else(|| format!("account-value-{}", command.target_asset.as_str()))
}

fn account_value_order_title(subject: AccountValueOrderSubject) -> &'static str {
    match subject {
        AccountValueOrderSubject::TokenBankRecharge => "Token Bank recharge",
        AccountValueOrderSubject::TokenBankPlanPurchase => "Token Bank plan purchase",
        AccountValueOrderSubject::TokenBankPlanRenewal => "Token Bank plan renewal",
        AccountValueOrderSubject::AccountRechargePackage => "Account recharge package",
        AccountValueOrderSubject::CouponRecharge => "Coupon recharge",
        _ => "Account value order",
    }
}

/// Adds the H5 cashier deep-link to a paid account-value recharge outcome.
///
/// The points recharge path already returns `cashierUrl` as the QR payload; the
/// account-value path must behave the same way so a desktop dialog can render a
/// scannable code instead of an empty payload. `nextAction = cashier` tells the
/// client that no provider intent exists yet. A provider-routed product
/// (`wechat_native` / `alipay_native`) overwrites these fields after
/// `pay_owner_order` runs.
fn with_account_value_cashier_deep_link(
    outcome: CreateAccountRechargeOrderOutcome,
    cashier_base_url: Option<&str>,
) -> CreateAccountRechargeOrderOutcome {
    if !matches!(
        outcome.subject,
        AccountValueOrderSubject::TokenBankRecharge
            | AccountValueOrderSubject::TokenBankPlanPurchase
            | AccountValueOrderSubject::TokenBankPlanRenewal
            | AccountValueOrderSubject::AccountRechargePackage
    ) {
        return outcome;
    }
    let cashier_url = build_commerce_cashier_url_with_base(
        commerce_cashier_scene(Some(outcome.subject.as_str())),
        &outcome.order_id,
        &outcome.out_trade_no,
        cashier_base_url,
    );
    let mut outcome = outcome;
    outcome.cashier_url = cashier_url.clone();
    outcome.qr_code_payload = cashier_url;
    outcome.next_action = "cashier".to_string();
    outcome
}

fn account_value_order_outcome_from_command(
    command: &CreateAccountRechargeOrderCommand,
) -> CreateAccountRechargeOrderOutcome {
    CreateAccountRechargeOrderOutcome {
        success: true,
        order_id: command.order_id.clone(),
        order_no: command.order_no.clone(),
        out_trade_no: command.out_trade_no.clone(),
        subject: command.subject,
        target_asset: command.target_asset,
        amount: command.amount.clone(),
        grant_amount: command.grant_amount.clone(),
        currency_code: command.currency_code.clone(),
        provider_code: String::new(),
        payment_method: String::new(),
        payment_product: String::new(),
        status: "pending".to_string(),
        next_action: "pay".to_string(),
        cashier_url: String::new(),
        qr_code_payload: String::new(),
        request_payment_payload: None,
    }
}

fn coupon_order_outcome_from_command(
    command: &CreateCouponRechargeOrderCommand,
) -> CreateAccountRechargeOrderOutcome {
    CreateAccountRechargeOrderOutcome {
        success: true,
        order_id: command.order_id.clone(),
        order_no: command.order_no.clone(),
        out_trade_no: command.out_trade_no.clone(),
        subject: command.subject,
        target_asset: command.target_asset,
        amount: command.amount.clone(),
        grant_amount: command.grant_amount.clone(),
        currency_code: command.currency_code.clone(),
        provider_code: String::new(),
        payment_method: String::new(),
        payment_product: String::new(),
        status: if command.payment_required {
            "pending".to_string()
        } else {
            "pending_fulfillment".to_string()
        },
        next_action: if command.payment_required {
            "pay".to_string()
        } else {
            "fulfill".to_string()
        },
        cashier_url: String::new(),
        qr_code_payload: String::new(),
        request_payment_payload: None,
    }
}

fn map_account_value_order_outcome(
    row: &sqlx::postgres::PgRow,
) -> Result<CreateAccountRechargeOrderOutcome, CommerceServiceError> {
    let subject = AccountValueOrderSubject::parse(&string_cell(row, "subject"))?;
    let target_asset = AccountValueAssetCode::parse(&string_cell(row, "target_asset"))?;
    Ok(CreateAccountRechargeOrderOutcome {
        success: true,
        order_id: string_cell(row, "order_id"),
        order_no: string_cell(row, "order_no"),
        out_trade_no: string_cell(row, "out_trade_no"),
        subject,
        target_asset,
        amount: commerce_money_cell(row, "amount", "account value order amount")?,
        grant_amount: commerce_money_cell(row, "grant_amount", "account value grant amount")?,
        currency_code: string_cell(row, "currency_code").to_ascii_uppercase(),
        provider_code: String::new(),
        payment_method: String::new(),
        payment_product: String::new(),
        status: string_cell(row, "status"),
        next_action: "pay".to_string(),
        cashier_url: String::new(),
        qr_code_payload: String::new(),
        request_payment_payload: None,
    })
}

fn map_account_value_package(
    row: &sqlx::postgres::PgRow,
) -> Result<AccountValuePackageItem, CommerceServiceError> {
    AccountValuePackageItem::new(
        &string_cell(row, "id"),
        &string_cell(row, "package_code"),
        &string_cell(row, "display_name"),
        AccountValueAssetCode::parse(&string_cell(row, "target_asset"))?,
        commerce_money_cell(row, "grant_amount", "account value package grant amount")?,
        commerce_money_cell(row, "bonus_amount", "account value package bonus amount")?,
        commerce_money_cell(row, "price_amount", "account value package price amount")?,
        &string_cell(row, "currency_code"),
        &string_cell(row, "status"),
    )
}

fn map_token_bank_plan(
    row: &sqlx::postgres::PgRow,
) -> Result<TokenBankPlanItem, CommerceServiceError> {
    TokenBankPlanItem::new(
        &string_cell(row, "plan_code"),
        &string_cell(row, "display_name"),
        TokenBankPlanPeriod::parse(&string_cell(row, "plan_period"))?,
        commerce_money_cell(row, "grant_amount", "Token Bank plan grant amount")?,
        commerce_money_cell(row, "bonus_amount", "Token Bank plan bonus amount")?,
        commerce_money_cell(row, "price_amount", "Token Bank plan price amount")?,
        &string_cell(row, "currency_code"),
        &string_cell(row, "renewal_policy"),
        &string_cell(row, "status"),
    )
}

fn map_refund_request(
    row: &sqlx::postgres::PgRow,
) -> Result<AccountValueRequestView, CommerceServiceError> {
    let mut view = AccountValueRequestView::new(
        &string_cell(row, "id"),
        &string_cell(row, "request_no"),
        optional_string_cell(row, "original_order_id").as_deref(),
        &string_cell(row, "owner_user_id"),
        AccountValueOrderSubject::RefundRequest,
        AccountValueAssetCode::parse(&string_cell(row, "target_asset"))?,
        commerce_money_cell(row, "amount", "refund request amount")?,
        &string_cell(row, "currency_code"),
        &string_cell(row, "status"),
        optional_string_cell(row, "provider_reference_id").as_deref(),
        &string_cell(row, "created_at"),
        &string_cell(row, "updated_at"),
    )?;
    if let (Some(amount), Some(currency_code)) = (
        optional_money_cell(row, "provider_amount", "refund provider amount")?,
        optional_string_cell(row, "provider_currency_code"),
    ) {
        view = view.with_provider_execution_amount(amount, &currency_code)?;
    }
    Ok(view.with_account_effect_reference_id(
        optional_string_cell(row, "account_effect_reference_id").as_deref(),
    ))
}

fn map_withdrawal_request(
    row: &sqlx::postgres::PgRow,
) -> Result<AccountValueRequestView, CommerceServiceError> {
    let mut view = AccountValueRequestView::new(
        &string_cell(row, "id"),
        &string_cell(row, "request_no"),
        None,
        &string_cell(row, "owner_user_id"),
        AccountValueOrderSubject::CashWithdrawal,
        AccountValueAssetCode::parse(&string_cell(row, "target_asset"))?,
        commerce_money_cell(row, "amount", "withdrawal request amount")?,
        &string_cell(row, "currency_code"),
        &string_cell(row, "status"),
        optional_string_cell(row, "provider_reference_id").as_deref(),
        &string_cell(row, "created_at"),
        &string_cell(row, "updated_at"),
    )?;
    if let (Some(amount), Some(currency_code)) = (
        optional_money_cell(row, "provider_amount", "withdrawal provider amount")?,
        optional_string_cell(row, "provider_currency_code"),
    ) {
        view = view.with_provider_execution_amount(amount, &currency_code)?;
    }
    Ok(view.with_account_effect_reference_id(
        optional_string_cell(row, "account_effect_reference_id").as_deref(),
    ))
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

fn optional_money_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
    field_name: &str,
) -> Result<Option<CommerceMoney>, CommerceServiceError> {
    let Some(value) = optional_string_cell(row, column) else {
        return Ok(None);
    };
    let normalized = normalize_money_minor_units(&value)
        .map_err(|_| CommerceServiceError::storage(format!("invalid {field_name}: {value}")))?;
    CommerceMoney::new(&normalized)
        .map(Some)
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

fn total_count_cell(row: &sqlx::postgres::PgRow) -> i64 {
    row.try_get::<i64, _>("total_count")
        .ok()
        .or_else(|| row.try_get::<i32, _>("total_count").ok().map(i64::from))
        .or_else(|| {
            row.try_get::<String, _>("total_count")
                .ok()
                .and_then(|value| value.parse::<i64>().ok())
        })
        .unwrap_or(0)
}

fn optional_string_cell(row: &sqlx::postgres::PgRow, column: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(column)
        .ok()
        .flatten()
        .filter(|value| !value.trim().is_empty())
}

fn string_cell(row: &sqlx::postgres::PgRow, column: &str) -> String {
    optional_string_cell(row, column).unwrap_or_default()
}

fn current_command_timestamp() -> String {
    crate::store_clock::now_canonical()
}

/// RFC3339 timestamp for columns typed `timestamptz` (e.g.
/// `commerce_order_amount_breakdown.created_at`); `current_command_timestamp`
/// returns Unix seconds which PostgreSQL cannot cast to timestamptz.
fn rfc3339_command_timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// RFC3339 timestamp shifted by the shared payment expiry window
/// (`SDKWORK_ORDER_PAYMENT_EXPIRE_SECONDS`, default 30 minutes).
fn rfc3339_after_payment_window(now: &str) -> String {
    let seconds = sdkwork_order_service::payment_expire_seconds();
    let base = chrono::DateTime::parse_from_rfc3339(now)
        .map(|value| value.with_timezone(&chrono::Utc))
        .unwrap_or_else(|_| chrono::Utc::now());
    (base + chrono::Duration::seconds(seconds)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Platform orders persist the sentinel organization scope (`"0"`) so that
/// list/status queries that normalize an empty organization to the sentinel
/// stay consistent with the stored row (same convention as recharge.rs).
fn normalize_organization_scope(organization_id: Option<&str>) -> String {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(PLATFORM_ORGANIZATION_SCOPE_SENTINEL)
        .to_owned()
}

const PLATFORM_ORGANIZATION_SCOPE_SENTINEL: &str = "0";

fn store_error(context: &str, error: sqlx::Error) -> CommerceServiceError {
    crate::sql_store_error::map_sqlx_store_error(context, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_bank_recharge_outcome() -> CreateAccountRechargeOrderOutcome {
        CreateAccountRechargeOrderOutcome {
            success: true,
            order_id: "ORDER-1".to_string(),
            order_no: "AVORDER-1".to_string(),
            out_trade_no: "ACCOUNTORDER-1".to_string(),
            subject: AccountValueOrderSubject::TokenBankRecharge,
            target_asset: AccountValueAssetCode::TokenBank,
            amount: CommerceMoney::new("5000").expect("amount"),
            grant_amount: CommerceMoney::new("500000000").expect("grant"),
            currency_code: "CNY".to_string(),
            provider_code: String::new(),
            payment_method: String::new(),
            payment_product: String::new(),
            status: "pending".to_string(),
            next_action: "pay".to_string(),
            cashier_url: String::new(),
            qr_code_payload: String::new(),
            request_payment_payload: None,
        }
    }

    #[test]
    fn account_value_recharge_outcomes_carry_the_cashier_deep_link() {
        let outcome = with_account_value_cashier_deep_link(
            token_bank_recharge_outcome(),
            Some("https://h5.example.com/"),
        );

        assert_eq!("cashier", outcome.next_action);
        assert_eq!(outcome.cashier_url, outcome.qr_code_payload);
        assert!(outcome
            .cashier_url
            .starts_with("https://h5.example.com/cashier/ORDER-1"));
        assert!(outcome.cashier_url.contains("scene=recharge"));
    }

    #[test]
    fn coupon_recharge_outcomes_keep_their_fulfillment_action() {
        let mut outcome = token_bank_recharge_outcome();
        outcome.subject = AccountValueOrderSubject::CouponRecharge;
        outcome.next_action = "fulfill".to_string();

        let outcome = with_account_value_cashier_deep_link(outcome, Some("https://h5.example.com"));

        assert_eq!("fulfill", outcome.next_action);
        assert!(outcome.cashier_url.is_empty());
        assert!(outcome.qr_code_payload.is_empty());
    }
}
