use sdkwork_database_sqlx::DatabasePool;
use sdkwork_order_database_host::{bootstrap_order_database_from_env, OrderDatabaseHost};
use sdkwork_order_integration_account::{
    account_points_credit_port_from_database_pool, account_value_ledger_port_from_database_pool,
};
use sdkwork_order_integration_deployments::app_template_purchase_fulfillment_port_from_database_pool;
use sdkwork_order_integration_membership::membership_purchase_fulfillment_port_from_database_pool;
use sdkwork_order_integration_membership::{
    membership_coupon_subscription_revoke_port_from_database_pool,
    membership_purchase_refund_port_from_database_pool,
};
use sdkwork_order_integration_partner::order_partner_relation_port_from_database_pool;
use sdkwork_order_integration_payment::{
    owner_order_payment_reconciliation_port_from_database_pool,
    payment_refund_executor_port_from_database_pool,
};
use sdkwork_order_integration_physical_commerce::physical_commerce_ports_from_env;
use sdkwork_order_integration_promotion::{
    promotion_coupon_redemption_port_from_database_pool,
    promotion_coupon_redemption_reversal_port_from_database_pool,
    promotion_discount_port_from_database_pool,
};
pub use sdkwork_order_service::order_service_contract;
use sdkwork_order_service::{
    AccountPointsCreditPort, AccountValueLedgerPort, AppTemplatePurchaseFulfillmentPort,
    CouponRedemptionPort, CouponRedemptionReversalPort, CouponSubscriptionRevokePort,
    MembershipPurchaseFulfillmentPort, MembershipPurchaseRefundPort,
    NoopAppTemplatePurchaseFulfillmentPort, NoopCouponRedemptionPort,
    NoopCouponRedemptionReversalPort, NoopCouponSubscriptionRevokePort,
    NoopPaymentPayoutExecutorPort, NoopPromotionDiscountPort, OrderPartnerRelationPort,
    OwnerOrderPaymentReconciliationPort, PaymentPayoutExecutorPort, PaymentRefundExecutorPort,
    PhysicalCheckoutResolverPort, PhysicalGoodsFulfillmentPort, PhysicalInventoryReservationPort,
    PromotionDiscountPort, UnavailablePhysicalCheckoutResolverPort,
    UnavailablePhysicalGoodsFulfillmentPort, UnavailablePhysicalInventoryReservationPort,
    UnavailableVirtualGoodsFulfillmentPort, VirtualGoodsFulfillmentPort,
};
use std::sync::Arc;

use sdkwork_database_id::IdGenerator;

pub mod compensation;
pub mod course_entitlement_relay;
pub mod dispatch_runtime;
pub mod expiration;
pub mod identity;
pub mod runtime_env;

pub use compensation::spawn_payment_compensation_worker;
pub use course_entitlement_relay::spawn_course_entitlement_relay;
pub use dispatch_runtime::{order_dispatch_notify_registry, spawn_dispatch_scheduler};
pub use expiration::spawn_order_expiration_scheduler;
pub use identity::{shared_identity, OrderIdentity};

pub struct OrderServiceHost {
    database: OrderDatabaseHost,
    account_credit_port: Arc<dyn AccountPointsCreditPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
    coupon_redemption_reversal_port: Arc<dyn CouponRedemptionReversalPort>,
    coupon_subscription_revoke_port: Arc<dyn CouponSubscriptionRevokePort>,
    promotion_discount_port: Arc<dyn PromotionDiscountPort>,
    membership_fulfillment_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    membership_refund_port: Arc<dyn MembershipPurchaseRefundPort>,
    app_template_fulfillment_port: Arc<dyn AppTemplatePurchaseFulfillmentPort>,
    owner_order_payment_reconciliation_port: Arc<dyn OwnerOrderPaymentReconciliationPort>,
    partner_relation_port: Arc<dyn OrderPartnerRelationPort>,
    payment_refund_executor_port: Arc<dyn PaymentRefundExecutorPort>,
    payment_payout_executor_port: Arc<dyn PaymentPayoutExecutorPort>,
    physical_checkout_resolver_port: Arc<dyn PhysicalCheckoutResolverPort>,
    physical_inventory_reservation_port: Arc<dyn PhysicalInventoryReservationPort>,
    physical_goods_fulfillment_port: Arc<dyn PhysicalGoodsFulfillmentPort>,
    virtual_goods_fulfillment_port: Arc<dyn VirtualGoodsFulfillmentPort>,
}

impl OrderServiceHost {
    pub async fn new() -> Self {
        Self::from_env()
            .await
            .expect("order service host bootstrap failed")
    }

    pub async fn from_env() -> Result<Self, String> {
        let database = bootstrap_order_database_from_env().await?;
        Self::from_database_with_env_integrations(database).await
    }

