//! Order app-api HTTP route manifest (`API_SPEC.md` §4.2.1, `WEB_FRAMEWORK_SPEC.md` §2/§7).

use sdkwork_web_core::{HttpMethod, HttpRoute, HttpRouteManifest};

pub const APP_API_PREFIX: &str = "/app/v3/api";

pub fn order_app_api_public_path_prefixes() -> Vec<String> {
    sdkwork_web_bootstrap::infra_public_path_prefixes()
}

const HTTP_ROUTES: &[HttpRoute] = &[
    // === Cart ===
    //
    // The buyer cart is the staging surface in front of checkout. The operation
    // ids match the published commerce app contract so existing storefront SDK
    // transports resolve unchanged.
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/cart/current",
        "orderCart",
        "cart.current.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/cart/items",
        "orderCart",
        "cart.items.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Patch,
        "/app/v3/api/cart/items/{cartItemId}",
        "orderCart",
        "cart.items.update",
    ),
    HttpRoute::dual_token(
        HttpMethod::Delete,
        "/app/v3/api/cart/items/{cartItemId}",
        "orderCart",
        "cart.items.delete",
    ),
    // === Checkout ===
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/checkout/sessions",
        "checkout",
        "checkout.sessions.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/checkout/sessions/{checkoutSessionId}",
        "checkout",
        "checkout.sessions.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/checkout/sessions/{checkoutSessionId}/quotes",
        "checkout",
        "checkout.sessions.quotes.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/checkout/sessions/{checkoutSessionId}/orders",
        "checkout",
        "checkout.sessions.orders.create",
    )
    .with_idempotent(true),
    // === Orders ===
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders",
        "orders",
        "orders.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/statistics",
        "orders",
        "orders.statistics.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/{orderId}/discount",
        "orders",
        "orders.discount.create",
    )
    .with_idempotent(true),
    // === Demand claims (抢单) ===
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/demand_claims",
        "demandClaims",
        "demandClaims.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims",
        "demandClaims",
        "demandClaims.create",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/demand_claims/statistics",
        "demandClaims",
        "demandClaims.statistics.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/demand_claims/{claimId}",
        "demandClaims",
        "demandClaims.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/demand_claims/{claimId}/events",
        "demandClaims",
        "demandClaims.events.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/withdraw",
        "demandClaims",
        "demandClaims.withdraw",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/start",
        "demandClaims",
        "demandClaims.start",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/deliver",
        "demandClaims",
        "demandClaims.deliver",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/shortlist",
        "demandClaims",
        "demandClaims.shortlist",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/accept",
        "demandClaims",
        "demandClaims.accept",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/reject",
        "demandClaims",
        "demandClaims.reject",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/complete",
        "demandClaims",
        "demandClaims.complete",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/rework",
        "demandClaims",
        "demandClaims.rework",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/demand_claims/{claimId}/cancel",
        "demandClaims",
        "demandClaims.cancel",
    ),
    // === Dispatch tasks (dual-track: instant local + enterprise professional) ===
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_tasks",
        "dispatchTasks",
        "dispatchTasks.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_tasks/statistics",
        "dispatchTasks",
        "dispatchTasks.statistics.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_tasks/{taskId}",
        "dispatchTasks",
        "dispatchTasks.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/events",
        "dispatchTasks",
        "dispatchTasks.events.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/grab",
        "dispatchTasks",
        "dispatchTasks.grab",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/accept",
        "dispatchTasks",
        "dispatchTasks.accept",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/decline",
        "dispatchTasks",
        "dispatchTasks.decline",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/arrive",
        "dispatchTasks",
        "dispatchTasks.arrive",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/start",
        "dispatchTasks",
        "dispatchTasks.start",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/deliver",
        "dispatchTasks",
        "dispatchTasks.deliver",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/complete",
        "dispatchTasks",
        "dispatchTasks.complete",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/rework",
        "dispatchTasks",
        "dispatchTasks.rework",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/release",
        "dispatchTasks",
        "dispatchTasks.release",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/cancel",
        "dispatchTasks",
        "dispatchTasks.cancel",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/stages",
        "dispatchTasks",
        "dispatchTasks.stages.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/stages/{stageId}/submit",
        "dispatchTasks",
        "dispatchTasks.stages.submit",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/stages/{stageId}/confirm",
        "dispatchTasks",
        "dispatchTasks.stages.confirm",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/stages/{stageId}/reject",
        "dispatchTasks",
        "dispatchTasks.stages.reject",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/materials",
        "dispatchTasks",
        "dispatchTasks.materials.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/materials/{materialId}/submit",
        "dispatchTasks",
        "dispatchTasks.materials.submit",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_tasks/{taskId}/materials/{materialId}/review",
        "dispatchTasks",
        "dispatchTasks.materials.review",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_hall",
        "dispatchHall",
        "dispatchHall.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_hall/statistics",
        "dispatchHall",
        "dispatchHall.statistics.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_workers/me/apply",
        "dispatchWorkers",
        "dispatchWorkers.apply",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_workers/me",
        "dispatchWorkers",
        "dispatchWorkers.me.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Put,
        "/app/v3/api/orders/dispatch_workers/me",
        "dispatchWorkers",
        "dispatchWorkers.me.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_workers/me/online",
        "dispatchWorkers",
        "dispatchWorkers.me.online",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_workers/me/offline",
        "dispatchWorkers",
        "dispatchWorkers.me.offline",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Put,
        "/app/v3/api/orders/dispatch_workers/me/location",
        "dispatchWorkers",
        "dispatchWorkers.me.location.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_workers/me/credentials",
        "dispatchWorkers",
        "dispatchWorkers.credentials.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/dispatch_workers/me/credentials",
        "dispatchWorkers",
        "dispatchWorkers.credentials.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_workers/me/offers",
        "dispatchWorkers",
        "dispatchWorkers.offers.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_earnings",
        "dispatchEarnings",
        "dispatchEarnings.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/dispatch_earnings/summary",
        "dispatchEarnings",
        "dispatchEarnings.summary.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/{orderId}",
        "orders",
        "orders.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/{orderId}/payments",
        "payments",
        "payments.orderPayments.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/{orderId}/payments",
        "orders",
        "orders.payments.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/{orderId}/status",
        "orders",
        "orders.status.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/{orderId}/payment_success",
        "orders",
        "orders.paymentSuccess.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/{orderId}/events",
        "orders",
        "orders.events.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/{orderId}/cancellations",
        "orders",
        "orders.cancellations.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/{orderId}/receipt_confirmations",
        "orders",
        "orders.receipts.confirm",
    )
    .with_idempotent(true),
    // === Anonymous cashier (capability-token authenticated, no session) ===
    // The scanned QR must work without signing in. Authorization is the signed
    // cashier token in the path; these routes are public and declare the anonymous
    // auth mode in the OpenAPI authority.
    HttpRoute::public(
        HttpMethod::Get,
        "/app/v3/api/cashier/{token}",
        "cashier",
        "cashier.retrieve",
    ),
    // Idempotency is server-derived (`tokenId` + method), so the route does not
    // declare `with_idempotent`: that marker requires a client-supplied
    // `Idempotency-Key` header, and a caller-chosen key would let a retry create a
    // second payment for the same order.
    HttpRoute::public(
        HttpMethod::Post,
        "/app/v3/api/cashier/{token}/payments",
        "cashier",
        "cashier.payments.create",
    ),
    HttpRoute::public(
        HttpMethod::Get,
        "/app/v3/api/cashier/{token}/status",
        "cashier",
        "cashier.status.retrieve",
    ),
    // Legacy QR links (`/cashier/{orderId}?outTradeNo=..`) exchange the pair for
    // a capability token so an already-printed QR is not a login wall. The route
    // is public; the out-trade number is the caller's proof.
    HttpRoute::public(
        HttpMethod::Post,
        "/app/v3/api/cashier/links",
        "cashier",
        "cashier.links.create",
    ),
    // === Payment webhooks (PSP callbacks; no user token) ===
    HttpRoute::public(
        HttpMethod::Post,
        "/app/v3/api/orders/payments/webhooks/{providerCode}",
        "orders",
        "orders.payments.webhooks.receive",
    ),
    HttpRoute::public(
        HttpMethod::Post,
        "/app/v3/api/orders/refunds/webhooks/{providerCode}",
        "orders",
        "orders.refunds.webhooks.receive",
    ),
    // === After-sales ===
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/after_sales/requests",
        "afterSales",
        "afterSales.requests.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/after_sales/requests",
        "afterSales",
        "afterSales.requests.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/after_sales/requests/{afterSalesRequestId}",
        "afterSales",
        "afterSales.requests.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Patch,
        "/app/v3/api/after_sales/requests/{afterSalesRequestId}",
        "afterSales",
        "afterSales.requests.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/after_sales/requests/{afterSalesRequestId}/events",
        "afterSales",
        "afterSales.events.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/after_sales/requests/{afterSalesRequestId}/return_shipments",
        "afterSales",
        "afterSales.returnShipments.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/after_sales/requests/{afterSalesRequestId}/return_shipments",
        "afterSales",
        "afterSales.returnShipments.create",
    )
    .with_idempotent(true),
    // === Fulfillment / shipment ===
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/fulfillments",
        "fulfillments",
        "fulfillments.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/fulfillments/{fulfillmentId}",
        "fulfillments",
        "fulfillments.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/shipments/{shipmentId}",
        "orderShipments",
        "shipments.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/shipments/{shipmentId}/packages",
        "orderShipments",
        "shipments.packages.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/shipments/{shipmentId}/tracking_events",
        "orderShipments",
        "shipments.trackingEvents.list",
    ),
    // === Recharges ===
    HttpRoute::public(
        HttpMethod::Get,
        "/app/v3/api/recharges/packages",
        "orderRecharges",
        "recharges.packages.list",
    ),
    HttpRoute::public(
        HttpMethod::Get,
        "/app/v3/api/recharges/plans",
        "orderRecharges",
        "recharges.plans.list",
    ),
    HttpRoute::public(
        HttpMethod::Get,
        "/app/v3/api/recharges/settings",
        "orderRecharges",
        "recharges.settings.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/recharges/orders",
        "orderRecharges",
        "recharges.orders.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/recharges/orders",
        "orderRecharges",
        "recharges.orders.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/recharges/orders/{orderId}",
        "orderRecharges",
        "recharges.orders.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/recharges/orders/{orderId}/cancel",
        "orderRecharges",
        "recharges.orders.cancel",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/coupon_redemptions",
        "orderOrders",
        "orders.couponRedemptions.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/refund_requests",
        "orderOrders",
        "orders.refundRequests.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/orders/refund_requests",
        "orderOrders",
        "orders.refundRequests.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/orders/refund_requests/{refundRequestId}",
        "orderOrders",
        "orders.refundRequests.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/withdrawals/requests",
        "orderWithdrawals",
        "withdrawals.requests.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/withdrawals/requests/{withdrawalRequestId}",
        "orderWithdrawals",
        "withdrawals.requests.retrieve",
    ),
    // === Memberships ===
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/memberships/orders",
        "orderMemberships",
        "memberships.orders.create",
    )
    .with_idempotent(true),
    // === App templates (catalog owned by sdkwork-deployments) ===
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/app/v3/api/app_template_orders",
        "orderAppTemplates",
        "appTemplateOrders.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/app/v3/api/app_template_orders",
        "orderAppTemplates",
        "appTemplateOrders.list",
    ),
];

