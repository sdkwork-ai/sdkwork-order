use sdkwork_contract_service::{CommerceMoney, CommerceServiceError};
use sdkwork_order_service::{
    CreateMembershipOrderCommand, CreateMembershipOrderOutcome, MAX_MEMBERSHIP_ORDER_QUANTITY,
    OrderScene,
};
use sdkwork_utils_rust::{build_commerce_cashier_url_with_base, commerce_cashier_scene};
use sqlx::{PgPool, Postgres, Row, Transaction};

use crate::membership_order_identity::{
    ensure_membership_intent_fingerprint_matches, ensure_membership_request_fingerprint_matches,
    membership_order_request_fingerprint, membership_purchase_intent_key_for_quote,
};
use crate::money_amount::multiply_money_amount;
use crate::recharge_platform_catalog::materialize_platform_catalog_sql;

const PLATFORM_ORGANIZATION_SCOPE_SENTINEL: &str = "0";

fn catalog_sql(template: &'static str) -> String {
    materialize_platform_catalog_sql(template)
}

/// Computes a membership order's total from the per-seat unit price and the
/// purchased seat quantity. Both the unit price and the result are canonical
/// integer smallest-unit currency strings, so `quantity = 1` reproduces the
/// historical single-seat total exactly.
///
/// Pricing note (`action = 'add_seats'`, 席位扩容): `quantity` is the number of
/// seats to ADD to the buyer organization's existing subscription. The order
/// service reads the organization's current active paid term from membership
/// and freezes an immutable remaining-period quote; it never prorates from the
/// mutable catalog. Team renewal and upgrade lock to the membership-owned
/// current `seats_purchased`.
/// Enforces the catalog's own seat bounds at order creation, before any
/// payment exists: a new seat-priced purchase sells `seat_min..=seat_max`
/// seats. `add_seats` adds 1..=seat_max to the existing pool, and
/// `renew`/`upgrade` keep the membership-owned current `seats_purchased`: the
/// buyer is continuing an existing subscription, not committing to a new
/// minimum, so the target package's `seat_min` never blocks those actions.
/// Package-priced packages are single-unit products — charging
/// `price × quantity` for them would bill multiples for one granted period.
fn validate_membership_order_quantity_bounds(
    package: &MembershipPackageCatalog,
    action: &str,
    quantity: i64,
) -> Result<(), CommerceServiceError> {
    if package.price_unit == "seat" {
        let min = if matches!(action, "add_seats" | "renew" | "upgrade") {
            1
        } else {
            package.seat_min.unwrap_or(1).max(1)
        };
        let max = package
            .seat_max
            .unwrap_or(MAX_MEMBERSHIP_ORDER_QUANTITY)
            .clamp(1, MAX_MEMBERSHIP_ORDER_QUANTITY);
        if !(min..=max).contains(&quantity) {
            return Err(CommerceServiceError::validation(format!(
                "membership order quantity must be between {min} and {max} for this seat-priced package"
            )));
        }
        return Ok(());
    }
    if action == "add_seats" {
        return Err(CommerceServiceError::validation(
            "membership seat expansion requires a seat-priced package",
        ));
    }
    if quantity != 1 {
        return Err(CommerceServiceError::validation(
            "membership order quantity must be 1 for a package-priced package",
        ));
    }
    Ok(())
}

fn membership_order_total(unit_price: &str, quantity: i64) -> Result<String, CommerceServiceError> {
    if !(1..=MAX_MEMBERSHIP_ORDER_QUANTITY).contains(&quantity) {
        return Err(CommerceServiceError::validation(
            "membership order quantity must be between 1 and 10000",
        ));
    }
    multiply_money_amount(unit_price, quantity)
}

/// The buyer organization's current team subscription seat count.
///
/// `renew` and `upgrade` must not change the licensed seat count. The seat pool
/// is owned by membership (`membership_subscription.seats_purchased`), so the
/// order side reads the current row instead of trusting a client-supplied
/// count. The selection mirrors membership's own team-renewal lookup: tenant,
/// bound organization subject, current statuses plus finally-expired (renew
/// after expiry is the restoration path), and a team-audience plan. It
/// deliberately does not filter on the target package, because an upgrade
/// moves to a different plan. The caller only uses this lookup for
/// `renew`/`upgrade`; a fresh `purchase` never reuses an expired term.
const LOAD_CURRENT_TEAM_SUBSCRIPTION_SEATS: &str = r#"
SELECT
    CAST(COALESCE(ms.seats_purchased, 1) AS BIGINT) AS seats_purchased
FROM membership_subscription ms
LEFT JOIN membership_plan l
    ON l.id = ms.plan_id
WHERE ms.tenant_id = CAST($1 AS TEXT)
  AND ms.subject_type = 'organization'
  AND ms.organization_binding_status = 'bound'
  AND (
        ms.subject_id = CAST($2 AS TEXT)
        OR ms.organization_id = CAST($3 AS TEXT)
      )
  AND ms.status IN ('pending_activation', 'active', 'grace_period', 'expired')
  AND COALESCE(l.audience, 'personal') = 'team'
ORDER BY ms.expires_at DESC, ms.created_at DESC, ms.id DESC
LIMIT 1
"#;

/// Resolves the only seat count a team `renew` or `upgrade` may be priced for.
///
/// - Both actions share this validation.
/// - Omitted quantity (`quantity_explicit = false`) adopts the current
///   subscription's `seats_purchased`.
/// - An explicit quantity is accepted only when it equals that current count;
///   any other value is a typed validation error and never expands or shrinks
///   the license. `add_seats` is the only expansion action.
/// - No current team subscription means there is no authoritative seat count;
///   the order is rejected rather than silently priced for the default one.
fn resolve_locked_team_seat_quantity(
    action: &str,
    requested_quantity: i64,
    quantity_explicit: bool,
    current_seats_purchased: Option<i64>,
) -> Result<i64, CommerceServiceError> {
    let current = current_seats_purchased.ok_or_else(|| {
        CommerceServiceError::validation(format!(
            "membership {action} requires an active team subscription"
        ))
    })?;
    if current <= 0 {
        return Err(CommerceServiceError::invalid_state(
            "membership team subscription seat count is invalid",
        ));
    }
    if quantity_explicit && requested_quantity != current {
        return Err(CommerceServiceError::validation(format!(
            "membership {action} must keep the current team seat count ({current}); use add_seats to add seats"
        )));
    }
    Ok(current)
}

const LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID: &str = r#"
SELECT
    CAST(p.external_id AS TEXT) AS package_external_id,
    p.name AS package_name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(p.duration_days AS BIGINT) AS duration_days,
    p.sku_id,
    -- `membership_package` owns this display name. The retired projection used to
    -- resolve it through `commerce_product_sku` / `commerce_product_spu`; merchandise
    -- owns those tables and nothing in this repo writes them any more, so there is no
    -- cross-owner row left to join.
    p.name AS product_name,
    p.price_unit,
    p.audience AS package_audience,
    CAST(p.seat_min AS BIGINT) AS seat_min,
    CAST(p.seat_max AS BIGINT) AS seat_max
    , CAST(p.seat_credit_monthly_amount AS BIGINT) AS seat_credit_monthly_amount
    , p.seat_credit_policy_version
FROM membership_package p
JOIN membership_package_group g
    ON g.id = p.package_group_id
   AND g.tenant_id = p.tenant_id
   AND g.organization_id = p.organization_id
WHERE p.tenant_id = CAST($1 AS TEXT)
  AND (
        p.organization_id = CAST($2 AS TEXT)
        OR (
            p.organization_id = '0'
            AND CAST($2 AS TEXT) <> '0'
            AND NOT EXISTS (
                SELECT 1
                FROM membership_package po
                WHERE po.tenant_id = CAST($1 AS TEXT)
                  AND po.organization_id = CAST($2 AS TEXT)
                  AND CAST(po.external_id AS TEXT) = CAST($3 AS TEXT)
                  AND po.deleted_at IS NULL
            )
        )
      )
  AND CAST(p.external_id AS TEXT) = $3
  AND p.status = 'active'
  AND p.deleted_at IS NULL
  AND g.status = 'active'
  AND g.deleted_at IS NULL
ORDER BY
    CASE
        WHEN p.organization_id = CAST($2 AS TEXT) THEN 0
        ELSE 1
    END ASC,
    COALESCE(p.sort_weight, 0) ASC,
    p.id ASC
LIMIT 1
"#;

const LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID_PUBLIC: &str = r#"
SELECT
    CAST(p.external_id AS TEXT) AS package_external_id,
    p.name AS package_name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(p.duration_days AS BIGINT) AS duration_days,
    p.sku_id,
    -- See the scoped query above: `product_name` is membership-owned.
    p.name AS product_name,
    p.price_unit,
    p.audience AS package_audience,
    CAST(p.seat_min AS BIGINT) AS seat_min,
    CAST(p.seat_max AS BIGINT) AS seat_max
    , CAST(p.seat_credit_monthly_amount AS BIGINT) AS seat_credit_monthly_amount
    , p.seat_credit_policy_version
FROM membership_package p
JOIN membership_package_group g
    ON g.id = p.package_group_id
   AND g.tenant_id = p.tenant_id
   AND g.organization_id = p.organization_id
