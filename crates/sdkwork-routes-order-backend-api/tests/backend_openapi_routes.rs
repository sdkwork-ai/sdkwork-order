use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use sdkwork_contract_service::CommerceMoney;
use sdkwork_iam_context_service::{AuthLevel, DeploymentMode, Environment, IamAppContext};
use sdkwork_order_repository_sqlx::order_points_recharge_e2e_postgres_pool_from_env;
use sdkwork_order_service::{
    AccountPointsCreditFuture, AccountPointsCreditPort, AccountValueFuture,
    AccountValueLedgerCommand, AccountValueLedgerOperation, AccountValueLedgerOutcome,
    AccountValueLedgerPort, NoopAccountValueLedgerPort, NoopAppTemplatePurchaseFulfillmentPort,
    NoopCouponRedemptionReversalPort, NoopCouponSubscriptionRevokePort,
    NoopMembershipPurchaseFulfillmentPort, NoopMembershipPurchaseRefundPort,
    NoopPaymentPayoutExecutorPort, NoopPaymentRefundExecutorPort, PaymentExecutorOutcome,
    PaymentPayoutExecutorPort, PaymentRefundExecutionRequest, PaymentRefundExecutorPort,
    PointsRechargeCreditOutcome, PointsRechargeCreditRequest,
    UnavailablePhysicalInventoryReservationPort,
};
use sdkwork_routes_order_backend_api::{
    backend_commerce_admin_router_with_postgres_pool_and_ports,
    backend_dispatch_router_with_postgres_pool, backend_order_admin_router_with_postgres_pool,
    openapi_contract::mount_backend_openapi, payment_confirmation_router_with_postgres_pool,
};
use serde_json::Value;
use std::sync::Arc;
use std::sync::Mutex;
use tower::util::ServiceExt;

struct NoopAccountPointsCreditPort;

impl AccountPointsCreditPort for NoopAccountPointsCreditPort {
    fn credit_points_recharge<'a>(
        &'a self,
        _request: PointsRechargeCreditRequest,
    ) -> AccountPointsCreditFuture<'a, PointsRechargeCreditOutcome> {
        Box::pin(async move {
            Ok(PointsRechargeCreditOutcome {
                accepted: true,
                replayed: false,
            })
        })
    }

    fn reverse_points_recharge_credit<'a>(
        &'a self,
        _request: PointsRechargeCreditRequest,
    ) -> AccountPointsCreditFuture<'a, PointsRechargeCreditOutcome> {
        Box::pin(async move {
            Ok(PointsRechargeCreditOutcome {
                accepted: true,
                replayed: false,
            })
        })
    }
}

fn build_test_backend_router(pool: sqlx::PgPool) -> Router {
    build_test_backend_router_with_ledger(
        pool,
        Arc::new(NoopAccountValueLedgerPort),
        Arc::new(NoopPaymentRefundExecutorPort),
        Arc::new(NoopPaymentPayoutExecutorPort),
    )
}

fn build_test_backend_router_with_ledger(
    pool: sqlx::PgPool,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    payment_refund_executor_port: Arc<dyn PaymentRefundExecutorPort>,
    payment_payout_executor_port: Arc<dyn PaymentPayoutExecutorPort>,
) -> Router {
    let credit = Arc::new(NoopAccountPointsCreditPort);
    mount_backend_openapi(
        Router::new()
            .merge(backend_order_admin_router_with_postgres_pool(
                pool.clone(),
                Arc::new(UnavailablePhysicalInventoryReservationPort),
            ))
            .merge(backend_commerce_admin_router_with_postgres_pool_and_ports(
                pool.clone(),
                account_value_ledger_port,
                payment_refund_executor_port,
                payment_payout_executor_port,
                Arc::new(UnavailablePhysicalInventoryReservationPort),
                Arc::new(NoopMembershipPurchaseRefundPort),
                Arc::new(NoopCouponRedemptionReversalPort),
                Arc::new(NoopCouponSubscriptionRevokePort),
            ))
            .merge(backend_dispatch_router_with_postgres_pool(pool.clone()))
            .merge(payment_confirmation_router_with_postgres_pool(
                pool,
                credit,
                Arc::new(NoopAccountValueLedgerPort),
                Arc::new(NoopMembershipPurchaseFulfillmentPort),
                Arc::new(NoopAppTemplatePurchaseFulfillmentPort),
            )),
    )
}

async fn test_pool() -> Option<sqlx::PgPool> {
    order_points_recharge_e2e_postgres_pool_from_env().await
}