    /// Builds the Order service container on a pool owned by an embedding gateway assembly.
    pub async fn from_database_pool(pool: DatabasePool) -> Result<Self, String> {
        let database = OrderDatabaseHost::from_pool(pool)?;
        Self::from_database_with_env_integrations(database).await
    }

    async fn from_database_with_env_integrations(
        database: OrderDatabaseHost,
    ) -> Result<Self, String> {
        // Cashier capability tokens are verified with the payment-center managed
        // signing secret; install the deployment-KEK provider once per process so
        // a standalone order gateway can open the stored secret too.
        sdkwork_utils_rust::install_local_file_cashier_signing_key_cipher_from_env()?;
        let account_credit_port = account_points_credit_port_from_database_pool(database.pool())?;
        let account_value_ledger_port =
            account_value_ledger_port_from_database_pool(database.pool())?;
        let coupon_redemption_port =
            promotion_coupon_redemption_port_from_database_pool(database.pool());
        let coupon_redemption_reversal_port =
            promotion_coupon_redemption_reversal_port_from_database_pool(database.pool());
        let promotion_discount_port = promotion_discount_port_from_database_pool(database.pool());
        let membership_fulfillment_port =
            membership_purchase_fulfillment_port_from_database_pool(database.pool())?;
        let membership_refund_port =
            membership_purchase_refund_port_from_database_pool(database.pool())?;
        let coupon_subscription_revoke_port =
            membership_coupon_subscription_revoke_port_from_database_pool(database.pool())?;
        let app_template_fulfillment_port =
            app_template_purchase_fulfillment_port_from_database_pool(database.pool())?;
        let owner_order_payment_reconciliation_port =
            owner_order_payment_reconciliation_port_from_database_pool(database.pool());
        let payment_refund_executor_port =
            payment_refund_executor_port_from_database_pool(database.pool());
        let payment_payout_executor_port = Arc::new(NoopPaymentPayoutExecutorPort);
        // One identity for the whole process. The physical-commerce checkout adapter writes through
        // the merchandise catalog tables, so the ids it mints for them must come from this process's
        // node id rather than from a second, divergent generator.
        let identity: Arc<dyn IdGenerator> =
            Arc::new(OrderIdentity::from_pool(database.pool()).await?);
        let physical_ports =
            physical_commerce_ports_from_env(database.pool(), Arc::clone(&identity)).await?;
        let partner_relation_port = order_partner_relation_port_from_database_pool(database.pool());
        Ok(Self {
            database,
            account_credit_port,
            account_value_ledger_port,
            coupon_redemption_port,
            coupon_redemption_reversal_port,
            coupon_subscription_revoke_port,
            promotion_discount_port,
            membership_fulfillment_port,
            membership_refund_port,
            app_template_fulfillment_port,
            owner_order_payment_reconciliation_port,
            partner_relation_port,
            payment_refund_executor_port,
            payment_payout_executor_port,
            physical_checkout_resolver_port: physical_ports.checkout_resolver,
            physical_inventory_reservation_port: physical_ports.inventory,
            physical_goods_fulfillment_port: physical_ports.fulfillment,
            virtual_goods_fulfillment_port: physical_ports.virtual_fulfillment,
        })
    }