WHERE p.tenant_id = '__PLATFORM_TENANT__'
  AND p.organization_id = '0'
  AND g.tenant_id = '__PLATFORM_TENANT__'
  AND g.organization_id = '0'
  AND CAST(p.external_id AS TEXT) = $1
  AND p.status = 'active'
  AND p.deleted_at IS NULL
  AND g.status = 'active'
  AND g.deleted_at IS NULL
ORDER BY COALESCE(p.sort_weight, 0) ASC, p.id ASC
LIMIT 1
"#;

/// Recharge uses a real catalog package and its published `ai_quota` benefit.
/// Neither price nor granted quantity is accepted from the order command.
const LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID: &str = r#"
SELECT
    CAST(p.external_id AS TEXT) AS package_external_id,
    p.name AS package_name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(p.duration_days AS BIGINT) AS duration_days,
    p.sku_id,
    p.name AS product_name,
    p.price_unit,
    p.audience AS package_audience,
    (
        SELECT CAST(b.grant_quantity AS TEXT)
        FROM membership_plan_benefit b
        WHERE b.tenant_id = p.tenant_id
          AND b.organization_id = p.organization_id
          AND b.plan_id = p.plan_id
          AND b.plan_version_id IS NOT DISTINCT FROM p.plan_version_id
          AND b.benefit_code = 'ai_quota'
          AND b.status = 'active'
        ORDER BY b.sort_weight ASC, b.id ASC
        LIMIT 1
    ) AS quota_grant_quantity
FROM membership_package p
JOIN membership_package_group g
    ON g.id = p.package_group_id
   AND g.tenant_id = p.tenant_id
   AND g.organization_id = p.organization_id
WHERE p.tenant_id = CAST($1 AS TEXT)
  AND (
        p.organization_id = CAST($2 AS TEXT)
        OR (
            p.organization_id = '0'
            AND CAST($2 AS TEXT) <> '0'
            AND NOT EXISTS (
                SELECT 1
                FROM membership_package po
                WHERE po.tenant_id = CAST($1 AS TEXT)
                  AND po.organization_id = CAST($2 AS TEXT)
                  AND CAST(po.external_id AS TEXT) = CAST($3 AS TEXT)
                  AND po.deleted_at IS NULL
            )
        )
      )
  AND CAST(p.external_id AS TEXT) = $3
  AND p.status = 'active'
  AND p.deleted_at IS NULL
  AND g.status = 'active'
  AND g.deleted_at IS NULL
ORDER BY
    CASE
        WHEN p.organization_id = CAST($2 AS TEXT) THEN 0
        ELSE 1
    END ASC,
    COALESCE(p.sort_weight, 0) ASC,
    p.id ASC
LIMIT 1
"#;

const LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID_PUBLIC: &str = r#"
SELECT
    CAST(p.external_id AS TEXT) AS package_external_id,
    p.name AS package_name,
    CAST(p.price_amount AS TEXT) AS price_amount,
    COALESCE(NULLIF(p.currency_code, ''), 'CNY') AS currency_code,
    CAST(p.duration_days AS BIGINT) AS duration_days,
    p.sku_id,
    p.name AS product_name,
    p.price_unit,
    p.audience AS package_audience,
    (
        SELECT CAST(b.grant_quantity AS TEXT)
        FROM membership_plan_benefit b
        WHERE b.tenant_id = p.tenant_id
          AND b.organization_id = p.organization_id
          AND b.plan_id = p.plan_id
          AND b.plan_version_id IS NOT DISTINCT FROM p.plan_version_id
          AND b.benefit_code = 'ai_quota'
          AND b.status = 'active'
        ORDER BY b.sort_weight ASC, b.id ASC
        LIMIT 1
    ) AS quota_grant_quantity
FROM membership_package p
JOIN membership_package_group g
    ON g.id = p.package_group_id
   AND g.tenant_id = p.tenant_id
   AND g.organization_id = p.organization_id
WHERE p.tenant_id = '__PLATFORM_TENANT__'
  AND p.organization_id = '0'
  AND g.tenant_id = '__PLATFORM_TENANT__'
  AND g.organization_id = '0'
  AND CAST(p.external_id AS TEXT) = $1
  AND p.status = 'active'
  AND p.deleted_at IS NULL
  AND g.status = 'active'
  AND g.deleted_at IS NULL
ORDER BY COALESCE(p.sort_weight, 0) ASC, p.id ASC
LIMIT 1
"#;

#[derive(Clone)]
pub struct PostgresCommerceMembershipOrderStore {
    pool: PgPool,
    partial_refund_executor:
        Option<std::sync::Arc<dyn sdkwork_order_service::PaymentRefundExecutorPort>>,
}

impl std::fmt::Debug for PostgresCommerceMembershipOrderStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PostgresCommerceMembershipOrderStore")
            .field("pool", &self.pool)
            .field(
                "partial_refund_executor",
                &self.partial_refund_executor.is_some(),
            )
            .finish()
    }
}

#[derive(Debug, Clone)]
struct MembershipPackageCatalog {
    package_external_id: String,
    package_name: String,
    price_amount: CommerceMoney,
    currency_code: String,
    duration_days: i64,
    sku_id: String,
    product_name: String,
    price_unit: String,
    audience: String,
    quota_grant_quantity: Option<i64>,
    seat_min: Option<i64>,
    seat_max: Option<i64>,
    seat_credit_monthly_amount: Option<i64>,
    seat_credit_policy_version: Option<String>,
}

/// Tenant-global packages with `team` audience deliver an organization-owned
/// asset; `personal`, `angel`, and `board` packages deliver user-owned assets.
/// Organization logins may buy only team-audience packages (tenant-global or
/// own-organization catalog rows), and tenant logins may not buy team packages.
/// This enforces the definition beneficiary rule in PAYMENT_SCOPE_SPEC.md section 2.
fn validate_membership_package_scope(
    package: &MembershipPackageCatalog,
    organization_id: &str,
) -> Result<(), CommerceServiceError> {
    let organization_scope = organization_id.trim();
    let is_organization = !organization_scope.is_empty() && organization_scope != "0";
    if is_organization && !package.audience.eq_ignore_ascii_case("team") {
        return Err(CommerceServiceError::conflict(
            "membership package beneficiary is not an organization",
        ));
    }
    if !is_organization && package.audience.eq_ignore_ascii_case("team") {
        return Err(CommerceServiceError::conflict(
            "team membership package requires an organization scope",
        ));
    }
    Ok(())
}