fn backend_iam_context() -> IamAppContext {
    IamAppContext::new(
        "100001",
        Some("org-1"),
        "900001",
        "session-1",
        "sdkwork-order-backend",
        Environment::Dev,
        DeploymentMode::Saas,
        AuthLevel::Mfa,
        vec!["tenant:100001".to_owned(), "organization:org-1".to_owned()],
        vec![
            "commerce.accountValue.review".to_owned(),
            "commerce.accountValue.read".to_owned(),
        ],
    )
}

#[derive(Default)]
struct RecordingAccountValueLedgerPort {
    commands: Mutex<Vec<AccountValueLedgerCommand>>,
}

impl RecordingAccountValueLedgerPort {
    fn operations(&self) -> Vec<AccountValueLedgerOperation> {
        self.commands
            .lock()
            .expect("ledger commands")
            .iter()
            .map(|command| command.operation)
            .collect()
    }
}

impl AccountValueLedgerPort for RecordingAccountValueLedgerPort {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        command: AccountValueLedgerCommand,
    ) -> AccountValueFuture<'a, AccountValueLedgerOutcome> {
        Box::pin(async move {
            let operation = command.operation;
            self.commands.lock().expect("ledger commands").push(command);
            Ok(AccountValueLedgerOutcome {
                accepted: true,
                replayed: false,
                ledger_entry_id: Some(format!("ledger-{operation:?}")),
                account_effect_reference_id: match operation {
                    AccountValueLedgerOperation::Hold => Some("hold-refund-1".to_owned()),
                    _ => None,
                },
            })
        })
    }
}

#[derive(Default)]
struct RecordingRefundExecutorPort {
    requests: Mutex<Vec<PaymentRefundExecutionRequest>>,
}

impl RecordingRefundExecutorPort {
    fn requests(&self) -> Vec<PaymentRefundExecutionRequest> {
        self.requests.lock().expect("refund requests").clone()
    }
}

impl PaymentRefundExecutorPort for RecordingRefundExecutorPort {
    fn execute_provider_refund<'a>(
        &'a self,
        request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async move {
            self.requests.lock().expect("refund requests").push(request);
            Ok(PaymentExecutorOutcome {
                accepted: true,
                replayed: false,
                provider_reference_id: Some("payment-refund-1".to_owned()),
                status: "succeeded".to_owned(),
            })
        })
    }
}

