mod account_ledger;
mod account_value;
mod app_template_fulfillment;
mod cart;
mod dispatch;
mod membership_fulfillment;
mod owner_order_payment;
mod partner_relation;
mod payment_notify;
mod physical_goods;
mod physical_purchase;
mod points_recharge_fulfillment;
mod promotion_discount;
mod refund_notify;
mod virtual_goods;

pub use partner_relation::{
    NoopOrderPartnerRelationPort, OrderPartnerRelationFuture, OrderPartnerRelationPort,
    OrderPartnerSnapshot, ORDER_PARTNER_RELATION_PORT,
};

pub use cart::{CartStoreFuture, CommerceCartStore};
pub use dispatch::{
    dispatch_cancel_refund_idempotency_key, dispatch_create_idempotency_key,
    dispatch_earning_credit_idempotency_key, DispatchCreateContext, DispatchCreateFuture,
    DispatchCreateOutcome, DispatchTaskStore, DISPATCH_TASK_STORE_PORT,
};

pub use account_ledger::{
    points_recharge_compensation_idempotency_key, points_recharge_compensation_transaction_no,
    points_recharge_fulfillment_idempotency_key, points_recharge_fulfillment_transaction_no,
    points_recharge_payment_success_idempotency_key, AccountPointsCreditFuture,
    AccountPointsCreditPort, PointsRechargeCreditOutcome, PointsRechargeCreditRequest,
    ACCOUNT_POINTS_CREDIT_PORT, POINTS_RECHARGE_LEDGER_BUSINESS_TYPE,
};
pub use account_value::{
    account_package_fulfillment_idempotency_key, account_value_transaction_no,
    coupon_recharge_fulfillment_idempotency_key, coupon_recharge_redemption_idempotency_key,
    coupon_redemption_reversal_idempotency_key, coupon_reversal_ledger_idempotency_key,
    refund_account_hold_idempotency_key, refund_payment_execution_idempotency_key,
    token_bank_plan_purchase_idempotency_key, token_bank_plan_renewal_idempotency_key,
    token_bank_recharge_fulfillment_idempotency_key, withdrawal_account_hold_idempotency_key,
    withdrawal_payment_execution_idempotency_key, AccountValueCreditCompensationClaim,
    AccountValueCreditRecovery, AccountValueFulfillmentFuture, AccountValueFulfillmentStore,
    AccountValueFuture, AccountValueLedgerCommand, AccountValueLedgerOperation,
    AccountValueLedgerOutcome, AccountValueLedgerPort, AccountValueRequestExecutionStore,
    AccountValueRequestStatusCommand, CouponEntitlementRefundReversal, CouponRedemptionBenefit,
    CouponRedemptionOutcome, CouponRedemptionPort, CouponRedemptionRequest,
    CouponRedemptionReversalOutcome, CouponRedemptionReversalPort, CouponRedemptionReversalRequest,
    CouponSubscriptionPeriod, EntitlementRefundBasis, EntitlementRefundProgressCommand,
    EntitlementRefundSettlementCommand, NoopAccountValueLedgerPort, NoopCouponRedemptionPort,
    NoopCouponRedemptionReversalPort, NoopPaymentPayoutExecutorPort, NoopPaymentRefundExecutorPort,
    OriginalOrderRefundBasis, PaymentExecutorOutcome, PaymentPayoutExecutionRequest,
    PaymentPayoutExecutorPort, PaymentRefundExecutionRequest, PaymentRefundExecutorPort,
    PaymentRefundPurpose, ACCOUNT_VALUE_LEDGER_PORT, COUPON_REDEMPTION_PORT,
    PAYMENT_PAYOUT_EXECUTOR_PORT, PAYMENT_REFUND_EXECUTOR_PORT,
};
pub use promotion_discount::{
    NoopPromotionDiscountPort, PromotionDiscountFuture, PromotionDiscountOutcome,
    PromotionDiscountPort, PromotionDiscountRequest, PromotionDiscountSettlementRequest,
};

