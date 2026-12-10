use axum::Router;
use sdkwork_database_sqlx::DatabasePool;
use sdkwork_order_service_host::{order_dispatch_notify_registry, OrderServiceHost};
use std::sync::Arc;

use crate::{
    backend_commerce_admin_router_with_postgres_pool_and_ports,
    backend_dispatch_router_with_postgres_pool,
    backend_order_admin_router_with_postgres_pool_and_promotion,
    openapi_contract::mount_backend_openapi,
    payment_confirmation_router_with_postgres_pool_and_ports,
};

pub fn build_order_backend_router(host: Arc<OrderServiceHost>) -> Router {
    mount_backend_openapi(build_order_backend_business_router(host))
}

/// Builds backend business routes without OpenAPI or process infrastructure mounts.
pub fn build_order_backend_business_router(host: Arc<OrderServiceHost>) -> Router {
    let credit_port = host.account_credit_port();
    let account_value_ledger_port = host.account_value_ledger_port();
    let coupon_redemption_port = host.coupon_redemption_port();
    let membership_port = host.membership_fulfillment_port();
    let app_template_port = host.app_template_fulfillment_port();
    let reconciliation_port = host.owner_order_payment_reconciliation_port();
    let physical_goods_port = host.physical_goods_fulfillment_port();
    let virtual_goods_port = host.virtual_goods_fulfillment_port();
    let payment_refund_executor_port = host.payment_refund_executor_port();
    let payment_payout_executor_port = host.payment_payout_executor_port();
    #[allow(unreachable_patterns)]
    let pool = match host.database_pool() {
        DatabasePool::Postgres(pool, _) => pool,
        _ => panic!("authoritative persistence requires a PostgreSQL pool (DATABASE_SPEC: authoritative-server)"),
    };

    Router::new()
        .merge(backend_order_admin_router_with_postgres_pool_and_promotion(
            pool.clone(),
            host.physical_inventory_reservation_port(),
            host.promotion_discount_port(),
        ))
        .merge(backend_dispatch_router_with_postgres_pool(pool.clone()))
        .merge(backend_commerce_admin_router_with_postgres_pool_and_ports(
            pool.clone(),
            account_value_ledger_port.clone(),
            payment_refund_executor_port.clone(),
            payment_payout_executor_port.clone(),
            host.physical_inventory_reservation_port(),
            host.membership_purchase_refund_port(),
            host.coupon_redemption_reversal_port(),
            host.coupon_subscription_revoke_port(),
        ))
        .merge(payment_confirmation_router_with_postgres_pool_and_ports(
            pool.clone(),
            credit_port,
            account_value_ledger_port,
            coupon_redemption_port,
            membership_port,
            app_template_port,
            reconciliation_port,
            physical_goods_port,
            virtual_goods_port,
            host.promotion_discount_port(),
            Some(order_dispatch_notify_registry(&pool)),
        ))
}

pub async fn build_order_backend_router_with_framework(host: Arc<OrderServiceHost>) -> Router {
    crate::web_bootstrap::wrap_router_with_web_framework_from_env(build_order_backend_router(host))
        .await
}
