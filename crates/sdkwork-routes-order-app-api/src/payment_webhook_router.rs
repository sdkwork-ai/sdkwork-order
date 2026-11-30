//! PSP payment webhooks are owned by order-app-api (Order → Payment ingest → in-process settlement).
//!
//! This module is a thin mount over the unified [`ProviderWebhookFramework`]:
//! the canonical all-families intake URL, with channel selection by the
//! `{providerCode}` path variable and event-family routing inside the
//! framework (single-URL providers deliver refund notifications here too).
//! All pipeline stages live in `payment_webhook_framework`; this file only
//! wires state and keeps the historical constructor surface stable.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use sdkwork_order_integration_payment::StorePaymentNotifyPorts;
use sdkwork_order_service::{
    default_payment_notify_handler_registry, AccountPointsCreditPort, AccountValueLedgerPort,
    AppTemplatePurchaseFulfillmentPort, CouponRedemptionPort, MembershipPurchaseFulfillmentPort,
    NoopCouponRedemptionPort, NoopPromotionDiscountPort, PaymentNotifyHandlerRegistry,
    PhysicalGoodsFulfillmentPort, PromotionDiscountPort, RefundNotifyHandlerRegistry,
    UnavailablePhysicalGoodsFulfillmentPort, UnavailableVirtualGoodsFulfillmentPort,
    VirtualGoodsFulfillmentPort,
};
use sdkwork_payment_providers::{PaymentProviderRegistry, ProviderCredentialBundle};
use sdkwork_web_core::WebRequestContext;
use sqlx::PgPool;

use crate::payment_webhook_framework::{
    collect_webhook_intake, ProviderWebhookFramework, ProviderWebhookPorts, WebhookFamilyPolicy,
    WEBHOOK_BODY_MAX_BYTES,
};

/// Maximum provider notification body size. Explicit and bounded so oversized
/// forged payloads are rejected before any signature work or persistence.
pub const PAYMENT_WEBHOOK_BODY_MAX_BYTES: usize = WEBHOOK_BODY_MAX_BYTES;

#[derive(Clone)]
struct PaymentWebhookState {
    framework: Arc<ProviderWebhookFramework>,
}

pub fn app_payment_webhook_router_with_postgres_pool(
    pool: PgPool,
    credit_port: Arc<dyn AccountPointsCreditPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    membership_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    app_template_port: Arc<dyn AppTemplatePurchaseFulfillmentPort>,
) -> Router {
    app_payment_webhook_router_with_postgres_pool_and_coupon(
        pool,
        credit_port,
        account_value_ledger_port,
        Arc::new(NoopCouponRedemptionPort),
        membership_port,
        app_template_port,
    )
}

