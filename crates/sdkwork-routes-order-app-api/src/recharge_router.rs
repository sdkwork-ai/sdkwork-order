use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use sdkwork_contract_service::{
    CommerceMoney, CommerceServiceError, PromotionCodeRedemptionFailure,
};
use std::collections::BTreeMap;

use sdkwork_iam_context_service::IamAppContext;
use sdkwork_order_repository_sqlx::{PostgresCommerceOrderStore, PostgresCommerceRechargeStore};
use sdkwork_order_service::{
    default_fulfill_account_value_order_command, redeem_coupon_and_fulfill_account_value_order,
    redeem_coupon_and_fulfill_order, AccountValueAssetCode, AccountValueCatalogListQuery,
    AccountValueFulfillmentStore, AccountValueLedgerPort, AccountValueOrderSubject,
    AccountValueRechargePricing, AccountValueRequestDetailQuery, AccountValueRequestListPage,
    AccountValueRequestListQuery, AccountValueRequestView, CancelOwnerOrderCommand,
    CheckoutStatusQuery, CheckoutStatusSnapshot, CouponFulfillmentError, CouponRedemptionBenefit,
    CouponRedemptionPort, CouponRedemptionRequest, CreateAccountRechargeOrderCommand,
    CreateAccountRechargeOrderOutcome, CreateCashWithdrawalRequestCommand,
    CreateCouponRechargeOrderCommand, CreateOrderRefundRequestCommand,
    CreatePointsRechargeOrderCommand, CreatePointsRechargeOrderOutcome,
    FulfillAccountValueOrderCommand, MembershipPurchaseFulfillmentPort, NoopAccountValueLedgerPort,
    NoopCouponRedemptionPort, NoopMembershipPurchaseFulfillmentPort, OrderOwnerListQuery,
    PayOwnerOrderCommand, PayOwnerOrderCommandInput, PayOwnerOrderOutcome, RechargeGrantPreview,
    RechargePackageItem, RechargePackageListPage, RechargePackageListQuery, RechargeSettingsQuery,
    RechargeSettingsSnapshot, TokenBankPlanItem, TokenBankPlanListPage, TokenBankPlanPeriod,
};
use sdkwork_payment_providers::{PaymentProviderRegistry, ProviderCredentialBundle};
use sdkwork_utils_rust::{add_minutes, format_datetime, now};
use sdkwork_web_core::WebRequestContext;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::api_response::{
    map_service_error, not_found, offset_list_page_params_from_query,
    parse_offset_list_params_validated, problem_with_presentation, resolve_trace_id,
    success_command, success_created_item, success_item, success_items, unauthorized, validation,
};
use crate::command_headers::required_app_write_command_headers;
use crate::order_router::{CommerceOrderStore, OwnerOrderPaymentStore};
use crate::owner_order_cancel::{cancel_owner_order_with_payments, compensate_failed_recharge_pay};
use crate::owner_order_payment_enrich::enriched_postgres_owner_order_payments;
use crate::subject::{
    app_runtime_subject_from_contexts, app_runtime_subject_from_contexts_or_default,
    AppRuntimeSubject,
};

const MAX_CHECKOUT_ORDER_NO_LEN: usize = 128;
const MAX_RECHARGE_CENTS: i64 = 1_000_000;
const PLATFORM_ORGANIZATION_SCOPE_SENTINEL: &str = "0";
const DEFAULT_PAYMENT_PRODUCT: &str = "mobile_cashier_h5";
/// Mirrors the `LEFT($1, 512)` bound in the store failure-evidence statement.
const MAX_FULFILLMENT_FAILURE_REASON_CHARS: usize = 512;
const DEFAULT_FULFILLMENT_FAILURE_REASON: &str = "coupon redemption fulfillment failed";
/// Payment countdown in minutes, backed by the shared expiry window
/// (`SDKWORK_ORDER_PAYMENT_EXPIRE_SECONDS`, default 30 minutes).
fn payment_expire_minutes() -> i64 {
    sdkwork_order_service::payment_expire_seconds() / 60
}

/// 允许的支付方式白名单。新增支付方式时只需扩展此处。
const ALLOWED_PAYMENT_METHODS: &[&str] = &["wechat_pay", "alipay", "balance"];

pub type CommerceRechargeCheckoutFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CommerceServiceError>> + Send + 'a>>;

pub trait CommerceRechargeCheckoutStore: Send + Sync {
    fn list_recharge_packages<'a>(
        &'a self,
        query: RechargePackageListQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, RechargePackageListPage>;

    fn load_recharge_settings<'a>(
        &'a self,
        query: RechargeSettingsQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, RechargeSettingsSnapshot>;

    fn create_points_recharge_order<'a>(
        &'a self,
        command: CreatePointsRechargeOrderCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, CreatePointsRechargeOrderOutcome>;

    fn retrieve_checkout_status<'a>(
        &'a self,
        query: CheckoutStatusQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<CheckoutStatusSnapshot>>;

    fn list_token_bank_plans<'a>(
        &'a self,
        query: AccountValueCatalogListQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, TokenBankPlanListPage>;

    fn create_account_recharge_order<'a>(
        &'a self,
        command: CreateAccountRechargeOrderCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, CreateAccountRechargeOrderOutcome>;

    /// Prices a Token Bank (or plan) recharge from server-side catalogs.
    ///
    /// The client-supplied `grantAmount` is deliberately ignored for these
    /// subjects: trusting it would let a tampered client mint balance.
    fn resolve_account_value_grant_amount<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        subject: &'a str,
        amount: &'a CommerceMoney,
        currency_code: &'a str,
        package_id: Option<&'a str>,
        plan_code: Option<&'a str>,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRechargePricing>;

    fn create_coupon_recharge_order<'a>(
        &'a self,
        command: CreateCouponRechargeOrderCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, CreateAccountRechargeOrderOutcome>;

    fn load_account_value_order_by_idempotency<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        owner_user_id: &'a str,
        idempotency_key: &'a str,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<CreateAccountRechargeOrderOutcome>>;

    fn list_order_refund_requests<'a>(
        &'a self,
        query: AccountValueRequestListQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestListPage>;

    fn create_order_refund_request<'a>(
        &'a self,
        command: CreateOrderRefundRequestCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestView>;

    fn retrieve_order_refund_request<'a>(
        &'a self,
        query: AccountValueRequestDetailQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<AccountValueRequestView>>;

    fn create_cash_withdrawal_request<'a>(
        &'a self,
        command: CreateCashWithdrawalRequestCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestView>;

    fn retrieve_cash_withdrawal_request<'a>(
        &'a self,
        query: AccountValueRequestDetailQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<AccountValueRequestView>>;
}

#[derive(Clone)]
struct AppRechargeCheckoutState {
    store: Arc<dyn CommerceRechargeCheckoutStore>,
    fulfillment_store: Arc<dyn AccountValueFulfillmentStore>,
    coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    membership_fulfillment_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    orders: Arc<dyn CommerceOrderStore>,
    payments: Arc<dyn OwnerOrderPaymentStore>,
}

/// Ports used by the coupon-redemption command.
///
/// Borrowed so the HTTP handler, the idempotent replay path, and the tests all
/// execute the same code instead of duplicating the fulfilment sequence.
struct CouponRedemptionPorts<'a> {
    store: &'a dyn CommerceRechargeCheckoutStore,
    fulfillment_store: &'a dyn AccountValueFulfillmentStore,
    coupon_redemption_port: &'a dyn CouponRedemptionPort,
    account_value_ledger_port: &'a dyn AccountValueLedgerPort,
    membership_fulfillment_port: &'a dyn MembershipPurchaseFulfillmentPort,
}

struct NoopAccountValueFulfillmentStore;

impl AccountValueFulfillmentStore for NoopAccountValueFulfillmentStore {
    fn load_account_value_fulfillment_context<'a>(
        &'a self,
        _command: &'a sdkwork_order_service::FulfillAccountValueOrderCommand,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
        'a,
        Option<sdkwork_order_service::AccountValueFulfillmentContext>,
    > {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value fulfillment store is not configured",
            ))
        })
    }

    fn reserve_account_value_fulfillment<'a>(
        &'a self,
        _command: &'a sdkwork_order_service::FulfillAccountValueOrderCommand,
        _context: &'a sdkwork_order_service::AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value fulfillment store is not configured",
            ))
        })
    }

    fn mark_account_value_credit_started<'a>(
        &'a self,
        _command: &'a sdkwork_order_service::FulfillAccountValueOrderCommand,
        _context: &'a sdkwork_order_service::AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value fulfillment store is not configured",
            ))
        })
    }

    fn claim_account_value_credit_compensation<'a>(
        &'a self,
        _command: &'a sdkwork_order_service::FulfillAccountValueOrderCommand,
        _context: &'a sdkwork_order_service::AccountValueFulfillmentContext,
        _recovery: Option<&'a sdkwork_order_service::AccountValueCreditRecovery>,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
        'a,
        sdkwork_order_service::AccountValueCreditCompensationClaim,
    > {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value fulfillment store is not configured",
            ))
        })
    }

    fn mark_account_value_credit_compensated<'a>(
        &'a self,
        _command: &'a sdkwork_order_service::FulfillAccountValueOrderCommand,
        _context: &'a sdkwork_order_service::AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
        'a,
        sdkwork_order_service::AccountValueFulfillmentContext,
    > {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value fulfillment store is not configured",
            ))
        })
    }

    fn mark_coupon_redemption_fulfillment_failed<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        _owner_user_id: &'a str,
        _order_id: &'a str,
        _reason: &'a str,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, bool> {
        Box::pin(async move { Ok(false) })
    }

    fn release_account_value_fulfillment_reservation<'a>(
        &'a self,
        _command: &'a sdkwork_order_service::FulfillAccountValueOrderCommand,
        _context: &'a sdkwork_order_service::AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
        Box::pin(async move { Ok(()) })
    }

    fn commit_account_value_fulfillment<'a>(
        &'a self,
        _command: sdkwork_order_service::FulfillAccountValueOrderCommand,
        _context: &'a sdkwork_order_service::AccountValueFulfillmentContext,
    ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
        'a,
        sdkwork_order_service::FulfillAccountValueOrderOutcome,
    > {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "account value fulfillment store is not configured",
            ))
        })
    }
}

