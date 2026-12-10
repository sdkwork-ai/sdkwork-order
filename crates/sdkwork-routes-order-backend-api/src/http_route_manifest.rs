//! Order backend-api HTTP route manifest (`API_SPEC.md` §4.2.1, `WEB_BACKEND_SPEC.md` §4.2).

use sdkwork_web_core::{HttpMethod, HttpRoute, HttpRouteManifest};

pub const BACKEND_API_PREFIX: &str = "/backend/v3/api";

pub fn order_backend_api_public_path_prefixes() -> Vec<String> {
    sdkwork_web_bootstrap::infra_public_path_prefixes()
}

const HTTP_ROUTES: &[HttpRoute] = &[
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders",
        "orders",
        "orders.admin.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/cancellations",
        "orders",
        "orders.admin.cancellations.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/facets",
        "orders",
        "orders.admin.facets.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/{orderId}",
        "orders",
        "orders.admin.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/{orderId}/tags",
        "orders",
        "orders.admin.tags.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Put,
        "/backend/v3/api/orders/{orderId}/classification",
        "orders",
        "orders.admin.classification.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/{orderId}/cancel",
        "orders",
        "orders.admin.cancel",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/{orderId}/close",
        "orders",
        "orders.admin.close",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/{orderId}/refund_requests",
        "orders",
        "orders.admin.refundRequests.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/{orderId}/events",
        "orders",
        "orders.admin.events.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/{orderId}/payment_confirmations",
        "orders",
        "orders.paymentConfirmations.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/account_value_packages",
        "backend",
        "backend.accountValuePackages.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/account_value_packages",
        "backend",
        "backend.accountValuePackages.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Patch,
        "/backend/v3/api/account_value_packages/{packageId}",
        "backend",
        "backend.accountValuePackages.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/account_value_packages/{packageId}/retire",
        "backend",
        "backend.accountValuePackages.retire",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/token_bank_plans",
        "backend",
        "backend.tokenBankPlans.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/token_bank_plans",
        "backend",
        "backend.tokenBankPlans.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Patch,
        "/backend/v3/api/token_bank_plans/{planCode}",
        "backend",
        "backend.tokenBankPlans.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/token_bank_plans/{planCode}/retire",
        "backend",
        "backend.tokenBankPlans.retire",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/refund_requests",
        "backend",
        "backend.refundRequests.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/refund_requests/{refundRequestId}/approve",
        "backend",
        "backend.refundRequests.approve",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/refund_requests/{refundRequestId}/reject",
        "backend",
        "backend.refundRequests.reject",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/refund_requests/{refundRequestId}/retry",
        "backend",
        "backend.refundRequests.retry",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/withdrawal_requests",
        "backend",
        "backend.withdrawalRequests.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/withdrawal_requests/{withdrawalRequestId}/approve",
        "backend",
        "backend.withdrawalRequests.approve",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/withdrawal_requests/{withdrawalRequestId}/reject",
        "backend",
        "backend.withdrawalRequests.reject",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/withdrawal_requests/{withdrawalRequestId}/retry",
        "backend",
        "backend.withdrawalRequests.retry",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/after_sales/requests",
        "afterSales",
        "afterSales.management.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/after_sales/requests/{afterSalesRequestId}",
        "afterSales",
        "afterSales.management.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/after_sales/requests/{afterSalesRequestId}/reviews",
        "afterSales",
        "afterSales.reviews.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/shipments",
        "commerce",
        "shipments.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/shipments/{shipmentId}",
        "commerce",
        "shipments.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/shipments/{shipmentId}/packages",
        "commerce",
        "shipments.packages.management.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/shipments/{shipmentId}/packages",
        "commerce",
        "shipments.packages.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Patch,
        "/backend/v3/api/shipments/{shipmentId}/packages/{packageId}",
        "commerce",
        "shipments.packages.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/shipments/{shipmentId}/tracking_events",
        "commerce",
        "shipments.trackingEvents.management.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/shipments/{shipmentId}/tracking_events",
        "commerce",
        "shipments.trackingEvents.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/carriers",
        "commerce",
        "carriers.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/carriers",
        "commerce",
        "carriers.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Patch,
        "/backend/v3/api/carriers/{carrierId}",
        "commerce",
        "carriers.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/fulfillments",
        "commerce",
        "fulfillments.management.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/shipments",
        "commerce",
        "shipments.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/shipments/{shipmentId}/mark_shipped",
        "commerce",
        "shipments.markShipped",
    )
    .with_idempotent(true),
    // === Dispatch (dual-track backend operations) ===
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_tasks",
        "backend.dispatchTasks",
        "backend.dispatchTasks.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/{orderId}/dispatch_tasks",
        "backend.dispatchTasks",
        "backend.dispatchTasks.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_claim_handoffs",
        "backend.dispatchTasks",
        "backend.dispatchTasks.claimHandoffs.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_tasks/{taskId}",
        "backend.dispatchTasks",
        "backend.dispatchTasks.retrieve",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_tasks/{taskId}/assign",
        "backend.dispatchTasks",
        "backend.dispatchTasks.assign",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_tasks/{taskId}/reassign",
        "backend.dispatchTasks",
        "backend.dispatchTasks.reassign",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_tasks/{taskId}/reopen",
        "backend.dispatchTasks",
        "backend.dispatchTasks.reopen",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_tasks/{taskId}/cancel",
        "backend.dispatchTasks",
        "backend.dispatchTasks.cancel",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_workers",
        "backend.dispatchWorkers",
        "backend.dispatchWorkers.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_workers/credentials",
        "backend.dispatchCredentials",
        "backend.dispatchCredentials.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_workers/{workerId}/approve",
        "backend.dispatchWorkers",
        "backend.dispatchWorkers.approve",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_workers/{workerId}/suspend",
        "backend.dispatchWorkers",
        "backend.dispatchWorkers.suspend",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_workers/{workerId}/credentials/{credentialId}/verify",
        "backend.dispatchCredentials",
        "backend.dispatchCredentials.verify",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_workers/{workerId}/credentials/{credentialId}/reject",
        "backend.dispatchCredentials",
        "backend.dispatchCredentials.reject",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_policies",
        "backend.dispatchPolicies",
        "backend.dispatchPolicies.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_policies",
        "backend.dispatchPolicies",
        "backend.dispatchPolicies.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Put,
        "/backend/v3/api/orders/dispatch_policies/{policyId}",
        "backend.dispatchPolicies",
        "backend.dispatchPolicies.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_stage_templates",
        "backend.dispatchStageTemplates",
        "backend.dispatchStageTemplates.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_stage_templates",
        "backend.dispatchStageTemplates",
        "backend.dispatchStageTemplates.create",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Put,
        "/backend/v3/api/orders/dispatch_stage_templates/{templateId}",
        "backend.dispatchStageTemplates",
        "backend.dispatchStageTemplates.update",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_stage_templates/{templateId}/activate",
        "backend.dispatchStageTemplates",
        "backend.dispatchStageTemplates.activate",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Get,
        "/backend/v3/api/orders/dispatch_earnings",
        "backend.dispatchEarnings",
        "backend.dispatchEarnings.list",
    ),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_earnings/{earningId}/settle",
        "backend.dispatchEarnings",
        "backend.dispatchEarnings.settle",
    )
    .with_idempotent(true),
    HttpRoute::dual_token(
        HttpMethod::Post,
        "/backend/v3/api/orders/dispatch_earnings/{earningId}/freeze",
        "backend.dispatchEarnings",
        "backend.dispatchEarnings.freeze",
    )
    .with_idempotent(true),
];

