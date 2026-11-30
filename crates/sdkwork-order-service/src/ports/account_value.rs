use std::future::Future;
use std::pin::Pin;

use sdkwork_contract_service::{CommerceLedgerDirection, CommerceMoney, CommerceServiceError};

use crate::{
    AccountValueAssetCode, AccountValueFulfillmentContext, AccountValueOrderSubject,
    AccountValueRequestReviewAction, AccountValueRequestView, FulfillAccountValueOrderCommand,
    FulfillAccountValueOrderOutcome, ReviewAccountValueRequestCommand,
};

pub type AccountValueFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CommerceServiceError>> + Send + 'a>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountValueLedgerOperation {
    Credit,
    Debit,
    Reversal,
    Hold,
    HoldSettle,
    HoldRelease,
}

impl AccountValueLedgerOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Credit => "credit",
            Self::Debit => "debit",
            Self::Reversal => "reversal",
            Self::Hold => "hold",
            Self::HoldSettle => "hold_settle",
            Self::HoldRelease => "hold_release",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountValueLedgerCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub asset: AccountValueAssetCode,
    pub amount: CommerceMoney,
    pub currency_code: String,
    pub operation: AccountValueLedgerOperation,
    pub direction: CommerceLedgerDirection,
    pub business_type: String,
    pub resource_id: String,
    pub request_no: String,
    pub idempotency_key: String,
    /// Credit owner fence. Only credit adjustments send this to Account.
    pub fencing_key: Option<String>,
    /// Original credit idempotency key for a fenced debit/reversal compensation.
    pub compensation_of_idempotency_key: Option<String>,
    /// Explicit recovery owner that supersedes the original credit fence.
    pub superseded_by_fencing_key: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountValueLedgerOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub ledger_entry_id: Option<String>,
    pub account_effect_reference_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaymentRefundExecutionRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub refund_request_id: String,
    pub original_order_id: String,
    pub amount: CommerceMoney,
    pub currency_code: String,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaymentPayoutExecutionRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub withdrawal_request_id: String,
    pub amount: CommerceMoney,
    pub currency_code: String,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaymentExecutorOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub provider_reference_id: Option<String>,
    pub status: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountValueRequestStatusCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub subject: AccountValueOrderSubject,
    pub request_id: String,
    pub action: AccountValueRequestReviewAction,
    pub status: String,
    pub reason_code: Option<String>,
    pub review_comment: Option<String>,
    pub provider_reference_id: Option<String>,
    pub account_effect_reference_id: Option<String>,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CouponRedemptionRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub coupon_code: String,
    pub order_id: String,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CouponSubscriptionPeriod {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CouponRedemptionBenefit {
    TokenBankCredit {
        grant_amount: CommerceMoney,
    },
    PointsCredit {
        grant_amount: CommerceMoney,
    },
    CashCredit {
        grant_amount: CommerceMoney,
        /// ISO-4217 currency of the cash wallet the coupon credits. The cash
        /// asset has no intrinsic unit, so this must travel from the coupon
        /// rule through the order snapshot instead of defaulting to CNY.
        currency_code: String,
    },
    Subscription {
        product_id: String,
        sku_id: String,
        package_id: i64,
        period: CouponSubscriptionPeriod,
        duration_days: i64,
        daily_quota: i64,
        total_quota: i64,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CouponRedemptionOutcome {
    pub accepted: bool,
    pub replayed: bool,
    pub benefit: CouponRedemptionBenefit,
}

impl CouponSubscriptionPeriod {
    pub fn parse(value: &str) -> Result<Self, CommerceServiceError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "day" => Ok(Self::Day),
            "week" => Ok(Self::Week),
            "month" => Ok(Self::Month),
            "quarter" => Ok(Self::Quarter),
            "year" => Ok(Self::Year),
            _ => Err(CommerceServiceError::validation(
                "coupon subscription period is invalid",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Year => "year",
        }
    }
}

impl CouponRedemptionBenefit {
    pub fn target_asset(&self) -> AccountValueAssetCode {
        match self {
            Self::TokenBankCredit { .. } => AccountValueAssetCode::TokenBank,
            Self::PointsCredit { .. } => AccountValueAssetCode::Points,
            Self::CashCredit { .. } => AccountValueAssetCode::Cash,
            Self::Subscription { .. } => AccountValueAssetCode::Subscription,
        }
    }

    pub fn grant_amount(&self) -> CommerceMoney {
        match self {
            Self::TokenBankCredit { grant_amount }
            | Self::PointsCredit { grant_amount }
            | Self::CashCredit { grant_amount, .. } => grant_amount.clone(),
            Self::Subscription { total_quota, .. } => CommerceMoney::new(&total_quota.to_string())
                .expect("validated subscription quota must be valid commerce money"),
        }
    }

    /// ISO currency for a cash grant; `None` for assets whose unit is intrinsic.
    pub fn cash_currency_code(&self) -> Option<&str> {
        match self {
            Self::CashCredit { currency_code, .. } if !currency_code.trim().is_empty() => {
                Some(currency_code.as_str())
            }
            _ => None,
        }
    }
}

pub trait AccountValueLedgerPort: Send + Sync {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        command: AccountValueLedgerCommand,
    ) -> AccountValueFuture<'a, AccountValueLedgerOutcome>;
}

pub struct NoopAccountValueLedgerPort;

impl AccountValueLedgerPort for NoopAccountValueLedgerPort {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        _command: AccountValueLedgerCommand,
    ) -> AccountValueFuture<'a, AccountValueLedgerOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value ledger port is not configured",
            ))
        })
    }
}