#[tokio::test]
async fn backend_openapi_document_is_served() {
    let Some(pool) = test_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    let app = build_test_backend_router(pool);
    let response = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/backend/v3/api/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn backend_router_mounts_every_openapi_operation_path() {
    let spec: Value = serde_json::from_str(include_str!(
        "../../../apis/backend-api/order/order-backend-api.openapi.json"
    ))
    .unwrap();
    let Some(pool) = test_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    let app = build_test_backend_router(pool);
    let paths = spec["paths"].as_object().unwrap();

    for (template_path, item) in paths {
        for method_name in item.as_object().unwrap().keys() {
            let Some(method) = openapi_http_method(method_name) else {
                // Path-item objects may carry `parameters`, `summary`,
                // `description`, `servers`, or `$ref`; those are metadata, not
                // operations, and mounting them as HTTP verbs is meaningless.
                continue;
            };
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(concrete_uri(template_path))
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert!(
                route_is_mounted(&response),
                "{method_name} {template_path} is not mounted"
            );
        }
    }
}

/// Whether a response came from a mounted route.
///
/// A matched SDKWork handler reports a missing resource (or a rejected command)
/// as `application/problem+json`, while the router fallback answers an unmounted
/// path with an empty default 404. A bare status check would misreport every
/// handler-level 404 (for example `GET /orders/{orderId}` for an unknown order)
/// as a missing route.
fn route_is_mounted(response: &axum::response::Response) -> bool {
    if response.status() != StatusCode::NOT_FOUND {
        return true;
    }
    response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/problem+json"))
}

#[tokio::test]
async fn approving_refund_request_executes_account_hold_payment_refund_and_hold_settlement() {
    let Some(pool) = test_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    sqlx::query("DELETE FROM commerce_order_refund_request WHERE id = 'refund-request-1'")
        .execute(&pool)
        .await
        .expect("clear refund request fixture");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_refund_request
            (id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
             target_asset, amount, currency_code, status, provider_amount, provider_currency_code,
             reason_code, reason_detail, review_comment, provider_reference_id,
             account_effect_reference_id, idempotency_key, created_at, updated_at)
        VALUES
            ('refund-request-1', '100001', 'org-1', 'refund-request-1', 'order-1', '200001',
             'token_bank', '32000', 'TOKEN_BANK', 'requested', '9900', 'CNY',
             'buyer_request', NULL, NULL, NULL, NULL, 'refund-request-idem',
             '2026-01-01T00:00:00.000Z'::timestamptz, '2026-01-01T00:00:00.000Z'::timestamptz)
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed refund request");

    let ledger = Arc::new(RecordingAccountValueLedgerPort::default());
    let refunds = Arc::new(RecordingRefundExecutorPort::default());

    let app = build_test_backend_router_with_ledger(
        pool.clone(),
        ledger.clone(),
        refunds.clone(),
        Arc::new(NoopPaymentPayoutExecutorPort),
    );
    let body = serde_json::json!({
        "reasonCode": "approved",
        "reviewComment": "approved by operator"
    });
    let response = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/backend/v3/api/refund_requests/refund-request-1/approve")
                .header("content-type", "application/json")
                .header("Idempotency-Key", "approve-refund-1")
                .header("Sdkwork-Request-No", "approve-refund-1")
                .extension(backend_iam_context())
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        ledger.operations(),
        vec![
            AccountValueLedgerOperation::Hold,
            AccountValueLedgerOperation::HoldSettle
        ]
    );
    let refund_requests = refunds.requests();
    assert_eq!(refund_requests.len(), 1);
    assert_eq!(refund_requests[0].refund_request_id, "refund-request-1");
    assert_eq!(
        refund_requests[0].amount,
        CommerceMoney::new("9900").unwrap()
    );
    assert_eq!(refund_requests[0].currency_code, "CNY");

    let row = sqlx::query(
        r#"
        SELECT status, provider_reference_id, account_effect_reference_id
        FROM commerce_order_refund_request
        WHERE id = 'refund-request-1'
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("refund request row");
    let status: String = sqlx::Row::try_get(&row, "status").unwrap();
    let provider_reference_id: Option<String> =
        sqlx::Row::try_get(&row, "provider_reference_id").unwrap();
    let account_effect_reference_id: Option<String> =
        sqlx::Row::try_get(&row, "account_effect_reference_id").unwrap();
    assert_eq!(status, "refunded");
    assert_eq!(provider_reference_id.as_deref(), Some("payment-refund-1"));
    assert_eq!(
        account_effect_reference_id.as_deref(),
        Some("hold-refund-1")
    );
}

#[tokio::test]
async fn approving_after_sales_with_refund_moves_money_and_links_the_case() {
    let Some(pool) = test_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    for sql in [
        "DELETE FROM commerce_after_sales_event WHERE after_sales_id = 'after-sales-refund-1'",
        "DELETE FROM commerce_after_sales_request WHERE id = 'after-sales-refund-1'",
        "DELETE FROM commerce_order_refund_request WHERE id = 'refund-after-sales-after-sales-refund-1'",
        "DELETE FROM commerce_order_amount_breakdown WHERE order_id = 'order-after-sales-1'",
        "DELETE FROM commerce_order WHERE id = 'order-after-sales-1'",
    ] {
        let _ = sqlx::query(sql).execute(&pool).await;
    }
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, fulfillment_status, refund_status, created_at, updated_at)
        VALUES
            ('order-after-sales-1', '100001', 'org-1', '200001', 'ORDER-AS-1', 'paid', 'product',
             'CNY', 'success', 'awaiting_shipment', 'none', NOW(), NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed after-sales order");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type, payable_amount,
             discount_amount, currency_code, created_at)
        VALUES
            ('breakdown-as-1', '100001', 'org-1', 'order-after-sales-1', 'order_total',
             500, 0, 'CNY', NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed after-sales amount");
    sqlx::query(
        r#"
        INSERT INTO commerce_after_sales_request
            (id, tenant_id, organization_id, after_sales_no, order_id, owner_user_id,
             after_sales_type, status, refund_status, return_status, exchange_status,
             reason_code, description, requested_amount, approved_amount, refund_request_id,
             currency_code, requested_by_type, requested_by, request_no, idempotency_key,
             created_at, updated_at)
        VALUES
            ('after-sales-refund-1', '100001', 'org-1', 'AS-REFUND-1', 'order-after-sales-1',
             '200001', 'refund', 'submitted', 'none', 'none', 'none', 'quality', '',
             500, 0, NULL, 'CNY', 'buyer', '200001', 'AS-REQ-1', 'as-refund-idem-1',
             NOW(), NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed after-sales request");

    let ledger = Arc::new(RecordingAccountValueLedgerPort::default());
    let refunds = Arc::new(RecordingRefundExecutorPort::default());
    let app = build_test_backend_router_with_ledger(
        pool.clone(),
        ledger.clone(),
        refunds.clone(),
        Arc::new(NoopPaymentPayoutExecutorPort),
    );
    let body = serde_json::json!({
        "reviewAction": "approve",
        "approvedAmount": "500",
        "reviewComment": "approved for refund"
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/backend/v3/api/after_sales/requests/after-sales-refund-1/reviews")
                .header("content-type", "application/json")
                .header("Idempotency-Key", "review-after-sales-1")
                .header("Sdkwork-Request-No", "review-after-sales-1")
                .extension(backend_after_sales_iam_context())
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);

    // Money moved through the existing refund chain: hold, provider refund,
    // hold settlement.
    assert_eq!(
        ledger.operations(),
        vec![
            AccountValueLedgerOperation::Hold,
            AccountValueLedgerOperation::HoldSettle
        ]
    );
    let refund_requests = refunds.requests();
    assert_eq!(1, refund_requests.len());
    assert_eq!(
        refund_requests[0].amount,
        CommerceMoney::new("500").expect("amount")
    );
    assert_eq!(refund_requests[0].currency_code, "CNY");

    let row = sqlx::query(
        r#"
        SELECT refund_request_id, refund_status, status
        FROM commerce_after_sales_request
        WHERE id = 'after-sales-refund-1'
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("after sales row");
    assert_eq!(
        sqlx::Row::try_get::<Option<String>, _>(&row, "refund_request_id").unwrap(),
        Some("refund-after-sales-after-sales-refund-1".to_owned())
    );
    assert_eq!(
        sqlx::Row::try_get::<String, _>(&row, "refund_status").unwrap(),
        "refunded"
    );
    assert_eq!(
        sqlx::Row::try_get::<String, _>(&row, "status").unwrap(),
        "approved"
    );
    let refund_request_status: String =
        sqlx::query_scalar("SELECT status FROM commerce_order_refund_request WHERE id = $1")
            .bind("refund-after-sales-after-sales-refund-1")
            .fetch_one(&pool)
            .await
            .expect("after-sales refund request");
    assert_eq!(refund_request_status, "refunded");

    // A second approval (new command idempotency key) must reuse the same
    // refund request and never call the provider twice.
    let response = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/backend/v3/api/after_sales/requests/after-sales-refund-1/reviews")
                .header("content-type", "application/json")
                .header("Idempotency-Key", "review-after-sales-2")
                .header("Sdkwork-Request-No", "review-after-sales-2")
                .extension(backend_after_sales_iam_context())
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(1, refunds.requests().len());
    let request_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM commerce_order_refund_request WHERE id = $1")
            .bind("refund-after-sales-after-sales-refund-1")
            .fetch_one(&pool)
            .await
            .expect("refund request count");
    assert_eq!(request_count, 1);
}

fn backend_after_sales_iam_context() -> IamAppContext {
    IamAppContext::new(
        "100001",
        Some("org-1"),
        "900001",
        "session-1",
        "sdkwork-order-backend",
        Environment::Dev,
        DeploymentMode::Saas,
        AuthLevel::Mfa,
        vec!["tenant:100001".to_owned(), "organization:org-1".to_owned()],
        vec![
            "commerce.afterSales.review".to_owned(),
            "commerce.accountValue.review".to_owned(),
        ],
    )
}

fn openapi_http_method(method_name: &str) -> Option<Method> {
    match method_name.to_ascii_lowercase().as_str() {
        "get" => Some(Method::GET),
        "post" => Some(Method::POST),
        "put" => Some(Method::PUT),
        "patch" => Some(Method::PATCH),
        "delete" => Some(Method::DELETE),
        _ => None,
    }
}

fn concrete_uri(template_path: &str) -> String {
    template_path
        .replace("{orderId}", "order-1")
        .replace("{checkoutSessionId}", "session-1")
        .replace("{afterSalesRequestId}", "as-1")
        .replace("{shipmentId}", "shipment-1")
        .replace("{packageId}", "package-1")
        .replace("{planCode}", "plan-1")
        .replace("{refundRequestId}", "refund-1")
        .replace("{withdrawalRequestId}", "withdrawal-1")
        .replace("{fulfillmentId}", "fulfillment-1")
        .replace("{providerCode}", "wechat_pay")
}