impl PostgresCommerceMembershipOrderStore {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            partial_refund_executor: None,
        }
    }

    /// Builds the store with the production PSP partial-refund executor. When
    /// absent (tests/embedded hosts) the shrink still persists the frozen
    /// quote, obligation and dedicated refund request, but never calls a PSP.
    pub fn with_partial_refund_executor(
        pool: PgPool,
        executor: std::sync::Arc<dyn sdkwork_order_service::PaymentRefundExecutorPort>,
    ) -> Self {
        Self {
            pool,
            partial_refund_executor: Some(executor),
        }
    }

    pub async fn create_membership_seat_shrink_request(
        &self,
        command: sdkwork_order_service::CreateMembershipSeatShrinkRequestCommand,
    ) -> Result<sdkwork_order_service::CreateMembershipSeatShrinkOutcome, CommerceServiceError>
    {
        let port = crate::membership_seat_shrink::RepositoryMembershipSeatShrinkPort::new(
            self.pool.clone(),
        );
        crate::membership_seat_shrink::create_membership_seat_shrink_request(
            &self.pool,
            command,
            &port,
            self.partial_refund_executor.as_deref(),
        )
        .await
    }

    pub async fn create_membership_seat_shrink_request_with_port(
        &self,
        command: sdkwork_order_service::CreateMembershipSeatShrinkRequestCommand,
        port: &dyn sdkwork_order_service::MembershipSeatShrinkPort,
    ) -> Result<sdkwork_order_service::CreateMembershipSeatShrinkOutcome, CommerceServiceError>
    {
        crate::membership_seat_shrink::create_membership_seat_shrink_request(
            &self.pool,
            command,
            port,
            self.partial_refund_executor.as_deref(),
        )
        .await
    }

    pub async fn create_membership_order(
        &self,
        mut command: CreateMembershipOrderCommand,
    ) -> Result<CreateMembershipOrderOutcome, CommerceServiceError> {
        // Resolve the operator-configured H5 payment domain (支付设置 → 域名设置)
        // before opening the transaction so the cashier deep-link follows it.
        let cashier_base_url = crate::payment_domain_bridge::resolve_h5_cashier_base_url(
            &self.pool,
            &command.tenant_id,
            command.organization_id.as_deref(),
        )
        .await?;
        let mut tx =
            self.pool.begin().await.map_err(|error| {
                store_error("failed to begin membership order transaction", error)
            })?;

        let mut package = if command.action == "recharge" {
            load_membership_quota_recharge_package(&mut tx, &command).await?
        } else {
            load_membership_package(&mut tx, &command).await?
        };
        // The package is the sole authority for recharge price and granted
        // quota: reject a client-supplied amount or grant before any replay
        // lookup can treat a changed parameter as a reused idempotency key.
        if command.action == "recharge" {
            validate_membership_quota_recharge_package(&package, &command)?;
        }
        if matches!(command.action.as_str(), "renew" | "upgrade") && package.price_unit == "seat" {
            // Team renewal/upgrade licenses are immutable. Read the
            // membership-owned seat pool and either adopt it (quantity omitted)
            // or require the explicit value to match it. Add_seats remains the
            // only way to expand the pool. Resolve before the transport replay
            // fingerprint so an omitted quantity and an explicit current-pool
            // quantity name the same request identity.
            let current_seats = load_current_team_subscription_seats(&mut tx, &command).await?;
            command.quantity = resolve_locked_team_seat_quantity(
                &command.action,
                command.quantity,
                command.quantity_explicit,
                current_seats,
            )?;
        }
        // The H5 cashier can resolve its provider after the order is created.
        // Persist the requested method without requiring a pre-seeded method
        // row. This transport replay check intentionally precedes quote reads:
        // an already-created order remains readable after its term expires.
        let method_key = normalize_method_key(&command.method);
        let request_fingerprint = membership_order_request_fingerprint(&command);
        if let Some(outcome) = load_membership_order_in_tx(
            &mut tx,
            &command,
            Some(&command.idempotency_key),
            None,
            cashier_base_url.as_deref(),
        )
        .await?
        {
            ensure_membership_request_fingerprint_matches(
                outcome.request_fingerprint.as_deref().unwrap_or_default(),
                &request_fingerprint,
            )?;
            tx.commit().await.map_err(|error| {
                store_error("failed to commit membership idempotency replay", error)
            })?;
            return Ok(outcome.value);
        }
        let mut seat_expansion_quote = None;
        let mut team_term_capture = None;
        if command.action == "add_seats" {
            let tenant_id = command.tenant_id.trim().parse::<i64>().map_err(|_| {
                CommerceServiceError::validation("membership order tenant id is invalid")
            })?;
            let organization_subject = command
                .organization_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    CommerceServiceError::validation(
                        "membership seat expansion requires an organization scope",
                    )
                })?;
            let organization_scope =
                sdkwork_utils_rust::organization_scope_id(Some(organization_subject))
                    .map(|value| i64::try_from(value).unwrap_or(0))
                    .unwrap_or(0);
            let current_term = sdkwork_membership_repository_sqlx::load_current_team_term(
                &mut *tx,
                tenant_id,
                organization_subject,
                organization_scope,
                &command.requested_at,
            )
            .await?
            .ok_or_else(|| {
                CommerceServiceError::conflict(
                    "team_subscription_inactive: no active current paid team term is available",
                )
            })?;
            let quote =
                crate::membership_seat_quote::build_seat_expansion_quote(&command, &current_term)?;
            // Expansion is priced only for the current term. Selling it while a
            // future prepaid period already exists would enlarge that period's
            // licensed seats without charging for it.
            let has_future_paid_period: bool = sqlx::query_scalar(
                r#"
                SELECT EXISTS (
                    SELECT 1
                    FROM membership_period
                    WHERE tenant_id = CAST($1 AS TEXT)
                      AND subscription_id = $2
                      AND organization_id = CAST($3 AS TEXT)
                      AND status NOT IN ('expired', 'cancelled')
                      AND starts_at >= CAST($4 AS TIMESTAMPTZ)
                )
                "#,
            )
            .bind(&command.tenant_id)
            .bind(&current_term.subscription_id)
            .bind(organization_scope.to_string())
            .bind(&current_term.period_ends_at)
            .fetch_one(&mut *tx)
            .await
            .map_err(|error| {
                store_error(
                    "failed to inspect future prepaid membership periods for seat expansion",
                    error,
                )
            })?;
            if has_future_paid_period {
                return Err(CommerceServiceError::conflict(
                    "membership_seat_expansion_future_period_conflict: seat expansion cannot cover a subscription with a future prepaid period",
                ));
            }
            let seat_ceiling = current_term
                .term
                .as_ref()
                .map(|term| term.seat_ceiling)
                .unwrap_or(0);
            let projected_seats = current_term
                .seats_purchased
                .checked_add(command.quantity)
                .unwrap_or(i64::MAX);
            if command.quantity < 1 || seat_ceiling <= 0 || projected_seats > seat_ceiling {
                return Err(CommerceServiceError::validation(
                    "membership seat expansion quantity exceeds the frozen term seat ceiling",
                ));
            }
            // The payment window cannot outlive the quoted term. Keeping the
            // order's own expiry equal to the quote window prevents the cashier
            // from accepting a payment that membership must later reject.
            command.expire_at = quote.valid_until.clone();
            seat_expansion_quote = Some(quote);
        } else if command.action != "recharge" {
            validate_membership_order_quantity_bounds(&package, &command.action, command.quantity)?;
            if package.price_unit == "seat" {
                team_term_capture = Some(crate::membership_seat_quote::build_team_term_capture(
                    &command,
                    package.price_amount.as_str().parse::<i64>().map_err(|_| {
                        CommerceServiceError::conflict(
                            "membership team seat unit price is not minor-unit money",
                        )
                    })?,
                    &package.currency_code,
                    package.seat_min.unwrap_or(1).max(1),
                    package.seat_max.unwrap_or(command.quantity).max(1),
                    package.seat_credit_monthly_amount,
                    package.seat_credit_policy_version.clone(),
                ));
            }
        }
        if command.action == "recharge" {
            // Recharge grants quota to the current subscription period and does
            // not create or extend a membership package duration.
            package.duration_days = 0;
        }
        // 团队/组织套餐的 `price_amount` 是单个席位一个计费周期的单价
        // （`price_unit='seat'`），订单金额按席位数量倍数计算。价格与金额都
        // 是最小货币单位的整数字符串，quantity=1 时与原单席位金额完全一致。
        let order_total = match seat_expansion_quote.as_ref() {
            Some(quote) => quote.quoted_amount_minor.to_string(),
            None => membership_order_total(package.price_amount.as_str(), command.quantity)?,
        };
        let order_currency_code = seat_expansion_quote
            .as_ref()
            .map(|quote| quote.currency_code.clone())
            .unwrap_or_else(|| package.currency_code.clone());
        let purchase_intent_key = membership_purchase_intent_key_for_quote(
            &command,
            &package.sku_id,
            // 购买意图的价格维度使用订单总额：同一套餐不同席位数不会复用
            // 彼此的待支付订单，quantity=1 时总额等于单价，历史行为不变。
            &order_total,
            &order_currency_code,
            package.duration_days,
            seat_expansion_quote.as_ref(),
        );

        expire_stale_membership_orders(&mut tx, &command, &purchase_intent_key).await?;
        if let Some(outcome) = load_membership_order_in_tx(
            &mut tx,
            &command,
            None,
            Some(&purchase_intent_key),
            cashier_base_url.as_deref(),
        )
        .await?
        {
            // The intent key binds package+total, but the payment method /
            // product ride in the fingerprint: reusing a pending order
            // created through a different method would silently charge the
            // wrong rail. Per-attempt identifiers (idempotency key, client
            // request number) are not bound here, so concurrent attempts at
            // the same intent still deduplicate onto the pending order.
            ensure_membership_intent_fingerprint_matches(
                outcome.request_fingerprint.as_deref().unwrap_or_default(),
                &request_fingerprint,
            )?;
            tx.commit().await.map_err(|error| {
                store_error("failed to commit reusable membership order", error)
            })?;
            return Ok(outcome.value);
        }

        let inserted = insert_membership_order(
            &mut tx,
            &command,
            &package,
            &order_total,
            &order_currency_code,
            &request_fingerprint,
            &purchase_intent_key,
        )
        .await?;
        if !inserted {
            if let Some(outcome) = load_membership_order_in_tx(
                &mut tx,
                &command,
                Some(&command.idempotency_key),
                None,
                cashier_base_url.as_deref(),
            )
            .await?
            {
                ensure_membership_request_fingerprint_matches(
                    outcome.request_fingerprint.as_deref().unwrap_or_default(),
                    &request_fingerprint,
                )?;
                tx.commit().await.map_err(|error| {
                    store_error("failed to commit concurrent membership replay", error)
                })?;
                return Ok(outcome.value);
            }
            if let Some(outcome) = load_membership_order_in_tx(
                &mut tx,
                &command,
                None,
                Some(&purchase_intent_key),
                cashier_base_url.as_deref(),
            )
            .await?
            {
                tx.commit().await.map_err(|error| {
                    store_error("failed to commit concurrent membership reuse", error)
                })?;
                return Ok(outcome.value);
            }
            return Err(CommerceServiceError::conflict(
                "membership order creation conflicted with another request",
            ));
        }
        insert_membership_order_item(
            &mut tx,
            &command,
            &package,
            &order_total,
            &order_currency_code,
            &method_key,
            team_term_capture.as_ref(),
            seat_expansion_quote.as_ref(),
        )
        .await?;
        insert_membership_order_amount_breakdown(
            &mut tx,
            &command,
            &package,
            &order_total,
            &order_currency_code,
        )
        .await?;
        if let Some(quote) = seat_expansion_quote.as_ref() {
            insert_membership_seat_quote(&mut tx, &command, quote).await?;
        }

        tx.commit()
            .await
            .map_err(|error| store_error("failed to commit membership order transaction", error))?;

        build_membership_order_outcome(
            &command,
            &package,
            &order_total,
            &order_currency_code,
            &method_key,
            cashier_base_url.as_deref(),
        )
    }

    /// Loads one membership order's immutable purchase metadata by order number
    /// for the order's owning user. Used by relay surfaces that poll an order
    /// after creation and must keep returning its package and action facts.
    pub async fn load_membership_order_by_order_no(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        order_no: &str,
    ) -> Result<Option<CreateMembershipOrderOutcome>, CommerceServiceError> {
        let cashier_base_url = crate::payment_domain_bridge::resolve_h5_cashier_base_url(
            &self.pool,
            tenant_id,
            organization_id,
        )
        .await?;
        let organization_id = normalize_organization_scope(organization_id);
        let row = sqlx::query(
            r#"
            SELECT
                o.id AS order_id,
                o.order_no,
                COALESCE(NULLIF(o.request_no, ''), o.order_no) AS out_trade_no,
                COALESCE(NULLIF(o.membership_action, ''), 'purchase') AS membership_action,
                TO_CHAR(o.expired_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS expires_at,
                CAST(COALESCE(ab.payable_amount, oi.total_amount, 0) AS TEXT) AS amount,
                COALESCE(NULLIF(ab.currency_code, ''), 'CNY') AS currency_code,
                COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'packageId', ''),
                    ''
                ) AS package_id,
                COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'productName', ''),
                    NULLIF(to_jsonb(oi) ->> 'title', ''),
                    NULLIF(to_jsonb(oi) ->> 'item_title', ''),
                    'Membership package'
                ) AS package_name,
                CAST(COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'durationDays', ''),
                    '0'
                ) AS BIGINT) AS duration_days,
                CAST(COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'quantity', ''),
                    '1'
                ) AS BIGINT) AS quantity,
                COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'paymentMethod', ''),
                    'wechat_pay'
                ) AS payment_method,
                o.status AS order_status
            FROM commerce_order o
            LEFT JOIN commerce_order_item oi
                ON oi.tenant_id = o.tenant_id
               AND oi.organization_id = o.organization_id
               AND oi.order_id = o.id
            LEFT JOIN commerce_order_amount_breakdown ab
                ON ab.tenant_id = o.tenant_id
               AND ab.organization_id = o.organization_id
               AND ab.order_id = o.id
               AND ab.allocation_type = 'order_total'
            WHERE o.tenant_id = CAST($1 AS TEXT)
              AND o.organization_id = CAST($2 AS TEXT)
              AND o.owner_user_id = CAST($3 AS TEXT)
              AND o.subject = 'membership'
              AND o.order_no = CAST($4 AS TEXT)
            ORDER BY oi.created_at ASC NULLS LAST, oi.id ASC
            LIMIT 1
            "#,
        )
        .bind(tenant_id)
        .bind(&organization_id)
        .bind(owner_user_id)
        .bind(order_no.trim())
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| store_error("failed to load membership order", error))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let action = string_cell(&row, "membership_action");
        let duration_days = if action == "recharge" {
            0
        } else {
            required_positive_integer_cell(&row, "duration_days")?
        };
        let amount = persisted_money_cell(&row, "amount", "membership order amount")?;
        let order_no = string_cell(&row, "order_no");
        let out_trade_no = string_cell(&row, "out_trade_no");
        let outcome = CreateMembershipOrderOutcome::new(
            &string_cell(&row, "order_id"),
            &action,
            &order_no,
            &out_trade_no,
            amount,
            &string_cell(&row, "currency_code"),
            &string_cell(&row, "package_id"),
            &string_cell(&row, "package_name"),
            duration_days,
            &string_cell(&row, "expires_at"),
            &string_cell(&row, "payment_method"),
            membership_order_status_label(&string_cell(&row, "order_status")),
            false,
            &membership_cashier_url(
                &string_cell(&row, "order_id"),
                &out_trade_no,
                cashier_base_url.as_deref(),
            ),
            row.try_get::<i64, _>("quantity").unwrap_or(1).max(1),
        )?;
        Ok(Some(outcome))
    }
}