pub trait PaymentRefundExecutorPort: Send + Sync {
    fn execute_provider_refund<'a>(
        &'a self,
        request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome>;
}

pub trait PaymentPayoutExecutorPort: Send + Sync {
    fn execute_provider_payout<'a>(
        &'a self,
        request: PaymentPayoutExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome>;
}

pub struct NoopPaymentRefundExecutorPort;

impl PaymentRefundExecutorPort for NoopPaymentRefundExecutorPort {
    fn execute_provider_refund<'a>(
        &'a self,
        _request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "payment refund executor port is not configured",
            ))
        })
    }
}

pub struct NoopPaymentPayoutExecutorPort;

impl PaymentPayoutExecutorPort for NoopPaymentPayoutExecutorPort {
    fn execute_provider_payout<'a>(
        &'a self,
        _request: PaymentPayoutExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "provider payout executor port is not configured",
            ))
        })
    }
}

pub trait CouponRedemptionPort: Send + Sync {
    fn preview_coupon<'a>(
        &'a self,
        request: CouponRedemptionRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionOutcome>;

    fn redeem_coupon<'a>(
        &'a self,
        request: CouponRedemptionRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionOutcome>;
}

pub struct NoopCouponRedemptionPort;

impl CouponRedemptionPort for NoopCouponRedemptionPort {
    fn preview_coupon<'a>(
        &'a self,
        _request: CouponRedemptionRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "coupon redemption port is not configured",
            ))
        })
    }

    fn redeem_coupon<'a>(
        &'a self,
        _request: CouponRedemptionRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "coupon redemption port is not configured",
            ))
        })
    }
}

/// Fail-closed message for coupon-granted subscription refunds.
///
/// A coupon redemption grants the subscription from the membership module and
/// consumes the entitlement from the promotion module. Neither owning module
/// exposes the reversal contract this refund workflow would have to call:
/// promotion has no coupon-redemption reversal (its reversal surface only rolls
/// back an applied order discount) and membership has no coupon-subscription
/// revoke (its compensation command requires a paid purchase snapshot). Money
/// must never be refunded while that entitlement stays granted, so order
/// creation and approval reject the target with this message.
pub const COUPON_SUBSCRIPTION_REFUND_REQUIRES_REVOKE: &str =
    "coupon-granted subscription refunds are unavailable: no promotion-owned coupon redemption reversal and no membership-owned coupon subscription revoke capability is exposed";

/// Membership/subscription entitlement facts of the original order behind a
/// refund request.
///
/// A membership order has no account-value asset to hold: the entitlement and
/// the money that bought it live in the owning membership module. The order
/// refund workflow therefore bounds the refund by the exact captured amount and
/// reverses the entitlement through [`crate::MembershipPurchaseRefundPort`]
/// only after the provider refund succeeded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntitlementRefundBasis {
    /// Captured (discounted) order amount in integer minor units.
    pub paid_amount: i64,
    /// ISO 4217 currency of the captured amount.
    pub currency_code: String,
    /// Membership fulfillment action resolved from the order snapshot
    /// (`purchase`/`renew`/`upgrade`/`add_seats`/`recharge`); `None` for legacy
    /// subscription orders whose snapshot predates the action field.
    pub membership_action: Option<String>,
    /// Seat quantity of an `add_seats` order (the number of seats to add).
    pub seat_quantity: Option<i64>,
}

