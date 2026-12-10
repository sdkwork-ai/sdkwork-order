use axum::Router;
use sdkwork_database_sqlx::DatabasePool;
use sdkwork_order_service_host::{order_dispatch_notify_registry, OrderServiceHost};
use std::sync::Arc;

use crate::openapi_contract::mount_app_openapi;
use crate::refund_webhook_router::app_refund_webhook_router_with_postgres_pool_and_handlers;
use crate::web_bootstrap::wrap_router_with_web_framework_from_env;
use crate::{
    app_after_sales_router_with_postgres_pool, app_app_template_order_router_with_postgres_pool,
    app_cart_router_with_postgres_pool, app_demand_claim_router_with_postgres_pool,
    app_dispatch_task_router_with_postgres_pool,
    app_fulfillment_router_with_postgres_pool,
    app_membership_order_router_with_postgres_pool_and_payments,
    app_order_discount_router_with_postgres_pool,
    app_order_router_with_postgres_pool_and_inventory_and_promotion,
    app_payment_webhook_router_with_postgres_pool_and_integrations_and_registries,
    app_shipment_router_with_postgres_pool, build_app_checkout_router_with_integrations_and_cart,
    build_app_recharge_checkout_router_with_integrations,
};
use sdkwork_order_repository_sqlx::{PostgresCommerceOrderStore, PostgresCommerceRechargeStore};
use sdkwork_order_service::{AccountValueLedgerPort, CouponRedemptionPort};
use sdkwork_payment_providers::{PaymentProviderRegistry, ProviderCredentialBundle};

pub fn build_order_app_router(host: Arc<OrderServiceHost>) -> Router {
    mount_app_openapi(build_order_app_business_router(host))
}

/// Builds the complete Order app-api business surface without infrastructure/OpenAPI routes.
/// Gateway assemblies use this entrypoint when Order is embedded into a shared HTTP ingress.
pub fn build_order_app_business_router(host: Arc<OrderServiceHost>) -> Router {
    let credit_port = host.account_credit_port();
    let account_value_ledger_port = host.account_value_ledger_port();
    let coupon_redemption_port = host.coupon_redemption_port();
    let promotion_discount_port = host.promotion_discount_port();
    let membership_port = host.membership_fulfillment_port();
    let app_template_port = host.app_template_fulfillment_port();
    let physical_checkout_resolver = host.physical_checkout_resolver_port();
    let physical_inventory = host.physical_inventory_reservation_port();
    let physical_goods = host.physical_goods_fulfillment_port();
    let virtual_goods = host.virtual_goods_fulfillment_port();
    let credentials = ProviderCredentialBundle::from_env();
    let registry = Arc::new(PaymentProviderRegistry::from_credentials(
        credentials.clone(),
    ));
    #[allow(unreachable_patterns)]
    let pool = match host.database_pool() {
        DatabasePool::Postgres(pool, _) => pool,
        _ => panic!("authoritative persistence requires a PostgreSQL pool (DATABASE_SPEC: authoritative-server)"),
    };
    let pool = pool.clone();

    Router::new()
        .merge(app_cart_router_with_postgres_pool(pool.clone()))
        .merge(
            app_order_router_with_postgres_pool_and_inventory_and_promotion(
                pool.clone(),
                registry.clone(),
                credentials.clone(),
                physical_inventory.clone(),
                promotion_discount_port.clone(),
            ),
        )
        .merge(build_app_checkout_router_with_integrations_and_cart(
            Arc::new(PostgresCommerceOrderStore::new(pool.clone())),
            physical_checkout_resolver.clone(),
            physical_inventory.clone(),
            Some(Arc::new(
                sdkwork_order_repository_sqlx::PostgresCartStore::new(pool.clone()),
            )),
        ))
        // Anonymous cashier: the scanned QR pays without a platform session. It
        // reuses the same owner-order payment store, so idempotency, attempt
        // reuse, and provider enrichment stay identical to the signed-in path.
        .merge(crate::cashier_router::build_app_cashier_router(
            pool.clone(),
            crate::owner_order_payment_enrich::enriched_postgres_owner_order_payments(
                pool.clone(),
                registry.clone(),
                credentials.clone(),
            ),
        ))
        .merge(app_order_discount_router_with_postgres_pool(
            &pool,
            promotion_discount_port.clone(),
        ))
        .merge(build_recharge_router_postgres(
            pool.clone(),
            registry.clone(),
            credentials.clone(),
            coupon_redemption_port.clone(),
            account_value_ledger_port.clone(),
            membership_port.clone(),
        ))
        .merge(app_membership_order_router_with_postgres_pool_and_payments(
            pool.clone(),
            registry,
            credentials,
        ))
        .merge(app_app_template_order_router_with_postgres_pool(
            pool.clone(),
        ))
        .merge(app_fulfillment_router_with_postgres_pool(pool.clone()))
        .merge(app_demand_claim_router_with_postgres_pool(pool.clone()))
        .merge(app_dispatch_task_router_with_postgres_pool(pool.clone()))
        .merge(app_shipment_router_with_postgres_pool(pool.clone()))
        .merge(app_after_sales_router_with_postgres_pool(pool.clone()))
        .merge(
            app_payment_webhook_router_with_postgres_pool_and_integrations_and_registries(
                pool.clone(),
                credit_port,
                account_value_ledger_port.clone(),
                coupon_redemption_port,
                membership_port,
                app_template_port,
                physical_goods,
                virtual_goods,
                promotion_discount_port,
                Some(order_dispatch_notify_registry(&pool)),
                None,
            ),
        )
        .merge(app_refund_webhook_router_with_postgres_pool_and_handlers(
            pool,
            Some(account_value_ledger_port.clone()),
            Some(physical_inventory),
            None,
        ))
}

fn build_recharge_router_postgres(
    pool: sqlx::PgPool,
    registry: Arc<PaymentProviderRegistry>,
    credentials: ProviderCredentialBundle,
    coupon: Arc<dyn CouponRedemptionPort>,
    ledger: Arc<dyn AccountValueLedgerPort>,
    membership: Arc<dyn sdkwork_order_service::MembershipPurchaseFulfillmentPort>,
) -> axum::Router {
    let store = Arc::new(PostgresCommerceRechargeStore::new(pool.clone()));
    build_app_recharge_checkout_router_with_integrations(
        store.clone(),
        store,
        coupon,
        ledger,
        membership,
        Arc::new(PostgresCommerceOrderStore::new(pool.clone())),
        crate::owner_order_payment_enrich::enriched_postgres_owner_order_payments(
            pool,
            registry,
            credentials,
        ),
    )
}

pub async fn build_order_app_router_with_framework(host: Arc<OrderServiceHost>) -> Router {
    wrap_router_with_web_framework_from_env(build_order_app_router(host)).await
}