struct StoredMembershipOrderOutcome {
    request_fingerprint: Option<String>,
    value: CreateMembershipOrderOutcome,
}

async fn load_membership_order_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
    idempotency_key: Option<&str>,
    purchase_intent_key: Option<&str>,
    cashier_base_url: Option<&str>,
) -> Result<Option<StoredMembershipOrderOutcome>, CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    let row = sqlx::query(
            r#"
            SELECT
                o.id AS order_id,
                o.order_no,
                COALESCE(NULLIF(o.request_no, ''), o.order_no) AS out_trade_no,
                o.request_fingerprint,
                COALESCE(NULLIF(o.membership_action, ''), $1) AS membership_action,
                TO_CHAR(o.expired_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS expires_at,
                CAST(COALESCE(ab.payable_amount, oi.total_amount, 0) AS TEXT) AS amount,
                COALESCE(NULLIF(ab.currency_code, ''), 'CNY') AS currency_code,
                COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'packageId', ''),
                    CAST(mp.external_id AS TEXT),
                    $2
                ) AS package_id,
                COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'productName', ''),
                    NULLIF(to_jsonb(oi) ->> 'title', ''),
                    NULLIF(to_jsonb(oi) ->> 'item_title', ''),
                    NULLIF(mp.name, ''),
                    'Membership package'
                ) AS package_name,
                CAST(COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'durationDays', ''),
                    CAST(mp.duration_days AS TEXT),
                    '0'
                ) AS BIGINT) AS duration_days,
                CAST(COALESCE(
                    NULLIF(COALESCE(to_jsonb(oi) ->> 'sku_snapshot_json', '{}')::jsonb ->> 'quantity', ''),
                    '1'
                ) AS BIGINT) AS quantity,
                $3 AS payment_method,
                o.status AS order_status
            FROM commerce_order o
            LEFT JOIN commerce_order_item oi
                ON oi.tenant_id = o.tenant_id
               AND oi.organization_id = o.organization_id
               AND oi.order_id = o.id
            LEFT JOIN commerce_order_amount_breakdown ab
                ON ab.tenant_id = o.tenant_id
               AND ab.organization_id = o.organization_id
               AND ab.order_id = o.id
            LEFT JOIN LATERAL (
                SELECT mp.external_id, mp.name, mp.duration_days
                FROM membership_package mp
                WHERE mp.sku_id = oi.sku_id
                  AND CAST(mp.external_id AS TEXT) = $2
                  AND mp.status = 'active'
                  AND mp.tenant_id = o.tenant_id
                  AND (
                        mp.organization_id = o.organization_id
                        OR (mp.organization_id = '0' AND o.organization_id <> '0')
                      )
                ORDER BY CASE WHEN mp.organization_id = o.organization_id THEN 0 ELSE 1 END,
                         mp.id ASC
                LIMIT 1
            ) mp ON TRUE
            WHERE o.tenant_id = CAST($4 AS TEXT)
              AND o.organization_id = CAST($5 AS TEXT)
              AND o.owner_user_id = CAST($6 AS TEXT)
              AND o.subject = 'membership'
              AND (
                    ($7::text IS NOT NULL AND o.idempotency_key = CAST($7 AS TEXT))
                    OR
                    ($8::text IS NOT NULL
                     AND o.purchase_intent_key = CAST($8 AS TEXT)
                     AND o.status IN ('draft', 'pending', 'pending_payment', 'unpaid', 'wait_pay', 'created')
                     AND o.expired_at IS NOT NULL
                     AND o.expired_at > $9::timestamptz)
                  )
            ORDER BY oi.created_at ASC NULLS LAST, oi.id ASC
            LIMIT 1
            "#,
        )
        .bind(&command.action)
        .bind(&command.package_id)
        .bind(normalize_method_key(&command.method))
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(idempotency_key)
        .bind(purchase_intent_key)
        .bind(&command.requested_at)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|error| store_error("failed to load reusable membership order", error))?;

    let Some(row) = row else {
        return Ok(None);
    };

    let order_no = string_cell(&row, "order_no");
    let out_trade_no = string_cell(&row, "out_trade_no");
    // `payable_amount`/`total_amount` are persisted integer minor units (money
    // columns are NUMERIC(20,0)). Converting them with the catalog-price helper
    // would multiply by 100 on every replay.
    let amount = persisted_money_cell(&row, "amount", "membership order amount")?;
    // 订阅期额度充值无时长概念，回放时按 0 处理
    let duration_days = if string_cell(&row, "membership_action") == "recharge" {
        0
    } else {
        required_positive_integer_cell(&row, "duration_days")?
    };

    let value = CreateMembershipOrderOutcome::new(
        &string_cell(&row, "order_id"),
        &string_cell(&row, "membership_action"),
        &order_no,
        &out_trade_no,
        amount,
        &string_cell(&row, "currency_code"),
        &string_cell(&row, "package_id"),
        &string_cell(&row, "package_name"),
        duration_days,
        &string_cell(&row, "expires_at"),
        &string_cell(&row, "payment_method"),
        membership_order_status_label(&string_cell(&row, "order_status")),
        true,
        &membership_cashier_url(
            &string_cell(&row, "order_id"),
            &out_trade_no,
            cashier_base_url,
        ),
        row.try_get::<i64, _>("quantity").unwrap_or(1).max(1),
    )?;
    Ok(Some(StoredMembershipOrderOutcome {
        request_fingerprint: optional_string_cell(&row, "request_fingerprint"),
        value,
    }))
}

