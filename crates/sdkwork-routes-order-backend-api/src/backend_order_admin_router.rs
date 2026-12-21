use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::{Extension, Path, Query, RawQuery, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use sdkwork_contract_service::{CommerceMoney, CommerceServiceError};
use sdkwork_iam_context_service::IamAppContext;
use sdkwork_order_repository_sqlx::{PostgresCommerceOrderStore, PostgresCommerceRechargeStore};
use sdkwork_order_service::{
    parse_optional_scene, AccountValueAssetCode, AccountValueRequestView, AddOrderTagsCommand,
    CancelManagementOrderCommand, CloseManagementOrderCommand, CreateOrderRefundRequestCommand,
    NoopPromotionDiscountPort, OrderCancellationListQuery, OrderCancellationPage,
    OrderCancellationView, OrderClassificationView, OrderManagementDetailQuery,
    OrderManagementEventListQuery, OrderManagementEventPage, OrderManagementEventView,
    OrderManagementFacetView, OrderManagementListPage, OrderManagementListQuery, OrderOwnerDetail,
    OrderOwnerSummary, OrderTag, OrderTagSet, PhysicalInventoryReservationPort,
    PromotionDiscountPort, ReplaceOrderClassificationCommand, ORDER_TAG_MAX_COUNT,
};
use sdkwork_payment_providers::{PaymentProviderRegistry, ProviderCredentialBundle};
use sdkwork_web_core::WebRequestContext;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::api_response::{
    conflict as api_conflict, map_service_error, not_found as api_not_found,
    offset_list_page_params_from_query, success_command, success_created_item, success_item,
    success_items, validation,
};
use crate::backend_acl::require_backend_operator;
use crate::backend_command_headers::resolve_required_backend_write_command_headers;
use crate::backend_commerce_admin_router::map_account_value_request;
use crate::backend_management_lifecycle::{
    cancel_management_order_with_payments, close_management_order_with_payments,
    resolve_management_order_owner_user_id, BackendManagementOrderStore,
    BackendManagementPaymentStore,
};

/// Permission codes enforced on the backend order admin API surface.
///
/// The codes are domain-scoped (`commerce.orders.*`) so they can be granted
/// through standard SDKWork IAM permission catalogs without colliding with
/// other commerce capabilities (payment, catalog, etc.).
mod permissions {
    /// Read access to orders, events, and cancellations.
    pub const READ: &str = "commerce.orders.read";
    /// Write access: cancel, close, or otherwise mutate order state.
    pub const MANAGE: &str = "commerce.orders.manage";
}

#[derive(Clone)]
struct BackendOrderAdminState {
    orders: BackendManagementOrderStore,
    payments: BackendManagementPaymentStore,
    refunds: Arc<dyn BackendAdminRefundPort>,
    inventory: Arc<dyn PhysicalInventoryReservationPort>,
    /// Promotion-owned discount reservations. A terminal cancel/close must
    /// release the order's reservation, not only the expiration sweeper.
    promotion: Arc<dyn PromotionDiscountPort>,
}

type BackendAdminRefundFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CommerceServiceError>> + Send + 'a>>;

/// Backend admin refund-request boundary.
///
/// Kept behind a port so the route/handler layer can be exercised with a fake
/// store in unit tests. The production adapter owns the owner lookup on the
/// order store and the refund-request insert on the recharge store; the handler
/// owns request parsing, target/amount validation and command construction.
trait BackendAdminRefundPort: Send + Sync {
    fn resolve_owner_user_id<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> BackendAdminRefundFuture<'a, String>;

    fn create_admin_order_refund_request<'a>(
        &'a self,
        command: CreateOrderRefundRequestCommand,
    ) -> BackendAdminRefundFuture<'a, AccountValueRequestView>;
}

#[derive(Clone)]
struct PostgresBackendAdminRefundPort {
    orders: BackendManagementOrderStore,
    recharge: PostgresCommerceRechargeStore,
}

impl BackendAdminRefundPort for PostgresBackendAdminRefundPort {
    fn resolve_owner_user_id<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> BackendAdminRefundFuture<'a, String> {
        let orders = self.orders.clone();
        Box::pin(async move {
            resolve_management_order_owner_user_id(&orders, tenant_id, organization_id, order_id)
                .await
        })
    }

    fn create_admin_order_refund_request<'a>(
        &'a self,
        command: CreateOrderRefundRequestCommand,
    ) -> BackendAdminRefundFuture<'a, AccountValueRequestView> {
        Box::pin(async move {
            self.recharge
                .create_admin_order_refund_request(command)
                .await
        })
    }
}