    pub fn from_parts(
        database: OrderDatabaseHost,
        account_credit_port: Arc<dyn AccountPointsCreditPort>,
        account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
        membership_fulfillment_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
        membership_refund_port: Arc<dyn MembershipPurchaseRefundPort>,
        payment_refund_executor_port: Arc<dyn PaymentRefundExecutorPort>,
        payment_payout_executor_port: Arc<dyn PaymentPayoutExecutorPort>,
    ) -> Self {
        Self::from_parts_with_coupon(
            database,
            account_credit_port,
            account_value_ledger_port,
            Arc::new(NoopCouponRedemptionPort),
            Arc::new(NoopCouponRedemptionReversalPort),
            Arc::new(NoopCouponSubscriptionRevokePort),
            membership_fulfillment_port,
            membership_refund_port,
            payment_refund_executor_port,
            payment_payout_executor_port,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_with_coupon(
        database: OrderDatabaseHost,
        account_credit_port: Arc<dyn AccountPointsCreditPort>,
        account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
        coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
        coupon_redemption_reversal_port: Arc<dyn CouponRedemptionReversalPort>,
        coupon_subscription_revoke_port: Arc<dyn CouponSubscriptionRevokePort>,
        membership_fulfillment_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
        membership_refund_port: Arc<dyn MembershipPurchaseRefundPort>,
        payment_refund_executor_port: Arc<dyn PaymentRefundExecutorPort>,
        payment_payout_executor_port: Arc<dyn PaymentPayoutExecutorPort>,
    ) -> Self {
        let owner_order_payment_reconciliation_port =
            owner_order_payment_reconciliation_port_from_database_pool(database.pool());
        let partner_relation_port = order_partner_relation_port_from_database_pool(database.pool());
        Self {
            database,
            account_credit_port,
            account_value_ledger_port,
            coupon_redemption_port,
            promotion_discount_port: Arc::new(NoopPromotionDiscountPort),
            coupon_redemption_reversal_port,
            coupon_subscription_revoke_port,
            membership_fulfillment_port,
            membership_refund_port,
            app_template_fulfillment_port: Arc::new(NoopAppTemplatePurchaseFulfillmentPort),
            owner_order_payment_reconciliation_port,
            partner_relation_port,
            payment_refund_executor_port,
            payment_payout_executor_port,
            physical_checkout_resolver_port: Arc::new(UnavailablePhysicalCheckoutResolverPort),
            physical_inventory_reservation_port: Arc::new(
                UnavailablePhysicalInventoryReservationPort,
            ),
            physical_goods_fulfillment_port: Arc::new(UnavailablePhysicalGoodsFulfillmentPort),
            virtual_goods_fulfillment_port: Arc::new(UnavailableVirtualGoodsFulfillmentPort),
        }
    }

    pub fn database_pool(&self) -> &DatabasePool {
        self.database.pool()
    }

    pub fn database_module(&self) -> std::sync::Arc<sdkwork_database_spi::DefaultDatabaseModule> {
        self.database.module()
    }

    pub fn account_credit_port(&self) -> Arc<dyn AccountPointsCreditPort> {
        self.account_credit_port.clone()
    }

    pub fn account_value_ledger_port(&self) -> Arc<dyn AccountValueLedgerPort> {
        self.account_value_ledger_port.clone()
    }

    pub fn coupon_redemption_port(&self) -> Arc<dyn CouponRedemptionPort> {
        self.coupon_redemption_port.clone()
    }

    /// Promotion-owned coupon redemption reversal used by coupon refunds.
    pub fn coupon_redemption_reversal_port(&self) -> Arc<dyn CouponRedemptionReversalPort> {
        self.coupon_redemption_reversal_port.clone()
    }

    /// Membership-owned coupon subscription revoke used by coupon refunds.
    pub fn coupon_subscription_revoke_port(&self) -> Arc<dyn CouponSubscriptionRevokePort> {
        self.coupon_subscription_revoke_port.clone()
    }

    pub fn promotion_discount_port(&self) -> Arc<dyn PromotionDiscountPort> {
        self.promotion_discount_port.clone()
    }

    pub fn membership_fulfillment_port(&self) -> Arc<dyn MembershipPurchaseFulfillmentPort> {
        self.membership_fulfillment_port.clone()
    }

    /// Membership entitlement reversal port used by the order refund workflow.
    pub fn membership_purchase_refund_port(&self) -> Arc<dyn MembershipPurchaseRefundPort> {
        self.membership_refund_port.clone()
    }

    pub fn app_template_fulfillment_port(&self) -> Arc<dyn AppTemplatePurchaseFulfillmentPort> {
        self.app_template_fulfillment_port.clone()
    }

    pub fn owner_order_payment_reconciliation_port(
        &self,
    ) -> Arc<dyn OwnerOrderPaymentReconciliationPort> {
        self.owner_order_payment_reconciliation_port.clone()
    }

    pub fn partner_relation_port(&self) -> Arc<dyn OrderPartnerRelationPort> {
        self.partner_relation_port.clone()
    }

    pub fn payment_refund_executor_port(&self) -> Arc<dyn PaymentRefundExecutorPort> {
        self.payment_refund_executor_port.clone()
    }

    pub fn payment_payout_executor_port(&self) -> Arc<dyn PaymentPayoutExecutorPort> {
        self.payment_payout_executor_port.clone()
    }

    pub fn physical_checkout_resolver_port(&self) -> Arc<dyn PhysicalCheckoutResolverPort> {
        self.physical_checkout_resolver_port.clone()
    }

    pub fn physical_inventory_reservation_port(&self) -> Arc<dyn PhysicalInventoryReservationPort> {
        self.physical_inventory_reservation_port.clone()
    }

    pub fn physical_goods_fulfillment_port(&self) -> Arc<dyn PhysicalGoodsFulfillmentPort> {
        self.physical_goods_fulfillment_port.clone()
    }

    /// Virtual-goods delivery port (payment success IS delivery for a virtual
    /// order). Wired from the same commerce fulfillment family as the physical
    /// port so no deployment can configure one delivery family and forget the
    /// other.
    pub fn virtual_goods_fulfillment_port(&self) -> Arc<dyn VirtualGoodsFulfillmentPort> {
        self.virtual_goods_fulfillment_port.clone()
    }
}
