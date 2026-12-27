use std::sync::Arc;

use sdkwork_contract_service::CommerceServiceError;
use sdkwork_database_sqlx::DatabasePool;
use sdkwork_membership_repository_sqlx::{
    AppMembershipStore, AppMembershipSubject, CompensateMembershipPurchaseCommand,
    FulfillPaidMembershipPurchaseCommand, GrantCouponSubscriptionCommand,
    MembershipCouponSubscriptionRevokePort as MembershipCouponRevokeStorePort,
    MembershipPurchaseRefundPort as MembershipRefundStorePort, PostgresCommerceMembershipStore,
    RechargeSubscriptionQuotaCommand, RevokeCouponSubscriptionCommand,
};
use sdkwork_order_service::{
    CouponSubscriptionFulfillmentOutcome, CouponSubscriptionFulfillmentRequest,
    CouponSubscriptionRevokeOutcome, CouponSubscriptionRevokePort, CouponSubscriptionRevokeRequest,
    MembershipPurchaseFulfillmentFuture, MembershipPurchaseFulfillmentOutcome,
    MembershipPurchaseFulfillmentPort, MembershipPurchaseFulfillmentRequest,
    MembershipPurchaseRefundCommand, MembershipPurchaseRefundOutcome, MembershipPurchaseRefundPort,
    MembershipQuotaRechargeFulfillmentOutcome, MembershipQuotaRechargeFulfillmentRequest,
};

#[derive(Clone)]
pub struct StoreMembershipFulfillmentAdapter {
    store: PostgresCommerceMembershipStore,
}

impl StoreMembershipFulfillmentAdapter {
    pub fn from_database_pool(pool: &DatabasePool) -> Result<Self, String> {
        // 服务端权威持久化仅支持 PostgreSQL（DATABASE_SPEC：authoritative-server）
        #[allow(unreachable_patterns)]
        let pool = match pool {
            DatabasePool::Postgres(pool, _) => pool,
            _ => panic!("authoritative persistence requires a PostgreSQL pool (DATABASE_SPEC: authoritative-server)"),
        };
        Ok(Self {
            store: PostgresCommerceMembershipStore::new(pool.clone()),
        })
    }
}

impl MembershipPurchaseFulfillmentPort for StoreMembershipFulfillmentAdapter {
    fn fulfill_membership_purchase<'a>(
        &'a self,
        request: MembershipPurchaseFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseFulfillmentOutcome> {
        Box::pin(async move {
            let command = paid_purchase_command(request)?;
            let outcome = self.store.fulfill_paid_purchase(command).await?;
            Ok(MembershipPurchaseFulfillmentOutcome {
                accepted: outcome.accepted,
                replayed: outcome.replayed,
                fulfillment_status: outcome.fulfillment_status,
            })
        })
    }

    fn fulfill_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionFulfillmentOutcome> {
        Box::pin(async move {
            let subject = membership_subject(
                &request.tenant_id,
                request.organization_id.as_deref(),
                &request.owner_user_id,
            )?;
            let command = GrantCouponSubscriptionCommand {
                subject,
                product_id: request.product_id,
                sku_id: request.sku_id,
                package_id: request.package_id,
                order_id: request.order_id.clone(),
                subscription_id: format!("coupon-subscription-{}", request.order_id),
                request_no: request.request_no,
                idempotency_key: request.idempotency_key,
                requested_at: sdkwork_membership_repository_sqlx::shared::current_timestamp_string(
                ),
                period: request.period,
                duration_days: request.duration_days,
                daily_quota: request.daily_quota,
                total_quota: request.total_quota,
            };
            let outcome = self.store.grant_coupon_subscription(command).await?;
            Ok(CouponSubscriptionFulfillmentOutcome {
                accepted: outcome.accepted,
                replayed: outcome.replayed,
                subscription_id: outcome.subscription_id,
                starts_at: outcome.starts_at,
                expires_at: outcome.expires_at,
                fulfillment_status: outcome.fulfillment_status,
            })
        })
    }

    fn fulfill_membership_quota_recharge<'a>(
        &'a self,
        request: MembershipQuotaRechargeFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipQuotaRechargeFulfillmentOutcome> {
        Box::pin(async move {
            let command = paid_recharge_command(request)?;
            let outcome = self.store.recharge_subscription_quota(command).await?;
            Ok(MembershipQuotaRechargeFulfillmentOutcome {
                accepted: outcome.accepted,
                replayed: outcome.replayed,
                subscription_id: outcome.subscription_id,
                balance_after: outcome.balance_after,
                fulfillment_status: if outcome.replayed {
                    "replayed".to_owned()
                } else {
                    "fulfilled".to_owned()
                },
            })
        })
    }
}