pub use app_template_fulfillment::{
    app_template_purchase_fulfillment_idempotency_key, AppTemplatePurchaseFulfillmentFuture,
    AppTemplatePurchaseFulfillmentOutcome, AppTemplatePurchaseFulfillmentPort,
    FulfillPaidAppTemplateOrderRequest, NoopAppTemplatePurchaseFulfillmentPort,
    APP_TEMPLATE_PURCHASE_FULFILLMENT_PORT,
};
pub use membership_fulfillment::{
    membership_coupon_subscription_revoke_idempotency_key,
    membership_purchase_fulfillment_idempotency_key, membership_quota_recharge_idempotency_key,
    CouponSubscriptionFulfillmentOutcome, CouponSubscriptionFulfillmentRequest,
    CouponSubscriptionRevokeOutcome, CouponSubscriptionRevokePort, CouponSubscriptionRevokeRequest,
    MembershipPurchaseFulfillmentFuture, MembershipPurchaseFulfillmentOutcome,
    MembershipPurchaseFulfillmentPort, MembershipPurchaseFulfillmentRequest,
    MembershipPurchaseRefundCommand, MembershipPurchaseRefundOutcome, MembershipPurchaseRefundPort,
    MembershipPurchaseRefundSubject, MembershipPurchaseSettlementSnapshot,
    MembershipQuotaRechargeFulfillmentOutcome, MembershipQuotaRechargeFulfillmentRequest,
    MembershipSeatExpansionQuote, MembershipTeamTermCapture, NoopCouponSubscriptionRevokePort,
    NoopMembershipPurchaseFulfillmentPort, NoopMembershipPurchaseRefundPort,
    MEMBERSHIP_COUPON_SUBSCRIPTION_REVOKE_PORT, MEMBERSHIP_PURCHASE_FULFILLMENT_PORT,
    MEMBERSHIP_PURCHASE_REFUND_PORT,
};
pub use owner_order_payment::{
    CommerceServiceErrorKind, ConfirmOwnerOrderPaymentOutcome, OrderPaymentSettlementAttempt,
    OwnerOrderPaymentConfirmationFuture, OwnerOrderPaymentConfirmationPort,
    OwnerOrderPaymentReconciliationPort, OwnerOrderPaymentStateOutcome, OwnerOrderPaymentStatePort,
    PromotionDiscountRetryTask, ReconcileOwnerOrderPaymentOutcome,
    ReconcileOwnerOrderPaymentRequest, UnavailableOwnerOrderPaymentReconciliationPort,
    OWNER_ORDER_PAYMENT_CONFIRMATION_PORT, OWNER_ORDER_PAYMENT_RECONCILIATION_PORT,
    OWNER_ORDER_PAYMENT_STATE_PORT,
};

pub use payment_notify::{
    PaymentNotifyAttemptContext, PaymentNotifyEvent, PaymentNotifyIngestFuture,
    PaymentNotifyIngestOutcome, PaymentNotifyIngestPort, PaymentNotifyOrderContext,
    PaymentNotifyOrderContextFuture, PaymentNotifyOrderContextPort, PaymentNotifyVerifyFuture,
    PaymentNotifyVerifyPort,
};

pub use physical_goods::{
    physical_goods_fulfillment_idempotency_key, FulfillPaidPhysicalOrderRequest,
    PhysicalGoodsFulfillmentOutcome, PhysicalGoodsFulfillmentPort, PhysicalGoodsFuture,
    UnavailablePhysicalGoodsFulfillmentPort, PHYSICAL_GOODS_FULFILLMENT_PORT,
};
pub use physical_purchase::{
    physical_inventory_release_idempotency_key, physical_inventory_reserve_idempotency_key,
    physical_order_fulfillment_requires_release, PhysicalCheckoutResolverPort,
    PhysicalInventoryLine, PhysicalInventoryMutationOutcome, PhysicalInventoryReservationPort,
    PhysicalPurchaseFuture, ReleasePhysicalOrderInventoryRequest,
    ReservePhysicalOrderInventoryRequest, ResolvePhysicalCheckoutLine,
    ResolvePhysicalCheckoutRequest, ResolvedPhysicalCheckout, ResolvedPhysicalCheckoutLine,
    ShippingAddressSnapshot, UnavailablePhysicalCheckoutResolverPort,
    UnavailablePhysicalInventoryReservationPort, PHYSICAL_CHECKOUT_RESOLVER_PORT,
    PHYSICAL_INVENTORY_RESERVATION_PORT,
};
pub use points_recharge_fulfillment::{
    PointsRechargeFulfillmentFuture, PointsRechargeFulfillmentStore,
    POINTS_RECHARGE_FULFILLMENT_STORE,
};
pub use refund_notify::{
    refund_notify_handler_registry_with, refund_notify_handler_registry_with_asset_reversal,
    AccountValueRefundNotifyHandler, OwnerOrderRefundStateFuture, OwnerOrderRefundStateOutcome,
    RefundAssetReversalPort, RefundNotifyContext, RefundNotifyHandler, RefundNotifyHandlerFuture,
    RefundNotifyHandlerRegistry, RefundNotifyIngestFuture, RefundNotifyIngestOutcome,
    RefundNotifyIngestPort, RefundNotifyStatePort, RefundRequestSettlementContext,
    RefundRequestSettlementFuture, RefundRequestSettlementPort, REFUND_NOTIFY_BUSINESS_REFUND,
};
pub use virtual_goods::{
    virtual_goods_fulfillment_idempotency_key, FulfillPaidVirtualOrderRequest,
    UnavailableVirtualGoodsFulfillmentPort, VirtualGoodsFulfillmentOutcome,
    VirtualGoodsFulfillmentPort, VirtualGoodsFuture, VIRTUAL_GOODS_FULFILLMENT_PORT,
};

/// 仓储端口标识符，用于 `CommerceServiceContract` 能力注册。
///
/// 服务端权威仓储唯一实现为 `PostgresCommerceOrderStore`（DATABASE_SPEC：
/// L1+ 权威服务端表必须运行在 PostgreSQL；SQLite 仅为客户端本地引擎），
/// 由路由层枚举适配器（`BackendManagementOrderStore` 等）装配，
/// 无需额外的同步 trait 抽象层。
pub const ORDER_REPOSITORY_PORT: &str = "order.repository";
pub const IDEMPOTENCY_REPOSITORY_PORT: &str = "idempotency.repository";