/// Refund basis resolved from the original order before any money moves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OriginalOrderRefundBasis {
    /// The original order grants no membership/subscription entitlement.
    None,
    /// A paid membership/subscription purchase the membership refund port can
    /// compensate idempotently, including `add_seats` seat expansion.
    PaidMembership(EntitlementRefundBasis),
    /// A subscription granted by a coupon redemption; see
    /// [`COUPON_SUBSCRIPTION_REFUND_REQUIRES_REVOKE`].
    CouponGrantedSubscription,
}

/// One entitlement refund terminalized through the order refund workflow.
///
/// The refund-request terminal status, the owner-order refund status and the
/// refund/entitlement audit events are written in a single transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntitlementRefundSettlementCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub request_id: String,
    pub original_order_id: String,
    pub owner_user_id: String,
    /// Provider (commerce) refund id returned by the refund executor. It is also
    /// the membership compensation's `refund_id`.
    pub provider_reference_id: String,
    pub reason_code: Option<String>,
    pub review_comment: Option<String>,
    pub request_no: String,
    pub idempotency_key: String,
}

pub trait AccountValueRequestExecutionStore: Send + Sync {
    fn load_account_value_request_for_execution<'a>(
        &'a self,
        command: &'a ReviewAccountValueRequestCommand,
    ) -> AccountValueFuture<'a, Option<AccountValueRequestView>>;

    /// Resolves the original order's refund basis before any money moves.
    ///
    /// Implementations MUST fail closed when an entitlement order's captured
    /// amount cannot be determined exactly, and MUST report a coupon-granted
    /// subscription as [`OriginalOrderRefundBasis::CouponGrantedSubscription`].
    fn load_original_order_refund_basis<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> AccountValueFuture<'a, OriginalOrderRefundBasis>;

    /// Merchant refund number of the provider refund linked to a refund request
    /// by the deterministic execution idempotency key.
    ///
    /// The membership compensation identity must match the PSP-webhook identity
    /// (`membership-refund:{refundId}` over the same refund number), so a
    /// webhook delivery that races the synchronous settlement is seen by the
    /// membership owner as a replay instead of a second compensation.
    fn load_linked_refund_number<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        request_id: &'a str,
    ) -> AccountValueFuture<'a, String>;

    fn mark_account_value_request_status<'a>(
        &'a self,
        command: AccountValueRequestStatusCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView>;

    /// Syncs the owner order's `refund_status` after a refund settles
    /// successfully, so order views reflect the real refund lifecycle.
    fn mark_owner_order_refunded<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        owner_user_id: &'a str,
        order_id: &'a str,
        refund_status: &'a str,
    ) -> AccountValueFuture<'a, ()>;

    /// Terminalizes a membership entitlement refund: the refund-request status,
    /// the owner-order refund status and the refund/entitlement audit events
    /// commit together, and a replay of an already-settled request is a no-op.
    fn settle_entitlement_refund<'a>(
        &'a self,
        command: EntitlementRefundSettlementCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView>;
}

pub type AccountValueFulfillmentFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CommerceServiceError>> + Send + 'a>>;

/// Explicit stale-credit recovery cutoff and unique compensation owner fence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountValueCreditRecovery {
    pub stale_before: String,
    pub fencing_key: String,
}

/// Result of an atomic credit-compensation ownership claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountValueCreditCompensationClaim {
    Claimed,
    AlreadyFulfilled,
    InProgress,
}

pub trait AccountValueFulfillmentStore: Send + Sync {
    fn load_account_value_fulfillment_context<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
    ) -> AccountValueFulfillmentFuture<'a, Option<AccountValueFulfillmentContext>>;

    fn reserve_account_value_fulfillment<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()>;

    /// Persists compensation intent before the account ledger credit is sent.
    fn mark_account_value_credit_started<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()>;

    /// Atomically claims recovery from `credit_started` to `compensating`.
    /// A missing recovery permits only the original fenced credit worker.
    /// Returns the ownership outcome without applying the ledger debit.
    fn claim_account_value_credit_compensation<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
        recovery: Option<&'a AccountValueCreditRecovery>,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueCreditCompensationClaim>;

    /// Marks an idempotently compensated credit retryable with a new durable intent.
    fn mark_account_value_credit_compensated<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueFulfillmentContext>;

    /// Persists failure evidence after a consumed coupon's benefit delivery fails.
    ///
    /// Implementations must leave `fulfilled`/`completed`, `processing`,
    /// `credit_started`, and `compensating` rows untouched. Only
    /// `unfulfilled`/`failed` rows and replay-safe `processing_membership_granted`
    /// rows may become retryable `failed` rows. Returns whether a row changed.
    fn mark_coupon_redemption_fulfillment_failed<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        owner_user_id: &'a str,
        order_id: &'a str,
        reason: &'a str,
    ) -> AccountValueFulfillmentFuture<'a, bool>;

    /// Records that the remote membership grant succeeded before the local
    /// order commit. Recovery must replay the same idempotency key rather than
    /// treating this reservation as an ungranted order.
    fn mark_coupon_subscription_remote_fulfilled<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()> {
        let _ = (command, context);
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "durable coupon subscription fulfillment stage is not configured",
            ))
        })
    }

    fn release_account_value_fulfillment_reservation<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()>;

    fn commit_account_value_fulfillment<'a>(
        &'a self,
        command: FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, FulfillAccountValueOrderOutcome>;
}

