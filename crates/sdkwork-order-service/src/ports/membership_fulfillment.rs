use std::future::Future;
use std::pin::Pin;

use sdkwork_contract_service::CommerceServiceError;

pub type MembershipPurchaseFulfillmentFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CommerceServiceError>> + Send + 'a>>;

/// Immutable commercial team-term snapshot carried from the order line into
/// membership at paid fulfillment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipTeamTermCapture {
    pub order_item_id: String,
    pub requested_at: String,
    pub seat_unit_price_minor: i64,
    pub currency_code: String,
    pub seat_floor: i64,
    pub seat_ceiling: i64,
    pub seat_credit_monthly_amount: Option<i64>,
    pub seat_credit_policy_version: Option<String>,
    pub pricing_source: String,
}

/// Immutable order-owned remaining-period quote proof for a paid expansion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipSeatExpansionQuote {
    pub quote_id: String,
    pub subscription_id: String,
    pub period_id: String,
    pub subscription_version: i64,
    pub term_version: i64,
    pub period_starts_at: String,
    pub period_ends_at: String,
    pub requested_at: String,
    pub valid_until: String,
    pub seat_unit_price_minor: i64,
    pub currency_code: String,
    pub added_seats: i64,
    pub total_time_micros: i64,
    pub remaining_time_micros: i64,
    pub formula_version: String,
    pub quoted_amount_minor: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipPurchaseSettlementSnapshot {
    pub action: String,
    pub order_no: String,
    pub package_id: i64,
    /// 订阅期额度充值数量（仅 action=recharge）。
    pub grant_quantity: Option<i64>,
    /// 席位数量：团队/组织套餐按席位计价，单席位订单为 1。
    pub quantity: i64,
    /// 订单优惠后的实付金额，单位为该币种的最小货币单位。
    pub paid_amount: i64,
    /// 实付金额的 ISO 4217 币种代码。
    pub currency_code: String,
    /// Frozen team term facts for a purchase/renewal/upgrade.
    pub team_term: Option<MembershipTeamTermCapture>,
    /// Frozen remaining-period price proof for an `add_seats` order.
    pub seat_expansion_quote: Option<MembershipSeatExpansionQuote>,
}

/// 订阅期额度充值履约请求：向当前有效会员订阅的权益账户追加额度。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipQuotaRechargeFulfillmentRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub order_id: String,
    pub quantity: i64,
    /// 订单优惠后的实付金额，单位为该币种的最小货币单位。
    pub paid_amount: i64,
    /// 实付金额的 ISO 4217 币种代码。
    pub currency_code: String,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipQuotaRechargeFulfillmentOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub subscription_id: String,
    pub balance_after: i64,
    pub fulfillment_status: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipPurchaseFulfillmentRequest {
    pub action: String,
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub order_id: String,
    pub order_no: String,
    pub package_id: i64,
    pub paid_at: String,
    pub request_no: String,
    pub idempotency_key: String,
    /// 席位数量：团队/组织套餐按席位计价，单席位订单为 1。
    pub quantity: i64,
    /// 订单优惠后的实付金额，单位为该币种的最小货币单位。
    pub paid_amount: i64,
    /// 实付金额的 ISO 4217 币种代码。
    pub currency_code: String,
    /// Frozen team term facts for a purchase/renewal/upgrade.
    pub team_term: Option<MembershipTeamTermCapture>,
    /// Frozen remaining-period price proof for an `add_seats` order.
    pub seat_expansion_quote: Option<MembershipSeatExpansionQuote>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipPurchaseFulfillmentOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub fulfillment_status: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipPurchaseRefundSubject {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipPurchaseRefundCommand {
    pub subject: MembershipPurchaseRefundSubject,
    pub refund_id: String,
    pub refund_no: String,
    pub order_id: String,
    pub amount: i64,
    pub currency_code: String,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipPurchaseRefundOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub fulfillment_status: String,
    pub compensation_id: String,
}

pub trait MembershipPurchaseRefundPort: Send + Sync {
    fn compensate_paid_purchase<'a>(
        &'a self,
        command: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome>;
}

pub const MEMBERSHIP_PURCHASE_REFUND_PORT: &str = "membership.purchase.refund";

pub struct NoopMembershipPurchaseRefundPort;

impl MembershipPurchaseRefundPort for NoopMembershipPurchaseRefundPort {
    fn compensate_paid_purchase<'a>(
        &'a self,
        _command: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "membership purchase refund compensation port is not configured",
            ))
        })
    }
}