async fn expire_stale_membership_orders(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
    purchase_intent_key: &str,
) -> Result<(), CommerceServiceError> {
    sqlx::query(
        r#"
        UPDATE commerce_order
        SET status = 'expired', payment_status = 'expired', updated_at = CAST($1 AS TIMESTAMPTZ)
        WHERE tenant_id = CAST($2 AS TEXT)
          AND organization_id = CAST($3 AS TEXT)
          AND owner_user_id = CAST($4 AS TEXT)
          AND subject = 'membership'
          AND purchase_intent_key = CAST($5 AS TEXT)
          AND status IN ('draft', 'pending', 'pending_payment', 'unpaid', 'wait_pay', 'created')
          AND expired_at IS NOT NULL
          AND expired_at <= $6::timestamptz
        "#,
    )
    .bind(&command.requested_at)
    .bind(&command.tenant_id)
    .bind(normalize_organization_scope(
        command.organization_id.as_deref(),
    ))
    .bind(&command.owner_user_id)
    .bind(purchase_intent_key)
    .bind(&command.requested_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to expire stale membership orders", error))?;
    Ok(())
}

async fn load_membership_package(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
) -> Result<MembershipPackageCatalog, CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    let row = if command.tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
        )))
        .bind(&command.package_id)
        .fetch_optional(&mut **tx)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID)
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.package_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|error| store_error("failed to load membership package", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            if membership_package_organization_configured_tx(
                tx,
                &command.tenant_id,
                &organization_id,
                &command.package_id,
            )
            .await?
            {
                return Err(CommerceServiceError::conflict(
                    "membership package is configured but not active",
                ));
            }
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
            )))
            .bind(&command.package_id)
            .fetch_optional(&mut **tx)
            .await
        }
    }
    .map_err(|error| store_error("failed to load membership package", error))?
    .ok_or_else(|| CommerceServiceError::conflict("membership package is unavailable"))?;

    let package = map_membership_package_row(&row)?;
    validate_membership_package_scope(&package, &organization_id)?;
    Ok(package)
}

async fn membership_package_organization_configured_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: &str,
    package_external_id: &str,
) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM membership_package
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id IN (CAST($2 AS TEXT), '0')
              AND CAST(external_id AS TEXT) = CAST($3 AS TEXT)
              AND deleted_at IS NULL
        )
        "#,
    )
    .bind(tenant_id)
    .bind(organization_id)
    .bind(package_external_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to inspect organization membership package configuration",
            error,
        )
    })
}

async fn load_current_team_subscription_seats(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
) -> Result<Option<i64>, CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    let organization_scope =
        sdkwork_utils_rust::organization_scope_id(Some(organization_id.as_str()))
            .map(|value| value.to_string())
            .unwrap_or_else(|| "0".to_owned());
    let row = sqlx::query(LOAD_CURRENT_TEAM_SUBSCRIPTION_SEATS)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&organization_scope)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to load the current team subscription seat count",
                error,
            )
        })?;
    row.map(|row| required_positive_integer_cell(&row, "seats_purchased"))
        .transpose()
}

async fn load_membership_quota_recharge_package(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
) -> Result<MembershipPackageCatalog, CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    let row = if command.tenant_id.trim().is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
            LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
        )))
        .bind(&command.package_id)
        .fetch_optional(&mut **tx)
        .await
    } else {
        let scoped_row = sqlx::query(LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID)
            .bind(&command.tenant_id)
            .bind(&organization_id)
            .bind(&command.package_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|error| store_error("failed to load membership recharge package", error))?;
        if scoped_row.is_some() {
            Ok(scoped_row)
        } else {
            if membership_package_organization_configured_tx(
                tx,
                &command.tenant_id,
                &organization_id,
                &command.package_id,
            )
            .await?
            {
                return Err(CommerceServiceError::conflict(
                    "membership recharge package is configured but not active",
                ));
            }
            sqlx::query(sqlx::AssertSqlSafe(catalog_sql(
                LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
            )))
            .bind(&command.package_id)
            .fetch_optional(&mut **tx)
            .await
        }
    }
    .map_err(|error| store_error("failed to load membership recharge package", error))?
    .ok_or_else(|| CommerceServiceError::conflict("membership recharge package is unavailable"))?;

    let package = map_membership_package_row(&row)?;
    validate_membership_package_scope(&package, &organization_id)?;
    Ok(package)
}

/// The package is the sole authority for recharge price and granted quota.
/// `quantity` remains the seat count and therefore cannot multiply a recharge.
fn validate_membership_quota_recharge_package(
    package: &MembershipPackageCatalog,
    command: &CreateMembershipOrderCommand,
) -> Result<(), CommerceServiceError> {
    if command.amount.is_some() {
        return Err(CommerceServiceError::validation(
            "membership recharge amount is server-priced and must not be supplied by the client",
        ));
    }
    if command.quantity != 1 {
        return Err(CommerceServiceError::validation(
            "membership quota recharge requires quantity to be 1",
        ));
    }
    if !package.price_unit.eq_ignore_ascii_case("package") {
        return Err(CommerceServiceError::conflict(
            "membership recharge package must use package pricing",
        ));
    }
    let expected_quantity = package.quota_grant_quantity.ok_or_else(|| {
        CommerceServiceError::conflict("membership recharge package has no active ai_quota benefit")
    })?;
    if expected_quantity <= 0 {
        return Err(CommerceServiceError::conflict(
            "membership recharge package ai_quota benefit is invalid",
        ));
    }
    if command.grant_quantity != Some(expected_quantity) {
        return Err(CommerceServiceError::validation(
            "membership recharge grantQuantity does not match the server package rule",
        ));
    }
    Ok(())
}

fn map_membership_package_row(
    row: &sqlx::postgres::PgRow,
) -> Result<MembershipPackageCatalog, CommerceServiceError> {
    let sku_id = string_cell(row, "sku_id");
    if sku_id.trim().is_empty() {
        return Err(CommerceServiceError::conflict(
            "membership package product sku is unavailable",
        ));
    }

    let quota_grant_quantity = optional_string_cell(row, "quota_grant_quantity")
        .map(|value| {
            value.trim().parse::<i64>().map_err(|_| {
                CommerceServiceError::conflict("membership package ai_quota benefit is invalid")
            })
        })
        .transpose()?;

    Ok(MembershipPackageCatalog {
        package_external_id: string_cell(row, "package_external_id"),
        package_name: string_cell(row, "package_name"),
        price_amount: commerce_money_cell(row, "price_amount", "membership package price amount")?,
        currency_code: string_cell(row, "currency_code")
            .trim()
            .to_ascii_uppercase(),
        duration_days: required_positive_integer_cell(row, "duration_days")?,
        sku_id,
        product_name: string_cell(row, "product_name"),
        price_unit: optional_string_cell(row, "price_unit")
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "package".to_owned()),
        audience: optional_string_cell(row, "package_audience")
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "personal".to_owned()),
        quota_grant_quantity,
        seat_min: row.try_get::<Option<i64>, _>("seat_min").ok().flatten(),
        seat_max: row.try_get::<Option<i64>, _>("seat_max").ok().flatten(),
        seat_credit_monthly_amount: row
            .try_get::<Option<i64>, _>("seat_credit_monthly_amount")
            .ok()
            .flatten(),
        seat_credit_policy_version: optional_string_cell(row, "seat_credit_policy_version"),
    })
}

async fn insert_membership_order(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
    _package: &MembershipPackageCatalog,
    order_total: &str,
    order_currency_code: &str,
    request_fingerprint: &str,
    purchase_intent_key: &str,
) -> Result<bool, CommerceServiceError> {
    let organization_id = normalize_organization_scope(command.organization_id.as_deref());
    let payload = serde_json::json!({
        "id": command.order_id,
        "tenant_id": command.tenant_id,
        "organization_id": organization_id,
        "owner_user_id": command.owner_user_id,
        "order_no": command.order_no,
        "order_type": "membership",
        "subject": "membership",
        // `jsonb_populate_record` writes NULL for every absent key, which
        // overrides the column default. `scene_code` is NOT NULL, so an absent
        // key fails the insert outright; state the scene this order belongs to.
        "scene_code": OrderScene::Membership.as_str(),
        // Same contract for `tags`, which is NOT NULL with a JSONB array check
        // constraint. The value must be a real JSON array: binding the string
        // "[]" would populate the column with a JSON *string* and trip
        // `ck_commerce_order_tags_json`.
        "tags": Vec::<String>::new(),
        "status": "pending_payment",
        "pay_status": "pending",
        "payment_status": "pending",
        "fulfillment_status": "unfulfilled",
        // `jsonb_populate_record` writes NULL for every absent key, which
        // overrides the column default. State the non-null attempt counter.
        "fulfillment_credit_attempt": 0,
        "refund_status": "none",
        "total_amount": order_total,
        "currency_code": order_currency_code,
        "request_no": command.out_trade_no,
        "idempotency_key": command.idempotency_key,
        "request_fingerprint": request_fingerprint,
        "purchase_intent_key": purchase_intent_key,
        "membership_action": command.action,
        "requested_at": command.requested_at,
        "requested_at_provenance": "order_request",
        "created_at": command.requested_at,
        "paid_at": null,
        "cancelled_at": null,
        "expired_at": command.expire_at,
        "updated_at": command.requested_at,
    });
    let result = sqlx::query(
        r#"
        INSERT INTO commerce_order
        SELECT * FROM jsonb_populate_record(NULL::commerce_order, $1::jsonb)
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(payload.to_string())
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert membership order", error))?;
    Ok(result.rows_affected() == 1)
}

async fn insert_membership_order_item(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
    package: &MembershipPackageCatalog,
    order_total: &str,
    order_currency_code: &str,
    payment_method: &str,
    team_term: Option<&sdkwork_order_service::MembershipTeamTermCapture>,
    seat_expansion_quote: Option<&sdkwork_order_service::MembershipSeatExpansionQuote>,
) -> Result<(), CommerceServiceError> {
    let snapshot = membership_order_item_snapshot_json(
        package,
        command,
        payment_method,
        order_total,
        order_currency_code,
        team_term,
        seat_expansion_quote,
    );
    let unit_price_amount = seat_expansion_quote
        .map(|quote| quote.seat_unit_price_minor.to_string())
        .unwrap_or_else(|| package.price_amount.as_str().to_owned());
    let payload = serde_json::json!({
        "id": command.order_item_id,
        "tenant_id": command.tenant_id,
        "organization_id": normalize_organization_scope(command.organization_id.as_deref()),
        "order_id": command.order_id,
        "sku_id": package.sku_id,
        "sku_snapshot_json": snapshot,
        "title": package.package_name,
        "item_title": package.package_name,
        "quantity": command.quantity,
        "unit_price_amount": unit_price_amount,
        // Amount columns store canonical integer smallest-unit strings; the
        // owner list/detail readers parse them with CommerceMoney::new.
        "discount_amount": "0",
        "tax_amount": "0",
        "total_amount": order_total,
        "fulfillment_status": "unfulfilled",
        "refund_status": "none",
        "created_at": command.requested_at,
    });
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
        SELECT * FROM jsonb_populate_record(NULL::commerce_order_item, $1::jsonb)
        ON CONFLICT (id) DO NOTHING
        "#,
    )
    .bind(payload.to_string())
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert membership order item", error))?;
    Ok(())
}