impl MembershipPurchaseRefundPort for StoreMembershipFulfillmentAdapter {
    fn compensate_paid_purchase<'a>(
        &'a self,
        request: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome> {
        Box::pin(async move {
            let subject = membership_subject(
                &request.subject.tenant_id,
                request.subject.organization_id.as_deref(),
                &request.subject.owner_user_id,
            )?;
            let outcome = self
                .store
                .compensate_paid_purchase(CompensateMembershipPurchaseCommand {
                    subject,
                    refund_id: request.refund_id,
                    refund_no: request.refund_no,
                    order_id: request.order_id,
                    amount: request.amount,
                    currency_code: request.currency_code,
                    request_no: request.request_no,
                    idempotency_key: request.idempotency_key,
                })
                .await?;
            Ok(MembershipPurchaseRefundOutcome {
                accepted: outcome.accepted,
                replayed: outcome.replayed,
                fulfillment_status: outcome.fulfillment_status,
                compensation_id: outcome.compensation_id,
            })
        })
    }
}

impl CouponSubscriptionRevokePort for StoreMembershipFulfillmentAdapter {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome> {
        Box::pin(async move {
            let subject = membership_subject(
                &request.tenant_id,
                request.organization_id.as_deref(),
                &request.owner_user_id,
            )?;
            let outcome = self
                .store
                .revoke_coupon_subscription(RevokeCouponSubscriptionCommand {
                    subject,
                    order_id: request.order_id,
                    request_no: request.request_no,
                    idempotency_key: request.idempotency_key,
                    reason: request.reason,
                })
                .await?;
            Ok(CouponSubscriptionRevokeOutcome {
                accepted: outcome.accepted,
                replayed: outcome.replayed,
                fulfillment_status: outcome.fulfillment_status,
                revocation_id: outcome.revocation_id,
                subscription_id: outcome.subscription_id,
                revoked_grant_count: outcome.revoked_grant_count,
            })
        })
    }
}

pub fn membership_purchase_fulfillment_port_from_database_pool(
    pool: &DatabasePool,
) -> Result<Arc<dyn MembershipPurchaseFulfillmentPort>, String> {
    StoreMembershipFulfillmentAdapter::from_database_pool(pool).map(|adapter| {
        let port: Arc<dyn MembershipPurchaseFulfillmentPort> = Arc::new(adapter);
        port
    })
}

pub fn membership_purchase_refund_port_from_database_pool(
    pool: &DatabasePool,
) -> Result<Arc<dyn MembershipPurchaseRefundPort>, String> {
    StoreMembershipFulfillmentAdapter::from_database_pool(pool).map(|adapter| {
        let port: Arc<dyn MembershipPurchaseRefundPort> = Arc::new(adapter);
        port
    })
}

/// Builds the purchase fulfillment port on a PostgreSQL pool owned by an
/// embedding host.
pub fn membership_purchase_fulfillment_port_from_postgres_pool(
    pool: sqlx::PgPool,
) -> Arc<dyn MembershipPurchaseFulfillmentPort> {
    Arc::new(StoreMembershipFulfillmentAdapter {
        store: PostgresCommerceMembershipStore::new(pool),
    })
}

pub fn membership_purchase_refund_port_from_postgres_pool(
    pool: sqlx::PgPool,
) -> Arc<dyn MembershipPurchaseRefundPort> {
    Arc::new(StoreMembershipFulfillmentAdapter {
        store: PostgresCommerceMembershipStore::new(pool),
    })
}

pub fn membership_coupon_subscription_revoke_port_from_database_pool(
    pool: &DatabasePool,
) -> Result<Arc<dyn CouponSubscriptionRevokePort>, String> {
    StoreMembershipFulfillmentAdapter::from_database_pool(pool).map(|adapter| {
        let port: Arc<dyn CouponSubscriptionRevokePort> = Arc::new(adapter);
        port
    })
}

pub fn membership_coupon_subscription_revoke_port_from_postgres_pool(
    pool: sqlx::PgPool,
) -> Arc<dyn CouponSubscriptionRevokePort> {
    Arc::new(StoreMembershipFulfillmentAdapter {
        store: PostgresCommerceMembershipStore::new(pool),
    })
}