/// Revokes a coupon-granted (zero-captured) membership subscription and exactly
/// the entitlement grants its internal purchase created.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CouponSubscriptionRevokeRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub order_id: String,
    pub request_no: String,
    pub idempotency_key: String,
    pub reason: String,
}

/// Recorded outcome of a coupon subscription revocation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CouponSubscriptionRevokeOutcome {
    pub accepted: bool,
    /// The order (or idempotency key) was already revoked; recorded facts were
    /// returned instead of acting again.
    pub replayed: bool,
    pub fulfillment_status: String,
    pub revocation_id: String,
    pub subscription_id: String,
    pub revoked_grant_count: i64,
}

/// Membership-owned coupon subscription revocation used by order refunds.
pub trait CouponSubscriptionRevokePort: Send + Sync {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome>;
}

/// Stable membership-owned identity of one refund's coupon subscription revoke.
///
/// `refund_id` is the provider refund id when money moved, and the refund
/// request id for a zero-captured coupon redemption refund.
pub fn membership_coupon_subscription_revoke_idempotency_key(refund_id: &str) -> String {
    format!("membership-coupon-revoke:{refund_id}")
}

pub const MEMBERSHIP_COUPON_SUBSCRIPTION_REVOKE_PORT: &str =
    "membership.coupon.subscription.revoke";

pub struct NoopCouponSubscriptionRevokePort;

impl CouponSubscriptionRevokePort for NoopCouponSubscriptionRevokePort {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        _request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "membership coupon subscription revoke port is not configured",
            ))
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CouponSubscriptionFulfillmentRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub order_id: String,
    pub product_id: String,
    pub sku_id: String,
    pub package_id: i64,
    pub period: String,
    pub duration_days: i64,
    pub daily_quota: i64,
    pub total_quota: i64,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CouponSubscriptionFulfillmentOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub subscription_id: String,
    pub starts_at: String,
    pub expires_at: String,
    pub fulfillment_status: String,
}

pub trait MembershipPurchaseFulfillmentPort: Send + Sync {
    fn fulfill_membership_purchase<'a>(
        &'a self,
        request: MembershipPurchaseFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseFulfillmentOutcome>;

    fn fulfill_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionFulfillmentOutcome>;

    fn fulfill_membership_quota_recharge<'a>(
        &'a self,
        request: MembershipQuotaRechargeFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipQuotaRechargeFulfillmentOutcome>;
}

pub fn membership_purchase_fulfillment_idempotency_key(order_id: &str) -> String {
    format!("membership-purchase:fulfill:{order_id}")
}

/// 订阅期额度充值的结算幂等键。
pub fn membership_quota_recharge_idempotency_key(order_id: &str) -> String {
    format!("membership-quota-recharge:fulfill:{order_id}")
}

pub const MEMBERSHIP_PURCHASE_FULFILLMENT_PORT: &str = "membership.purchase.fulfillment";

/// No-op adapter used when membership fulfillment is not wired at gateway assembly.
pub struct NoopMembershipPurchaseFulfillmentPort;

impl MembershipPurchaseFulfillmentPort for NoopMembershipPurchaseFulfillmentPort {
    fn fulfill_membership_purchase<'a>(
        &'a self,
        _request: MembershipPurchaseFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseFulfillmentOutcome> {
        Box::pin(async move {
            Ok(MembershipPurchaseFulfillmentOutcome {
                accepted: false,
                replayed: false,
                fulfillment_status: "awaiting_external_fulfillment".to_owned(),
            })
        })
    }

    fn fulfill_coupon_subscription<'a>(
        &'a self,
        _request: CouponSubscriptionFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionFulfillmentOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "membership coupon subscription fulfillment port is not configured",
            ))
        })
    }

    fn fulfill_membership_quota_recharge<'a>(
        &'a self,
        _request: MembershipQuotaRechargeFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipQuotaRechargeFulfillmentOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "membership quota recharge fulfillment port is not configured",
            ))
        })
    }
}