async fn insert_membership_order_amount_breakdown(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
    _package: &MembershipPackageCatalog,
    order_total: &str,
    order_currency_code: &str,
) -> Result<(), CommerceServiceError> {
    let payload = serde_json::json!({
        "id": format!("{}-amount", command.order_id),
        "tenant_id": command.tenant_id,
        "organization_id": normalize_organization_scope(command.organization_id.as_deref()),
        "order_id": command.order_id,
        "order_item_id": null,
        "allocation_type": "order_total",
        "original_amount": order_total,
        // Canonical integer smallest-unit string; the owner order list parses
        // discount_amount with CommerceMoney::new and rejects decimals.
        "discount_amount": "0",
        "payable_amount": order_total,
        "currency_code": order_currency_code,
        "created_at": command.requested_at,
        "updated_at": command.requested_at,
    });
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
        SELECT * FROM jsonb_populate_record(NULL::commerce_order_amount_breakdown, $1::jsonb)
        ON CONFLICT (id) DO NOTHING
        "#,
    )
    .bind(payload.to_string())
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert membership order amount breakdown", error))?;
    Ok(())
}

fn membership_order_item_snapshot_json(
    package: &MembershipPackageCatalog,
    command: &CreateMembershipOrderCommand,
    payment_method: &str,
    order_total: &str,
    order_currency_code: &str,
    team_term: Option<&sdkwork_order_service::MembershipTeamTermCapture>,
    seat_expansion_quote: Option<&sdkwork_order_service::MembershipSeatExpansionQuote>,
) -> String {
    let mut snapshot = serde_json::json!({
        "skuId": package.sku_id,
        "productName": package.product_name,
        "packageId": package.package_external_id,
        "durationDays": package.duration_days,
        "quantity": command.quantity,
        "clientRequestNo": command.client_request_no,
        "source": command.source,
        "action": command.action,
        "paymentMethod": payment_method,
        "paymentProduct": command.payment_product,
        "orderItemId": command.order_item_id,
        "requestedAt": command.requested_at,
        "currencyCode": order_currency_code,
    });
    // Recharge settlement consumes only the validated server package grant;
    // the recorded amount is the authoritative order total, never client input.
    if command.action == "recharge" {
        snapshot["grantQuantity"] = serde_json::json!(package.quota_grant_quantity);
        snapshot["rechargeAmount"] = serde_json::json!(order_total);
    }
    if let Some(term) = team_term {
        snapshot["teamTerm"] = serde_json::json!({
            "orderItemId": term.order_item_id,
            "requestedAt": term.requested_at,
            "seatUnitPriceMinor": term.seat_unit_price_minor,
            "currencyCode": term.currency_code,
            "seatFloor": term.seat_floor,
            "seatCeiling": term.seat_ceiling,
            "seatCreditMonthlyAmount": term.seat_credit_monthly_amount,
            "seatCreditPolicyVersion": term.seat_credit_policy_version,
            "pricingSource": term.pricing_source,
        });
    }
    if let Some(quote) = seat_expansion_quote {
        snapshot["seatExpansion"] = serde_json::json!({
            "quoteId": quote.quote_id,
            "subscriptionId": quote.subscription_id,
            "periodId": quote.period_id,
            "subscriptionVersion": quote.subscription_version,
            "termVersion": quote.term_version,
            "periodStartsAt": quote.period_starts_at,
            "periodEndsAt": quote.period_ends_at,
            "requestedAt": quote.requested_at,
            "validUntil": quote.valid_until,
            "seatUnitPriceMinor": quote.seat_unit_price_minor,
            "currencyCode": quote.currency_code,
            "addedSeats": quote.added_seats,
            "totalTimeMicros": quote.total_time_micros,
            "remainingTimeMicros": quote.remaining_time_micros,
            "formulaVersion": quote.formula_version,
            "quotedAmountMinor": quote.quoted_amount_minor,
        });
    }
    snapshot.to_string()
}

fn build_membership_order_outcome(
    command: &CreateMembershipOrderCommand,
    package: &MembershipPackageCatalog,
    order_total: &str,
    order_currency_code: &str,
    payment_method: &str,
    cashier_base_url: Option<&str>,
) -> Result<CreateMembershipOrderOutcome, CommerceServiceError> {
    let order_total = CommerceMoney::new(order_total).map_err(|message| {
        CommerceServiceError::storage(format!("invalid membership order total: {message}"))
    })?;
    CreateMembershipOrderOutcome::new(
        &command.order_id,
        &command.action,
        &command.order_no,
        &command.out_trade_no,
        order_total,
        order_currency_code,
        &package.package_external_id,
        &package.package_name,
        package.duration_days,
        &command.expire_at,
        payment_method,
        "pending_payment",
        false,
        &membership_cashier_url(&command.order_id, &command.out_trade_no, cashier_base_url),
        command.quantity,
    )
}

#[allow(clippy::too_many_arguments)]
async fn insert_membership_seat_quote(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipOrderCommand,
    quote: &sdkwork_order_service::MembershipSeatExpansionQuote,
) -> Result<(), CommerceServiceError> {
    sqlx::query(
        r#"
        INSERT INTO commerce_membership_seat_quote
            (id, tenant_id, organization_id, owner_user_id, order_id, order_item_id,
             subscription_id, period_id, subscription_version, term_version,
             period_starts_at, period_ends_at, requested_at, term_unit_price_minor,
             currency_code, added_seats, total_time_micros, remaining_time_micros,
             formula_version, quoted_amount_minor, valid_until, created_at)
        VALUES
            ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT), $5, $6,
             $7, $8, $9, $10,
             CAST($11 AS TIMESTAMPTZ), CAST($12 AS TIMESTAMPTZ),
             CAST($13 AS TIMESTAMPTZ), $14,
             $15, $16, $17, $18,
             $19, $20, CAST($21 AS TIMESTAMPTZ), CAST($13 AS TIMESTAMPTZ))
        "#,
    )
    .bind(&quote.quote_id)
    .bind(&command.tenant_id)
    .bind(normalize_organization_scope(
        command.organization_id.as_deref(),
    ))
    .bind(&command.owner_user_id)
    .bind(&command.order_id)
    .bind(&command.order_item_id)
    .bind(&quote.subscription_id)
    .bind(&quote.period_id)
    .bind(quote.subscription_version)
    .bind(quote.term_version)
    .bind(&quote.period_starts_at)
    .bind(&quote.period_ends_at)
    .bind(&quote.requested_at)
    .bind(quote.seat_unit_price_minor)
    .bind(&quote.currency_code)
    .bind(quote.added_seats)
    .bind(quote.total_time_micros)
    .bind(quote.remaining_time_micros)
    .bind(&quote.formula_version)
    .bind(quote.quoted_amount_minor)
    .bind(&quote.valid_until)
    .execute(&mut **tx)
    .await
    .map_err(|error| store_error("failed to insert membership seat quote", error))?;
    Ok(())
}

fn membership_cashier_url(
    order_id: &str,
    out_trade_no: &str,
    cashier_base_url: Option<&str>,
) -> String {
    build_commerce_cashier_url_with_base(
        commerce_cashier_scene(Some("membership")),
        order_id,
        out_trade_no,
        cashier_base_url,
    )
}

fn membership_order_status_label(status: &str) -> &str {
    match status.trim().to_ascii_lowercase().as_str() {
        "paid" | "fulfilled" | "completed" => "paid",
        "cancelled" | "canceled" | "expired" => "closed",
        _ => "pending_payment",
    }
}

fn normalize_organization_scope(organization_id: Option<&str>) -> String {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(PLATFORM_ORGANIZATION_SCOPE_SENTINEL)
        .to_owned()
}

fn normalize_method_key(method: &str) -> String {
    match method.trim().to_ascii_lowercase().as_str() {
        "wechat" => "wechat_pay".to_string(),
        other => other.to_string(),
    }
}