pub fn backend_route_manifest() -> HttpRouteManifest {
    HttpRouteManifest::new(HTTP_ROUTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdkwork_web_core::{RouteAuth, WebRequestContextProfile};

    #[test]
    fn manifest_declares_all_routes_with_dual_token_auth() {
        let manifest = backend_route_manifest();
        for route in manifest.routes() {
            assert_eq!(route.auth, RouteAuth::DualToken);
            assert!(route.path.starts_with(BACKEND_API_PREFIX));
        }
    }

    #[test]
    fn manifest_passes_framework_validations() {
        let manifest = backend_route_manifest();
        let profile = WebRequestContextProfile {
            public_path_prefixes: order_backend_api_public_path_prefixes(),
            ..WebRequestContextProfile::default()
        };
        manifest
            .validate_public_path_prefixes(&profile.public_path_prefixes)
            .expect("public prefixes must not cover protected manifest routes");
        manifest
            .validate_route_auth_for_surfaces(&profile)
            .expect("all backend-api routes must declare dual-token auth");
        manifest
            .validate_no_ambient_context_path_markers(&profile)
            .expect("manifest must not embed ambient tenant/org scoping");
    }

    #[test]
    fn manifest_methods_match_openapi_authority() {
        let manifest = backend_route_manifest();
        let openapi: serde_json::Value = serde_json::from_str(include_str!(
            "../../../apis/backend-api/order/order-backend-api.openapi.json"
        ))
        .expect("parse backend openapi authority");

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

    /// Every operation the backend OpenAPI authority publishes must have a
    /// manifest entry. A handler mounted in a router but missing here answers
    /// `404 route-not-in-manifest` at the gateway, so the authority and the
    /// manifest are the same routing contract in both directions.
    #[test]
    fn openapi_operations_are_declared_in_manifest() {
        let manifest = backend_route_manifest();
        let declared = exact_declared_routes(&manifest);
        let openapi: serde_json::Value = serde_json::from_str(include_str!(
            "../../../apis/backend-api/order/order-backend-api.openapi.json"
        ))
        .expect("parse backend openapi authority");

        let paths = openapi["paths"]
            .as_object()
            .expect("openapi paths must be an object");
        for (path, item) in paths {
            let operations = item.as_object().unwrap_or_else(|| {
                panic!("openapi path {path} must be an object");
            });
            for method in ["get", "post", "put", "patch", "delete"] {
                let Some(operation) = operations.get(method) else {
                    continue;
                };
                assert!(
                    operation["operationId"].is_string(),
                    "{method} {path} must declare an operationId"
                );
                let key = (method.to_owned(), path.to_owned());
                assert!(
                    declared.contains(&key),
                    "OpenAPI operation {method} {path} ({}) is missing from the route manifest",
                    operation["operationId"]
                );
            }
        }
    }

    /// The routers are the code that actually mounts handlers; the manifest is
    /// the gateway's authorization set. Scanning the router declarations closes
    /// the last hop so a handler that is mounted but never manifested (or the
    /// reverse) fails this test instead of surfacing as a production 404.
    #[test]
    fn router_declarations_are_declared_in_manifest() {
        let manifest = backend_route_manifest();
        let declared = exact_declared_routes(&manifest);
        let routes = declared_router_routes();
        assert!(
            !routes.is_empty(),
            "router scan found no backend routes; the static scan is broken"
        );
        for (method, path) in routes {
            let key = (method.clone(), path.clone());
            assert!(
                declared.contains(&key),
                "router route {method} {path} is missing from the route manifest"
            );
        }
    }

    /// Exact `(method, path)` manifest pairs.
    ///
    /// `HttpRouteManifest::match_route` is a runtime matcher that treats a
    /// template segment as a wildcard, so `/orders/facets` would match the
    /// `/orders/{orderId}` template and hide a missing literal route. Contract
    /// checks must compare the declared pairs exactly instead.
    fn exact_declared_routes(manifest: &HttpRouteManifest) -> Vec<(String, String)> {
        manifest
            .routes()
            .iter()
            .map(|route| {
                (
                    manifest_method_wire(route.method).to_owned(),
                    route.path.to_owned(),
                )
            })
            .collect()
    }

    /// Extract `(method, path)` pairs from the `.route(...)` chains the backend
    /// router modules declare. The route builders live in this crate, so the
    /// scan is a static contract check rather than runtime reflection (axum's
    /// `Router` does not expose its registered routes).
    fn declared_router_routes() -> Vec<(String, String)> {
        let sources = [
            include_str!("backend_order_admin_router.rs"),
            include_str!("backend_commerce_admin_router.rs"),
            include_str!("backend_dispatch_router.rs"),
            include_str!("payment_confirmation_router.rs"),
        ];
        let mut routes = Vec::new();
        for source in sources {
            let mut cursor = 0usize;
            while let Some(offset) = source[cursor..].find(".route(") {
                let start = cursor + offset;
                let next = source[start + ".route(".len()..]
                    .find(".route(")
                    .map(|index| start + ".route(".len() + index)
                    .unwrap_or(source.len());
                let segment = &source[start..next];
                if let Some(path) = segment.split('"').nth(1) {
                    if path.starts_with(BACKEND_API_PREFIX) {
                        for method in ["get", "post", "put", "patch", "delete"] {
                            if segment.contains(&format!("{method}(")) {
                                routes.push((method.to_owned(), path.to_owned()));
                            }
                        }
                    }
                }
                cursor = next;
            }
        }
        routes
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