pub fn app_route_manifest() -> HttpRouteManifest {
    HttpRouteManifest::new(HTTP_ROUTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdkwork_web_core::{RouteAuth, WebRequestContextProfile};

    #[test]
    fn manifest_declares_all_routes_with_dual_token_auth() {
        let manifest = app_route_manifest();
        assert!(!manifest.routes().is_empty());
        for route in manifest.routes() {
            if route.path.contains("/payments/webhooks/")
                || route.path.contains("/refunds/webhooks/")
                || route.path.contains("/recharges/packages")
                || route.path.contains("/recharges/plans")
                || route.path.contains("/recharges/settings")
                || route.path.contains("/cashier/")
            {
                assert_eq!(
                    route.auth,
                    RouteAuth::Public,
                    "provider webhook and anonymous cashier routes must be public"
                );
                continue;
            }
            assert_eq!(
                route.auth,
                RouteAuth::DualToken,
                "route {:?} {} must use dual-token auth",
                route.method,
                route.path,
            );
            assert!(
                route.path.starts_with(APP_API_PREFIX),
                "route {:?} {} must start with {APP_API_PREFIX}",
                route.method,
                route.path,
            );
        }
    }

    #[test]
    fn manifest_passes_framework_validations() {
        let manifest = app_route_manifest();
        let profile = WebRequestContextProfile {
            public_path_prefixes: order_app_api_public_path_prefixes(),
            ..WebRequestContextProfile::default()
        };
        manifest
            .validate_public_path_prefixes(&profile.public_path_prefixes)
            .expect("public prefixes must not cover protected manifest routes");
        manifest
            .validate_route_auth_for_surfaces(&profile)
            .expect("all app-api routes must declare dual-token auth");
        manifest
            .validate_no_ambient_context_path_markers(&profile)
            .expect("manifest must not embed ambient tenant/org scoping");
    }

    #[test]
    fn manifest_methods_match_openapi_authority() {
        let manifest = app_route_manifest();
        let openapi: serde_json::Value = serde_json::from_str(include_str!(
            "../../../apis/app-api/order/order-app-api.openapi.json"
        ))
        .expect("parse app openapi authority");

        for route in manifest.routes() {
            let wire_method = manifest_method_wire(route.method);
            let methods = openapi["paths"][route.path].as_object().unwrap_or_else(|| {
                panic!(
                    "manifest route {:?} {} missing from OpenAPI paths",
                    route.method, route.path
                )
            });
            assert!(
                methods.contains_key(wire_method),
                "manifest route {:?} {} must declare {wire_method} in OpenAPI",
                route.method,
                route.path
            );
        }
    }

    fn manifest_method_wire(method: HttpMethod) -> &'static str {
        match method {
            HttpMethod::Get => "get",
            HttpMethod::Post => "post",
            HttpMethod::Put => "put",
            HttpMethod::Patch => "patch",
            HttpMethod::Delete => "delete",
        }
    }
}