#[derive(Debug, Deserialize)]
struct OrderListParams {
    status: Option<String>,
    q: Option<String>,
    created_from: Option<String>,
    created_to: Option<String>,
    /// Commerce scene facet; `all`/`*` disables the filter.
    scene: Option<String>,
    /// Tag facet; accepts `tags=a,b` and repeated `tags=a&tags=b`.
    tags: Option<String>,
    /// `any` (default) or `all`.
    tag_match: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

/// Body for the tag/classification write endpoints.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderClassificationBody {
    /// Tags to add/remove, or the full replacement set. Accepts the raw
    /// operator input; canonicalization happens in the service layer.
    #[serde(default)]
    tags: Vec<String>,
    /// Replacement scene (`replace` only). Ignored by add/remove.
    scene: Option<String>,
    /// Operator note recorded beside the classification.
    remark: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OrderEventListParams {
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct CancellationListParams {
    status: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CancelOrderBody {
    reason: Option<String>,
    /// 取消类型，例如 `user_request`、`admin_operation`、`system_timeout`。
    /// 透传到 `CancelManagementOrderCommand::with_cancel_type` 用于审计与事件溯源。
    cancel_type: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CloseOrderBody {
    reason: Option<String>,
    /// 关闭类型，例如 `timeout`、`manual`、`risk_control`。
    /// 透传到 `CloseManagementOrderCommand::with_close_type` 用于审计与事件溯源。
    close_type: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderSummaryResponse {
    order_id: String,
    order_sn: String,
    status: String,
    status_name: String,
    subject: String,
    total_amount: String,
    currency_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    paid_amount: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discount_amount: Option<String>,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    quantity: i64,
    created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pay_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expire_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payment_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partner_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partner_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partner_level_no: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partner_status: Option<String>,
    /// Commerce scene the order was placed in.
    scene: String,
    /// Operator/attribution tags (canonical, possibly empty).
    tags: Vec<String>,
    /// Operator note recorded beside the classification.
    #[serde(skip_serializing_if = "Option::is_none")]
    remark: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderDetailResponse {
    #[serde(flatten)]
    summary: OrderSummaryResponse,
    #[serde(skip_serializing_if = "Option::is_none")]
    refund_status: Option<String>,
    items: Vec<OrderItemResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_trade_no: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transaction_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderItemResponse {
    id: String,
    product_name: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    quantity: i64,
    unit_price: String,
    total_amount: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderEventResponse {
    id: String,
    event_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    from_status: Option<String>,
    to_status: String,
    actor_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderCancellationResponse {
    id: String,
    order_id: String,
    status: String,
    reason_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason_message: Option<String>,
    created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderClassificationResponse {
    order_id: String,
    scene: String,
    tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remark: Option<String>,
    updated_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderSceneFacetResponse {
    scene: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderTagFacetResponse {
    tag: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderFacetResponse {
    scenes: Vec<OrderSceneFacetResponse>,
    tags: Vec<OrderTagFacetResponse>,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    total_orders: i64,
}

pub fn backend_order_admin_router_with_postgres_pool(
    pool: PgPool,
    inventory: Arc<dyn PhysicalInventoryReservationPort>,
) -> Router {
    backend_order_admin_router_with_postgres_pool_and_promotion(
        pool,
        inventory,
        Arc::new(NoopPromotionDiscountPort),
    )
}

pub fn backend_order_admin_router_with_postgres_pool_and_promotion(
    pool: PgPool,
    inventory: Arc<dyn PhysicalInventoryReservationPort>,
    promotion: Arc<dyn PromotionDiscountPort>,
) -> Router {
    let credentials = ProviderCredentialBundle::from_env();
    let registry = Arc::new(PaymentProviderRegistry::from_credentials(
        credentials.clone(),
    ));
    build_backend_order_admin_router(
        BackendManagementOrderStore::Postgres(Arc::new(PostgresCommerceOrderStore::new(
            pool.clone(),
        ))),
        BackendManagementPaymentStore::Postgres {
            pool: pool.clone(),
            registry,
            credentials,
        },
        PostgresCommerceRechargeStore::new(pool),
        inventory,
        promotion,
    )
}

fn build_backend_order_admin_router(
    orders: BackendManagementOrderStore,
    payments: BackendManagementPaymentStore,
    recharge: PostgresCommerceRechargeStore,
    inventory: Arc<dyn PhysicalInventoryReservationPort>,
    promotion: Arc<dyn PromotionDiscountPort>,
) -> Router {
    let refunds: Arc<dyn BackendAdminRefundPort> = Arc::new(PostgresBackendAdminRefundPort {
        orders: orders.clone(),
        recharge,
    });
    let state = BackendOrderAdminState {
        orders,
        payments,
        refunds,
        inventory,
        promotion,
    };
    Router::new()
        .route("/backend/v3/api/orders", get(list_orders))
        .route("/backend/v3/api/orders/facets", get(list_order_facets))
        .route(
            "/backend/v3/api/orders/cancellations",
            get(list_cancellations),
        )
        .route("/backend/v3/api/orders/{orderId}", get(retrieve_order))
        .route(
            "/backend/v3/api/orders/{orderId}/tags",
            post(add_order_tags),
        )
        .route(
            "/backend/v3/api/orders/{orderId}/classification",
            put(replace_order_classification),
        )
        .route(
            "/backend/v3/api/orders/{orderId}/cancel",
            post(cancel_order),
        )
        .route("/backend/v3/api/orders/{orderId}/close", post(close_order))
        .route(
            "/backend/v3/api/orders/{orderId}/refund_requests",
            post(create_refund_request),
        )
        .route(
            "/backend/v3/api/orders/{orderId}/events",
            get(list_order_events),
        )
        .with_state(state)
}

impl BackendManagementOrderStore {
    async fn list_management_orders(
        &self,
        query: OrderManagementListQuery,
    ) -> Result<OrderManagementListPage, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.list_management_orders(query).await,
        }
    }

    async fn retrieve_management_order(
        &self,
        query: OrderManagementDetailQuery,
    ) -> Result<Option<OrderOwnerDetail>, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.retrieve_management_order(query).await,
        }
    }

    async fn list_management_order_events(
        &self,
        query: OrderManagementEventListQuery,
    ) -> Result<OrderManagementEventPage, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.list_management_order_events(query).await,
        }
    }

    async fn list_order_cancellations(
        &self,
        query: OrderCancellationListQuery,
    ) -> Result<OrderCancellationPage, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.list_order_cancellations(query).await,
        }
    }

    async fn management_order_facets(
        &self,
        query: &OrderManagementListQuery,
    ) -> Result<OrderManagementFacetView, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.management_order_facets(query).await,
        }
    }

    async fn add_order_tags(
        &self,
        command: AddOrderTagsCommand,
    ) -> Result<OrderClassificationView, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.add_management_order_tags(command).await,
        }
    }

    async fn replace_order_classification(
        &self,
        command: ReplaceOrderClassificationCommand,
    ) -> Result<OrderClassificationView, CommerceServiceError> {
        match self {
            Self::Postgres(store) => store.replace_management_order_classification(command).await,
        }
    }
}

async fn list_orders(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    RawQuery(raw_query): RawQuery,
    Query(params): Query<OrderListParams>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let repeated_tags =
        sdkwork_order_service::collect_repeated_query_values(raw_query.as_deref(), "tags");
    let facets = match sdkwork_order_service::OrderListFacets::parse(
        params.scene.as_deref(),
        params.tags.as_deref(),
        &repeated_tags,
        params.tag_match.as_deref(),
    ) {
        Ok(facets) => facets,
        Err(error) => return validation(ctx, error.message()),
    };
    let query = match OrderManagementListQuery::with_created_range(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        params.status.as_deref(),
        params.q.as_deref(),
        params.created_from.as_deref(),
        params.created_to.as_deref(),
        params.page,
        params.page_size,
    ) {
        Ok(query) => query,
        Err(error) => return validation(ctx, error.message()),
    }
    .with_facets(facets.scene, facets.tags, facets.tag_match);

    match state.orders.list_management_orders(query.clone()).await {
        Ok(page) => {
            let page_params = offset_list_page_params_from_query(query.page, query.page_size);
            success_items(
                ctx,
                page.items.into_iter().map(map_order_summary).collect(),
                page.total,
                page_params,
            )
        }
        Err(error) => map_service_error(ctx, error),
    }
}

/// Returns the scene/tag facet buckets for the current list scope.
///
/// This is what makes the filter bar honest: it shows how many orders sit in
/// each bucket *before* the tag/scene narrowing, so an operator never clicks a
/// filter that yields nothing when they could see the count upfront.
async fn list_order_facets(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    RawQuery(query_string): RawQuery,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    // The facet scope honours status/q/created_* but ignores tags/scene, so the
    // same query string as the list request can be forwarded and only the
    // narrowing facets are dropped.
    let params = match parse_facet_scope_params(query_string.as_deref()) {
        Ok(params) => params,
        Err(message) => return validation(ctx, message),
    };
    let query = match OrderManagementListQuery::with_created_range(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        params.status.as_deref(),
        params.q.as_deref(),
        params.created_from.as_deref(),
        params.created_to.as_deref(),
        Some(1),
        Some(1),
    ) {
        Ok(query) => query,
        Err(error) => return validation(ctx, error.message()),
    };

    match state.orders.management_order_facets(&query).await {
        Ok(facets) => success_item(ctx, map_order_facets(facets)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn retrieve_order(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(order_id): Path<String>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let query = match OrderManagementDetailQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
    ) {
        Ok(query) => query,
        Err(error) => return validation(ctx, error.message()),
    };

    match state.orders.retrieve_management_order(query).await {
        Ok(Some(detail)) => success_item(ctx, map_order_detail(detail)),
        Ok(None) => api_not_found(ctx, "order not found"),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn cancel_order(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    headers: HeaderMap,
    Path(order_id): Path<String>,
    body: Option<Json<CancelOrderBody>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let body = body.map(|Json(value)| value).unwrap_or(CancelOrderBody {
        reason: None,
        cancel_type: None,
    });
    let _write_headers =
        match resolve_required_backend_write_command_headers(ctx, &headers, |idempotency_key| {
            format!("admin-cancel-{order_id}-{idempotency_key}")
        }) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let command = match CancelManagementOrderCommand::with_cancel_type(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
        body.reason.as_deref(),
        body.cancel_type.as_deref(),
    ) {
        Ok(command) => command,
        Err(error) => return validation(ctx, error.message()),
    };

    match cancel_management_order_with_payments(
        &state.orders,
        &state.payments,
        state.inventory.as_ref(),
        state.promotion.as_ref(),
        command,
    )
    .await
    {
        Ok(()) => success_command(ctx, Some(order_id), Some("cancelled".to_owned())),
        Err(error) if error.code() == "conflict" => api_conflict(ctx, error.message()),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn close_order(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    headers: HeaderMap,
    Path(order_id): Path<String>,
    body: Option<Json<CloseOrderBody>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let body = body.map(|Json(value)| value).unwrap_or(CloseOrderBody {
        reason: None,
        close_type: None,
    });
    let _write_headers =
        match resolve_required_backend_write_command_headers(ctx, &headers, |idempotency_key| {
            format!("admin-close-{order_id}-{idempotency_key}")
        }) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let command = match CloseManagementOrderCommand::with_close_type(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
        body.reason.as_deref(),
        body.close_type.as_deref(),
    ) {
        Ok(command) => command,
        Err(error) => return validation(ctx, error.message()),
    };

    match close_management_order_with_payments(
        &state.orders,
        &state.payments,
        state.inventory.as_ref(),
        state.promotion.as_ref(),
        command,
    )
    .await
    {
        Ok(()) => success_command(ctx, Some(order_id), Some("closed".to_owned())),
        Err(error) if error.code() == "conflict" => api_conflict(ctx, error.message()),
        Err(error) => map_service_error(ctx, error),
    }
}

/// Resolves the admin refund target, which is required because it selects the
/// order's reversal path.
///
/// `token_bank` covers Token Bank orders, `points`/`cash` their orders, and
/// `subscription` membership or coupon-granted subscription orders. There is no
/// default: guessing `token_bank` is what made subscription refunds impossible.
fn required_admin_refund_target(value: Option<&str>) -> Result<AccountValueAssetCode, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Err("targetAsset is required".to_string());
    };
    AccountValueAssetCode::parse(value).map_err(|error| error.message().to_string())
}

fn validate_admin_refund_amount_for_target(
    value: &str,
    target_asset: AccountValueAssetCode,
) -> Result<CommerceMoney, String> {
    // A subscription refund may be exactly 0 when the original order captured no
    // money (a coupon-granted subscription); the repository still requires the
    // amount to equal the captured amount exactly. Every other target keeps the
    // positive-amount rule.
    validate_admin_refund_amount_with_zero(
        value,
        "refund amount",
        target_asset == AccountValueAssetCode::Subscription,
    )
}

fn validate_admin_refund_amount_with_zero(
    value: &str,
    field_name: &str,
    allow_zero: bool,
) -> Result<CommerceMoney, String> {
    let cents =
        admin_money_cents(value).map_err(|_| format!("{field_name} must be a decimal amount"))?;
    if cents < 0 || (!allow_zero && cents == 0) {
        return Err(format!("{field_name} must be greater than zero"));
    }
    CommerceMoney::new(&cents.to_string()).map_err(str::to_string)
}

fn validate_admin_currency_code(value: Option<&str>) -> Result<String, String> {
    let currency_code = value.unwrap_or_default().trim().to_ascii_uppercase();
    if currency_code.len() != 3
        || !currency_code
            .chars()
            .all(|character| character.is_ascii_uppercase())
    {
        return Err("currency code must be a 3-letter uppercase code".to_string());
    }
    Ok(currency_code)
}

fn admin_money_cents(amount: &str) -> Result<i64, ()> {
    let value = amount.trim();
    if value.starts_with('-') {
        return Err(());
    }
    let mut parts = value.split('.');
    let whole = parts
        .next()
        .unwrap_or_default()
        .parse::<i64>()
        .map_err(|_| ())?;
    let fraction = parts.next().unwrap_or_default();
    if parts.next().is_some() || fraction.len() > 2 {
        return Err(());
    }
    let mut padded = fraction.to_string();
    while padded.len() < 2 {
        padded.push('0');
    }
    let cents = if padded.is_empty() {
        0
    } else {
        padded.parse::<i64>().map_err(|_| ())?
    };
    whole
        .checked_mul(100)
        .and_then(|amount| amount.checked_add(cents))
        .ok_or(())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminCreateRefundRequestBody {
    amount: String,
    currency_code: Option<String>,
    target_asset: Option<String>,
    reason_code: Option<String>,
    reason_message: Option<String>,
}

/// Creates a refund request for a paid order from the admin surface.
///
/// The refund request id is derived from the idempotency key, so replaying
/// the same key returns the same request. The repository layer validates the
/// paid state and the cumulative refund ceiling before inserting.
async fn create_refund_request(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    headers: HeaderMap,
    Path(order_id): Path<String>,
    Json(body): Json<AdminCreateRefundRequestBody>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let write_headers =
        match resolve_required_backend_write_command_headers(ctx, &headers, |idempotency_key| {
            format!("admin-refund-{order_id}-{idempotency_key}")
        }) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let target_asset = match required_admin_refund_target(body.target_asset.as_deref()) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let amount = match validate_admin_refund_amount_for_target(&body.amount, target_asset) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let currency_code =
        match validate_admin_currency_code(Some(body.currency_code.as_deref().unwrap_or("CNY"))) {
            Ok(value) => value,
            Err(message) => return validation(ctx, message),
        };
    let owner_user_id = match state
        .refunds
        .resolve_owner_user_id(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &order_id,
        )
        .await
    {
        Ok(owner) => owner,
        Err(error) => return map_service_error(ctx, error),
    };
    // The refund request id is derived from the idempotency key so the same
    // admin action always resolves to the same request (duplicate-safe).
    let refund_request_id = format!(
        "refund-{}-{}-{}",
        subject.tenant_id, owner_user_id, write_headers.idempotency_key
    );
    let mut command = match CreateOrderRefundRequestCommand::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &owner_user_id,
        &refund_request_id,
        &order_id,
        target_asset,
        amount,
        &currency_code,
        &write_headers.idempotency_key,
    ) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    command.request_no = write_headers.request_no;
    command.reason_code = body.reason_code;
    command.reason_detail = body.reason_message;
    match state
        .refunds
        .create_admin_order_refund_request(command)
        .await
    {
        Ok(view) => success_created_item(ctx, map_account_value_request(view)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_order_events(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(order_id): Path<String>,
    Query(params): Query<OrderEventListParams>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let query = match OrderManagementEventListQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
        params.page,
        params.page_size,
    ) {
        Ok(query) => query,
        Err(error) => return validation(ctx, error.message()),
    };

    match state
        .orders
        .list_management_order_events(query.clone())
        .await
    {
        Ok(page) => {
            let page_params = offset_list_page_params_from_query(query.page, query.page_size);
            success_items(
                ctx,
                page.items.into_iter().map(map_order_event).collect(),
                page.total,
                page_params,
            )
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_cancellations(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<CancellationListParams>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let query = match OrderCancellationListQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        params.status.as_deref(),
        params.page,
        params.page_size,
    ) {
        Ok(query) => query,
        Err(error) => return validation(ctx, error.message()),
    };

    match state.orders.list_order_cancellations(query.clone()).await {
        Ok(page) => {
            let page_params = offset_list_page_params_from_query(query.page, query.page_size);
            success_items(
                ctx,
                page.items.into_iter().map(map_order_cancellation).collect(),
                page.total,
                page_params,
            )
        }
        Err(error) => map_service_error(ctx, error),
    }
}

/// Parses the facet-scope subset of the order list query string.
///
/// Reuses the list handler's parameter shape so a client can forward the exact
/// same query string to `/orders/facets`; the narrowing facets (`tags`,
/// `scene`) and paging are deliberately ignored.
fn parse_facet_scope_params(raw_query: Option<&str>) -> Result<OrderListParams, String> {
    let mut params = OrderListParams {
        status: None,
        q: None,
        created_from: None,
        created_to: None,
        scene: None,
        tags: None,
        tag_match: None,
        page: None,
        page_size: None,
    };
    for pair in raw_query.unwrap_or_default().split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode_query_value(value);
        match name {
            "status" => params.status = non_empty(value),
            "q" => params.q = non_empty(value),
            "created_from" => params.created_from = non_empty(value),
            "created_to" => params.created_to = non_empty(value),
            _ => {}
        }
    }
    Ok(params)
}

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn percent_decode_query_value(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let decode = |byte: u8| match byte {
                    b'0'..=b'9' => Some(byte - b'0'),
                    b'a'..=b'f' => Some(byte - b'a' + 10),
                    b'A'..=b'F' => Some(byte - b'A' + 10),
                    _ => None,
                };
                match (decode(bytes[index + 1]), decode(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high << 4 | low);
                        index += 3;
                    }
                    _ => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_classification_tags(raw: &[String]) -> Result<Vec<OrderTag>, CommerceServiceError> {
    // Operators paste lists as `a,b` or `a b`; split on the common separators
    // before canonicalizing so the API accepts what the UI shows.
    let flattened: Vec<String> = raw
        .iter()
        .flat_map(|value| {
            value
                .split([',', '|'])
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    let set = OrderTagSet::parse_many(flattened, "tags", ORDER_TAG_MAX_COUNT)?;
    Ok(set.as_slice().to_vec())
}

async fn add_order_tags(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    headers: HeaderMap,
    Path(order_id): Path<String>,
    Json(body): Json<OrderClassificationBody>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let _write_headers =
        match resolve_required_backend_write_command_headers(ctx, &headers, |idempotency_key| {
            format!("admin-order-tags-add-{order_id}-{idempotency_key}")
        }) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let tags = match parse_classification_tags(&body.tags) {
        Ok(tags) => tags,
        Err(error) => return validation(ctx, error.message()),
    };
    let command = match AddOrderTagsCommand::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
        tags,
        body.remark.as_deref(),
    ) {
        Ok(command) => command,
        Err(error) => return validation(ctx, error.message()),
    };
    match state.orders.add_order_tags(command).await {
        Ok(view) => success_item(ctx, map_order_classification(view)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn replace_order_classification(
    State(state): State<BackendOrderAdminState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    headers: HeaderMap,
    Path(order_id): Path<String>,
    Json(body): Json<OrderClassificationBody>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let _write_headers =
        match resolve_required_backend_write_command_headers(ctx, &headers, |idempotency_key| {
            format!("admin-order-classification-{order_id}-{idempotency_key}")
        }) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let tags = match parse_classification_tags(&body.tags) {
        Ok(tags) => tags,
        Err(error) => return validation(ctx, error.message()),
    };
    let scene = match parse_optional_scene(body.scene.as_deref()) {
        Ok(scene) => scene,
        Err(error) => return validation(ctx, error.message()),
    };
    let command = match ReplaceOrderClassificationCommand::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
        tags,
        scene,
        body.remark.as_deref(),
    ) {
        Ok(command) => command,
        Err(error) => return validation(ctx, error.message()),
    };
    match state.orders.replace_order_classification(command).await {
        Ok(view) => success_item(ctx, map_order_classification(view)),
        Err(error) => map_service_error(ctx, error),
    }
}

fn map_order_classification(value: OrderClassificationView) -> OrderClassificationResponse {
    OrderClassificationResponse {
        order_id: value.order_id,
        scene: value.scene.as_str().to_owned(),
        tags: value.tags,
        remark: value.remark,
        updated_at: value.updated_at,
    }
}

fn map_order_facets(value: OrderManagementFacetView) -> OrderFacetResponse {
    OrderFacetResponse {
        scenes: value
            .scenes
            .into_iter()
            .map(|bucket| OrderSceneFacetResponse {
                scene: bucket.scene.as_str().to_owned(),
                count: bucket.count,
            })
            .collect(),
        tags: value
            .tags
            .into_iter()
            .map(|bucket| OrderTagFacetResponse {
                tag: bucket.tag,
                count: bucket.count,
            })
            .collect(),
        total_orders: value.total_orders,
    }
}

fn map_order_summary(value: OrderOwnerSummary) -> OrderSummaryResponse {
    OrderSummaryResponse {
        order_id: value.order_id,
        order_sn: value.order_sn,
        status: value.status.clone(),
        status_name: format_order_status_name(&value.status),
        subject: value.subject,
        total_amount: value.total_amount.as_str().to_owned(),
        currency_code: value.currency_code,
        paid_amount: value.paid_amount.map(|amount| amount.as_str().to_owned()),
        discount_amount: value
            .discount_amount
            .map(|amount| amount.as_str().to_owned()),
        quantity: value.quantity,
        created_at: value.created_at,
        pay_time: value.pay_time,
        expire_time: value.expire_time,
        payment_method: value.payment_method,
        partner_id: value
            .partner
            .as_ref()
            .map(|partner| partner.partner_id.clone()),
        partner_name: value.partner.as_ref().map(|partner| partner.name.clone()),
        partner_level_no: value
            .partner
            .as_ref()
            .map(|partner| partner.level_no.clone()),
        partner_status: value.partner.as_ref().map(|partner| partner.status.clone()),
        scene: value.scene.as_str().to_owned(),
        tags: value.tags,
        remark: value.remark,
    }
}

fn map_order_detail(value: OrderOwnerDetail) -> OrderDetailResponse {
    OrderDetailResponse {
        summary: map_order_summary(value.summary),
        refund_status: value.refund_status,
        items: value
            .items
            .into_iter()
            .map(|item| OrderItemResponse {
                id: item.id,
                product_name: item.product_name,
                quantity: item.quantity,
                unit_price: item.unit_price.as_str().to_owned(),
                total_amount: item.total_amount.as_str().to_owned(),
            })
            .collect(),
        out_trade_no: value.out_trade_no,
        transaction_id: value.transaction_id,
    }
}

fn map_order_event(value: OrderManagementEventView) -> OrderEventResponse {
    OrderEventResponse {
        id: value.id,
        event_type: value.event_type,
        from_status: value.from_status,
        to_status: value.to_status,
        actor_type: value.actor_type,
        actor_id: value.actor_id,
        message: value.message,
        created_at: value.created_at,
    }
}

fn map_order_cancellation(value: OrderCancellationView) -> OrderCancellationResponse {
    OrderCancellationResponse {
        id: value.id,
        order_id: value.order_id,
        status: value.status,
        reason_code: value.reason_code,
        reason_message: value.reason_message,
        created_at: value.created_at,
    }
}

fn format_order_status_name(status: &str) -> String {
    match status.trim().to_ascii_lowercase().as_str() {
        "pending_payment" | "unpaid" | "wait_pay" => "Pending payment".to_owned(),
        "paid" => "Paid".to_owned(),
        "completed" | "finished" => "Completed".to_owned(),
        "cancelled" | "canceled" | "closed" => "Cancelled".to_owned(),
        "expired" | "timeout" => "Expired".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod admin_refund_request_tests {
    use std::sync::Mutex;

    use axum::extract::{Extension, Path, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::Json;
    use sdkwork_iam_context_service::{AuthLevel, DeploymentMode, Environment, IamAppContext};
    use sdkwork_order_repository_sqlx::PostgresCommerceOrderStore;
    use sdkwork_order_service::{
        AccountValueOrderSubject, AccountValueRequestView, CreateOrderRefundRequestCommand,
        NoopPromotionDiscountPort, UnavailablePhysicalInventoryReservationPort,
    };
    use sdkwork_payment_providers::{PaymentProviderRegistry, ProviderCredentialBundle};
    use sdkwork_web_core::{
        ServerRequestId, WebApiSurface, WebAuthMode, WebOperationBinding, WebRequestContext,
        WebTransportFacts,
    };

    use super::{
        admin_money_cents, create_refund_request, required_admin_refund_target,
        validate_admin_currency_code, validate_admin_refund_amount_for_target,
        AdminCreateRefundRequestBody, BackendAdminRefundFuture, BackendAdminRefundPort,
        BackendManagementOrderStore, BackendManagementPaymentStore, BackendOrderAdminState,
    };

    #[test]
    fn refund_amount_must_be_positive() {
        let token_bank = sdkwork_order_service::AccountValueAssetCode::TokenBank;
        assert!(validate_admin_refund_amount_for_target("0.00", token_bank).is_err());
        assert!(validate_admin_refund_amount_for_target("-1.00", token_bank).is_err());
        assert!(validate_admin_refund_amount_for_target("abc", token_bank).is_err());
        assert!(validate_admin_refund_amount_for_target("1.234", token_bank).is_err());
        assert!(validate_admin_refund_amount_for_target("50.00", token_bank).is_ok());
        assert!(validate_admin_refund_amount_for_target("100", token_bank).is_ok());
    }

    #[test]
    fn refund_amount_converts_to_smallest_units() {
        assert_eq!(admin_money_cents("50.00").unwrap(), 5_000);
        assert_eq!(admin_money_cents("1.5").unwrap(), 150);
        assert_eq!(admin_money_cents("100").unwrap(), 10_000);
        assert!(admin_money_cents("1.2.3").is_err());
        assert!(admin_money_cents("1.234").is_err());
    }

    #[test]
    fn currency_code_must_be_three_uppercase_letters() {
        assert!(validate_admin_currency_code(None).is_err());
        assert_eq!(validate_admin_currency_code(Some("usd")).unwrap(), "USD");
        assert!(validate_admin_currency_code(Some("US")).is_err());
        assert!(validate_admin_currency_code(Some("US1")).is_err());
    }

    #[test]
    fn refund_target_is_required_and_only_accepts_domain_assets() {
        assert_eq!(
            required_admin_refund_target(Some("token_bank")).expect("token bank"),
            sdkwork_order_service::AccountValueAssetCode::TokenBank
        );
        assert_eq!(
            required_admin_refund_target(Some(" points ")).expect("points"),
            sdkwork_order_service::AccountValueAssetCode::Points
        );
        assert_eq!(
            required_admin_refund_target(Some("cash")).expect("cash"),
            sdkwork_order_service::AccountValueAssetCode::Cash
        );
        assert_eq!(
            required_admin_refund_target(Some("subscription")).expect("subscription"),
            sdkwork_order_service::AccountValueAssetCode::Subscription
        );
        assert_eq!(
            required_admin_refund_target(None).expect_err("missing target"),
            "targetAsset is required"
        );
        assert_eq!(
            required_admin_refund_target(Some("  ")).expect_err("blank target"),
            "targetAsset is required"
        );
        assert!(
            required_admin_refund_target(Some("gift_card")).is_err(),
            "unsupported targets must be rejected"
        );
    }

    #[test]
    fn subscription_refund_may_be_zero_while_other_targets_stay_positive() {
        let subscription = sdkwork_order_service::AccountValueAssetCode::Subscription;
        assert_eq!(
            validate_admin_refund_amount_for_target("0", subscription)
                .expect("coupon-granted subscription refund")
                .as_str(),
            "0"
        );
        assert!(validate_admin_refund_amount_for_target(
            "0",
            sdkwork_order_service::AccountValueAssetCode::TokenBank
        )
        .is_err());
        assert!(validate_admin_refund_amount_for_target("-0.50", subscription).is_err());
    }

    #[derive(Default)]
    struct FakeAdminRefundPort {
        commands: Mutex<Vec<CreateOrderRefundRequestCommand>>,
    }

    impl FakeAdminRefundPort {
        fn commands(&self) -> Vec<CreateOrderRefundRequestCommand> {
            self.commands.lock().expect("commands lock").clone()
        }
    }

    impl BackendAdminRefundPort for FakeAdminRefundPort {
        fn resolve_owner_user_id<'a>(
            &'a self,
            _tenant_id: &'a str,
            _organization_id: Option<&'a str>,
            _order_id: &'a str,
        ) -> BackendAdminRefundFuture<'a, String> {
            Box::pin(async move { Ok("user-1".to_owned()) })
        }

        fn create_admin_order_refund_request<'a>(
            &'a self,
            command: CreateOrderRefundRequestCommand,
        ) -> BackendAdminRefundFuture<'a, AccountValueRequestView> {
            self.commands
                .lock()
                .expect("commands lock")
                .push(command.clone());
            let view = AccountValueRequestView::new(
                &command.refund_request_id,
                &command.request_no,
                Some(&command.original_order_id),
                &command.owner_user_id,
                AccountValueOrderSubject::RefundRequest,
                command.target_asset,
                command.amount,
                &command.currency_code,
                "requested",
                None,
                "2026-01-01T00:00:00.000Z",
                "2026-01-01T00:00:00.000Z",
            )
            .expect("refund request view");
            Box::pin(async move { Ok(view) })
        }
    }

    fn backend_operator_context() -> IamAppContext {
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
            vec!["commerce.orders.manage".to_owned()],
        )
    }

    fn backend_web_context() -> WebRequestContext {
        WebRequestContext {
            request_id: ServerRequestId("request-admin-refund-1".to_owned()),
            api_surface: WebApiSurface::BackendApi,
            auth_mode: WebAuthMode::DualToken,
            transport: WebTransportFacts {
                path: "/backend/v3/api/orders/order-sub-1/refund_requests".to_owned(),
                method: "POST".to_owned(),
                auth_token_present: true,
                access_token_present: true,
                api_key_present: false,
                ingress_token_present: false,
                oauth_bearer_present: false,
                agent_token_present: false,
            },
            principal: None,
            locale: None,
            client_kind: None,
            operation: Some(WebOperationBinding {
                operation_id: "orders.admin.refundRequests.create".to_owned(),
                route_template: "/backend/v3/api/orders/{orderId}/refund_requests".to_owned(),
                rate_limit_tier: None,
                idempotent: true,
            }),
            trace_id: Some("trace-admin-refund-1".to_owned()),
            idempotency_key: None,
        }
    }

    fn test_state(refunds: std::sync::Arc<FakeAdminRefundPort>) -> BackendOrderAdminState {
        let pool = sqlx::PgPool::connect_lazy("postgresql://postgres@127.0.0.1:1/postgres")
            .expect("lazy pool");
        let credentials = ProviderCredentialBundle::from_env();
        let registry = std::sync::Arc::new(PaymentProviderRegistry::from_credentials(
            credentials.clone(),
        ));
        BackendOrderAdminState {
            orders: BackendManagementOrderStore::Postgres(std::sync::Arc::new(
                PostgresCommerceOrderStore::new(pool.clone()),
            )),
            payments: BackendManagementPaymentStore::Postgres {
                pool,
                registry,
                credentials,
            },
            refunds,
            inventory: std::sync::Arc::new(UnavailablePhysicalInventoryReservationPort),
            promotion: std::sync::Arc::new(NoopPromotionDiscountPort),
        }
    }

    async fn call_create_refund(
        state: BackendOrderAdminState,
        body: AdminCreateRefundRequestBody,
    ) -> axum::response::Response {
        let mut headers = HeaderMap::new();
        headers.insert(
            "Idempotency-Key",
            HeaderValue::from_static("admin-refund-1"),
        );
        headers.insert(
            "Sdkwork-Request-No",
            HeaderValue::from_static("ADMIN-REFUND-1"),
        );
        create_refund_request(
            State(state),
            Extension(backend_operator_context()),
            Extension(backend_web_context()),
            headers,
            Path("order-sub-1".to_owned()),
            Json(body),
        )
        .await
    }

    fn refund_body(target_asset: &str, amount: &str) -> AdminCreateRefundRequestBody {
        AdminCreateRefundRequestBody {
            amount: amount.to_owned(),
            currency_code: Some("CNY".to_owned()),
            target_asset: Some(target_asset.to_owned()),
            reason_code: Some("member_request".to_owned()),
            reason_message: None,
        }
    }

    #[tokio::test]
    async fn admin_route_creates_a_subscription_target_refund() {
        let refunds = std::sync::Arc::new(FakeAdminRefundPort::default());
        let response = call_create_refund(
            test_state(refunds.clone()),
            refund_body("subscription", "0"),
        )
        .await;

        assert_eq!(response.status(), StatusCode::CREATED);
        let commands = refunds.commands();
        assert_eq!(commands.len(), 1);
        let command = &commands[0];
        assert_eq!(
            command.target_asset,
            sdkwork_order_service::AccountValueAssetCode::Subscription,
            "the admin route must pass the requested target through, not default it"
        );
        assert_eq!(command.amount.as_str(), "0");
        assert_eq!(command.currency_code, "CNY");
        assert_eq!(command.original_order_id, "order-sub-1");
        assert_eq!(command.owner_user_id, "user-1");
        assert_eq!(command.request_no, "ADMIN-REFUND-1");
        assert_eq!(command.idempotency_key, "admin-refund-1");
        assert_eq!(
            command.refund_request_id,
            "refund-100001-user-1-admin-refund-1"
        );
    }

    #[tokio::test]
    async fn admin_route_rejects_an_unsupported_or_missing_target() {
        let refunds = std::sync::Arc::new(FakeAdminRefundPort::default());
        let unsupported =
            call_create_refund(test_state(refunds.clone()), refund_body("gift_card", "100")).await;
        assert_eq!(unsupported.status(), StatusCode::BAD_REQUEST);
        assert!(
            refunds.commands().is_empty(),
            "an unsupported target must never reach the refund store"
        );

        let mut missing = refund_body("subscription", "100");
        missing.target_asset = None;
        let response = call_create_refund(test_state(refunds.clone()), missing).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("problem body");
        let body: serde_json::Value = serde_json::from_slice(&body).expect("problem json");
        assert!(
            body["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("targetAsset is required")),
            "missing targetAsset must be reported as a validation error: {body}"
        );
        assert!(refunds.commands().is_empty());
    }
}

#[cfg(test)]
mod order_wire_serialization_tests {
    use super::{
        OrderFacetResponse, OrderItemResponse, OrderSceneFacetResponse, OrderSummaryResponse,
        OrderTagFacetResponse,
    };

    #[test]
    fn int64_order_fields_cross_the_wire_as_decimal_strings() {
        let summary = OrderSummaryResponse {
            order_id: "order-1".to_owned(),
            order_sn: "SO-1".to_owned(),
            status: "paid".to_owned(),
            status_name: "Paid".to_owned(),
            subject: "Points".to_owned(),
            total_amount: "9007199254740993".to_owned(),
            currency_code: "USD".to_owned(),
            paid_amount: None,
            discount_amount: None,
            quantity: 9_007_199_254_740_993,
            created_at: "2026-12-21T00:00:00Z".to_owned(),
            pay_time: None,
            expire_time: None,
            payment_method: None,
            partner_id: None,
            partner_name: None,
            partner_level_no: None,
            partner_status: None,
            scene: "recharge".to_owned(),
            tags: Vec::new(),
            remark: None,
        };
        let summary = serde_json::to_value(&summary).expect("order summary json");
        assert_eq!(summary["quantity"], "9007199254740993");

        let item = OrderItemResponse {
            id: "item-1".to_owned(),
            product_name: "Points".to_owned(),
            quantity: 2,
            unit_price: "1".to_owned(),
            total_amount: "2".to_owned(),
        };
        let item = serde_json::to_value(&item).expect("order item json");
        assert_eq!(item["quantity"], "2");

        let facets = OrderFacetResponse {
            scenes: vec![OrderSceneFacetResponse {
                scene: "recharge".to_owned(),
                count: 3,
            }],
            tags: vec![OrderTagFacetResponse {
                tag: "vip".to_owned(),
                count: 4,
            }],
            total_orders: 5,
        };
        let facets = serde_json::to_value(&facets).expect("order facet json");
        assert_eq!(facets["totalOrders"], "5");
        assert_eq!(facets["scenes"][0]["count"], "3");
        assert_eq!(facets["tags"][0]["count"], "4");
    }
}