impl AccountValueLedgerCommand {
    #[allow(clippy::too_many_arguments)]
    pub fn credit(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        business_type: &str,
        resource_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        Self::new(
            tenant_id,
            organization_id,
            owner_user_id,
            asset,
            amount,
            currency_code,
            AccountValueLedgerOperation::Credit,
            CommerceLedgerDirection::Credit,
            business_type,
            resource_id,
            request_no,
            idempotency_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn debit(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        business_type: &str,
        resource_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        Self::new(
            tenant_id,
            organization_id,
            owner_user_id,
            asset,
            amount,
            currency_code,
            AccountValueLedgerOperation::Debit,
            CommerceLedgerDirection::Debit,
            business_type,
            resource_id,
            request_no,
            idempotency_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn reversal(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        business_type: &str,
        resource_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        Self::new(
            tenant_id,
            organization_id,
            owner_user_id,
            asset,
            amount,
            currency_code,
            AccountValueLedgerOperation::Reversal,
            CommerceLedgerDirection::Debit,
            business_type,
            resource_id,
            request_no,
            idempotency_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hold(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        business_type: &str,
        resource_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        Self::new(
            tenant_id,
            organization_id,
            owner_user_id,
            asset,
            amount,
            currency_code,
            AccountValueLedgerOperation::Hold,
            CommerceLedgerDirection::Debit,
            business_type,
            resource_id,
            request_no,
            idempotency_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hold_settle(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        business_type: &str,
        hold_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        Self::new(
            tenant_id,
            organization_id,
            owner_user_id,
            asset,
            amount,
            currency_code,
            AccountValueLedgerOperation::HoldSettle,
            CommerceLedgerDirection::Debit,
            business_type,
            hold_id,
            request_no,
            idempotency_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hold_release(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        business_type: &str,
        hold_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        Self::new(
            tenant_id,
            organization_id,
            owner_user_id,
            asset,
            amount,
            currency_code,
            AccountValueLedgerOperation::HoldRelease,
            CommerceLedgerDirection::Credit,
            business_type,
            hold_id,
            request_no,
            idempotency_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        asset: AccountValueAssetCode,
        amount: CommerceMoney,
        currency_code: &str,
        operation: AccountValueLedgerOperation,
        direction: CommerceLedgerDirection,
        business_type: &str,
        resource_id: &str,
        request_no: &str,
        idempotency_key: &str,
    ) -> Result<Self, CommerceServiceError> {
        crate::validation::require_non_empty("tenant_id", tenant_id)?;
        crate::validation::require_non_empty("owner_user_id", owner_user_id)?;
        crate::validation::require_non_empty("currency_code", currency_code)?;
        sdkwork_contract_service::CommerceLedgerBusinessType::validate(business_type)?;
        crate::validation::require_non_empty("resource_id", resource_id)?;
        crate::validation::require_non_empty("request_no", request_no)?;
        crate::validation::require_non_empty("idempotency_key", idempotency_key)?;

        Ok(Self {
            tenant_id: tenant_id.trim().to_string(),
            organization_id: optional_text(organization_id),
            owner_user_id: owner_user_id.trim().to_string(),
            asset,
            amount,
            currency_code: currency_code.trim().to_ascii_uppercase(),
            operation,
            direction,
            business_type: business_type.trim().to_string(),
            resource_id: resource_id.trim().to_string(),
            request_no: request_no.trim().to_string(),
            idempotency_key: idempotency_key.trim().to_string(),
            fencing_key: None,
            compensation_of_idempotency_key: None,
            superseded_by_fencing_key: None,
        })
    }

    /// Attaches the durable credit owner fence and its order resource scope.
    ///
    /// # Errors
    /// Returns a validation error when the fence is empty.
    pub fn with_fence(mut self, fencing_key: &str) -> Result<Self, CommerceServiceError> {
        if !matches!(
            self.operation,
            AccountValueLedgerOperation::Credit
                | AccountValueLedgerOperation::Debit
                | AccountValueLedgerOperation::Reversal
        ) {
            return Err(CommerceServiceError::validation(
                "only credit or fenced compensation commands can carry fencing_key",
            ));
        }
        crate::validation::require_non_empty("fencing_key", fencing_key)?;
        self.fencing_key = Some(fencing_key.trim().to_owned());
        Ok(self)
    }

    /// Marks a fenced debit/reversal as compensation of an earlier credit.
    ///
    /// # Errors
    /// Returns a validation error unless this is a fenced debit/reversal and
    /// both idempotency references are non-empty.
    pub fn with_compensation(
        mut self,
        compensates_idempotency_key: &str,
        superseded_by_fencing_key: Option<&str>,
    ) -> Result<Self, CommerceServiceError> {
        if !matches!(
            self.operation,
            AccountValueLedgerOperation::Debit | AccountValueLedgerOperation::Reversal
        ) {
            return Err(CommerceServiceError::validation(
                "only debit or reversal commands can compensate a fenced credit",
            ));
        }
        if self.fencing_key.is_none() {
            return Err(CommerceServiceError::validation(
                "fenced credit compensation requires the original fencing_key",
            ));
        }
        crate::validation::require_non_empty(
            "compensates_idempotency_key",
            compensates_idempotency_key,
        )?;
        self.compensation_of_idempotency_key = Some(compensates_idempotency_key.trim().to_owned());
        self.superseded_by_fencing_key = superseded_by_fencing_key
            .map(|key| {
                crate::validation::require_non_empty("superseded_by_fencing_key", key)?;
                Ok::<_, CommerceServiceError>(key.trim().to_owned())
            })
            .transpose()?;
        Ok(self)
    }
}

/// Stable Account business number for one ledger request attempt.
///
/// Recovery credits reuse the order and business type but must never reuse the
/// prior journal/ledger-entry unique business number.
pub fn account_value_transaction_no(command: &AccountValueLedgerCommand) -> String {
    format!(
        "{}:{}:{}",
        command.business_type, command.resource_id, command.request_no
    )
}

pub fn token_bank_recharge_fulfillment_idempotency_key(order_id: &str) -> String {
    format!("token-bank-recharge:fulfill:{order_id}")
}

pub fn token_bank_plan_purchase_idempotency_key(order_id: &str) -> String {
    format!("token-bank-plan:purchase:{order_id}")
}

pub fn token_bank_plan_renewal_idempotency_key(order_id: &str) -> String {
    format!("token-bank-plan:renewal:{order_id}")
}

pub fn account_package_fulfillment_idempotency_key(order_id: &str) -> String {
    format!("account-package:fulfill:{order_id}")
}

pub fn coupon_recharge_fulfillment_idempotency_key(order_id: &str) -> String {
    format!("coupon-recharge:fulfill:{order_id}")
}

pub fn coupon_recharge_redemption_idempotency_key(order_id: &str) -> String {
    format!("coupon-recharge:redeem:{order_id}")
}

pub fn refund_account_hold_idempotency_key(refund_request_id: &str) -> String {
    format!("refund-request:account-hold:{refund_request_id}")
}

pub fn refund_payment_execution_idempotency_key(refund_request_id: &str) -> String {
    format!("refund-request:payment-refund:{refund_request_id}")
}

pub fn withdrawal_account_hold_idempotency_key(withdrawal_request_id: &str) -> String {
    format!("withdrawal:account-hold:{withdrawal_request_id}")
}

pub fn withdrawal_payment_execution_idempotency_key(withdrawal_request_id: &str) -> String {
    format!("withdrawal:payment-payout:{withdrawal_request_id}")
}

pub const ACCOUNT_VALUE_LEDGER_PORT: &str = "account.value.ledger";
pub const PAYMENT_REFUND_EXECUTOR_PORT: &str = "payment.refund.executor";
pub const PAYMENT_PAYOUT_EXECUTOR_PORT: &str = "payment.payout.executor";
pub const COUPON_REDEMPTION_PORT: &str = "coupon.redemption";

fn optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}