fn paid_purchase_command(
    request: MembershipPurchaseFulfillmentRequest,
) -> Result<FulfillPaidMembershipPurchaseCommand, CommerceServiceError> {
    let (paid_amount, currency_code) =
        paid_order_money(request.paid_amount, request.currency_code)?;
    let membership_id = format!("membership-{}", request.order_id);
    let subject = membership_subject(
        &request.tenant_id,
        request.organization_id.as_deref(),
        &request.owner_user_id,
    )?;
    Ok(FulfillPaidMembershipPurchaseCommand {
        subject,
        // 团队/组织套餐的原始组织主体字符串（可能不是数字 id）；
        // 非数字主体在上面已映射为 organization_id = 0，但仍由该通道
        // 透传给会员仓库存档。
        organization_subject_id: request
            .organization_id
            .clone()
            .filter(|value| !value.trim().is_empty()),
        // 团队/组织套餐的席位数。`action = 'add_seats'` 时这是**要追加**
        // 的席位数（会员侧执行 `seats_purchased += seats`），其余动作仍是
        // 订单购买的席位总数。
        seats: request.quantity.max(1),
        package_id: request.package_id,
        order_id: request.order_id,
        membership_id,
        order_no: request.order_no,
        request_no: request.request_no,
        idempotency_key: request.idempotency_key,
        paid_at: request.paid_at,
        // 动作原样透传：`add_seats` 在会员侧先于新建订阅路径分流，
        // `purchase`/`renew`/`upgrade` 行为不变。
        action: request.action,
        paid_amount,
        currency_code,
        team_term: request.team_term.map(|term| {
            sdkwork_membership_repository_sqlx::MembershipTeamTermCapture {
                order_item_id: term.order_item_id,
                requested_at: term.requested_at,
                seat_unit_price_minor: term.seat_unit_price_minor,
                currency_code: term.currency_code,
                seat_floor: term.seat_floor,
                seat_ceiling: term.seat_ceiling,
                seat_credit_monthly_amount: term.seat_credit_monthly_amount,
                seat_credit_policy_version: term.seat_credit_policy_version,
                pricing_source: term.pricing_source,
            }
        }),
        seat_expansion_quote: request.seat_expansion_quote.map(|quote| {
            sdkwork_membership_repository_sqlx::MembershipSeatExpansionQuote {
                quote_id: quote.quote_id,
                subscription_id: quote.subscription_id,
                period_id: quote.period_id,
                subscription_version: quote.subscription_version,
                term_version: quote.term_version,
                period_starts_at: quote.period_starts_at,
                period_ends_at: quote.period_ends_at,
                requested_at: quote.requested_at,
                valid_until: quote.valid_until,
                seat_unit_price_minor: quote.seat_unit_price_minor,
                currency_code: quote.currency_code,
                added_seats: quote.added_seats,
                total_time_micros: quote.total_time_micros,
                remaining_time_micros: quote.remaining_time_micros,
                formula_version: quote.formula_version,
                quoted_amount_minor: quote.quoted_amount_minor,
            }
        }),
    })
}

fn paid_recharge_command(
    request: MembershipQuotaRechargeFulfillmentRequest,
) -> Result<RechargeSubscriptionQuotaCommand, CommerceServiceError> {
    let (paid_amount, currency_code) =
        paid_order_money(request.paid_amount, request.currency_code)?;
    let subject = membership_subject(
        &request.tenant_id,
        request.organization_id.as_deref(),
        &request.owner_user_id,
    )?;
    Ok(RechargeSubscriptionQuotaCommand {
        subject,
        order_id: request.order_id,
        quantity: request.quantity,
        paid_amount,
        currency_code,
        request_no: request.request_no,
        idempotency_key: request.idempotency_key,
        requested_at: sdkwork_membership_repository_sqlx::shared::current_timestamp_string(),
    })
}

fn paid_order_money(
    paid_amount: i64,
    currency_code: String,
) -> Result<(i64, String), CommerceServiceError> {
    if paid_amount <= 0 {
        return Err(CommerceServiceError::validation(
            "membership order paid amount must be greater than zero",
        ));
    }
    let currency_code = currency_code.trim().to_ascii_uppercase();
    if currency_code.len() != 3
        || !currency_code
            .bytes()
            .all(|value| value.is_ascii_alphabetic())
    {
        return Err(CommerceServiceError::validation(
            "membership order paid currency must be an ISO 4217 code",
        ));
    }
    Ok((paid_amount, currency_code))
}

