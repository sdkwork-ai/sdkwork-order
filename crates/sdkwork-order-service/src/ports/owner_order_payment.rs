pub use sdkwork_payment_service::{
    ConfirmOwnerOrderPaymentOutcome, OrderPaymentSettlementAttempt,
    OwnerOrderPaymentConfirmationFuture, OwnerOrderPaymentConfirmationPort,
    OWNER_ORDER_PAYMENT_CONFIRMATION_PORT,
};

use sdkwork_contract_service::CommerceServiceError;
pub use sdkwork_contract_service::CommerceServiceErrorKind;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PromotionDiscountRetryTask {
    pub attempt: OrderPaymentSettlementAttempt,
    pub attempts: i32,
    /// Exclusive lease deadline; completion must present this exact value.
    pub next_attempt_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileOwnerOrderPaymentRequest {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub order_id: String,
    /// Required when an order has multiple payment attempts. Selection remains
    /// tenant/org/owner scoped in the repository; it is never trusted as scope.
    pub payment_attempt_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileOwnerOrderPaymentOutcome {
    pub attempt: OrderPaymentSettlementAttempt,
    pub provider_code: String,
    pub provider_status: String,
    pub replayed: bool,
}

/// Resolves an exact attempt and confirms the PSP state before manual recovery.
pub trait OwnerOrderPaymentReconciliationPort: Send + Sync {
    fn reconcile_owner_order_payment<'a>(
        &'a self,
        request: ReconcileOwnerOrderPaymentRequest,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ReconcileOwnerOrderPaymentOutcome>;
}

#[derive(Default)]
pub struct UnavailableOwnerOrderPaymentReconciliationPort;

impl OwnerOrderPaymentReconciliationPort for UnavailableOwnerOrderPaymentReconciliationPort {
    fn reconcile_owner_order_payment<'a>(
        &'a self,
        _request: ReconcileOwnerOrderPaymentRequest,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ReconcileOwnerOrderPaymentOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::provider_unavailable(
                "payment provider reconciliation is not configured",
            ))
        })
    }
}

pub const OWNER_ORDER_PAYMENT_RECONCILIATION_PORT: &str =
    "payment.owner_order_payment.reconciliation";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerOrderPaymentStateOutcome {
    pub order_status: String,
    pub terminal_order_preserved: bool,
}

/// Order-owned persistence boundary for the payment-success/failure parts of
/// settlement.
///
/// Payment confirms the provider intent/attempt, while Order remains the only
/// owner allowed to advance `commerce_order` lifecycle state.
pub trait OwnerOrderPaymentStatePort: Send + Sync {
    fn fail_promotion_discount_retry<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        _order_id: &'a str,
        _claim_lease_until: &'a str,
        _error: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "terminal promotion settlement failure is not configured",
            ))
        })
    }

    fn mark_owner_order_payment_succeeded<'a>(
        &'a self,
        attempt: &'a OrderPaymentSettlementAttempt,
        paid_at: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, OwnerOrderPaymentStateOutcome>;

    /// Records that the capability-owned fulfillment accepted the paid
    /// settlement and the purchased entitlement now exists.
    ///
    /// Membership subscription orders have no order-side fulfillment state
    /// machine of their own: their credit/activation happens in the membership
    /// service. Without this mark a paid membership order keeps
    /// `fulfillment_status = 'unfulfilled'`, so operations cannot tell a
    /// delivered subscription from a lost fulfillment, and the convergence
    /// sweep has no way to find paid-but-unfulfilled orders. Replay-safe: an
    /// already fulfilled order stays fulfilled. The default is a no-op so
    /// test doubles and deployments without the order state store keep
    /// compiling.
    fn mark_owner_order_fulfilled<'a>(
        &'a self,
        _attempt: &'a OrderPaymentSettlementAttempt,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    /// Durably records failed promotion settlement. Replays upsert the same
    /// order task; the remote promotion operation itself is idempotent.
    fn enqueue_promotion_discount_retry<'a>(
        &'a self,
        _attempt: &'a OrderPaymentSettlementAttempt,
        _error: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "durable promotion settlement retry is not configured",
            ))
        })
    }

    fn claim_due_promotion_discount_retries<'a>(
        &'a self,
        _now: &'a str,
        _lease_until: &'a str,
        _limit: i64,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, Vec<PromotionDiscountRetryTask>> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "durable promotion settlement retry is not configured",
            ))
        })
    }

    fn complete_promotion_discount_retry<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        _order_id: &'a str,
        _claim_lease_until: &'a str,
        _next_attempt_at: Option<&'a str>,
        _error: Option<&'a str>,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "durable promotion settlement retry is not configured",
            ))
        })
    }

    /// Marks the owner order failed/cancelled after a provider payment failure
    /// or closure webhook. The transition is idempotent: a terminal order
    /// (already paid, fulfilled, or cancelled) is preserved and reported via
    /// `terminal_order_preserved`, so a late failure callback can never
    /// overwrite a confirmed success.
    ///
    /// The default implementation fails loudly so deployments without the
    /// order-owned Postgres store notice that failure-state marking is
    /// unconfigured instead of silently acking the webhook.
    fn mark_owner_order_payment_failed<'a>(
        &'a self,
        _attempt: &'a OrderPaymentSettlementAttempt,
        _failure_status: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, OwnerOrderPaymentStateOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::provider_unavailable(
                "order payment failure state marking is not configured",
            ))
        })
    }
}

pub const OWNER_ORDER_PAYMENT_STATE_PORT: &str = "order.owner_order_payment.state";