#[derive(Debug, Deserialize)]
struct RechargeOrderListQueryParams {
    page: Option<i64>,
    page_size: Option<i64>,
    status: Option<String>,
    subject: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RechargePackageListQueryParams {
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct AccountValueRequestListQueryParams {
    page: Option<i64>,
    page_size: Option<i64>,
    status: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct RefundRequestCreateBody {
    original_order_id: Option<String>,
    target_asset: Option<String>,
    amount: Option<serde_json::Value>,
    currency_code: Option<String>,
    reason_code: Option<String>,
    reason_detail: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct WithdrawalRequestCreateBody {
    asset: Option<String>,
    amount: Option<serde_json::Value>,
    currency_code: Option<String>,
    payout_method: Option<String>,
    payout_account_ref: Option<String>,
    reason_code: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RechargeOrderSummaryResponse {
    order_id: String,
    order_no: String,
    status: String,
    subject: String,
    amount: String,
    points: i64,
    created_at: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SubmitRechargeRequest {
    subject: Option<String>,
    target_asset: Option<String>,
    amount: Option<serde_json::Value>,
    grant_amount: Option<serde_json::Value>,
    client_request_no: Option<String>,
    currency_code: Option<String>,
    package_id: Option<String>,
    plan_code: Option<String>,
    plan_period: Option<String>,
    coupon_code: Option<String>,
    city_code: Option<String>,
    payment_method: Option<String>,
    payment_product: Option<String>,
    payment_password: Option<String>,
    source: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CouponRedemptionCreateBody {
    city_code: Option<String>,
    coupon_code: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CouponRedemptionResponse {
    order_id: String,
    order_no: String,
    status: String,
    replayed: bool,
    benefit: serde_json::Value,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct RechargeCancelRequest {
    #[serde(rename = "cancelReason", alias = "cancel_reason")]
    cancel_reason: Option<String>,
    #[serde(rename = "cancelType", alias = "cancel_type")]
    cancel_type: Option<String>,
}

struct CreateRechargeCommandInput<'a> {
    subject: &'a AppRuntimeSubject,
    amount: CommerceMoney,
    currency_code: &'a str,
    method: &'a str,
    request_no: &'a str,
    idempotency_key: &'a str,
    package_id: Option<&'a str>,
    client_request_no: Option<&'a str>,
    source: Option<&'a str>,
}

struct CreateAccountRechargeCommandInput<'a> {
    subject: &'a AppRuntimeSubject,
    order_subject: AccountValueOrderSubject,
    target_asset: AccountValueAssetCode,
    amount: CommerceMoney,
    grant_amount: CommerceMoney,
    currency_code: &'a str,
    method: Option<&'a str>,
    request_no: &'a str,
    idempotency_key: &'a str,
    package_id: Option<&'a str>,
    plan_code: Option<&'a str>,
    plan_period: Option<TokenBankPlanPeriod>,
    coupon_code: Option<&'a str>,
    client_request_no: Option<&'a str>,
}

impl SubmitRechargeRequest {
    fn subject(&self) -> Option<&str> {
        self.subject.as_deref()
    }

    fn target_asset(&self) -> Option<&str> {
        self.target_asset.as_deref()
    }

    fn amount_value(&self) -> Option<&serde_json::Value> {
        self.amount.as_ref()
    }

    fn grant_amount_value(&self) -> Option<&serde_json::Value> {
        self.grant_amount.as_ref()
    }

    fn currency_code(&self) -> Option<&str> {
        self.currency_code.as_deref()
    }

    fn package_id(&self) -> Option<&str> {
        self.package_id.as_deref()
    }

    fn plan_code(&self) -> Option<&str> {
        self.plan_code.as_deref()
    }

    fn plan_period(&self) -> Option<&str> {
        self.plan_period.as_deref()
    }

    fn coupon_code(&self) -> Option<&str> {
        self.coupon_code.as_deref()
    }

    fn city_code(&self) -> Option<&str> {
        self.city_code.as_deref()
    }

    fn client_request_no(&self) -> Option<&str> {
        self.client_request_no.as_deref()
    }

    fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    fn payment_method(&self) -> Option<&str> {
        self.payment_method.as_deref()
    }

    fn payment_product(&self) -> Option<&str> {
        self.payment_product.as_deref()
    }

    fn payment_password(&self) -> Option<&str> {
        self.payment_password.as_deref()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RechargePackageResponse {
    id: String,
    price_amount: String,
    currency_code: String,
    bonus_points: i64,
    grant_amount: i64,
    points: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RechargeGrantPreviewResponse {
    grant_amount: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RechargeSettingsResponse {
    base_currency_code: String,
    base_points_per_cny: String,
    currency_to_cny_rates: BTreeMap<String, String>,
    preview_examples: BTreeMap<String, BTreeMap<String, RechargeGrantPreviewResponse>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SubmitRechargeResponse {
    success: bool,
    order_id: String,
    order_no: String,
    out_trade_no: String,
    subject: String,
    target_asset: String,
    amount: String,
    grant_amount: String,
    currency_code: String,
    points: i64,
    provider_code: String,
    payment_method: String,
    payment_product: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<String>,
    status: String,
    next_action: String,
    cashier_url: String,
    qr_code_payload: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_payment_payload: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckoutStatusResponse {
    order_no: String,
    out_trade_no: String,
    amount: String,
    currency_code: String,
    points: i64,
    provider_code: String,
    payment_method: String,
    payment_product: String,
    order_status: String,
    payment_status: String,
    recharge_status: String,
    status: String,
    created_at: String,
    expires_at: String,
    paid_at: String,
    next_action: String,
    cashier_url: String,
    qr_code_payload: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_payment_payload: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenBankPlanResponse {
    plan_code: String,
    display_name: String,
    plan_period: String,
    grant_amount: String,
    bonus_amount: String,
    price_amount: String,
    currency_code: String,
    renewal_policy: String,
    status: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountValueRequestResponse {
    account_value_request_id: String,
    request_no: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_order_id: Option<String>,
    owner_user_id: String,
    subject: String,
    target_asset: String,
    amount: String,
    currency_code: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_reference_id: Option<String>,
    created_at: String,
    updated_at: String,
}

impl CommerceRechargeCheckoutStore for PostgresCommerceRechargeStore {
    fn list_recharge_packages<'a>(
        &'a self,
        query: RechargePackageListQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, RechargePackageListPage> {
        Box::pin(async move { self.list_recharge_packages(query).await })
    }

    fn create_points_recharge_order<'a>(
        &'a self,
        command: CreatePointsRechargeOrderCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, CreatePointsRechargeOrderOutcome> {
        Box::pin(async move { self.create_points_recharge_order(command).await })
    }

    fn load_recharge_settings<'a>(
        &'a self,
        query: RechargeSettingsQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, RechargeSettingsSnapshot> {
        Box::pin(async move { self.load_recharge_settings(query).await })
    }

    fn retrieve_checkout_status<'a>(
        &'a self,
        query: CheckoutStatusQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<CheckoutStatusSnapshot>> {
        Box::pin(async move { self.load_checkout_status(query).await })
    }

    fn list_token_bank_plans<'a>(
        &'a self,
        query: AccountValueCatalogListQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, TokenBankPlanListPage> {
        Box::pin(async move { self.list_token_bank_plans(query).await })
    }

    fn create_account_recharge_order<'a>(
        &'a self,
        command: CreateAccountRechargeOrderCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, CreateAccountRechargeOrderOutcome> {
        Box::pin(async move { self.create_account_recharge_order(command).await })
    }

    fn resolve_account_value_grant_amount<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        subject: &'a str,
        amount: &'a CommerceMoney,
        currency_code: &'a str,
        package_id: Option<&'a str>,
        plan_code: Option<&'a str>,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRechargePricing> {
        Box::pin(async move {
            self.resolve_account_value_grant_amount(
                tenant_id,
                organization_id,
                subject,
                amount,
                currency_code,
                package_id,
                plan_code,
            )
            .await
        })
    }

    fn create_coupon_recharge_order<'a>(
        &'a self,
        command: CreateCouponRechargeOrderCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, CreateAccountRechargeOrderOutcome> {
        Box::pin(async move { self.create_coupon_recharge_order(command).await })
    }

    fn load_account_value_order_by_idempotency<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        owner_user_id: &'a str,
        idempotency_key: &'a str,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<CreateAccountRechargeOrderOutcome>> {
        Box::pin(async move {
            self.load_account_value_order_by_idempotency(
                tenant_id,
                organization_id,
                owner_user_id,
                idempotency_key,
            )
            .await
        })
    }

    fn list_order_refund_requests<'a>(
        &'a self,
        query: AccountValueRequestListQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestListPage> {
        Box::pin(async move { self.list_order_refund_requests(query).await })
    }

    fn create_order_refund_request<'a>(
        &'a self,
        command: CreateOrderRefundRequestCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestView> {
        Box::pin(async move { self.create_order_refund_request(command).await })
    }

    fn retrieve_order_refund_request<'a>(
        &'a self,
        query: AccountValueRequestDetailQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<AccountValueRequestView>> {
        Box::pin(async move { self.retrieve_order_refund_request(query).await })
    }

    fn create_cash_withdrawal_request<'a>(
        &'a self,
        command: CreateCashWithdrawalRequestCommand,
    ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestView> {
        Box::pin(async move { self.create_cash_withdrawal_request(command).await })
    }

    fn retrieve_cash_withdrawal_request<'a>(
        &'a self,
        query: AccountValueRequestDetailQuery,
    ) -> CommerceRechargeCheckoutFuture<'a, Option<AccountValueRequestView>> {
        Box::pin(async move { self.retrieve_cash_withdrawal_request(query).await })
    }
}

pub fn app_recharge_checkout_router_with_postgres_pool(
    pool: PgPool,
    registry: Arc<PaymentProviderRegistry>,
    credentials: ProviderCredentialBundle,
) -> Router {
    let pool_for_orders = pool.clone();
    let store = Arc::new(PostgresCommerceRechargeStore::new(pool));
    build_app_recharge_checkout_router_with_integrations(
        store.clone(),
        store,
        Arc::new(NoopCouponRedemptionPort),
        Arc::new(NoopAccountValueLedgerPort),
        Arc::new(NoopMembershipPurchaseFulfillmentPort),
        Arc::new(PostgresCommerceOrderStore::new(pool_for_orders.clone())),
        enriched_postgres_owner_order_payments(pool_for_orders, registry, credentials),
    )
}

pub fn build_app_recharge_checkout_router(
    store: Arc<dyn CommerceRechargeCheckoutStore>,
    orders: Arc<dyn CommerceOrderStore>,
    payments: Arc<dyn OwnerOrderPaymentStore>,
) -> Router {
    build_app_recharge_checkout_router_with_integrations(
        store,
        Arc::new(NoopAccountValueFulfillmentStore),
        Arc::new(NoopCouponRedemptionPort),
        Arc::new(NoopAccountValueLedgerPort),
        Arc::new(NoopMembershipPurchaseFulfillmentPort),
        orders,
        payments,
    )
}

pub fn build_app_recharge_checkout_router_with_integrations(
    store: Arc<dyn CommerceRechargeCheckoutStore>,
    fulfillment_store: Arc<dyn AccountValueFulfillmentStore>,
    coupon_redemption_port: Arc<dyn CouponRedemptionPort>,
    account_value_ledger_port: Arc<dyn AccountValueLedgerPort>,
    membership_fulfillment_port: Arc<dyn MembershipPurchaseFulfillmentPort>,
    orders: Arc<dyn CommerceOrderStore>,
    payments: Arc<dyn OwnerOrderPaymentStore>,
) -> Router {
    Router::new()
        .route(
            "/app/v3/api/recharges/packages",
            get(fetch_recharge_packages),
        )
        .route(
            "/app/v3/api/recharges/settings",
            get(fetch_recharge_settings),
        )
        .route("/app/v3/api/recharges/plans", get(list_token_bank_plans))
        .route(
            "/app/v3/api/recharges/orders",
            get(list_recharge_orders).post(submit_recharge),
        )
        .route(
            "/app/v3/api/recharges/orders/{orderId}",
            get(fetch_checkout_status),
        )
        .route(
            "/app/v3/api/recharges/orders/{orderId}/cancel",
            post(cancel_recharge_order),
        )
        .route(
            "/app/v3/api/orders/coupon_redemptions",
            post(create_coupon_redemption),
        )
        .route(
            "/app/v3/api/orders/refund_requests",
            get(list_refund_requests).post(create_refund_request),
        )
        .route(
            "/app/v3/api/orders/refund_requests/{refundRequestId}",
            get(retrieve_refund_request),
        )
        .route(
            "/app/v3/api/withdrawals/requests",
            post(create_withdrawal_request),
        )
        .route(
            "/app/v3/api/withdrawals/requests/{withdrawalRequestId}",
            get(retrieve_withdrawal_request),
        )
        .with_state(AppRechargeCheckoutState {
            store,
            fulfillment_store,
            coupon_redemption_port,
            account_value_ledger_port,
            membership_fulfillment_port,
            orders,
            payments,
        })
}

async fn list_token_bank_plans(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Query(params): Query<RechargePackageListQueryParams>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = app_runtime_subject_from_contexts_or_default(runtime_context, ctx);
    let page_params = match parse_offset_list_params_validated(ctx, params.page, params.page_size) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let query = match AccountValueCatalogListQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        Some(AccountValueAssetCode::TokenBank),
        Some("active"),
        Some(page_params.page),
        Some(page_params.page_size),
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.store.list_token_bank_plans(query).await {
        Ok(page) => success_items(
            ctx,
            page.items.into_iter().map(map_token_bank_plan).collect(),
            page.total,
            page_params,
        ),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_refund_requests(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Query(params): Query<AccountValueRequestListQueryParams>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = app_runtime_subject_from_contexts_or_default(runtime_context, ctx);
    let page_params = match parse_offset_list_params_validated(ctx, params.page, params.page_size) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let query = match AccountValueRequestListQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        Some(&subject.user_id),
        Some(AccountValueOrderSubject::RefundRequest),
        params.status.as_deref(),
        Some(page_params.page),
        Some(page_params.page_size),
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.store.list_order_refund_requests(query).await {
        Ok(page) => success_items(
            ctx,
            page.items
                .into_iter()
                .map(map_account_value_request)
                .collect(),
            page.total,
            page_params,
        ),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_refund_request(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    headers: HeaderMap,
    Json(body): Json<RefundRequestCreateBody>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let write_headers = match required_app_write_command_headers(ctx, &headers, |idempotency_key| {
        format!("refund-request-{}-{idempotency_key}", subject.user_id)
    }) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let target_asset = match body
        .target_asset
        .as_deref()
        .ok_or_else(|| "targetAsset is required".to_string())
        .and_then(|value| {
            AccountValueAssetCode::parse(value).map_err(|error| error.message().to_string())
        }) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    // A coupon-granted subscription captured no money; its refund withdraws the
    // entitlement and must equal the (zero) captured amount. Every other target
    // keeps the positive-amount rule, and the store still enforces the exact
    // captured amount for both membership and coupon-granted orders.
    let require_positive = target_asset != AccountValueAssetCode::Subscription;
    let amount =
        match validate_money_amount(body.amount.as_ref(), "refund amount", require_positive) {
            Ok(value) => value,
            Err(message) => return validation(ctx, message),
        };
    let currency_code = match validate_currency_code(body.currency_code.as_deref()) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let original_order_id =
        match required_text(body.original_order_id.as_deref(), "originalOrderId") {
            Ok(value) => value,
            Err(message) => return validation(ctx, message),
        };
    let refund_request_id = stable_storage_id(&[
        "refund",
        &subject.tenant_id,
        &subject.user_id,
        &write_headers.idempotency_key,
    ]);
    let mut command = match CreateOrderRefundRequestCommand::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        &refund_request_id,
        &original_order_id,
        target_asset,
        amount,
        &currency_code,
        &write_headers.idempotency_key,
    ) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    command.request_no = write_headers.request_no;
    command.reason_code = optional_string(body.reason_code.as_deref());
    command.reason_detail = optional_string(body.reason_detail.as_deref());
    match state.store.create_order_refund_request(command).await {
        Ok(view) => success_created_item(ctx, map_account_value_request(view)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn retrieve_refund_request(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Path(refund_request_id): Path<String>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let query = match AccountValueRequestDetailQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        Some(&subject.user_id),
        Some(AccountValueOrderSubject::RefundRequest),
        &refund_request_id,
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.store.retrieve_order_refund_request(query).await {
        Ok(Some(view)) => success_item(ctx, map_account_value_request(view)),
        Ok(None) => not_found(ctx, "refund request was not found"),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_withdrawal_request(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    headers: HeaderMap,
    Json(body): Json<WithdrawalRequestCreateBody>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let write_headers = match required_app_write_command_headers(ctx, &headers, |idempotency_key| {
        format!("withdrawal-request-{}-{idempotency_key}", subject.user_id)
    }) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let asset = match body
        .asset
        .as_deref()
        .unwrap_or(AccountValueAssetCode::Cash.as_str())
        .parse::<String>()
        .map_err(|_| "asset is invalid".to_string())
        .and_then(|value| {
            AccountValueAssetCode::parse(&value).map_err(|error| error.message().to_string())
        }) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let amount = match validate_positive_money_amount(body.amount.as_ref(), "withdrawal amount") {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let currency_code = match validate_currency_code(body.currency_code.as_deref()) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let withdrawal_request_id = stable_storage_id(&[
        "withdrawal",
        &subject.tenant_id,
        &subject.user_id,
        &write_headers.idempotency_key,
    ]);
    let mut command = match CreateCashWithdrawalRequestCommand::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        &withdrawal_request_id,
        asset,
        amount,
        &currency_code,
        &write_headers.idempotency_key,
    ) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    command.request_no = write_headers.request_no;
    command.payout_method = optional_string(body.payout_method.as_deref());
    command.payout_account_ref = optional_string(body.payout_account_ref.as_deref());
    command.reason_code = optional_string(body.reason_code.as_deref());
    match state.store.create_cash_withdrawal_request(command).await {
        Ok(view) => success_created_item(ctx, map_account_value_request(view)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn retrieve_withdrawal_request(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Path(withdrawal_request_id): Path<String>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let query = match AccountValueRequestDetailQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        Some(&subject.user_id),
        Some(AccountValueOrderSubject::CashWithdrawal),
        &withdrawal_request_id,
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.store.retrieve_cash_withdrawal_request(query).await {
        Ok(Some(view)) => success_item(ctx, map_account_value_request(view)),
        Ok(None) => not_found(ctx, "withdrawal request was not found"),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn fetch_recharge_packages(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Query(params): Query<RechargePackageListQueryParams>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = app_runtime_subject_from_contexts_or_default(runtime_context, ctx);
    let query = match RechargePackageListQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        params.page,
        params.page_size,
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };

    match state.store.list_recharge_packages(query.clone()).await {
        Ok(page) => {
            let mapped = page
                .items
                .into_iter()
                .map(map_recharge_package)
                .collect::<Vec<_>>();
            let page_params = offset_list_page_params_from_query(query.page, query.page_size);
            success_items(ctx, mapped, page.total, page_params)
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn fetch_recharge_settings(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = app_runtime_subject_from_contexts_or_default(runtime_context, ctx);
    let query =
        match RechargeSettingsQuery::new(&subject.tenant_id, subject.organization_id.as_deref()) {
            Ok(query) => query,
            Err(error) => return map_service_error(ctx, error),
        };

    match state.store.load_recharge_settings(query).await {
        Ok(settings) => success_item(ctx, map_recharge_settings(settings)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_recharge_orders(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Query(params): Query<RechargeOrderListQueryParams>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let query = match OrderOwnerListQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        params.status.as_deref(),
        params.page,
        params.page_size,
        params.subject.as_deref().or(Some("points_recharge")),
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };

    match state.orders.list_owner_orders(query).await {
        Ok(page) => {
            let page_params = offset_list_page_params_from_query(page.page, page.page_size);
            success_items(
                ctx,
                page.items
                    .into_iter()
                    .map(|item| RechargeOrderSummaryResponse {
                        order_id: item.order_id,
                        order_no: item.order_sn,
                        status: item.status,
                        subject: item.subject,
                        amount: item.total_amount.as_str().to_string(),
                        points: item.points.unwrap_or(0),
                        created_at: item.created_at,
                    })
                    .collect(),
                page.total,
                page_params,
            )
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn cancel_recharge_order(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    headers: HeaderMap,
    Path(order_id): Path<String>,
    body: Option<Json<RechargeCancelRequest>>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let body = body.map(|Json(value)| value).unwrap_or_default();
    let _write_headers =
        match required_app_write_command_headers(ctx, &headers, |idempotency_key| {
            format!("recharge-cancel-{order_id}-{idempotency_key}")
        }) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let cancel_reason = body
        .cancel_reason
        .as_deref()
        .or(Some("recharge cancelled by owner"));
    let command = match CancelOwnerOrderCommand::with_cancel_type(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        &order_id,
        cancel_reason,
        body.cancel_type.as_deref(),
    ) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };

    match cancel_owner_order_with_payments(&*state.orders, &*state.payments, command).await {
        Ok(()) => success_command(ctx, Some(order_id.clone()), Some("cancelled".to_string())),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn submit_recharge(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    headers: HeaderMap,
    Json(request): Json<SubmitRechargeRequest>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let order_subject =
        match AccountValueOrderSubject::parse(request.subject().unwrap_or("points_recharge")) {
            Ok(value) => value,
            Err(error) => return map_service_error(ctx, error),
        };
    if matches!(
        order_subject,
        AccountValueOrderSubject::RefundRequest | AccountValueOrderSubject::CashWithdrawal
    ) {
        return validation(
            ctx,
            "refund_request and cash_withdrawal are managed by their dedicated request APIs",
        );
    }
    let mut amount = if matches!(order_subject, AccountValueOrderSubject::CouponRecharge) {
        match validate_non_negative_money_amount(request.amount_value(), "recharge amount") {
            Ok(amount) => amount,
            Err(message) => return validation(ctx, message),
        }
    } else {
        match validate_recharge_amount(request.amount_value()) {
            Ok(amount) => amount,
            Err(message) => return validation(ctx, message),
        }
    };
    let mut currency_code = match validate_currency_code(request.currency_code()) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    let payment_required = order_subject.requires_payment_collection()
        || (order_subject.payment_collection_is_optional() && amount.as_str() != "0");
    let method = if payment_required {
        match validate_payment_method(request.payment_method()) {
            Ok(value) => Some(value),
            Err(message) => return validation(ctx, message),
        }
    } else {
        match request
            .payment_method()
            .map(|value| validate_payment_method(Some(value)))
            .transpose()
        {
            Ok(value) => value,
            Err(message) => return validation(ctx, message),
        }
    };
    let write_headers = match required_app_write_command_headers(ctx, &headers, |idempotency_key| {
        fallback_account_value_request_no(
            &subject,
            order_subject,
            amount.as_str(),
            method.as_deref(),
            idempotency_key,
        )
    }) {
        Ok(value) => value,
        Err(response) => return *response,
    };

    if matches!(order_subject, AccountValueOrderSubject::PointsRecharge) {
        let Some(method) = method.as_deref() else {
            return validation(ctx, "payment method must be provided");
        };
        let payment_product = match validate_payment_product(request.payment_product()) {
            Ok(value) => value,
            Err(message) => return validation(ctx, message),
        };
        if let Err(message) = validate_payment_method_for_product(method, &payment_product) {
            return validation(ctx, message);
        }
        return submit_points_recharge_order(
            state,
            ctx,
            &subject,
            &request,
            amount,
            &currency_code,
            method,
            &payment_product,
            &write_headers.request_no,
            &write_headers.idempotency_key,
        )
        .await;
    }

    let mut target_asset =
        match resolve_account_value_target_asset(order_subject, request.target_asset()) {
            Ok(value) => value,
            Err(error) => return map_service_error(ctx, error),
        };
    let (grant_amount, coupon_benefit, priced_target_asset) =
        if matches!(order_subject, AccountValueOrderSubject::CouponRecharge) {
            if request.grant_amount_value().is_some() {
                return validation(ctx, "coupon recharge grantAmount is server-controlled");
            }
            let coupon_code = match request
                .coupon_code()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(value) => value,
                None => return validation(ctx, "coupon recharge requires couponCode"),
            };
            let preview = state
                .coupon_redemption_port
                .preview_coupon(CouponRedemptionRequest {
                    city_code: request.city_code().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned),
                    tenant_id: subject.tenant_id.clone(),
                    organization_id: subject.organization_id.clone(),
                    owner_user_id: subject.user_id.clone(),
                    coupon_code: coupon_code.to_owned(),
                    order_id: write_headers.request_no.clone(),
                    request_no: write_headers.request_no.clone(),
                    idempotency_key: format!(
                        "coupon-recharge:preview:{}",
                        write_headers.idempotency_key
                    ),
                })
                .await;
            match preview {
                Ok(value) if value.accepted => match value.benefit {
                    benefit @ CouponRedemptionBenefit::TokenBankCredit { .. }
                    | benefit @ CouponRedemptionBenefit::PointsCredit { .. }
                    | benefit @ CouponRedemptionBenefit::CashCredit { .. } => {
                        (benefit.grant_amount(), Some(benefit), None)
                    }
                    CouponRedemptionBenefit::Subscription { .. } => {
                        return map_service_error(
                            ctx,
                            CommerceServiceError::conflict(
                                "subscription coupons must use the coupon redemption API",
                            ),
                        )
                    }
                },
                Ok(_) => {
                    return map_service_error(
                        ctx,
                        CommerceServiceError::conflict(
                            "coupon does not grant a supported asset benefit",
                        ),
                    )
                }
                Err(error) => return map_service_error(ctx, error),
            }
        } else if server_priced_account_value_subject(order_subject) {
            // The grant and the payable price are server-owned for every
            // catalog-priced subject. Trusting a client `grantAmount` would let a
            // tampered request mint value (Token Bank credits, points, or cash)
            // for an arbitrary small payment.
            if request.grant_amount_value().is_some() {
                return validation(
                    ctx,
                    "grantAmount is server-controlled for this recharge subject",
                );
            }
            match state
                .store
                .resolve_account_value_grant_amount(
                    &subject.tenant_id,
                    subject.organization_id.as_deref(),
                    order_subject.as_str(),
                    &amount,
                    &currency_code,
                    request.package_id(),
                    request.plan_code(),
                )
                .await
            {
                Ok(pricing) => {
                    // The catalog owns the price for plan/package purchases;
                    // replace the client amount/currency so a tampered client
                    // cannot underpay.
                    if let Some(payable) = pricing.payable_amount {
                        amount = payable;
                    }
                    if let Some(code) = pricing.payable_currency_code {
                        currency_code = code;
                    }
                    (pricing.grant_amount, None, pricing.target_asset)
                }
                Err(error) => return map_service_error(ctx, error),
            }
        } else {
            // Fail closed: no account-value subject may fall back to
            // client-supplied pricing. Every purchase subject is handled above
            // (points exchange rule, coupon preview, or catalog pricing) and
            // refund/withdrawal are rejected before an order exists, so reaching
            // this arm means a subject was added without a pricing decision.
            return validation(
                ctx,
                "recharge subject has no server-side pricing and cannot be purchased here",
            );
        };
    // A catalog package owns the granted asset as well as its amount; the client
    // cannot redirect the grant to another wallet (for example cash).
    if let Some(priced_asset) = priced_target_asset {
        if priced_asset != target_asset {
            return validation(
                ctx,
                "account recharge package target asset does not match the package",
            );
        }
        target_asset = priced_asset;
    }
    // Cash coupons must use the offer's currency, never the client-supplied
    // order currency: the cash asset is currency-denominated. Token Bank and
    // membership points keep the request currency as an inert order field.
    let currency_code = match coupon_benefit.as_ref() {
        Some(CouponRedemptionBenefit::CashCredit { currency_code, .. }) => currency_code.clone(),
        _ => currency_code,
    };
    let plan_period = match request
        .plan_period()
        .map(TokenBankPlanPeriod::parse)
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return map_service_error(ctx, error),
    };

    if matches!(order_subject, AccountValueOrderSubject::CouponRecharge) {
        let command = match build_create_coupon_recharge_command(
            CreateAccountRechargeCommandInput {
                subject: &subject,
                order_subject,
                target_asset,
                amount,
                grant_amount,
                currency_code: &currency_code,
                method: method.as_deref(),
                request_no: &write_headers.request_no,
                idempotency_key: &write_headers.idempotency_key,
                package_id: request.package_id(),
                plan_code: request.plan_code(),
                plan_period,
                coupon_code: request.coupon_code(),
                client_request_no: request.client_request_no(),
            },
            coupon_benefit.expect("coupon preview benefit must be available"),
            request.city_code(),
        ) {
            Ok(command) => command,
            Err(error) => return map_service_error(ctx, error),
        };
        let command_for_payment = command.clone();
        return match state.store.create_coupon_recharge_order(command).await {
            Ok(outcome) if command_for_payment.payment_required => {
                let Some(method) = method.as_deref() else {
                    return validation(ctx, "payment method must be provided");
                };
                pay_coupon_recharge_order(
                    state,
                    ctx,
                    &subject,
                    &command_for_payment,
                    method,
                    request.payment_password(),
                    &write_headers.request_no,
                    &write_headers.idempotency_key,
                    outcome,
                )
                .await
            }
            Ok(mut outcome) => {
                let fulfill_command = match default_fulfill_account_value_order_command(
                    AccountValueOrderSubject::CouponRecharge,
                    &subject.tenant_id,
                    subject.organization_id.as_deref(),
                    &subject.user_id,
                    &outcome.order_id,
                    &write_headers.request_no,
                ) {
                    Ok(value) => value,
                    Err(error) => return map_service_error(ctx, error),
                };
                match redeem_coupon_and_fulfill_account_value_order(
                    &*state.fulfillment_store,
                    &*state.coupon_redemption_port,
                    &*state.account_value_ledger_port,
                    fulfill_command,
                )
                .await
                {
                    Ok(fulfillment) => {
                        outcome.status = fulfillment.fulfillment_status;
                        outcome.next_action = "completed".to_owned();
                        success_created_item(ctx, map_account_recharge_outcome(outcome))
                    }
                    Err(error) => {
                        record_coupon_redemption_failure(
                            &*state.fulfillment_store,
                            &subject.tenant_id,
                            subject.organization_id.as_deref(),
                            &subject.user_id,
                            &outcome.order_id,
                            &error,
                        )
                        .await;
                        map_service_error(ctx, error)
                    }
                }
            }
            Err(error) => map_service_error(ctx, error),
        };
    }

    let command = match build_create_account_recharge_command(CreateAccountRechargeCommandInput {
        subject: &subject,
        order_subject,
        target_asset,
        amount,
        grant_amount,
        currency_code: &currency_code,
        method: method.as_deref(),
        request_no: &write_headers.request_no,
        idempotency_key: &write_headers.idempotency_key,
        package_id: request.package_id(),
        plan_code: request.plan_code(),
        plan_period,
        coupon_code: request.coupon_code(),
        client_request_no: request.client_request_no(),
    }) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    let payment_product = match validate_payment_product(request.payment_product()) {
        Ok(value) => value,
        Err(message) => return validation(ctx, message),
    };
    if let Some(method) = method.as_deref() {
        if let Err(message) = validate_payment_method_for_product(method, &payment_product) {
            return validation(ctx, message);
        }
    }
    let command_for_payment = command.clone();
    match state.store.create_account_recharge_order(command).await {
        Ok(mut outcome) => {
            let Some(method) = method.as_deref() else {
                return validation(ctx, "payment method must be provided");
            };
            outcome.payment_product = payment_product.clone();
            if !payment_product_requires_provider_route(&payment_product) {
                // The mobile cashier product is settled by the H5 cashier page:
                // return the deep-link now and start no provider payment.
                outcome.next_action = "cashier".to_string();
                if outcome.qr_code_payload.is_empty() {
                    outcome.qr_code_payload = outcome.cashier_url.clone();
                }
                return success_created_item(ctx, map_account_recharge_outcome(outcome));
            }
            pay_account_value_order(
                state,
                ctx,
                &subject,
                &command_for_payment,
                method,
                request.payment_password(),
                &write_headers.request_no,
                &write_headers.idempotency_key,
                outcome,
            )
            .await
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_coupon_redemption(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    headers: HeaderMap,
    Json(request): Json<CouponRedemptionCreateBody>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let ports = CouponRedemptionPorts {
        store: state.store.as_ref(),
        fulfillment_store: state.fulfillment_store.as_ref(),
        coupon_redemption_port: state.coupon_redemption_port.as_ref(),
        account_value_ledger_port: state.account_value_ledger_port.as_ref(),
        membership_fulfillment_port: state.membership_fulfillment_port.as_ref(),
    };
    create_coupon_redemption_order(&ports, ctx, &subject, &headers, request).await
}

/// Applies the coupon-redemption idempotency contract.
///
/// The same `Idempotency-Key` always resolves to one persisted order:
/// - an existing order is re-fulfilled (never re-previewed) and the coupon code
///   must still match the one recorded on that order;
/// - a failed order is re-fulfilled in place, so a retry can deliver the
///   benefit exactly once;
/// - if a concurrent request won the unique order insert, the store returns
///   that order and this request re-fulfils it instead of creating a second
///   order or consuming a second coupon.
async fn create_coupon_redemption_order(
    ports: &CouponRedemptionPorts<'_>,
    ctx: Option<&WebRequestContext>,
    subject: &AppRuntimeSubject,
    headers: &HeaderMap,
    request: CouponRedemptionCreateBody,
) -> Response {
    let coupon_code = request.coupon_code.trim();
    if coupon_code.is_empty() {
        return validation(ctx, "couponCode is required");
    }
    let zero = CommerceMoney::new("0").expect("zero must be valid commerce money");
    let write_headers = match required_app_write_command_headers(ctx, headers, |idempotency_key| {
        fallback_account_value_request_no(
            subject,
            AccountValueOrderSubject::CouponRecharge,
            zero.as_str(),
            None,
            idempotency_key,
        )
    }) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let existing_order = match ports
        .store
        .load_account_value_order_by_idempotency(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
            &write_headers.idempotency_key,
        )
        .await
    {
        Ok(value) => value,
        Err(error) => return map_service_error(ctx, error),
    };
    if let Some(existing_order) = existing_order {
        return replay_coupon_redemption_order(
            ports,
            ctx,
            subject,
            existing_order,
            coupon_code,
            &write_headers.request_no,
        )
        .await;
    }
    let preview = match ports
        .coupon_redemption_port
        .preview_coupon(CouponRedemptionRequest {
            city_code: request.city_code.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned),
            tenant_id: subject.tenant_id.clone(),
            organization_id: subject.organization_id.clone(),
            owner_user_id: subject.user_id.clone(),
            coupon_code: coupon_code.to_owned(),
            order_id: write_headers.request_no.clone(),
            request_no: write_headers.request_no.clone(),
            idempotency_key: format!(
                "coupon-redemption:preview:{}",
                write_headers.idempotency_key
            ),
        })
        .await
    {
        Ok(value) if value.accepted => value,
        Ok(_) => {
            return map_service_error(
                ctx,
                CommerceServiceError::conflict("coupon redemption preview was rejected")
                    .with_promotion_code_redemption_failure(
                        PromotionCodeRedemptionFailure::BenefitInvalid,
                    ),
            )
        }
        Err(error) => return map_service_error(ctx, error),
    };
    let benefit = preview.benefit;
    let target_asset = benefit.target_asset();
    let grant_amount = benefit.grant_amount();
    // A cash coupon credits a currency-denominated cash wallet; the offer's
    // currency is the only correct unit. Token Bank and membership points have
    // intrinsic ledger units, so the order currency is irrelevant for them.
    let coupon_currency_code = benefit
        .cash_currency_code()
        .map(str::to_owned)
        .unwrap_or_else(|| "CNY".to_owned());
    let command = match build_create_coupon_recharge_command(
        CreateAccountRechargeCommandInput {
            subject,
            order_subject: AccountValueOrderSubject::CouponRecharge,
            target_asset,
            amount: zero,
            grant_amount,
            currency_code: &coupon_currency_code,
            method: None,
            request_no: &write_headers.request_no,
            idempotency_key: &write_headers.idempotency_key,
            package_id: None,
            plan_code: None,
            plan_period: None,
            coupon_code: Some(coupon_code),
            client_request_no: None,
        },
        benefit,
        request.city_code.as_deref(),
    ) {
        Ok(value) => value,
        Err(error) => return map_service_error(ctx, error),
    };
    let requested_order_id = command.order_id.clone();
    let created = match ports.store.create_coupon_recharge_order(command).await {
        Ok(outcome) => outcome,
        Err(error) => return map_service_error(ctx, error),
    };
    if created.order_id != requested_order_id {
        // A concurrent request with the same idempotency key won the unique
        // order insert; the store returned the persisted order. Fulfilment must
        // target that order (and re-validate the coupon) so a replay never
        // creates a second order or consumes a second coupon.
        return replay_coupon_redemption_order(
            ports,
            ctx,
            subject,
            created,
            coupon_code,
            &write_headers.request_no,
        )
        .await;
    }
    let fulfill_command = match default_fulfill_account_value_order_command(
        AccountValueOrderSubject::CouponRecharge,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        &created.order_id,
        &write_headers.request_no,
    ) {
        Ok(value) => value,
        Err(error) => return map_service_error(ctx, error),
    };
    fulfill_coupon_redemption_order(ports, ctx, fulfill_command).await
}

/// Re-fulfils a persisted coupon-redemption order for an idempotent replay.
async fn replay_coupon_redemption_order(
    ports: &CouponRedemptionPorts<'_>,
    ctx: Option<&WebRequestContext>,
    subject: &AppRuntimeSubject,
    existing_order: CreateAccountRechargeOrderOutcome,
    coupon_code: &str,
    request_no: &str,
) -> Response {
    let fulfill_command = match default_fulfill_account_value_order_command(
        AccountValueOrderSubject::CouponRecharge,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        &existing_order.order_id,
        request_no,
    ) {
        Ok(value) => value,
        Err(error) => return map_service_error(ctx, error),
    };
    let context = match ports
        .fulfillment_store
        .load_account_value_fulfillment_context(&fulfill_command)
        .await
    {
        Ok(Some(value)) => value,
        Ok(None) => {
            return map_service_error(
                ctx,
                CommerceServiceError::not_found("coupon redemption order was not found"),
            )
        }
        Err(error) => return map_service_error(ctx, error),
    };
    if let Err(error) = validate_coupon_redemption_replay(
        existing_order.subject,
        context.coupon_code.as_deref(),
        coupon_code,
    ) {
        return map_service_error(ctx, error);
    }
    fulfill_coupon_redemption_order(ports, ctx, fulfill_command).await
}

fn validate_coupon_redemption_replay(
    existing_subject: AccountValueOrderSubject,
    stored_coupon_code: Option<&str>,
    requested_coupon_code: &str,
) -> Result<(), CommerceServiceError> {
    if existing_subject != AccountValueOrderSubject::CouponRecharge {
        return Err(CommerceServiceError::conflict(
            "idempotency key is already used by a different order subject",
        ));
    }
    if stored_coupon_code.map(str::trim) != Some(requested_coupon_code.trim()) {
        return Err(CommerceServiceError::conflict(
            "idempotency key was replayed with a different coupon code",
        )
        .with_promotion_code_redemption_failure(
            PromotionCodeRedemptionFailure::IdempotencyConflict,
        ));
    }
    Ok(())
}

fn truncate_fulfillment_failure_reason(message: &str) -> String {
    let message = message.trim();
    if message.is_empty() {
        return DEFAULT_FULFILLMENT_FAILURE_REASON.to_owned();
    }
    message
        .chars()
        .take(MAX_FULFILLMENT_FAILURE_REASON_CHARS)
        .collect()
}

fn coupon_fulfillment_failure_reason(error: &CommerceServiceError) -> String {
    truncate_fulfillment_failure_reason(error.message())
}

/// Best-effort failure evidence for a coupon-redemption fulfilment error.
///
/// The marker result is deliberately swallowed and only logged: a storage
/// failure here must never replace the business error that triggered it, and
/// the caller keeps mapping the original `CommerceServiceError`.
async fn record_coupon_redemption_failure(
    fulfillment_store: &dyn AccountValueFulfillmentStore,
    tenant_id: &str,
    organization_id: Option<&str>,
    owner_user_id: &str,
    order_id: &str,
    error: &CommerceServiceError,
) {
    let reason = coupon_fulfillment_failure_reason(error);
    match fulfillment_store
        .mark_coupon_redemption_fulfillment_failed(
            tenant_id,
            organization_id,
            owner_user_id,
            order_id,
            &reason,
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => tracing::warn!(
            target = "order.recharge",
            order_id = %order_id,
            "coupon redemption failure evidence did not match an order row"
        ),
        Err(marker_error) => tracing::warn!(
            target = "order.recharge",
            order_id = %order_id,
            error = %marker_error.message(),
            "failed to persist coupon redemption failure evidence"
        ),
    }
}

async fn fulfill_coupon_redemption_order(
    ports: &CouponRedemptionPorts<'_>,
    ctx: Option<&WebRequestContext>,
    command: FulfillAccountValueOrderCommand,
) -> Response {
    match redeem_coupon_and_fulfill_order(
        ports.fulfillment_store,
        ports.coupon_redemption_port,
        ports.account_value_ledger_port,
        ports.membership_fulfillment_port,
        command.clone(),
    )
    .await
    {
        Ok(outcome) => success_created_item(
            ctx,
            CouponRedemptionResponse {
                order_id: outcome.order_id,
                order_no: outcome.order_no,
                status: outcome.fulfillment_status,
                replayed: outcome.replayed,
                benefit: map_coupon_fulfilled_benefit(outcome.benefit),
            },
        ),
        Err(error) => {
            if error.coupon_consumed() {
                record_coupon_redemption_failure(
                    ports.fulfillment_store,
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &command.owner_user_id,
                    &command.order_id,
                    error.service_error(),
                )
                .await;
            }
            map_coupon_fulfillment_error(ctx, error)
        }
    }
}

/// Maps a staged coupon-fulfilment failure to its wire contract.
///
/// A `BenefitDelivery` failure means the coupon was already consumed and the
/// order exists, so it becomes an actionable, retry-safe `503`. A
/// `BeforeRedemption` failure never consumed anything and keeps its historical
/// classification (validation/conflict/...), so no other behaviour changes.
fn map_coupon_fulfillment_error(
    ctx: Option<&WebRequestContext>,
    error: CouponFulfillmentError,
) -> Response {
    match error {
        CouponFulfillmentError::BenefitDelivery(internal) => {
            coupon_benefit_delivery_failed_problem(ctx, &internal)
        }
        CouponFulfillmentError::BeforeRedemption(internal) => map_service_error(ctx, internal),
    }
}

fn coupon_benefit_delivery_failed_problem(
    ctx: Option<&WebRequestContext>,
    internal: &CommerceServiceError,
) -> Response {
    let failure = PromotionCodeRedemptionFailure::BenefitDeliveryFailed;
    let trace_id = resolve_trace_id(ctx);
    let operation_id = ctx
        .and_then(|context| context.operation.as_ref())
        .map(|operation| operation.operation_id.as_str())
        .unwrap_or("unknown");
    tracing::error!(
        target = "order.recharge",
        trace_id = %trace_id,
        operation_id,
        error_code = internal.code(),
        error = %internal.message(),
        "coupon redemption consumed the coupon but benefit delivery failed; the same idempotency key can be retried safely"
    );
    problem_with_presentation(
        ctx,
        &trace_id,
        StatusCode::from_u16(failure.http_status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        failure.code(),
        failure.title(),
        failure.detail(),
        failure.i18n_key(),
    )
}

fn map_coupon_fulfilled_benefit(
    benefit: sdkwork_order_service::CouponFulfilledBenefit,
) -> serde_json::Value {
    match benefit {
        sdkwork_order_service::CouponFulfilledBenefit::TokenBankCredit { grant_amount } => {
            serde_json::json!({
                "kind": "token_bank_credit",
                "targetAsset": "token_bank",
                "grantAmount": grant_amount.as_str(),
            })
        }
        sdkwork_order_service::CouponFulfilledBenefit::PointsCredit { grant_amount } => {
            serde_json::json!({
                "kind": "points_credit",
                "grantPoints": grant_amount.as_str(),
            })
        }
        sdkwork_order_service::CouponFulfilledBenefit::CashCredit {
            grant_amount,
            currency_code,
        } => {
            serde_json::json!({
                "kind": "cash_credit",
                "grantAmount": grant_amount.as_str(),
                "currencyCode": currency_code,
            })
        }
        sdkwork_order_service::CouponFulfilledBenefit::Subscription {
            product_id,
            sku_id,
            package_id,
            period,
            duration_days,
            daily_quota,
            total_quota,
            subscription_id,
            starts_at,
            expires_at,
        } => serde_json::json!({
            "kind": "subscription",
            "productId": product_id,
            "skuId": sku_id,
            "packageId": package_id.to_string(),
            "period": period,
            "durationDays": duration_days,
            "dailyQuota": daily_quota.to_string(),
            "totalQuota": total_quota.to_string(),
            "subscriptionId": subscription_id,
            "startsAt": starts_at,
            "expiresAt": expires_at,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
async fn pay_coupon_recharge_order(
    state: AppRechargeCheckoutState,
    ctx: Option<&WebRequestContext>,
    subject: &AppRuntimeSubject,
    command: &CreateCouponRechargeOrderCommand,
    method: &str,
    payment_password: Option<&str>,
    request_no: &str,
    idempotency_key: &str,
    outcome: CreateAccountRechargeOrderOutcome,
) -> Response {
    let callback_payload = coupon_recharge_callback_payload(command, payment_password);
    let persisted_order_id = outcome.order_id.clone();
    let persisted_organization_id =
        points_recharge_organization_scope(subject.organization_id.as_deref());
    let pay_command = match PayOwnerOrderCommand::new(PayOwnerOrderCommandInput {
        tenant_id: subject.tenant_id.clone(),
        organization_id: Some(persisted_organization_id.clone()),
        owner_user_id: subject.user_id.clone(),
        order_id: persisted_order_id.clone(),
        payment_method: method.to_owned(),
        payment_scene: None,
        payment_attempt_callback_payload: Some(callback_payload),
        payment_metadata: serde_json::json!({}),
        request_no: format!("{request_no}:pay"),
        idempotency_key: format!("{idempotency_key}:pay"),
    }) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.payments.pay_owner_order(pay_command).await {
        Ok(pay_outcome) => success_created_item(
            ctx,
            map_account_recharge_outcome(merge_account_recharge_pay_outcome(outcome, pay_outcome)),
        ),
        Err(error) => {
            let rollback = CancelOwnerOrderCommand::new(
                &subject.tenant_id,
                subject.organization_id.as_deref(),
                &subject.user_id,
                &persisted_order_id,
                Some("auto-cancel: coupon recharge payment initiation failed"),
            );
            if let Ok(rollback_command) = rollback {
                compensate_failed_recharge_pay(&*state.orders, &*state.payments, rollback_command)
                    .await;
            }
            map_service_error(ctx, error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn submit_points_recharge_order(
    state: AppRechargeCheckoutState,
    ctx: Option<&WebRequestContext>,
    subject: &AppRuntimeSubject,
    request: &SubmitRechargeRequest,
    amount: CommerceMoney,
    currency_code: &str,
    method: &str,
    payment_product: &str,
    request_no: &str,
    idempotency_key: &str,
) -> Response {
    let command = match build_create_recharge_command(CreateRechargeCommandInput {
        subject,
        amount,
        currency_code,
        method,
        request_no,
        idempotency_key,
        package_id: request.package_id(),
        client_request_no: request.client_request_no(),
        source: request.source(),
    }) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };

    match state
        .store
        .create_points_recharge_order(command.clone())
        .await
    {
        Ok(mut outcome) => {
            if !payment_product_requires_provider_route(payment_product) {
                outcome.payment_product = payment_product.to_owned();
                outcome.next_action = "cashier".to_owned();
                outcome.qr_code_payload = outcome.cashier_url.clone();
                return success_created_item(ctx, map_recharge_outcome(outcome));
            }

            outcome.payment_product = payment_product.to_owned();
            let persisted_order_id = outcome.order_id.clone();
            let persisted_organization_id =
                points_recharge_organization_scope(subject.organization_id.as_deref());
            let callback_payload = serde_json::json!({
                "points": outcome.points,
                "packageId": command.package_id,
                "clientRequestNo": command.client_request_no,
                "source": command.source,
                // The payment password is a credential and is never persisted in
                // the durable attempt payload; balance authorization belongs to
                // the account capability's own request.
            })
            .to_string();
            let pay_command = match PayOwnerOrderCommand::new(PayOwnerOrderCommandInput {
                tenant_id: subject.tenant_id.clone(),
                organization_id: Some(persisted_organization_id.clone()),
                owner_user_id: subject.user_id.clone(),
                order_id: persisted_order_id.clone(),
                payment_method: method.to_owned(),
                payment_scene: Some(payment_scene(payment_product).to_owned()),
                payment_attempt_callback_payload: Some(callback_payload),
                payment_metadata: serde_json::json!({
                    "paymentProduct": payment_product,
                }),
                request_no: format!("{request_no}:pay"),
                idempotency_key: format!("{idempotency_key}:pay"),
            }) {
                Ok(command) => command,
                Err(error) => return map_service_error(ctx, error),
            };
            match state.payments.pay_owner_order(pay_command).await {
                Ok(pay_outcome) => {
                    outcome = merge_recharge_pay_outcome(outcome, pay_outcome, payment_product);
                    success_created_item(ctx, map_recharge_outcome(outcome))
                }
                Err(error) => {
                    let rollback = CancelOwnerOrderCommand::new(
                        &subject.tenant_id,
                        Some(&persisted_organization_id),
                        &subject.user_id,
                        &persisted_order_id,
                        Some("auto-cancel: recharge payment initiation failed"),
                    );
                    if let Ok(rollback_command) = rollback {
                        compensate_failed_recharge_pay(
                            &*state.orders,
                            &*state.payments,
                            rollback_command,
                        )
                        .await;
                    }
                    map_service_error(ctx, error)
                }
            }
        }
        Err(error) => map_service_error(ctx, error),
    }
}

#[allow(clippy::too_many_arguments)]
async fn pay_account_value_order(
    state: AppRechargeCheckoutState,
    ctx: Option<&WebRequestContext>,
    subject: &AppRuntimeSubject,
    command: &CreateAccountRechargeOrderCommand,
    method: &str,
    payment_password: Option<&str>,
    request_no: &str,
    idempotency_key: &str,
    outcome: CreateAccountRechargeOrderOutcome,
) -> Response {
    let callback_payload = account_value_callback_payload(command, payment_password);
    let persisted_order_id = outcome.order_id.clone();
    let persisted_organization_id =
        points_recharge_organization_scope(subject.organization_id.as_deref());
    let pay_command = match PayOwnerOrderCommand::new(PayOwnerOrderCommandInput {
        tenant_id: subject.tenant_id.clone(),
        organization_id: Some(persisted_organization_id.clone()),
        owner_user_id: subject.user_id.clone(),
        order_id: persisted_order_id.clone(),
        payment_method: method.to_owned(),
        payment_scene: None,
        payment_attempt_callback_payload: Some(callback_payload),
        payment_metadata: serde_json::json!({}),
        request_no: format!("{request_no}:pay"),
        idempotency_key: format!("{idempotency_key}:pay"),
    }) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.payments.pay_owner_order(pay_command).await {
        Ok(pay_outcome) => success_created_item(
            ctx,
            map_account_recharge_outcome(merge_account_recharge_pay_outcome(outcome, pay_outcome)),
        ),
        Err(error) => {
            let rollback = CancelOwnerOrderCommand::new(
                &subject.tenant_id,
                subject.organization_id.as_deref(),
                &subject.user_id,
                &persisted_order_id,
                Some("auto-cancel: account value payment initiation failed"),
            );
            if let Ok(rollback_command) = rollback {
                compensate_failed_recharge_pay(&*state.orders, &*state.payments, rollback_command)
                    .await;
            }
            map_service_error(ctx, error)
        }
    }
}

fn points_recharge_organization_scope(organization_id: Option<&str>) -> String {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(PLATFORM_ORGANIZATION_SCOPE_SENTINEL)
        .to_owned()
}

async fn fetch_checkout_status(
    State(state): State<AppRechargeCheckoutState>,
    runtime_context: Option<Extension<IamAppContext>>,
    request_context: Option<Extension<WebRequestContext>>,
    Path(order_lookup): Path<String>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let subject = match app_runtime_subject_from_contexts(runtime_context, ctx) {
        Ok(subject) => subject,
        Err(message) => return unauthorized(ctx, message),
    };
    let order_lookup = match validate_recharge_order_lookup_key(order_lookup) {
        Ok(order_lookup) => order_lookup,
        Err(message) => return validation(ctx, message),
    };
    let query = match CheckoutStatusQuery::new(
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &subject.user_id,
        &order_lookup,
    ) {
        Ok(query) => query,
        Err(error) => return map_service_error(ctx, error),
    };

    match state.store.retrieve_checkout_status(query).await {
        Ok(Some(snapshot)) => success_item(ctx, map_checkout_status(snapshot)),
        Ok(None) => not_found(ctx, "checkout order was not found"),
        Err(error) => map_service_error(ctx, error),
    }
}

fn validate_recharge_amount(value: Option<&serde_json::Value>) -> Result<CommerceMoney, String> {
    validate_money_amount(value, "recharge amount", true)
}

fn validate_positive_money_amount(
    value: Option<&serde_json::Value>,
    field_name: &str,
) -> Result<CommerceMoney, String> {
    validate_money_amount(value, field_name, true)
}

fn validate_non_negative_money_amount(
    value: Option<&serde_json::Value>,
    field_name: &str,
) -> Result<CommerceMoney, String> {
    validate_money_amount(value, field_name, false)
}

fn validate_money_amount(
    value: Option<&serde_json::Value>,
    field_name: &str,
    require_positive: bool,
) -> Result<CommerceMoney, String> {
    let Some(value) = value else {
        return Err(format!("{field_name} must be provided"));
    };
    let raw = match value {
        serde_json::Value::String(value) => value.trim().to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        _ => return Err(format!("{field_name} must be a decimal amount")),
    };
    let cents = money_cents(&raw).map_err(|_| format!("{field_name} must be a decimal amount"))?;
    if require_positive && cents <= 0 {
        return Err(format!("{field_name} must be greater than zero"));
    }
    if !require_positive && cents < 0 {
        return Err(format!("{field_name} must be non-negative"));
    }
    if cents > MAX_RECHARGE_CENTS {
        return Err(format!("{field_name} must not exceed 10000.00"));
    }
    CommerceMoney::new(&cents.to_string()).map_err(str::to_string)
}

fn validate_currency_code(value: Option<&str>) -> Result<String, String> {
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

fn validate_payment_method(value: Option<&str>) -> Result<String, String> {
    let method = value.unwrap_or_default().trim().to_ascii_lowercase();
    if method.is_empty() {
        return Err("payment method must be provided".to_string());
    }
    if !ALLOWED_PAYMENT_METHODS
        .iter()
        .any(|allowed| *allowed == method)
    {
        return Err(format!(
            "payment method must be one of: {}",
            ALLOWED_PAYMENT_METHODS.join(", ")
        ));
    }
    Ok(method)
}

fn validate_payment_product(value: Option<&str>) -> Result<String, String> {
    let product = value
        .unwrap_or(DEFAULT_PAYMENT_PRODUCT)
        .trim()
        .to_ascii_lowercase();
    if matches!(
        product.as_str(),
        "mobile_cashier_h5" | "wechat_native" | "alipay_native"
    ) {
        return Ok(product);
    }
    Err(
        "payment product must be one of: mobile_cashier_h5, wechat_native, alipay_native"
            .to_string(),
    )
}

fn validate_payment_method_for_product(
    payment_method: &str,
    payment_product: &str,
) -> Result<(), String> {
    let expected = match payment_product {
        "wechat_native" => Some("wechat_pay"),
        "alipay_native" => Some("alipay"),
        _ => None,
    };
    if expected.is_some_and(|expected| expected != payment_method) {
        return Err(format!(
            "payment product {payment_product} requires payment method {}",
            expected.unwrap_or_default()
        ));
    }
    Ok(())
}

fn payment_scene(payment_product: &str) -> &str {
    match payment_product {
        "wechat_native" => "wechat_native",
        "alipay_native" => "alipay_qr",
        _ => DEFAULT_PAYMENT_PRODUCT,
    }
}

fn payment_product_requires_provider_route(payment_product: &str) -> bool {
    payment_product != DEFAULT_PAYMENT_PRODUCT
}

fn validate_recharge_order_lookup_key(order_lookup: String) -> Result<String, String> {
    let order_lookup = order_lookup.trim().to_string();
    if order_lookup.is_empty() {
        return Err("order id must not be empty".to_string());
    }
    if order_lookup.chars().count() > MAX_CHECKOUT_ORDER_NO_LEN {
        return Err(format!(
            "order id length must not exceed {MAX_CHECKOUT_ORDER_NO_LEN} characters"
        ));
    }
    if !order_lookup
        .bytes()
        .all(|byte| (0x21..=0x7e).contains(&byte))
    {
        return Err("order id must contain only visible ASCII characters".to_string());
    }
    Ok(order_lookup)
}

fn build_create_recharge_command(
    input: CreateRechargeCommandInput<'_>,
) -> Result<CreatePointsRechargeOrderCommand, CommerceServiceError> {
    let requested_at_instant = now();
    let requested_at = format_datetime(requested_at_instant, None);
    let expire_at = format_datetime(
        add_minutes(requested_at_instant, payment_expire_minutes()),
        None,
    );
    let seed = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        input.subject.tenant_id,
        input.subject.organization_id.as_deref().unwrap_or(""),
        input.subject.user_id,
        input.amount.as_str(),
        input.method,
        input.request_no,
        input.idempotency_key,
    );
    let token = stable_hex_token(&seed);
    let order_no = format!("RC{}", token);
    let out_trade_no = format!("RECHARGE{}", token);

    CreatePointsRechargeOrderCommand::new(
        &input.subject.tenant_id,
        input.subject.organization_id.as_deref(),
        &input.subject.user_id,
        input.amount,
        input.currency_code,
        input.method,
        &format!("order-{token}"),
        &format!("order-item-{token}"),
        &format!("payment-intent-{token}"),
        &format!("payment-attempt-{token}"),
        &order_no,
        &out_trade_no,
        &requested_at,
        &expire_at,
        input.idempotency_key,
        input.package_id,
        input.client_request_no,
        input.source,
    )
}

fn build_create_account_recharge_command(
    input: CreateAccountRechargeCommandInput<'_>,
) -> Result<CreateAccountRechargeOrderCommand, CommerceServiceError> {
    if matches!(
        input.order_subject,
        AccountValueOrderSubject::PointsRecharge
            | AccountValueOrderSubject::CouponRecharge
            | AccountValueOrderSubject::RefundRequest
            | AccountValueOrderSubject::CashWithdrawal
    ) {
        return Err(CommerceServiceError::validation(
            "account recharge command requires a paid account value order subject",
        ));
    }
    let requested_at_instant = now();
    let requested_at = format_datetime(requested_at_instant, None);
    let expire_at = format_datetime(
        add_minutes(requested_at_instant, payment_expire_minutes()),
        None,
    );
    let seed = account_value_command_seed(&input);
    let token = stable_hex_token(&seed);
    let order_no = format!("AV{}", token);
    let out_trade_no = format!("ACCOUNT{}", token);
    let plan = match (input.plan_code, input.plan_period) {
        (Some(plan_code), Some(period)) => Some((plan_code, period)),
        _ => None,
    };
    let mut command = CreateAccountRechargeOrderCommand::new(
        &input.subject.tenant_id,
        input.subject.organization_id.as_deref(),
        &input.subject.user_id,
        input.order_subject,
        input.target_asset,
        input.amount,
        input.currency_code,
        &format!("order-{token}"),
        &format!("order-item-{token}"),
        &order_no,
        &out_trade_no,
        &requested_at,
        &expire_at,
        input.idempotency_key,
        input.package_id,
        plan,
        input.client_request_no,
    )?;
    command.grant_amount = input.grant_amount;
    Ok(command)
}

fn build_create_coupon_recharge_command(
    input: CreateAccountRechargeCommandInput<'_>,
    benefit: CouponRedemptionBenefit,
    city_code: Option<&str>,
) -> Result<CreateCouponRechargeOrderCommand, CommerceServiceError> {
    if !matches!(
        input.order_subject,
        AccountValueOrderSubject::CouponRecharge
    ) {
        return Err(CommerceServiceError::validation(
            "coupon recharge command requires subject coupon_recharge",
        ));
    }
    let coupon_code = input
        .coupon_code
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CommerceServiceError::validation("coupon recharge requires couponCode"))?;
    if input.grant_amount.as_str() == "0" {
        return Err(CommerceServiceError::validation(
            "coupon recharge requires positive grantAmount",
        ));
    }
    let seed = account_value_command_seed(&input);
    let token = stable_hex_token(&seed);
    let order_no = format!("CP{}", token);
    let out_trade_no = format!("COUPON{}", token);
    // A zero-amount coupon has nothing to collect. A client that also supplies a
    // payment method must not turn a free redemption into a zero-amount provider
    // payment: the payment store rejects a non-positive amount, which would fail
    // the redemption instead of granting the coupon benefit.
    let payment_required = input.amount.as_str() != "0";
    let mut command = CreateCouponRechargeOrderCommand::new_with_benefit(
        &input.subject.tenant_id,
        input.subject.organization_id.as_deref(),
        &input.subject.user_id,
        input.target_asset,
        input.amount,
        input.currency_code,
        &format!("order-{token}"),
        &format!("order-item-{token}"),
        &order_no,
        &out_trade_no,
        coupon_code,
        input.idempotency_key,
        payment_required,
        benefit,
    )?;
    command.grant_amount = input.grant_amount;
    command.city_code = city_code
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_uppercase());
    Ok(command)
}

fn account_value_command_seed(input: &CreateAccountRechargeCommandInput<'_>) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        input.subject.tenant_id,
        input.subject.organization_id.as_deref().unwrap_or(""),
        input.subject.user_id,
        input.order_subject.as_str(),
        input.target_asset.as_str(),
        input.amount.as_str(),
        input.grant_amount.as_str(),
        input.currency_code,
        input.method.unwrap_or(""),
        input.package_id.unwrap_or(""),
        input.plan_code.unwrap_or(""),
        input.coupon_code.unwrap_or(""),
        input.request_no,
        input.idempotency_key,
    )
}

fn resolve_account_value_target_asset(
    subject: AccountValueOrderSubject,
    target_asset: Option<&str>,
) -> Result<AccountValueAssetCode, CommerceServiceError> {
    let asset = match subject.fixed_target_asset() {
        Some(fixed) => {
            if let Some(value) = target_asset {
                let requested = AccountValueAssetCode::parse(value)?;
                subject.validate_target_asset(requested)?;
            }
            fixed
        }
        None => {
            let value = target_asset
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    CommerceServiceError::validation("account value recharge requires targetAsset")
                })?;
            AccountValueAssetCode::parse(value)?
        }
    };
    subject.validate_target_asset(asset)?;
    Ok(asset)
}

/// Subjects whose grant is priced by the server, never by the client.
///
/// `AccountRechargePackage` belongs here: an operator-defined package row owns
/// the grant, the price, and the target asset. Treating it as client-priced let
/// any authenticated caller post a one-cent payment with an arbitrary
/// `grantAmount` and mint that value into the wallet of their choice (including
/// withdrawable cash).
fn server_priced_account_value_subject(subject: AccountValueOrderSubject) -> bool {
    matches!(
        subject,
        AccountValueOrderSubject::TokenBankRecharge
            | AccountValueOrderSubject::TokenBankPlanPurchase
            | AccountValueOrderSubject::TokenBankPlanRenewal
            | AccountValueOrderSubject::AccountRechargePackage
    )
}

/// How the app-api recharge route prices one account-value subject.
///
/// The match is exhaustive on purpose: adding a subject without deciding how it
/// is priced fails the test build, and the recharge route fails closed for
/// anything that is not explicitly priced. This is the structural guard against
/// a client `grantAmount` ever becoming the credited amount again. The helper is
/// test-only; the route itself branches on [`server_priced_account_value_subject`]
/// plus the points/coupon paths above it.
#[cfg(test)]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum RechargePricingDecision {
    /// Priced from the seller catalog (exchange rule, plan, or package row).
    CatalogPriced,
    /// Priced by the points exchange settings (`points_recharge` legacy path).
    PointsExchangePriced,
    /// Priced from the coupon preview benefit.
    CouponPreviewPriced,
    /// Not purchasable through this route.
    Rejected,
}

#[cfg(test)]
fn recharge_pricing_decision(subject: AccountValueOrderSubject) -> RechargePricingDecision {
    match subject {
        AccountValueOrderSubject::TokenBankRecharge
        | AccountValueOrderSubject::TokenBankPlanPurchase
        | AccountValueOrderSubject::TokenBankPlanRenewal
        | AccountValueOrderSubject::AccountRechargePackage => {
            RechargePricingDecision::CatalogPriced
        }
        AccountValueOrderSubject::PointsRecharge => RechargePricingDecision::PointsExchangePriced,
        AccountValueOrderSubject::CouponRecharge => RechargePricingDecision::CouponPreviewPriced,
        AccountValueOrderSubject::RefundRequest | AccountValueOrderSubject::CashWithdrawal => {
            RechargePricingDecision::Rejected
        }
    }
}

fn account_value_callback_payload(
    command: &CreateAccountRechargeOrderCommand,
    // Accepted for wire compatibility only. The payment password is a credential:
    // it must never be written into the durable attempt `callback_payload`.
    _payment_password: Option<&str>,
) -> String {
    serde_json::json!({
        "subject": command.subject.as_str(),
        "targetAsset": command.target_asset.as_str(),
        "assetCode": command.target_asset.as_str(),
        "assetUnitCode": command.target_asset.default_unit_code(),
        "grantAmount": command.grant_amount.as_str(),
        "packageId": command.package_id,
        "planCode": command.plan_code,
        "planPeriod": command.plan_period.map(TokenBankPlanPeriod::as_str),
        "clientRequestNo": command.client_request_no,
    })
    .to_string()
}

fn coupon_recharge_callback_payload(
    command: &CreateCouponRechargeOrderCommand,
    // Accepted for wire compatibility only; never persisted (see above).
    _payment_password: Option<&str>,
) -> String {
    serde_json::json!({
        "subject": command.subject.as_str(),
        "targetAsset": command.target_asset.as_str(),
        "assetCode": command.target_asset.as_str(),
        "assetUnitCode": command.target_asset.default_unit_code(),
        "grantAmount": command.grant_amount.as_str(),
        "couponCode": command.coupon_code,
    })
    .to_string()
}

fn map_token_bank_plan(value: TokenBankPlanItem) -> TokenBankPlanResponse {
    TokenBankPlanResponse {
        plan_code: value.plan_code,
        display_name: value.display_name,
        plan_period: value.plan_period.as_str().to_string(),
        grant_amount: value.grant_amount.as_str().to_string(),
        bonus_amount: value.bonus_amount.as_str().to_string(),
        price_amount: value.price_amount.as_str().to_string(),
        currency_code: value.currency_code,
        renewal_policy: value.renewal_policy,
        status: value.status,
    }
}

fn map_account_value_request(value: AccountValueRequestView) -> AccountValueRequestResponse {
    AccountValueRequestResponse {
        account_value_request_id: value.request_id,
        request_no: value.request_no,
        original_order_id: value.original_order_id,
        owner_user_id: value.owner_user_id,
        subject: value.subject.as_str().to_string(),
        target_asset: value.target_asset.as_str().to_string(),
        amount: value.amount.as_str().to_string(),
        currency_code: value.currency_code,
        status: value.status,
        provider_reference_id: value.provider_reference_id,
        created_at: value.created_at,
        updated_at: value.updated_at,
    }
}

fn required_text(value: Option<&str>, field_name: &str) -> Result<String, String> {
    let value = value.unwrap_or_default().trim();
    if value.is_empty() {
        return Err(format!("{field_name} is required"));
    }
    Ok(value.to_string())
}

fn optional_string(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn map_recharge_package(value: RechargePackageItem) -> RechargePackageResponse {
    RechargePackageResponse {
        id: value.id,
        price_amount: format_money_minor(value.price_amount.as_str()),
        currency_code: value.currency_code,
        bonus_points: value.bonus_points,
        grant_amount: value.grant_amount,
        points: value.points,
    }
}

fn map_recharge_settings(value: RechargeSettingsSnapshot) -> RechargeSettingsResponse {
    RechargeSettingsResponse {
        base_currency_code: value.base_currency_code,
        base_points_per_cny: value.base_points_per_cny,
        currency_to_cny_rates: value.currency_to_cny_rates,
        preview_examples: value
            .preview_examples
            .into_iter()
            .map(|(currency_code, amount_map)| {
                (
                    currency_code,
                    amount_map
                        .into_iter()
                        .map(|(amount, preview)| (amount, map_recharge_preview(preview)))
                        .collect::<BTreeMap<_, _>>(),
                )
            })
            .collect(),
    }
}

fn map_recharge_preview(value: RechargeGrantPreview) -> RechargeGrantPreviewResponse {
    RechargeGrantPreviewResponse {
        grant_amount: value.grant_amount,
    }
}

fn merge_recharge_pay_outcome(
    mut order: CreatePointsRechargeOrderOutcome,
    pay: PayOwnerOrderOutcome,
    payment_product: &str,
) -> CreatePointsRechargeOrderOutcome {
    order.out_trade_no = pay.out_trade_no;
    order.payment_method = pay.payment_method;
    order.payment_product = payment_product.to_owned();
    if let Some(cashier_url) = pay.payment_params.get("cashierUrl") {
        order.cashier_url = cashier_url.clone();
    }
    if let Some(qr_code_payload) = provider_qr_code(&pay.payment_params) {
        order.qr_code_payload = qr_code_payload.clone();
    }
    order.next_action = pay
        .payment_params
        .get("nextAction")
        .cloned()
        .unwrap_or_else(|| "scan_qr".to_string());
    order
}

fn provider_qr_code(payment_params: &BTreeMap<String, String>) -> Option<&String> {
    payment_params
        .get("qrCodeUrl")
        .or_else(|| payment_params.get("qrCode"))
        .or_else(|| payment_params.get("codeUrl"))
        .filter(|value| !value.trim().is_empty())
}

fn merge_account_recharge_pay_outcome(
    mut order: CreateAccountRechargeOrderOutcome,
    pay: PayOwnerOrderOutcome,
) -> CreateAccountRechargeOrderOutcome {
    order.out_trade_no = pay.out_trade_no;
    order.payment_method = pay.payment_method;
    order.status = pay.status;
    if let Some(provider_code) = pay.payment_params.get("providerCode") {
        order.provider_code = provider_code.clone();
    }
    order.payment_product = pay
        .payment_params
        .get("paymentProduct")
        .cloned()
        .unwrap_or_else(|| payment_product_for_method(&order.payment_method).to_string());
    if let Some(cashier_url) = pay.payment_params.get("cashierUrl") {
        order.cashier_url = cashier_url.clone();
    }
    if let Some(qr_code_payload) = pay.payment_params.get("qrCodePayload") {
        order.qr_code_payload = qr_code_payload.clone();
    } else if !order.cashier_url.is_empty() {
        order.qr_code_payload = order.cashier_url.clone();
    }
    order.next_action = pay
        .payment_params
        .get("nextAction")
        .cloned()
        .unwrap_or_else(|| "cashier".to_string());
    order
}

fn map_recharge_outcome(value: CreatePointsRechargeOrderOutcome) -> SubmitRechargeResponse {
    SubmitRechargeResponse {
        success: value.success,
        order_id: value.order_id,
        order_no: value.order_no,
        out_trade_no: value.out_trade_no,
        subject: AccountValueOrderSubject::PointsRecharge
            .as_str()
            .to_string(),
        target_asset: AccountValueAssetCode::Points.as_str().to_string(),
        amount: format_money_minor(value.amount.as_str()),
        grant_amount: value.points.to_string(),
        currency_code: value.currency_code,
        points: value.points,
        provider_code: value.provider_code,
        payment_method: value.payment_method,
        payment_product: value.payment_product,
        expires_at: Some(value.expires_at),
        status: value.status,
        next_action: value.next_action,
        cashier_url: value.cashier_url,
        qr_code_payload: value.qr_code_payload,
        request_payment_payload: value.request_payment_payload,
    }
}

fn map_account_recharge_outcome(
    value: CreateAccountRechargeOrderOutcome,
) -> SubmitRechargeResponse {
    let points = if matches!(value.target_asset, AccountValueAssetCode::Points) {
        value.grant_amount.as_str().parse::<i64>().unwrap_or(0)
    } else {
        0
    };
    SubmitRechargeResponse {
        success: value.success,
        order_id: value.order_id,
        order_no: value.order_no,
        out_trade_no: value.out_trade_no,
        subject: value.subject.as_str().to_string(),
        target_asset: value.target_asset.as_str().to_string(),
        amount: value.amount.as_str().to_string(),
        grant_amount: value.grant_amount.as_str().to_string(),
        currency_code: value.currency_code,
        points,
        provider_code: value.provider_code,
        payment_method: value.payment_method,
        payment_product: value.payment_product,
        expires_at: None,
        status: value.status,
        next_action: value.next_action,
        cashier_url: value.cashier_url,
        qr_code_payload: value.qr_code_payload,
        request_payment_payload: value.request_payment_payload,
    }
}

fn map_checkout_status(value: CheckoutStatusSnapshot) -> CheckoutStatusResponse {
    CheckoutStatusResponse {
        order_no: value.order_no,
        out_trade_no: value.out_trade_no,
        amount: format_money_minor(value.amount.as_str()),
        currency_code: value.currency_code,
        points: value.points,
        provider_code: value.provider_code,
        payment_method: value.payment_method,
        payment_product: value.payment_product,
        order_status: value.order_status,
        payment_status: value.payment_status,
        recharge_status: value.recharge_status,
        status: value.status,
        created_at: value.created_at,
        expires_at: value.expires_at,
        paid_at: value.paid_at,
        next_action: value.next_action,
        cashier_url: value.cashier_url,
        qr_code_payload: value.qr_code_payload,
        request_payment_payload: value.request_payment_payload,
    }
}

fn format_money_minor(value: &str) -> String {
    let Ok(minor_units) = value.trim().parse::<i64>() else {
        return value.trim().to_string();
    };
    let sign = if minor_units < 0 { "-" } else { "" };
    let absolute = minor_units.unsigned_abs();
    format!("{sign}{}.{:02}", absolute / 100, absolute % 100)
}

fn fallback_account_value_request_no(
    subject: &AppRuntimeSubject,
    order_subject: AccountValueOrderSubject,
    amount: &str,
    method: Option<&str>,
    idempotency_key: &str,
) -> String {
    stable_header_token(&format!(
        "{}-{}-{}-{}-{}",
        order_subject.as_str(),
        subject.user_id,
        amount,
        method.unwrap_or("no-payment"),
        idempotency_key
    ))
}

fn payment_product_for_method(method: &str) -> &'static str {
    match method.trim().to_ascii_lowercase().as_str() {
        "wechat_pay" | "wechat" => "wechat_native",
        "alipay" => "alipay_page",
        "balance" | "wallet_balance" => "wallet_balance",
        _ => "",
    }
}

fn stable_header_token(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect()
}

fn stable_hex_token(value: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in value.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn stable_storage_id(parts: &[&str]) -> String {
    let prefix = parts.first().copied().unwrap_or("account-value");
    stable_header_token(&format!("{prefix}-{}", stable_hex_token(&parts.join("|"))))
}

fn money_cents(amount: &str) -> Result<i64, ()> {
    let value = amount.trim();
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use axum::http::HeaderValue;
    use sdkwork_order_service::{
        AccountValueCreditCompensationClaim, AccountValueCreditRecovery,
        AccountValueFulfillmentContext, AccountValueLedgerCommand, AccountValueLedgerOutcome,
        CouponRedemptionOutcome, FulfillAccountValueOrderOutcome,
    };
    use sdkwork_web_core::{
        ServerRequestId, WebApiSurface, WebAuthMode, WebOperationBinding, WebRequestContext,
        WebTransportFacts,
    };

    use super::*;

    #[test]
    fn formats_internal_minor_units_as_api_major_amounts() {
        assert_eq!("0.00", format_money_minor("0"));
        assert_eq!("75.00", format_money_minor("7500"));
        assert_eq!("899.00", format_money_minor("89900"));
    }

    #[test]
    fn recharge_commands_use_iso_8601_utc_expiration_boundaries() {
        let subject = test_subject();
        let command = build_create_recharge_command(CreateRechargeCommandInput {
            subject: &subject,
            amount: CommerceMoney::new("5000").expect("recharge amount"),
            currency_code: "CNY",
            method: "wechat_pay",
            request_no: "REQ-RECHARGE-UTC-1",
            idempotency_key: "IDEMP-RECHARGE-UTC-1",
            package_id: Some("recharge-500"),
            client_request_no: None,
            source: Some("token-plan"),
        })
        .expect("recharge command");

        let requested_at = sdkwork_utils_rust::parse_datetime(&command.requested_at, None)
            .expect("requestedAt must be ISO 8601 UTC");
        let expire_at = sdkwork_utils_rust::parse_datetime(&command.expire_at, None)
            .expect("expiresAt must be ISO 8601 UTC");
        assert_eq!(
            payment_expire_minutes(),
            (expire_at - requested_at).num_minutes()
        );
        assert!(command.requested_at.ends_with('Z'));
        assert!(command.expire_at.ends_with('Z'));
    }

    #[test]
    fn catalog_priced_subjects_are_server_priced_and_points_subjects_are_not() {
        for subject in [
            AccountValueOrderSubject::TokenBankRecharge,
            AccountValueOrderSubject::TokenBankPlanPurchase,
            AccountValueOrderSubject::TokenBankPlanRenewal,
            AccountValueOrderSubject::AccountRechargePackage,
        ] {
            assert!(
                server_priced_account_value_subject(subject),
                "{subject:?} must be priced by the server"
            );
        }
        // Regression guard for a minting path: a client-priced
        // `account_recharge_package` accepted any `grantAmount`, so a one-cent
        // payment could credit an arbitrary Token Bank / points / cash amount.
        assert!(
            server_priced_account_value_subject(AccountValueOrderSubject::AccountRechargePackage),
            "account recharge packages must price from the package row, never from the client"
        );
        for subject in [
            AccountValueOrderSubject::PointsRecharge,
            AccountValueOrderSubject::CouponRecharge,
            AccountValueOrderSubject::RefundRequest,
            AccountValueOrderSubject::CashWithdrawal,
        ] {
            assert!(
                !server_priced_account_value_subject(subject),
                "{subject:?} must not use the catalog pricing path"
            );
        }
    }

    #[test]
    fn builds_token_bank_plan_purchase_account_recharge_command() {
        let subject = test_subject();
        let command = build_create_account_recharge_command(CreateAccountRechargeCommandInput {
            subject: &subject,
            order_subject: AccountValueOrderSubject::TokenBankPlanPurchase,
            target_asset: AccountValueAssetCode::TokenBank,
            amount: CommerceMoney::new("9900").unwrap(),
            grant_amount: CommerceMoney::new("120000").unwrap(),
            currency_code: "CNY",
            method: Some("wechat_pay"),
            request_no: "REQ-PLAN-1",
            idempotency_key: "IDEMP-PLAN-1",
            package_id: None,
            plan_code: Some("token-bank-pro-monthly"),
            plan_period: Some(TokenBankPlanPeriod::Monthly),
            coupon_code: None,
            client_request_no: Some("client-plan-1"),
        })
        .expect("plan purchase command");

        assert_eq!(
            AccountValueOrderSubject::TokenBankPlanPurchase,
            command.subject
        );
        assert_eq!(AccountValueAssetCode::TokenBank, command.target_asset);
        assert_eq!("9900", command.amount.as_str());
        assert_eq!("120000", command.grant_amount.as_str());
        assert_eq!(Some("token-bank-pro-monthly"), command.plan_code.as_deref());
        assert_eq!(Some(TokenBankPlanPeriod::Monthly), command.plan_period);
        assert!(command.order_no.starts_with("AV"));
        assert!(command.out_trade_no.starts_with("ACCOUNT"));
    }

    #[test]
    fn coupon_recharge_cash_order_uses_the_coupon_currency() {
        let subject = test_subject();
        let benefit = CouponRedemptionBenefit::CashCredit {
            grant_amount: CommerceMoney::new("10050").unwrap(),
            currency_code: "USD".to_owned(),
        };
        let command = build_create_coupon_recharge_command(
            CreateAccountRechargeCommandInput {
                subject: &subject,
                order_subject: AccountValueOrderSubject::CouponRecharge,
                target_asset: AccountValueAssetCode::Cash,
                amount: CommerceMoney::new("0").unwrap(),
                grant_amount: CommerceMoney::new("10050").unwrap(),
                currency_code: "USD",
                method: None,
                request_no: "REQ-COUPON-USD",
                idempotency_key: "IDEMP-COUPON-USD",
                package_id: None,
                plan_code: None,
                plan_period: None,
                coupon_code: Some("CASH-USD-100"),
                client_request_no: None,
            },
            benefit,
            None,
        )
        .expect("cash coupon recharge command");

        assert_eq!(AccountValueAssetCode::Cash, command.target_asset);
        assert_eq!("USD", command.currency_code);
        assert_eq!("10050", command.grant_amount.as_str());
    }

    #[test]
    fn builds_zero_amount_coupon_recharge_without_payment_required() {
        let subject = test_subject();
        let benefit = CouponRedemptionBenefit::TokenBankCredit {
            grant_amount: CommerceMoney::new("5000").unwrap(),
        };
        let command = build_create_coupon_recharge_command(
            CreateAccountRechargeCommandInput {
                subject: &subject,
                order_subject: AccountValueOrderSubject::CouponRecharge,
                target_asset: AccountValueAssetCode::TokenBank,
                amount: CommerceMoney::new("0").unwrap(),
                grant_amount: CommerceMoney::new("5000").unwrap(),
                currency_code: "CNY",
                method: None,
                request_no: "REQ-COUPON-1",
                idempotency_key: "IDEMP-COUPON-1",
                package_id: None,
                plan_code: None,
                plan_period: None,
                coupon_code: Some("WELCOME-TOKEN-BANK"),
                client_request_no: Some("client-coupon-1"),
            },
            benefit,
            None,
        )
        .expect("coupon recharge command");

        assert_eq!(AccountValueOrderSubject::CouponRecharge, command.subject);
        assert_eq!(AccountValueAssetCode::TokenBank, command.target_asset);
        assert_eq!("0", command.amount.as_str());
        assert_eq!("5000", command.grant_amount.as_str());
        assert_eq!("WELCOME-TOKEN-BANK", command.coupon_code);
        assert!(!command.payment_required);
        assert!(command.order_no.starts_with("CP"));
        assert!(command.out_trade_no.starts_with("COUPON"));
    }

    #[test]
    fn a_free_coupon_is_never_marked_payment_required_by_a_supplied_method() {
        let subject = test_subject();
        let benefit = CouponRedemptionBenefit::TokenBankCredit {
            grant_amount: CommerceMoney::new("5000").unwrap(),
        };
        let command = build_create_coupon_recharge_command(
            CreateAccountRechargeCommandInput {
                subject: &subject,
                order_subject: AccountValueOrderSubject::CouponRecharge,
                target_asset: AccountValueAssetCode::TokenBank,
                amount: CommerceMoney::new("0").unwrap(),
                grant_amount: CommerceMoney::new("5000").unwrap(),
                currency_code: "CNY",
                // A client that always sends a payment method must not turn a
                // free coupon into a (rejected) zero-amount provider payment.
                method: Some("wechat_pay"),
                request_no: "REQ-COUPON-2",
                idempotency_key: "IDEMP-COUPON-2",
                package_id: None,
                plan_code: None,
                plan_period: None,
                coupon_code: Some("WELCOME-TOKEN-BANK"),
                client_request_no: Some("client-coupon-2"),
            },
            benefit,
            None,
        )
        .expect("coupon recharge command");

        assert!(!command.payment_required);
    }

    #[test]
    fn persisted_payment_payloads_never_carry_the_payment_password() {
        // Regression: the recharge and order payment paths wrote the caller's
        // payment password into `commerce_payment_attempt.callback_payload`, a
        // durable column, even though nothing consumes it. A credential must
        // never be persisted as payment metadata.
        const PIN: &str = "123456";
        let subject = test_subject();
        let account_value =
            build_create_account_recharge_command(CreateAccountRechargeCommandInput {
                subject: &subject,
                order_subject: AccountValueOrderSubject::TokenBankRecharge,
                target_asset: AccountValueAssetCode::TokenBank,
                amount: CommerceMoney::new("1000").expect("amount"),
                grant_amount: CommerceMoney::new("100000000").expect("grant"),
                currency_code: "CNY",
                method: Some("wechat_pay"),
                request_no: "REQ-PIN-1",
                idempotency_key: "IDEMP-PIN-1",
                package_id: None,
                plan_code: None,
                plan_period: None,
                coupon_code: None,
                client_request_no: None,
            })
            .expect("account value command");
        let account_value_payload = account_value_callback_payload(&account_value, Some(PIN));
        assert!(!account_value_payload.contains(PIN));
        assert!(!account_value_payload.contains("paymentPassword"));

        let coupon = build_create_coupon_recharge_command(
            CreateAccountRechargeCommandInput {
                subject: &subject,
                order_subject: AccountValueOrderSubject::CouponRecharge,
                target_asset: AccountValueAssetCode::TokenBank,
                amount: CommerceMoney::new("0").expect("amount"),
                grant_amount: CommerceMoney::new("5000").expect("grant"),
                currency_code: "CNY",
                method: None,
                request_no: "REQ-PIN-2",
                idempotency_key: "IDEMP-PIN-2",
                package_id: None,
                plan_code: None,
                plan_period: None,
                coupon_code: Some("WELCOME-TOKEN-BANK"),
                client_request_no: None,
            },
            CouponRedemptionBenefit::TokenBankCredit {
                grant_amount: CommerceMoney::new("5000").expect("grant"),
            },
            None,
        )
        .expect("coupon command");
        let coupon_payload = coupon_recharge_callback_payload(&coupon, Some(PIN));
        assert!(!coupon_payload.contains(PIN));
        assert!(!coupon_payload.contains("paymentPassword"));
    }

    #[test]
    fn every_account_value_subject_has_an_explicit_pricing_decision() {
        use AccountValueOrderSubject::*;
        // Purchases must be priced by the server; the decision table is what the
        // route uses to pick the pricing path, so it must agree with the guard.
        for subject in [
            PointsRecharge,
            TokenBankRecharge,
            TokenBankPlanPurchase,
            TokenBankPlanRenewal,
            AccountRechargePackage,
            CouponRecharge,
        ] {
            let decision = recharge_pricing_decision(subject);
            assert_ne!(
                RechargePricingDecision::Rejected,
                decision,
                "{subject:?} is a purchase subject and must be priced"
            );
            assert_eq!(
                RechargePricingDecision::CatalogPriced == decision,
                server_priced_account_value_subject(subject),
                "{subject:?} catalog-pricing decision must match the route guard"
            );
        }
        // Refund and withdrawal are request APIs, never recharge purchases.
        for subject in [RefundRequest, CashWithdrawal] {
            assert_eq!(
                RechargePricingDecision::Rejected,
                recharge_pricing_decision(subject)
            );
        }
    }

    #[test]
    fn coupon_redemption_replay_requires_the_original_coupon_code() {
        assert!(validate_coupon_redemption_replay(
            AccountValueOrderSubject::CouponRecharge,
            Some(" SUB-MONTH "),
            "SUB-MONTH",
        )
        .is_ok());
        let error = validate_coupon_redemption_replay(
            AccountValueOrderSubject::CouponRecharge,
            Some("SUB-MONTH"),
            "TOKEN-500",
        )
        .expect_err("different coupon code must not replay the original order");
        assert_eq!("conflict", error.code());
    }

    #[test]
    fn coupon_redemption_restores_an_existing_order_before_promotion_preview() {
        let source = include_str!("recharge_router.rs");
        let handler = source
            .split("async fn create_coupon_redemption_order")
            .nth(1)
            .expect("coupon redemption handler");
        let replay_lookup = handler
            .find("load_account_value_order_by_idempotency")
            .expect("order replay lookup");
        let promotion_preview = handler.find(".preview_coupon").expect("Promotion preview");
        assert!(replay_lookup < promotion_preview);
    }

    fn top_level_function<'a>(source: &'a str, signature: &str) -> &'a str {
        let start = source
            .find(signature)
            .unwrap_or_else(|| panic!("missing function {signature}"));
        let rest = &source[start..];
        let end = rest
            .find("\n}\n")
            .unwrap_or_else(|| panic!("unterminated function {signature}"))
            + "\n}\n".len();
        &rest[..end]
    }

    #[test]
    fn fulfillment_failure_reason_truncates_to_512_chars_on_char_boundaries() {
        let oversized = "错".repeat(MAX_FULFILLMENT_FAILURE_REASON_CHARS + 37);
        let reason = truncate_fulfillment_failure_reason(&oversized);
        assert_eq!(MAX_FULFILLMENT_FAILURE_REASON_CHARS, reason.chars().count());
        assert!(reason.chars().all(|value| value == '错'));

        let ascii = "x".repeat(MAX_FULFILLMENT_FAILURE_REASON_CHARS + 1);
        assert_eq!(
            MAX_FULFILLMENT_FAILURE_REASON_CHARS,
            truncate_fulfillment_failure_reason(&ascii).len()
        );
        assert_eq!(
            "card declined",
            truncate_fulfillment_failure_reason("  card declined  ")
        );
        assert_eq!(
            DEFAULT_FULFILLMENT_FAILURE_REASON,
            truncate_fulfillment_failure_reason("   ")
        );
    }

    #[test]
    fn coupon_redemption_failure_evidence_is_best_effort_after_the_fulfilment_error() {
        let source = include_str!("recharge_router.rs");

        let recorder = top_level_function(source, "async fn record_coupon_redemption_failure");
        let marker = recorder
            .find("mark_coupon_redemption_fulfillment_failed(")
            .expect("failure marker call");
        let marker_await = recorder[marker..]
            .find(".await")
            .map(|offset| marker + offset)
            .expect("marker await");
        assert!(
            !recorder[marker..marker_await].contains('?'),
            "the failure marker result must not be ?-propagated"
        );
        assert!(
            recorder[..marker_await].contains("match fulfillment_store"),
            "the failure marker must be wrapped so its own error is contained"
        );
        assert!(recorder.contains("Err(marker_error)"));
        assert!(recorder.contains("tracing::warn!"));
        assert!(
            !recorder.contains("-> Result"),
            "recording failure evidence must never return the business error"
        );

        let fulfilment = top_level_function(source, "async fn fulfill_coupon_redemption_order(");
        let fulfilment_call = fulfilment
            .find("redeem_coupon_and_fulfill_order(")
            .expect("coupon redemption fulfilment call");
        let error_branch = fulfilment
            .find("Err(error) =>")
            .expect("fulfilment error branch");
        let evidence_call = fulfilment
            .find("record_coupon_redemption_failure(")
            .expect("failure evidence call");
        assert!(fulfilment_call < error_branch);
        assert!(error_branch < evidence_call);
        assert!(fulfilment[evidence_call..].contains("map_coupon_fulfillment_error(ctx, error)"));
        assert!(!fulfilment.contains("map_service_error(ctx, marker_error)"));

        let paid_handler = top_level_function(source, "async fn submit_recharge(");
        let paid_call = paid_handler
            .find("redeem_coupon_and_fulfill_account_value_order(")
            .expect("paid coupon recharge fulfilment call");
        let paid_evidence = paid_handler
            .find("record_coupon_redemption_failure(")
            .expect("paid coupon recharge failure evidence call");
        assert!(paid_call < paid_evidence);
        assert!(paid_handler[paid_evidence..].contains("map_service_error(ctx, error)"));
    }

    #[test]
    fn points_recharge_payment_scope_matches_persisted_platform_scope() {
        assert_eq!(
            "0",
            points_recharge_organization_scope(None),
            "an unscoped points recharge order is persisted in the platform organization scope"
        );
        assert_eq!("org-1", points_recharge_organization_scope(Some(" org-1 ")));
    }

    #[test]
    fn points_recharge_defaults_to_the_mobile_h5_cashier() {
        assert_eq!(
            DEFAULT_PAYMENT_PRODUCT,
            validate_payment_product(None).expect("default payment product")
        );
        assert!(validate_payment_method_for_product("wechat_pay", DEFAULT_PAYMENT_PRODUCT).is_ok());
        assert!(!payment_product_requires_provider_route(
            DEFAULT_PAYMENT_PRODUCT
        ));
        assert!(payment_product_requires_provider_route("wechat_native"));
        assert_eq!(
            "wechat_native",
            payment_scene("wechat_native"),
            "native products retain provider channel routing"
        );
    }

    const COUPON_TRACE_ID: &str = "trace-coupon-redemption-1";
    const COUPON_ORDER_IDEMPOTENCY_KEY: &str = "coupon-redemption-idempotency-1";

    fn coupon_redemption_request(coupon_code: &str) -> CouponRedemptionCreateBody {
        CouponRedemptionCreateBody {
            city_code: None,
            coupon_code: coupon_code.to_owned(),
        }
    }

    fn coupon_redemption_headers(idempotency_key: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            crate::command_headers::IDEMPOTENCY_KEY_HEADER,
            HeaderValue::from_str(idempotency_key).expect("idempotency key header"),
        );
        headers
    }

    fn coupon_redemption_web_context() -> WebRequestContext {
        WebRequestContext {
            request_id: ServerRequestId("request-coupon-redemption-1".to_owned()),
            api_surface: WebApiSurface::AppApi,
            auth_mode: WebAuthMode::DualToken,
            transport: WebTransportFacts {
                path: "/app/v3/api/orders/coupon_redemptions".to_owned(),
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
                operation_id: "orders.couponRedemptions.create".to_owned(),
                route_template: "/app/v3/api/orders/coupon_redemptions".to_owned(),
                rate_limit_tier: None,
                idempotent: true,
            }),
            trace_id: Some(COUPON_TRACE_ID.to_owned()),
            idempotency_key: None,
        }
    }

    async fn response_json(response: Response) -> serde_json::Value {
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("response body");
        serde_json::from_slice(&body).expect("response json")
    }

    struct CouponRedemptionHarness {
        store: Arc<MockRechargeCheckoutStore>,
        fulfillment: Arc<MockAccountValueFulfillmentStore>,
        coupon: Arc<MockCouponRedemptionPort>,
        ledger: Arc<MockAccountValueLedgerPort>,
    }

    impl CouponRedemptionHarness {
        fn new() -> Self {
            let fulfillment = Arc::new(MockAccountValueFulfillmentStore::default());
            Self {
                store: Arc::new(MockRechargeCheckoutStore::new(fulfillment.clone())),
                fulfillment,
                coupon: Arc::new(MockCouponRedemptionPort::with_benefit("5000")),
                ledger: Arc::new(MockAccountValueLedgerPort::default()),
            }
        }

        fn ports(&self) -> CouponRedemptionPorts<'_> {
            CouponRedemptionPorts {
                store: self.store.as_ref(),
                fulfillment_store: self.fulfillment.as_ref(),
                coupon_redemption_port: self.coupon.as_ref(),
                account_value_ledger_port: self.ledger.as_ref(),
                membership_fulfillment_port: &NoopMembershipPurchaseFulfillmentPort,
            }
        }

        async fn call(&self, idempotency_key: &str, coupon_code: &str) -> Response {
            let ctx = coupon_redemption_web_context();
            let ports = self.ports();
            create_coupon_redemption_order(
                &ports,
                Some(&ctx),
                &test_subject(),
                &coupon_redemption_headers(idempotency_key),
                coupon_redemption_request(coupon_code),
            )
            .await
        }
    }

    #[tokio::test]
    async fn coupon_redemption_success_replays_the_same_order_without_double_redemption() {
        let harness = CouponRedemptionHarness::new();

        let first = harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME").await;
        assert_eq!(first.status(), StatusCode::CREATED);
        let first_body = response_json(first).await;

        let second = harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME").await;
        assert_eq!(second.status(), StatusCode::CREATED);
        let second_body = response_json(second).await;

        let first_item = &first_body["data"]["item"];
        let second_item = &second_body["data"]["item"];
        assert_eq!(first_item["orderId"], second_item["orderId"]);
        assert_eq!(first_item["orderNo"], second_item["orderNo"]);
        assert_eq!(false, first_item["replayed"]);
        assert_eq!(true, second_item["replayed"]);
        assert_eq!(1, harness.store.insert_calls());
        assert_eq!(1, harness.coupon.consumed_redemptions());
        assert_eq!(1, harness.ledger.applied_commands());
        assert_eq!(1, harness.coupon.preview_calls());

        let redeem_requests = harness.coupon.redeem_requests();
        assert_eq!(2, redeem_requests.len());
        assert_eq!(
            redeem_requests[0].idempotency_key, redeem_requests[1].idempotency_key,
            "both attempts must redeem under the same order-scoped idempotency key"
        );
        assert_eq!(
            redeem_requests[0].request_no, redeem_requests[1].request_no,
            "a replay must reuse the persisted order as the redemption target"
        );
    }

    #[tokio::test]
    async fn coupon_redemption_failure_retains_credit_intent_and_replay_fails_closed() {
        let harness = CouponRedemptionHarness::new();
        harness
            .ledger
            .fail_next("SDKWORK_ACCESS_TOKEN is required for account value ledger commands");

        let failure = harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME").await;
        assert_eq!(failure.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            Some("application/problem+json"),
            failure
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
        );
        let problem = response_json(failure).await;
        let delivery_failure = PromotionCodeRedemptionFailure::BenefitDeliveryFailed;
        assert_eq!(503, problem["status"]);
        assert_eq!(delivery_failure.code(), problem["code"]);
        assert_eq!(delivery_failure.title(), problem["title"]);
        assert_eq!(delivery_failure.detail(), problem["detail"]);
        assert_eq!(delivery_failure.i18n_key(), problem["i18nKey"]);
        assert_eq!(COUPON_TRACE_ID, problem["traceId"]);
        assert_eq!("orders.couponRedemptions.create", problem["operationId"]);
        assert_eq!(
            "POST /app/v3/api/orders/coupon_redemptions",
            problem["instance"]
        );
        assert!(
            !problem["detail"]
                .as_str()
                .unwrap_or_default()
                .contains("SDKWORK_ACCESS_TOKEN"),
            "the internal credential/environment cause must never reach the client"
        );

        let order_id = harness
            .fulfillment
            .only_order_id()
            .expect("a coupon order must have been created");
        let pending_context = harness
            .fulfillment
            .context(&order_id)
            .expect("pending order context");
        assert_eq!("credit_started", pending_context.fulfillment_status);
        assert!(
            pending_context.credit_intent.is_some(),
            "the durable credit identity must survive a ledger transport failure"
        );
        assert!(
            harness.fulfillment.failure_evidence(&order_id).is_none(),
            "failure evidence must not overwrite an active credit intent"
        );

        let replay = harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME").await;
        assert_eq!(replay.status(), StatusCode::SERVICE_UNAVAILABLE);
        let replay_body = response_json(replay).await;
        assert_eq!(503, replay_body["status"]);
        assert_eq!(
            PromotionCodeRedemptionFailure::BenefitDeliveryFailed.code(),
            replay_body["code"]
        );
        assert_eq!(1, harness.store.insert_calls());
        assert_eq!(1, harness.coupon.consumed_redemptions());
        assert_eq!(0, harness.ledger.applied_commands());
        assert_eq!(
            1,
            harness.ledger.attempts(),
            "ordinary replay must not resubmit an active credit intent"
        );

        let retained_context = harness
            .fulfillment
            .context(&order_id)
            .expect("retained order context");
        assert_eq!("credit_started", retained_context.fulfillment_status);
        assert_eq!(
            pending_context.credit_intent, retained_context.credit_intent,
            "ordinary replay must not rotate the credit identity without explicit stale recovery"
        );
        assert!(harness.fulfillment.failure_evidence(&order_id).is_none());
    }

    #[tokio::test]
    async fn concurrent_coupon_redemption_replay_cannot_double_consume() {
        let harness = CouponRedemptionHarness::new();

        let (first, second) = tokio::join!(
            harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME"),
            harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME"),
        );
        let first_status = first.status();
        let second_status = second.status();
        assert!(matches!(
            (first_status, second_status),
            (StatusCode::CREATED, StatusCode::CREATED)
                | (StatusCode::CREATED, StatusCode::SERVICE_UNAVAILABLE)
                | (StatusCode::SERVICE_UNAVAILABLE, StatusCode::CREATED)
        ));
        let first_body = response_json(first).await;
        let second_body = response_json(second).await;

        let replay = harness.call(COUPON_ORDER_IDEMPOTENCY_KEY, "WELCOME").await;
        assert_eq!(replay.status(), StatusCode::CREATED);
        let replay_body = response_json(replay).await;
        assert_eq!(true, replay_body["data"]["item"]["replayed"]);
        let order_id = replay_body["data"]["item"]["orderId"]
            .as_str()
            .expect("replayed order id");
        assert!(!first_body["data"]["item"].is_null() || !second_body["data"]["item"].is_null());
        assert_eq!(
            "fulfilled",
            harness
                .fulfillment
                .context(order_id)
                .expect("concurrent order context")
                .fulfillment_status
        );
        assert_eq!(1, harness.store.insert_calls());
        assert_eq!(2, harness.store.create_attempts());
        assert_eq!(1, harness.fulfillment.order_count());
        assert_eq!(
            1,
            harness.coupon.consumed_redemptions(),
            "a concurrent replay must never consume a second coupon"
        );
        assert_eq!(
            1,
            harness.ledger.applied_commands(),
            "a concurrent replay must never credit the benefit twice"
        );
    }

    #[tokio::test]
    async fn coupon_redemption_pre_redemption_errors_keep_their_http_class() {
        let response = map_coupon_fulfillment_error(
            Some(&coupon_redemption_web_context()),
            CouponFulfillmentError::BeforeRedemption(
                CommerceServiceError::conflict(
                    "promotion code belongs to a different organization",
                )
                .with_promotion_code_redemption_failure(
                    PromotionCodeRedemptionFailure::CodeOrganizationMismatch,
                ),
            ),
        );
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = response_json(response).await;
        let failure = PromotionCodeRedemptionFailure::CodeOrganizationMismatch;
        assert_eq!(failure.code(), body["code"]);
        assert_eq!(failure.title(), body["title"]);
        assert_eq!(failure.detail(), body["detail"]);
        assert_eq!(failure.i18n_key(), body["i18nKey"]);
        assert_eq!("orders.couponRedemptions.create", body["operationId"]);
    }

    struct MockCouponRedemptionPort {
        benefit: CouponRedemptionBenefit,
        preview_calls: Mutex<u32>,
        redeem_requests: Mutex<Vec<CouponRedemptionRequest>>,
        consumed_request_nos: Mutex<Vec<String>>,
    }

    impl MockCouponRedemptionPort {
        fn with_benefit(grant_amount: &str) -> Self {
            Self {
                benefit: CouponRedemptionBenefit::TokenBankCredit {
                    grant_amount: CommerceMoney::new(grant_amount).expect("coupon benefit"),
                },
                preview_calls: Mutex::new(0),
                redeem_requests: Mutex::new(Vec::new()),
                consumed_request_nos: Mutex::new(Vec::new()),
            }
        }

        fn preview_calls(&self) -> u32 {
            *self.preview_calls.lock().expect("preview lock")
        }

        fn redeem_requests(&self) -> Vec<CouponRedemptionRequest> {
            self.redeem_requests
                .lock()
                .expect("redeem requests lock")
                .clone()
        }

        fn consumed_redemptions(&self) -> usize {
            self.consumed_request_nos
                .lock()
                .expect("consumed locks")
                .len()
        }

        /// Mirrors Promotion's order-scoped redemption: the first request for an
        /// order consumes the coupon, every later request for that order replays.
        fn redeem(&self, request: CouponRedemptionRequest) -> CouponRedemptionOutcome {
            self.redeem_requests
                .lock()
                .expect("redeem requests lock")
                .push(request.clone());
            let mut consumed = self.consumed_request_nos.lock().expect("consumed lock");
            let replayed = consumed.iter().any(|value| value == &request.request_no);
            if !replayed {
                consumed.push(request.request_no.clone());
            }
            CouponRedemptionOutcome {
                accepted: true,
                replayed,
                benefit: self.benefit.clone(),
            }
        }
    }

    impl CouponRedemptionPort for MockCouponRedemptionPort {
        fn preview_coupon<'a>(
            &'a self,
            _request: CouponRedemptionRequest,
        ) -> sdkwork_order_service::AccountValueFuture<'a, CouponRedemptionOutcome> {
            *self.preview_calls.lock().expect("preview lock") += 1;
            let benefit = self.benefit.clone();
            Box::pin(async move {
                // Yield so a concurrent replay genuinely interleaves between
                // preview and order creation instead of completing serially.
                tokio::task::yield_now().await;
                Ok(CouponRedemptionOutcome {
                    accepted: true,
                    replayed: false,
                    benefit,
                })
            })
        }

        fn redeem_coupon<'a>(
            &'a self,
            request: CouponRedemptionRequest,
        ) -> sdkwork_order_service::AccountValueFuture<'a, CouponRedemptionOutcome> {
            let outcome = self.redeem(request);
            Box::pin(async move {
                // Yield so a concurrent replay can reach fulfilment too.
                tokio::task::yield_now().await;
                Ok(outcome)
            })
        }
    }

    #[derive(Default)]
    struct MockAccountValueFulfillmentStore {
        contexts: Mutex<HashMap<String, AccountValueFulfillmentContext>>,
        failure_evidence: Mutex<HashMap<String, String>>,
        reserve_calls: Mutex<u32>,
        release_calls: Mutex<u32>,
        commit_calls: Mutex<u32>,
    }

    impl MockAccountValueFulfillmentStore {
        fn seed(&self, context: AccountValueFulfillmentContext) {
            self.contexts
                .lock()
                .expect("contexts lock")
                .insert(context.order_id.clone(), context);
        }

        fn context(&self, order_id: &str) -> Option<AccountValueFulfillmentContext> {
            self.contexts
                .lock()
                .expect("contexts lock")
                .get(order_id)
                .cloned()
        }

        fn only_order_id(&self) -> Option<String> {
            let contexts = self.contexts.lock().expect("contexts lock");
            if contexts.len() == 1 {
                contexts.keys().next().cloned()
            } else {
                None
            }
        }

        fn order_count(&self) -> usize {
            self.contexts.lock().expect("contexts lock").len()
        }

        fn failure_evidence(&self, order_id: &str) -> Option<String> {
            self.failure_evidence
                .lock()
                .expect("failure evidence lock")
                .get(order_id)
                .cloned()
        }
    }

    impl AccountValueFulfillmentStore for MockAccountValueFulfillmentStore {
        fn load_account_value_fulfillment_context<'a>(
            &'a self,
            command: &'a FulfillAccountValueOrderCommand,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
            'a,
            Option<AccountValueFulfillmentContext>,
        > {
            let context = self.context(&command.order_id);
            Box::pin(async move { Ok(context) })
        }

        fn reserve_account_value_fulfillment<'a>(
            &'a self,
            command: &'a FulfillAccountValueOrderCommand,
            _context: &'a AccountValueFulfillmentContext,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
            *self.reserve_calls.lock().expect("reserve lock") += 1;
            let mut contexts = self.contexts.lock().expect("contexts lock");
            let Some(context) = contexts.get_mut(&command.order_id) else {
                return Box::pin(async {
                    Err(CommerceServiceError::not_found(
                        "account value order was not found",
                    ))
                });
            };
            if !context.already_fulfilled() && !context.fulfillment_in_progress() {
                context.fulfillment_status = "processing".to_owned();
            }
            Box::pin(async { Ok(()) })
        }

        fn mark_coupon_redemption_fulfillment_failed<'a>(
            &'a self,
            _tenant_id: &'a str,
            _organization_id: Option<&'a str>,
            _owner_user_id: &'a str,
            order_id: &'a str,
            reason: &'a str,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, bool> {
            let mut contexts = self.contexts.lock().expect("contexts lock");
            let Some(context) = contexts.get_mut(order_id) else {
                return Box::pin(async { Ok(false) });
            };
            if context.already_fulfilled()
                || matches!(
                    context.fulfillment_status.as_str(),
                    "credit_started" | "compensating"
                )
            {
                return Box::pin(async { Ok(false) });
            }
            context.fulfillment_status = "failed".to_owned();
            self.failure_evidence
                .lock()
                .expect("failure evidence lock")
                .insert(order_id.to_owned(), reason.to_owned());
            Box::pin(async { Ok(true) })
        }

        fn release_account_value_fulfillment_reservation<'a>(
            &'a self,
            command: &'a FulfillAccountValueOrderCommand,
            _context: &'a AccountValueFulfillmentContext,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
            *self.release_calls.lock().expect("release lock") += 1;
            let mut contexts = self.contexts.lock().expect("contexts lock");
            if let Some(context) = contexts.get_mut(&command.order_id) {
                if matches!(
                    context.fulfillment_status.as_str(),
                    "processing" | "processing_membership_granted"
                ) {
                    context.fulfillment_status = "unfulfilled".to_owned();
                }
            }
            Box::pin(async { Ok(()) })
        }

        fn mark_account_value_credit_started<'a>(
            &'a self,
            _command: &'a FulfillAccountValueOrderCommand,
            context: &'a AccountValueFulfillmentContext,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, ()> {
            let mut contexts = self.contexts.lock().expect("contexts lock");
            let result = match contexts.get_mut(&context.order_id) {
                Some(current)
                    if current.fulfillment_status == "processing"
                        && (current.credit_intent.is_none()
                            || current.credit_intent == context.credit_intent) =>
                {
                    current.fulfillment_status = "credit_started".to_owned();
                    current.credit_intent = context.credit_intent.clone();
                    Ok(())
                }
                Some(current)
                    if current.fulfillment_status == "credit_started"
                        && current.credit_intent == context.credit_intent =>
                {
                    Ok(())
                }
                _ => Err(CommerceServiceError::conflict(
                    "account value credit intent could not be persisted",
                )),
            };
            Box::pin(async move { result })
        }

        fn claim_account_value_credit_compensation<'a>(
            &'a self,
            _command: &'a FulfillAccountValueOrderCommand,
            context: &'a AccountValueFulfillmentContext,
            recovery: Option<&'a AccountValueCreditRecovery>,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<
            'a,
            AccountValueCreditCompensationClaim,
        > {
            let mut contexts = self.contexts.lock().expect("contexts lock");
            let Some(current) = contexts.get_mut(&context.order_id) else {
                return Box::pin(async { Ok(AccountValueCreditCompensationClaim::InProgress) });
            };
            if current.already_fulfilled() {
                return Box::pin(async move {
                    Ok(AccountValueCreditCompensationClaim::AlreadyFulfilled)
                });
            }
            if current.fulfillment_status == "compensating"
                || (recovery.is_none() && current.credit_intent != context.credit_intent)
            {
                return Box::pin(
                    async move { Ok(AccountValueCreditCompensationClaim::InProgress) },
                );
            }
            current.fulfillment_status = "compensating".to_owned();
            if let Some(recovery) = recovery {
                if let Some(intent) = current.credit_intent.as_mut() {
                    intent.fencing_key = recovery.fencing_key.clone();
                }
            }
            Box::pin(async move { Ok(AccountValueCreditCompensationClaim::Claimed) })
        }

        fn mark_account_value_credit_compensated<'a>(
            &'a self,
            _command: &'a FulfillAccountValueOrderCommand,
            context: &'a AccountValueFulfillmentContext,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, AccountValueFulfillmentContext>
        {
            let mut contexts = self.contexts.lock().expect("contexts lock");
            let mut recovered = context.clone();
            recovered.fulfillment_status = "processing".to_owned();
            if let Some(intent) = recovered.credit_intent.as_mut() {
                let next_attempt = intent.attempt.saturating_add(1);
                intent.request_no = format!("{}:credit:{next_attempt}", intent.request_no);
                intent.idempotency_key =
                    format!("{}:credit:{next_attempt}", intent.idempotency_key);
            }
            if let Some(current) = contexts.get_mut(&context.order_id) {
                if current.already_fulfilled() {
                    let fulfilled = current.clone();
                    return Box::pin(async move { Ok(fulfilled) });
                }
                *current = recovered.clone();
            }
            Box::pin(async move { Ok(recovered) })
        }

        fn commit_account_value_fulfillment<'a>(
            &'a self,
            _command: FulfillAccountValueOrderCommand,
            context: &'a AccountValueFulfillmentContext,
        ) -> sdkwork_order_service::AccountValueFulfillmentFuture<'a, FulfillAccountValueOrderOutcome>
        {
            *self.commit_calls.lock().expect("commit lock") += 1;
            let mut contexts = self.contexts.lock().expect("contexts lock");
            let Some(current) = contexts.get_mut(&context.order_id) else {
                return Box::pin(async {
                    Err(CommerceServiceError::not_found(
                        "account value order was not found",
                    ))
                });
            };
            if current.already_fulfilled() {
                return Box::pin(
                    async move { Ok(FulfillAccountValueOrderOutcome::replayed(context)) },
                );
            }
            if current.fulfillment_status != "credit_started"
                || current.credit_intent != context.credit_intent
            {
                return Box::pin(async {
                    Err(CommerceServiceError::conflict(
                        "account value credit intent is no longer current",
                    ))
                });
            }
            current.fulfillment_status = "fulfilled".to_owned();
            self.failure_evidence
                .lock()
                .expect("failure evidence lock")
                .remove(&context.order_id);
            Box::pin(async move { Ok(FulfillAccountValueOrderOutcome::fulfilled(context)) })
        }
    }

    #[derive(Default)]
    struct MockAccountValueLedgerPort {
        applied: Mutex<Vec<AccountValueLedgerCommand>>,
        applied_keys: Mutex<Vec<String>>,
        attempts: Mutex<u32>,
        fail_next: Mutex<Option<String>>,
    }

    impl MockAccountValueLedgerPort {
        fn fail_next(&self, message: &str) {
            *self.fail_next.lock().expect("fail next lock") = Some(message.to_owned());
        }

        fn applied_commands(&self) -> usize {
            self.applied.lock().expect("applied lock").len()
        }

        fn attempts(&self) -> u32 {
            *self.attempts.lock().expect("attempts lock")
        }
    }

    impl AccountValueLedgerPort for MockAccountValueLedgerPort {
        fn apply_account_value_ledger_command<'a>(
            &'a self,
            command: AccountValueLedgerCommand,
        ) -> sdkwork_order_service::AccountValueFuture<'a, AccountValueLedgerOutcome> {
            *self.attempts.lock().expect("attempts lock") += 1;
            if let Some(message) = self.fail_next.lock().expect("fail next lock").take() {
                return Box::pin(async move {
                    Err(CommerceServiceError::provider_unavailable(message))
                });
            }
            Box::pin(async move {
                // Yield so a concurrent replay reaches the idempotency guard
                // before this credit records, mirroring the real ledger.
                tokio::task::yield_now().await;
                let mut applied_keys = self.applied_keys.lock().expect("applied keys lock");
                let replayed = applied_keys
                    .iter()
                    .any(|key| key == &command.idempotency_key);
                if !replayed {
                    applied_keys.push(command.idempotency_key.clone());
                    self.applied.lock().expect("applied lock").push(command);
                }
                Ok(AccountValueLedgerOutcome {
                    accepted: true,
                    replayed,
                    ledger_entry_id: Some("ledger-coupon-redemption-1".to_owned()),
                    account_effect_reference_id: None,
                })
            })
        }
    }

    struct MockRechargeCheckoutStore {
        fulfillment: Arc<MockAccountValueFulfillmentStore>,
        orders: Mutex<HashMap<String, CreateAccountRechargeOrderOutcome>>,
        create_attempts: Mutex<u32>,
        insert_calls: Mutex<u32>,
    }

    impl MockRechargeCheckoutStore {
        fn new(fulfillment: Arc<MockAccountValueFulfillmentStore>) -> Self {
            Self {
                fulfillment,
                orders: Mutex::new(HashMap::new()),
                create_attempts: Mutex::new(0),
                insert_calls: Mutex::new(0),
            }
        }

        fn insert_calls(&self) -> u32 {
            *self.insert_calls.lock().expect("insert calls lock")
        }

        fn create_attempts(&self) -> u32 {
            *self.create_attempts.lock().expect("create attempts lock")
        }
    }

    impl CommerceRechargeCheckoutStore for MockRechargeCheckoutStore {
        fn list_recharge_packages<'a>(
            &'a self,
            _query: RechargePackageListQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, RechargePackageListPage> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn load_recharge_settings<'a>(
            &'a self,
            _query: RechargeSettingsQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, RechargeSettingsSnapshot> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn create_points_recharge_order<'a>(
            &'a self,
            _command: CreatePointsRechargeOrderCommand,
        ) -> CommerceRechargeCheckoutFuture<'a, CreatePointsRechargeOrderOutcome> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn retrieve_checkout_status<'a>(
            &'a self,
            _query: CheckoutStatusQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, Option<CheckoutStatusSnapshot>> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn list_token_bank_plans<'a>(
            &'a self,
            _query: AccountValueCatalogListQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, TokenBankPlanListPage> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn create_account_recharge_order<'a>(
            &'a self,
            _command: CreateAccountRechargeOrderCommand,
        ) -> CommerceRechargeCheckoutFuture<'a, CreateAccountRechargeOrderOutcome> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn resolve_account_value_grant_amount<'a>(
            &'a self,
            _tenant_id: &'a str,
            _organization_id: Option<&'a str>,
            _subject: &'a str,
            _amount: &'a CommerceMoney,
            _currency_code: &'a str,
            _package_id: Option<&'a str>,
            _plan_code: Option<&'a str>,
        ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRechargePricing> {
            // One credit in micro-units: route tests assert the wire shape, not
            // the pricing rule (the repository owns that and covers it).
            Box::pin(async {
                let grant_amount = CommerceMoney::new("1000000")
                    .map_err(|error| CommerceServiceError::storage(error.to_string()))?;
                Ok(AccountValueRechargePricing {
                    grant_amount,
                    payable_amount: None,
                    payable_currency_code: None,
                    target_asset: None,
                })
            })
        }

        /// Emulates the unique `commerce_order` idempotency index: the first
        /// command for a key inserts, every later command returns the winner.
        fn create_coupon_recharge_order<'a>(
            &'a self,
            command: CreateCouponRechargeOrderCommand,
        ) -> CommerceRechargeCheckoutFuture<'a, CreateAccountRechargeOrderOutcome> {
            *self.create_attempts.lock().expect("create attempts lock") += 1;
            let mut orders = self.orders.lock().expect("orders lock");
            if let Some(existing) = orders.get(&command.idempotency_key) {
                let existing = existing.clone();
                return Box::pin(async move { Ok(existing) });
            }
            let outcome = CreateAccountRechargeOrderOutcome {
                success: true,
                order_id: command.order_id.clone(),
                order_no: command.order_no.clone(),
                out_trade_no: command.out_trade_no.clone(),
                subject: command.subject,
                target_asset: command.target_asset,
                amount: command.amount.clone(),
                grant_amount: command.grant_amount.clone(),
                currency_code: command.currency_code.clone(),
                provider_code: String::new(),
                payment_method: String::new(),
                payment_product: String::new(),
                status: "paid".to_owned(),
                next_action: "completed".to_owned(),
                cashier_url: String::new(),
                qr_code_payload: String::new(),
                request_payment_payload: None,
            };
            self.fulfillment.seed(AccountValueFulfillmentContext {
                city_code: None,
                order_id: command.order_id.clone(),
                order_no: command.order_no.clone(),
                subject: command.subject,
                target_asset: command.target_asset,
                order_status: "paid".to_owned(),
                fulfillment_status: "unfulfilled".to_owned(),
                payment_status: "succeeded".to_owned(),
                payment_attempt_status: "succeeded".to_owned(),
                grant_amount: command.grant_amount.clone(),
                asset_unit_code: command.target_asset.default_unit_code().to_owned(),
                coupon_code: Some(command.coupon_code.clone()),
                coupon_benefit: Some(command.benefit.clone()),
                credit_intent: None,
            });
            orders.insert(command.idempotency_key.clone(), outcome.clone());
            *self.insert_calls.lock().expect("insert calls lock") += 1;
            drop(orders);
            Box::pin(async move { Ok(outcome) })
        }

        fn load_account_value_order_by_idempotency<'a>(
            &'a self,
            _tenant_id: &'a str,
            _organization_id: Option<&'a str>,
            _owner_user_id: &'a str,
            idempotency_key: &'a str,
        ) -> CommerceRechargeCheckoutFuture<'a, Option<CreateAccountRechargeOrderOutcome>> {
            let outcome = self
                .orders
                .lock()
                .expect("orders lock")
                .get(idempotency_key)
                .cloned();
            Box::pin(async move { Ok(outcome) })
        }

        fn list_order_refund_requests<'a>(
            &'a self,
            _query: AccountValueRequestListQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestListPage> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn create_order_refund_request<'a>(
            &'a self,
            _command: CreateOrderRefundRequestCommand,
        ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestView> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn retrieve_order_refund_request<'a>(
            &'a self,
            _query: AccountValueRequestDetailQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, Option<AccountValueRequestView>> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn create_cash_withdrawal_request<'a>(
            &'a self,
            _command: CreateCashWithdrawalRequestCommand,
        ) -> CommerceRechargeCheckoutFuture<'a, AccountValueRequestView> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }

        fn retrieve_cash_withdrawal_request<'a>(
            &'a self,
            _query: AccountValueRequestDetailQuery,
        ) -> CommerceRechargeCheckoutFuture<'a, Option<AccountValueRequestView>> {
            Box::pin(async { Err(mock_store_unsupported()) })
        }
    }

    fn mock_store_unsupported() -> CommerceServiceError {
        CommerceServiceError::unsupported_capability(
            "mock coupon store only serves coupon redemptions",
        )
    }

    fn test_subject() -> AppRuntimeSubject {
        AppRuntimeSubject {
            tenant_id: "tenant-1".to_string(),
            organization_id: Some("org-1".to_string()),
            user_id: "user-1".to_string(),
        }
    }
}