fn membership_subject(
    tenant_id: &str,
    organization_id: Option<&str>,
    owner_user_id: &str,
) -> Result<AppMembershipSubject, CommerceServiceError> {
    Ok(AppMembershipSubject {
        tenant_id: positive_identifier(tenant_id, "tenant id")?,
        organization_id: organization_identifier(organization_id),
        user_id: positive_identifier(owner_user_id, "owner user id")?,
    })
}

fn positive_identifier(value: &str, name: &str) -> Result<i64, CommerceServiceError> {
    value
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| CommerceServiceError::validation(format!("membership {name} is invalid")))
}

/// 组织主体 id 在上游是字符串（团队/组织套餐可能使用非数字主体标识），而
/// `AppMembershipSubject.organization_id` 仍是 i64：数字主体原样传递，字符串
/// 平面主体（`iamorg-<uuid>`）经 canonical 投影映射为确定性数值作用域，
/// 原始字符串仍由 `organization_subject_id` 继续透传。
fn organization_identifier(value: Option<&str>) -> i64 {
    sdkwork_utils_rust::organization_scope_id(value)
        .and_then(|mapped| i64::try_from(mapped).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{
        paid_purchase_command, paid_recharge_command, MembershipPurchaseFulfillmentRequest,
        MembershipQuotaRechargeFulfillmentRequest,
    };

    fn purchase_request() -> MembershipPurchaseFulfillmentRequest {
        MembershipPurchaseFulfillmentRequest {
            action: "upgrade".to_owned(),
            tenant_id: "100001".to_owned(),
            organization_id: Some("0".to_owned()),
            owner_user_id: "42".to_owned(),
            order_id: "order-1".to_owned(),
            order_no: "MB-1".to_owned(),
            package_id: 21,
            paid_at: "2026-07-08T00:00:00Z".to_owned(),
            request_no: "request-1".to_owned(),
            idempotency_key: "membership-purchase:fulfill:order-1".to_owned(),
            quantity: 2,
            paid_amount: 6500,
            currency_code: "cny".to_owned(),
            team_term: None,
            seat_expansion_quote: None,
        }
    }

    #[test]
    fn paid_purchase_command_carries_discounted_order_amount_and_currency() {
        let command = paid_purchase_command(purchase_request()).expect("valid paid purchase");

        assert_eq!(command.paid_amount, 6500);
        assert_eq!(command.currency_code, "CNY");
        assert_eq!(command.package_id, 21);
        assert_eq!(command.seats, 2);
    }

    #[test]
    fn paid_purchase_command_rejects_non_positive_amount_or_invalid_currency() {
        for (paid_amount, currency_code) in [(0, "CNY"), (-1, "CNY"), (6500, ""), (6500, "CN")] {
            let mut request = purchase_request();
            request.paid_amount = paid_amount;
            request.currency_code = currency_code.to_owned();
            assert!(paid_purchase_command(request).is_err());
        }
    }

    #[test]
    fn paid_recharge_command_carries_discounted_order_amount_and_currency() {
        let request = MembershipQuotaRechargeFulfillmentRequest {
            tenant_id: "100001".to_owned(),
            organization_id: Some("0".to_owned()),
            owner_user_id: "42".to_owned(),
            order_id: "order-2".to_owned(),
            quantity: 1000,
            paid_amount: 2990,
            currency_code: "cny".to_owned(),
            request_no: "request-2".to_owned(),
            idempotency_key: "membership-recharge:fulfill:order-2".to_owned(),
        };
        let command = paid_recharge_command(request).expect("valid paid recharge");

        assert_eq!(command.paid_amount, 2990);
        assert_eq!(command.currency_code, "CNY");
        assert_eq!(command.quantity, 1000);
    }

    #[test]
    fn paid_recharge_command_rejects_non_positive_amount_or_invalid_currency() {
        for (paid_amount, currency_code) in [(0, "CNY"), (-1, "CNY"), (2990, ""), (2990, "CN")] {
            let request = MembershipQuotaRechargeFulfillmentRequest {
                tenant_id: "100001".to_owned(),
                organization_id: None,
                owner_user_id: "42".to_owned(),
                order_id: "order-2".to_owned(),
                quantity: 1000,
                paid_amount,
                currency_code: currency_code.to_owned(),
                request_no: "request-2".to_owned(),
                idempotency_key: "membership-recharge:fulfill:order-2".to_owned(),
            };
            assert!(paid_recharge_command(request).is_err());
        }
    }
}