fn commerce_money_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
    field_name: &str,
) -> Result<CommerceMoney, CommerceServiceError> {
    let value = string_cell(row, column);
    let cents = money_cents(&value)
        .map_err(|_| CommerceServiceError::storage(format!("invalid {field_name}: {value}")))?;
    CommerceMoney::new(&cents.to_string())
        .map_err(|message| CommerceServiceError::storage(format!("{message}: {value}")))
}

/// Reads a persisted money column that is already integer minor units.
///
/// Money columns are `NUMERIC(20,0)`; applying the catalog-price (major → minor)
/// conversion to them multiplies the amount by 100 on every replay.
fn persisted_money_cell(
    row: &sqlx::postgres::PgRow,
    column: &str,
    field_name: &str,
) -> Result<CommerceMoney, CommerceServiceError> {
    let value = string_cell(row, column);
    CommerceMoney::new(value.trim()).map_err(|message| {
        CommerceServiceError::storage(format!("invalid {field_name}: {message}: {value}"))
    })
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

fn optional_string_cell(row: &sqlx::postgres::PgRow, column: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(column).ok().flatten()
}

fn string_cell(row: &sqlx::postgres::PgRow, column: &str) -> String {
    optional_string_cell(row, column).unwrap_or_default()
}

fn required_positive_integer_cell(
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
    if value <= 0 {
        return Err(CommerceServiceError::storage(format!(
            "integer column {column} must be greater than zero"
        )));
    }
    Ok(value)
}

fn store_error(context: &str, error: sqlx::Error) -> CommerceServiceError {
    crate::sql_store_error::map_sqlx_store_error(context, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_membership_cashier_url_uses_virtual_scene() {
        let url = membership_cashier_url("MB123", "MEMBERSHIP123", None);
        assert!(url.contains("scene=virtual"));
        assert!(url.contains("/cashier/MB123"));
        let configured =
            membership_cashier_url("MB123", "MEMBERSHIP123", Some("https://h5.example.com/"));
        assert!(configured.starts_with("https://h5.example.com/cashier/MB123"));
    }

    #[test]
    fn postgres_membership_package_query_stays_within_the_membership_owner() {
        // The SKU projection into the merchandise-owned `commerce_product_sku` /
        // `commerce_product_spu` tables was retired on 2026-09-23. `membership_package`
        // owns the display name, so neither package query may reach across owners: no
        // left join, and none of the version-agnostic `to_jsonb(s) ->> '...'` reflection
        // that used to paper over the two catalog column shapes.
        for sql in [
            LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID,
            LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
            LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID,
            LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
        ] {
            assert!(!sql.contains("LEFT JOIN"));
            assert!(!sql.contains("to_jsonb("));
            assert!(sql.contains("p.name AS product_name"));
            // Membership-owned lifecycle filter, unrelated to catalog sales status.
            assert!(sql.contains("p.status = 'active'"));
            assert!(sql.contains("g.status = 'active'"));
        }

        let source = include_str!("postgres_membership_order.rs");
        assert!(source.contains("jsonb_populate_record(NULL::commerce_order,"));
        assert!(source.contains("jsonb_populate_record(NULL::commerce_order_item,"));
        assert!(source.contains("jsonb_populate_record(NULL::commerce_order_amount_breakdown,"));
        assert!(source.contains("to_jsonb(oi) ->> 'sku_snapshot_json'"));
        assert!(source.contains("to_jsonb(oi) ->> 'item_title'"));
        assert!(source.contains("AND o.expired_at > $9::timestamptz"));
        assert!(source.contains("AND expired_at <= $6::timestamptz"));
    }

    #[test]
    fn membership_order_payload_states_every_not_null_column_added_by_migrations() {
        // `jsonb_populate_record` writes NULL for every absent key, and that
        // NULL overrides the column default. So every NOT NULL column whose
        // default was added by a migration must be named explicitly in the
        // payload. Omitting `scene_code` failed every membership checkout with
        // "null value in column \"scene_code\" ... violates not-null
        // constraint" (HTTP 50001); `tags` is the same trap one column over.
        let source = include_str!("postgres_membership_order.rs");
        assert!(source.contains(r#""scene_code": OrderScene::Membership.as_str(),"#));
        assert!(source.contains(r#""tags": Vec::<String>::new(),"#));
        // The stated scene must be canonical and reachable from the filters.
        assert_eq!(
            OrderScene::parse(OrderScene::Membership.as_str()),
            Ok(OrderScene::Membership)
        );
    }

    #[test]
    fn postgres_membership_catalog_queries_resolve_the_platform_tenant_placeholder() {
        for template in [
            LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
            LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID_PUBLIC,
        ] {
            let sql = catalog_sql(template);
            assert!(!sql.contains("__PLATFORM_TENANT__"));
        }
    }

    #[test]
    fn postgres_membership_total_multiplies_the_per_seat_price() {
        assert_eq!(membership_order_total("9900", 1).unwrap(), "9900");
        assert_eq!(membership_order_total("9900", 3).unwrap(), "29700");
        assert!(membership_order_total("9900", 0).is_err());
        assert!(membership_order_total("9900", 10_001).is_err());
    }

    #[test]
    fn renew_and_upgrade_quantity_locks_adopt_or_match_the_current_team_seats() {
        for action in ["renew", "upgrade"] {
            // Omitted quantity adopts the authoritative membership seat pool,
            // not the router's historical default of one.
            assert_eq!(
                resolve_locked_team_seat_quantity(action, 1, false, Some(7)).unwrap(),
                7
            );
            // Supplying the current count explicitly is an equivalent intent.
            assert_eq!(
                resolve_locked_team_seat_quantity(action, 7, true, Some(7)).unwrap(),
                7
            );

            for requested in [1, 6, 8] {
                let error = resolve_locked_team_seat_quantity(action, requested, true, Some(7))
                    .expect_err("a different explicit seat quantity must be rejected");
                assert_eq!(
                    error.kind(),
                    &sdkwork_contract_service::CommerceServiceErrorKind::Validation
                );
                assert!(error.message().contains("keep the current team seat count"));
                assert!(error.message().contains(action));
            }
        }
    }

    #[test]
    fn renew_and_upgrade_quantity_locks_require_a_current_team_subscription() {
        for action in ["renew", "upgrade"] {
            let error = resolve_locked_team_seat_quantity(action, 1, false, None)
                .expect_err("without a current seat pool there is no authoritative count");
            assert_eq!(
                error.kind(),
                &sdkwork_contract_service::CommerceServiceErrorKind::Validation
            );
            assert!(error.message().contains("active team subscription"));
            assert!(resolve_locked_team_seat_quantity(action, 0, true, Some(0)).is_err());
        }
    }

    #[test]
    fn renew_and_upgrade_seat_lookup_reads_the_membership_owned_current_seat_pool() {
        let sql = LOAD_CURRENT_TEAM_SUBSCRIPTION_SEATS;
        assert!(sql.contains("FROM membership_subscription ms"));
        assert!(sql.contains("ms.seats_purchased"));
        assert!(sql.contains("ms.subject_type = 'organization'"));
        assert!(sql.contains("ms.organization_binding_status = 'bound'"));
        assert!(
            sql.contains(
                "ms.status IN ('pending_activation', 'active', 'grace_period', 'expired')"
            )
        );
        assert!(sql.contains("LEFT JOIN membership_plan l"));
        assert!(sql.contains("COALESCE(l.audience, 'personal') = 'team'"));
        // Only the current seat count is read; no mutable catalog price is
        // turned into a proration basis here.
        assert!(!sql.contains("price_amount"));
    }

    #[test]
    fn postgres_membership_snapshot_records_the_seat_quantity() {
        let command = CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "team-package-1",
            "purchase",
            "wechat_pay",
            "wechat_native",
            "order-1",
            "item-1",
            "MB1",
            "MEMBERSHIP1",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-1",
            None,
            None,
            None,
            None,
            3,
        )
        .expect("membership command");
        let package = MembershipPackageCatalog {
            package_external_id: "team-package-1".to_owned(),
            package_name: "Team Seats".to_owned(),
            price_amount: CommerceMoney::new("9900").expect("unit price"),
            currency_code: "CNY".to_owned(),
            duration_days: 30,
            sku_id: "sku-team-1".to_owned(),
            product_name: "Team Seats".to_owned(),
            price_unit: "seat".to_owned(),
            audience: "team".to_owned(),
            quota_grant_quantity: None,
            seat_min: None,
            seat_max: None,
            seat_credit_monthly_amount: None,
            seat_credit_policy_version: None,
        };

        let snapshot = membership_order_item_snapshot_json(
            &package,
            &command,
            "wechat_pay",
            "29700",
            "CNY",
            None,
            None,
        );
        let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
        assert_eq!(value["quantity"], 3);
        assert_eq!(value["packageId"], "team-package-1");
    }

    /// A non-prorated order total still uses one frozen unit price × quantity.
    /// An `add_seats` total is supplied by the immutable remaining-term quote.
    #[test]
    fn postgres_membership_order_total_is_unit_price_times_quantity() {
        assert_eq!(membership_order_total("6800", 5).unwrap(), "34000");
        assert_eq!(membership_order_total("6800", 1).unwrap(), "6800");

        let command = CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "team-package-1",
            "add_seats",
            "wechat_pay",
            "wechat_native",
            "order-2",
            "item-2",
            "MB2",
            "MEMBERSHIP2",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-2",
            None,
            None,
            None,
            None,
            5,
        )
        .expect("seat expansion command");
        let package = MembershipPackageCatalog {
            package_external_id: "team-package-1".to_owned(),
            package_name: "Team Seats".to_owned(),
            price_amount: CommerceMoney::new("6800").expect("unit price"),
            currency_code: "CNY".to_owned(),
            duration_days: 30,
            sku_id: "sku-team-1".to_owned(),
            product_name: "Team Seats".to_owned(),
            price_unit: "seat".to_owned(),
            audience: "team".to_owned(),
            quota_grant_quantity: None,
            seat_min: None,
            seat_max: None,
            seat_credit_monthly_amount: None,
            seat_credit_policy_version: None,
        };

        let snapshot = membership_order_item_snapshot_json(
            &package,
            &command,
            "wechat_pay",
            "34000",
            "CNY",
            None,
            None,
        );
        let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
        // The settlement snapshot carries the action and the added seat count so
        // membership fulfillment can branch on `add_seats` before the
        // new-subscription path.
        assert_eq!(value["action"], "add_seats");
        assert_eq!(value["quantity"], 5);
    }

    #[test]
    fn membership_order_snapshot_carries_request_time_and_frozen_term_policy() {
        let command = CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "team-package-1",
            "renew",
            "wechat_pay",
            "wechat_native",
            "order-1",
            "item-1",
            "MB1",
            "MEMBERSHIP1",
            "2026-07-26T00:00:00.123456Z",
            "2026-07-26T00:30:00Z",
            "idem-1",
            None,
            None,
            None,
            None,
            3,
        )
        .expect("membership command");
        let package = MembershipPackageCatalog {
            package_external_id: "team-package-1".to_owned(),
            package_name: "Team Seats".to_owned(),
            price_amount: CommerceMoney::new("9900").expect("unit price"),
            currency_code: "CNY".to_owned(),
            duration_days: 30,
            sku_id: "sku-team-1".to_owned(),
            product_name: "Team Seats".to_owned(),
            price_unit: "seat".to_owned(),
            audience: "team".to_owned(),
            quota_grant_quantity: None,
            seat_min: Some(3),
            seat_max: Some(200),
            seat_credit_monthly_amount: None,
            seat_credit_policy_version: None,
        };
        let capture = crate::membership_seat_quote::build_team_term_capture(
            &command, 9900, "CNY", 3, 200, None, None,
        );
        let snapshot = membership_order_item_snapshot_json(
            &package,
            &command,
            "wechat_pay",
            "29700",
            "CNY",
            Some(&capture),
            None,
        );
        let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
        assert_eq!(value["orderItemId"], "item-1");
        assert_eq!(value["requestedAt"], "2026-07-26T00:00:00.123456Z");
        assert_eq!(value["teamTerm"]["seatUnitPriceMinor"], 9900);
        assert_eq!(value["teamTerm"]["seatFloor"], 3);
        assert_eq!(value["teamTerm"]["pricingSource"], "order_catalog_capture");
    }

    fn recharge_command() -> CreateMembershipOrderCommand {
        CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "201",
            "recharge",
            "wechat_pay",
            "wechat_native",
            "order-recharge",
            "item-recharge",
            "MB-RECHARGE",
            "MEMBERSHIP-RECHARGE",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-recharge",
            None,
            None,
            Some(500),
            None,
            1,
        )
        .expect("valid recharge command")
    }

    fn recharge_package() -> MembershipPackageCatalog {
        MembershipPackageCatalog {
            package_external_id: "201".to_owned(),
            package_name: "Basic Monthly".to_owned(),
            price_amount: CommerceMoney::new("9900").expect("server package price"),
            currency_code: "CNY".to_owned(),
            duration_days: 30,
            sku_id: "sku-basic-monthly".to_owned(),
            product_name: "Basic Monthly".to_owned(),
            price_unit: "package".to_owned(),
            audience: "personal".to_owned(),
            quota_grant_quantity: Some(500),
            seat_min: None,
            seat_max: None,
            seat_credit_monthly_amount: None,
            seat_credit_policy_version: None,
        }
    }

    #[test]
    fn membership_package_beneficiary_must_match_payment_scope() {
        let mut team = recharge_package();
        team.audience = "team".to_owned();
        assert!(validate_membership_package_scope(&team, "900001").is_ok());
        assert!(validate_membership_package_scope(&team, "0").is_err());
        assert!(validate_membership_package_scope(&team, "").is_err());

        let mut personal = recharge_package();
        personal.audience = "personal".to_owned();
        assert!(validate_membership_package_scope(&personal, "0").is_ok());
        assert!(validate_membership_package_scope(&personal, "").is_ok());
        assert!(validate_membership_package_scope(&personal, "900001").is_err());
    }

    #[test]
    fn membership_package_queries_keep_same_owner_group_and_block_inactive_org_fallback() {
        for sql in [
            LOAD_MEMBERSHIP_PACKAGE_BY_EXTERNAL_ID,
            LOAD_MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_BY_EXTERNAL_ID,
        ] {
            assert!(sql.contains("g.tenant_id = p.tenant_id"));
            assert!(sql.contains("g.organization_id = p.organization_id"));
            assert!(sql.contains("NOT EXISTS ("));
            assert!(sql.contains("po.organization_id = CAST($2 AS TEXT)"));
            assert!(sql.contains("p.audience AS package_audience"));
        }
    }

    #[test]
    fn seat_priced_packages_enforce_catalog_bounds_before_payment() {
        let mut package = recharge_package();
        package.price_unit = "seat".to_owned();
        package.seat_min = Some(3);
        package.seat_max = Some(200);
        assert!(validate_membership_order_quantity_bounds(&package, "purchase", 2).is_err());
        assert!(validate_membership_order_quantity_bounds(&package, "purchase", 3).is_ok());
        // Renew/upgrade keep the current seat count: an existing subscriber is
        // not making a new minimum commitment, so the catalog floor does not
        // block continuing on a higher plan. The ceiling still applies.
        assert!(validate_membership_order_quantity_bounds(&package, "renew", 2).is_ok());
        assert!(validate_membership_order_quantity_bounds(&package, "upgrade", 2).is_ok());
        assert!(validate_membership_order_quantity_bounds(&package, "renew", 0).is_err());
        assert!(validate_membership_order_quantity_bounds(&package, "upgrade", 0).is_err());
        assert!(validate_membership_order_quantity_bounds(&package, "renew", 200).is_ok());
        assert!(validate_membership_order_quantity_bounds(&package, "renew", 201).is_err());
        assert!(validate_membership_order_quantity_bounds(&package, "upgrade", 201).is_err());
        assert!(validate_membership_order_quantity_bounds(&package, "add_seats", 1).is_ok());
        assert!(validate_membership_order_quantity_bounds(&package, "add_seats", 201).is_err());
    }

    #[test]
    fn package_priced_packages_reject_quantity_multiplication_and_expansion() {
        let package = recharge_package();
        assert!(validate_membership_order_quantity_bounds(&package, "purchase", 1).is_ok());
        assert!(validate_membership_order_quantity_bounds(&package, "purchase", 3).is_err());
        assert!(validate_membership_order_quantity_bounds(&package, "add_seats", 1).is_err());
    }

    #[test]
    fn postgres_membership_purchase_keeps_loading_the_server_catalog_price() {
        let mut command = recharge_command();
        command.action = "purchase".to_owned();
        command.grant_quantity = None;
        let package = recharge_package();
        let total = membership_order_total(package.price_amount.as_str(), command.quantity)
            .expect("catalog-priced purchase total");
        assert_eq!(total, "9900");
        let snapshot = membership_order_item_snapshot_json(
            &package,
            &command,
            "wechat_pay",
            &total,
            "CNY",
            None,
            None,
        );
        let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
        assert_eq!(value["packageId"], "201");
        assert_eq!(value["action"], "purchase");
        assert!(value.get("rechargeAmount").is_none());
    }

    #[test]
    fn postgres_membership_recharge_uses_server_package_price_and_grant_rule() {
        let command = recharge_command();
        let package = recharge_package();
        validate_membership_quota_recharge_package(&package, &command)
            .expect("valid server-priced recharge");
        let total = membership_order_total(package.price_amount.as_str(), command.quantity)
            .expect("recharge total");
        assert_eq!(total, "9900");

        let snapshot = membership_order_item_snapshot_json(
            &package,
            &command,
            "wechat_pay",
            &total,
            "CNY",
            None,
            None,
        );
        let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
        assert_eq!(value["grantQuantity"], 500);
        assert_eq!(value["rechargeAmount"], "9900");
    }

    #[test]
    fn postgres_membership_recharge_rejects_client_amounts_and_illegal_quantities() {
        for amount in ["0.01", "-1.00", "10.00"] {
            let mut command = recharge_command();
            command.amount = Some(amount.to_owned());
            assert!(
                validate_membership_quota_recharge_package(&recharge_package(), &command).is_err()
            );
        }
        for grant_quantity in [None, Some(-1), Some(0), Some(499), Some(501)] {
            let mut command = recharge_command();
            command.grant_quantity = grant_quantity;
            assert!(
                validate_membership_quota_recharge_package(&recharge_package(), &command).is_err()
            );
        }
        let mut command = recharge_command();
        command.quantity = 3;
        assert!(validate_membership_quota_recharge_package(&recharge_package(), &command).is_err());

        let mut package = recharge_package();
        package.price_unit = "seat".to_owned();
        assert!(validate_membership_quota_recharge_package(&package, &recharge_command()).is_err());
    }
}