pub fn app_payment_webhook_router_with_postgres_pool_and_coupon(
    pool: PgPool,
    credit_port: Arc<dyn AccountPointsCreditPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
    membership_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    app_template_port: Arc<dyn AppTemplatePurchaseFulfillmentPort>,
) -> Router {
    app_payment_webhook_router_with_postgres_pool_and_integrations(
        pool,
        credit_port,
        account_value_ledger_port,
        coupon_redemption_port,
        membership_port,
        app_template_port,
        Arc::new(UnavailablePhysicalGoodsFulfillmentPort),
        Arc::new(UnavailableVirtualGoodsFulfillmentPort),
        Arc::new(NoopPromotionDiscountPort),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn app_payment_webhook_router_with_postgres_pool_and_integrations(
    pool: PgPool,
    credit_port: Arc<dyn AccountPointsCreditPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
    membership_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    app_template_port: Arc<dyn AppTemplatePurchaseFulfillmentPort>,
    physical_goods_port: Arc<dyn PhysicalGoodsFulfillmentPort>,
    virtual_goods_port: Arc<dyn VirtualGoodsFulfillmentPort>,
    promotion_discount_port: Arc<dyn PromotionDiscountPort>,
) -> Router {
    app_payment_webhook_router_with_postgres_pool_and_integrations_and_registries(
        pool,
        credit_port,
        account_value_ledger_port,
        coupon_redemption_port,
        membership_port,
        app_template_port,
        physical_goods_port,
        virtual_goods_port,
        promotion_discount_port,
        None,
        None,
    )
}

/// Extension seam: deployments inject their business handler registries
/// (payment fulfillment + refund post-processing) without forking the routes
/// crate. `None` falls back to the default registries.
#[allow(clippy::too_many_arguments)]
pub fn app_payment_webhook_router_with_postgres_pool_and_integrations_and_registries(
    pool: PgPool,
    credit_port: Arc<dyn AccountPointsCreditPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
    membership_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    app_template_port: Arc<dyn AppTemplatePurchaseFulfillmentPort>,
    physical_goods_port: Arc<dyn PhysicalGoodsFulfillmentPort>,
    virtual_goods_port: Arc<dyn VirtualGoodsFulfillmentPort>,
    promotion_discount_port: Arc<dyn PromotionDiscountPort>,
    payment_notify_handler_registry: Option<Arc<dyn PaymentNotifyHandlerRegistry>>,
    refund_notify_handler_registry: Option<Arc<dyn RefundNotifyHandlerRegistry>>,
) -> Router {
    let credentials = ProviderCredentialBundle::from_env();
    let deployment_registry = Arc::new(PaymentProviderRegistry::from_credentials(
        credentials.clone(),
    ));
    // Default refund post-processing: request-backed refunds settle their
    // account hold and terminalize their refund request from the webhook
    // outcome (same idempotency keys as the synchronous execution path).
    let refund_registry = refund_notify_handler_registry.unwrap_or_else(|| {
        sdkwork_order_service::refund_notify_handler_registry_with_asset_reversal(
            Arc::new(
                sdkwork_order_repository_sqlx::PostgresRefundRequestSettlementStore::new(
                    pool.clone(),
                ),
            ),
            account_value_ledger_port.clone(),
            None,
            None,
            Arc::new(
                sdkwork_order_repository_sqlx::PostgresRefundAssetReversalStore::with_membership_refund(
                    pool.clone(),
                    account_value_ledger_port.clone(),
                    sdkwork_order_integration_membership::membership_purchase_refund_port_from_postgres_pool(pool.clone()),
                ),
            ),
        )
    });
    let framework = Arc::new(ProviderWebhookFramework::new(
        pool.clone(),
        ProviderWebhookPorts {
            credit_port,
            account_value_ledger_port,
            coupon_redemption_port,
            membership_port,
            app_template_port,
            physical_goods_port,
            virtual_goods_port,
            promotion_discount_port,
        },
        payment_notify_handler_registry.unwrap_or_else(default_payment_notify_handler_registry),
        refund_registry,
    ));
    Router::new()
        .route(
            "/app/v3/api/orders/payments/webhooks/{providerCode}",
            post(receive_provider_webhook),
        )
        .with_state(PaymentWebhookState { framework })
        .layer(axum::extract::DefaultBodyLimit::max(
            PAYMENT_WEBHOOK_BODY_MAX_BYTES,
        ))
        .layer(axum::Extension(StorePaymentNotifyPorts::postgres(
            pool,
            credentials,
            deployment_registry,
        )))
}

async fn receive_provider_webhook(
    State(state): State<PaymentWebhookState>,
    Extension(ports): Extension<StorePaymentNotifyPorts>,
    request_context: Option<Extension<WebRequestContext>>,
    Path(provider_code): Path<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let ctx = request_context.as_ref().map(|Extension(value)| value);
    let header_pairs = collect_webhook_intake(&headers);
    state
        .framework
        .receive(
            ctx,
            &ports,
            &provider_code,
            &header_pairs,
            &body,
            WebhookFamilyPolicy::All,
        )
        .await
}
