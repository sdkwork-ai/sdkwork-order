//! End-to-end order -> payment -> provider callback regressions against the real
//! order and payment baselines. The payment provider is an in-process adapter
//! with scripted outcomes; no request reaches a real PSP.
//!
//! Skips cleanly when `SDKWORK_DATABASE_TEST_POSTGRES_URL` is not configured.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};

use axum::body::Bytes;
use chrono::{Duration, SecondsFormat, Utc};
use sdkwork_contract_service::{CommerceMoney, CommerceServiceError};
use sdkwork_order_repository_sqlx::{
    PostgresCommerceOrderStore, PostgresCommerceRechargeStore,
};
use sdkwork_order_service::{
    AccountPointsCreditFuture, AccountPointsCreditPort, CancelOwnerOrderCommand,
    CreatePointsRechargeOrderCommand, DefaultRefundNotifyHandlerRegistry,
    NoopAccountValueLedgerPort,
    NoopAppTemplatePurchaseFulfillmentPort, NoopCouponRedemptionPort,
    NoopMembershipPurchaseFulfillmentPort, NoopPromotionDiscountPort,
    OwnerOrderSettlementPorts, PayOwnerOrderCommand, PayOwnerOrderCommandInput,
    PaymentRefundExecutionRequest, PaymentRefundExecutorPort, PaymentRefundPurpose,
    PointsRechargeCreditOutcome,
    PointsRechargeCreditRequest, UnavailablePhysicalGoodsFulfillmentPort,
    UnavailableVirtualGoodsFulfillmentPort,
};
use sdkwork_order_integration_payment::{
    run_payment_compensation_pass, PaymentCompensationPassConfig,
    PaymentCompensationRunSummary, StorePaymentNotifyPorts, StorePaymentRefundExecutorAdapter,
};
use sdkwork_payment_repository_sqlx::PostgresCommerceOwnerOrderPaymentStore;
use sdkwork_payment_providers::{
    CurrencyPolicy, PaymentAdapterFuture, PaymentAdapterOperation,
    PaymentCancelPaymentIntentRequest, PaymentCreateIntentRequest,
    PaymentNormalizedWebhookEvent, PaymentProviderAdapter, PaymentProviderCapabilities,
    PaymentProviderOperationOutcome, PaymentProviderRegistry, PaymentQueryPaymentIntentRequest,
    PaymentQueryRefundRequest, PaymentVerifyWebhookRequest, PaymentWebhookVerificationOutcome,
    ProviderCredentialBundle, ProviderError, RefundMode,
};
use sdkwork_routes_order_app_api::owner_order_payment_enrich::enriched_postgres_owner_order_payments;
use sdkwork_routes_order_app_api::{
    ProviderWebhookFramework, ProviderWebhookPorts, WebhookFamilyPolicy,
};
use serde_json::{json, Value};
use sqlx::postgres::{PgPool, PgPoolOptions};

const TENANT: &str = "910001";
const ORG: &str = "0";
const OWNER: &str = "order-regression-owner";
const CALLER_APP: &str = "deploy-app-regression";
const PROVIDER_APP_ID: &str = "wx-mock-app";
const PAYMENT_APP_ID: &str = "papp-mock";
const MERCHANT_ID: &str = "merchant-mock";
const PROVIDER_ACCOUNT_ID: &str = "pa-mock";

static INSTALL_CIPHER: Once = Once::new();

fn install_payment_cipher() {
    INSTALL_CIPHER.call_once(|| {
        let _ = sdkwork_payment_providers::install_payment_credential_cipher(Arc::new(
            sdkwork_payment_providers::LocalFilePaymentCredentialCipher::from_key_material(
                b"order-payment-regression-master-key".to_vec(),
            )
            .expect("regression credential cipher"),
        ));
    });
}

static MOCK_CAPABILITIES: PaymentProviderCapabilities = PaymentProviderCapabilities {
    provider_code: "wechat_pay",
    operations: &[
        PaymentAdapterOperation::CreatePaymentIntent,
        PaymentAdapterOperation::QueryPaymentIntent,
        PaymentAdapterOperation::CancelPaymentIntent,
        PaymentAdapterOperation::CreateRefund,
        PaymentAdapterOperation::QueryRefund,
        PaymentAdapterOperation::VerifyWebhook,
        PaymentAdapterOperation::NormalizeWebhook,
    ],
    products: &[
        "wechat_pay",
        "wechat_native",
        "wechat_jsapi",
        "wechat_h5",
        "wechat_app",
    ],
    currencies: CurrencyPolicy::AnyTwoDecimal,
    refund_mode: RefundMode::FullOrPartial,
};

static MOCK_ALIPAY_CAPABILITIES: PaymentProviderCapabilities = PaymentProviderCapabilities {
    provider_code: "alipay",
    operations: &[
        PaymentAdapterOperation::CreatePaymentIntent,
        PaymentAdapterOperation::QueryPaymentIntent,
        PaymentAdapterOperation::CancelPaymentIntent,
        PaymentAdapterOperation::CreateRefund,
        PaymentAdapterOperation::QueryRefund,
        PaymentAdapterOperation::VerifyWebhook,
        PaymentAdapterOperation::NormalizeWebhook,
    ],
    products: &["alipay", "alipay_wap", "alipay_qr", "alipay_app"],
    currencies: CurrencyPolicy::AnyTwoDecimal,
    refund_mode: RefundMode::FullOrPartial,
};

#[derive(Default)]
struct MockProviderState {
    create_calls: AtomicUsize,
    cancel_calls: AtomicUsize,
    query_calls: AtomicUsize,
    refund_calls: AtomicUsize,
    refund_known: AtomicBool,
    fail_refund: AtomicBool,
    fail_create: AtomicBool,
    reject_webhook: AtomicBool,
    query_status: Mutex<String>,
}

impl MockProviderState {
    fn set_query_status(&self, status: &str) {
        *self.query_status.lock().expect("query status lock") = status.to_owned();
    }
}

struct MockProvider {
    state: Arc<MockProviderState>,
    capabilities: &'static PaymentProviderCapabilities,
}

impl MockProvider {
    fn wechat(state: Arc<MockProviderState>) -> Self {
        Self {
            state,
            capabilities: &MOCK_CAPABILITIES,
        }
    }

    fn alipay(state: Arc<MockProviderState>) -> Self {
        Self {
            state,
            capabilities: &MOCK_ALIPAY_CAPABILITIES,
        }
    }

    fn provider_code(&self) -> &'static str {
        self.capabilities.provider_code
    }
}

fn operation_outcome(
    provider_code: &str,
    status: &str,
    id: &str,
) -> PaymentProviderOperationOutcome {
    PaymentProviderOperationOutcome {
        provider_code: provider_code.to_owned(),
        native_id: Some(id.to_owned()),
        raw_status: Some(status.to_owned()),
        payload: json!({ "status": status }),
    }
}

impl PaymentProviderAdapter for MockProvider {
    fn capabilities(&self) -> &'static PaymentProviderCapabilities {
        self.capabilities
    }

    fn create_payment_intent<'a>(
        &'a self,
        _request: PaymentCreateIntentRequest,
    ) -> PaymentAdapterFuture<'a, PaymentProviderOperationOutcome> {
        self.state.create_calls.fetch_add(1, Ordering::SeqCst);
        let failed = self.state.fail_create.load(Ordering::SeqCst);
        let provider_code = self.provider_code();
        Box::pin(async move {
            if failed {
                return Err(ProviderError::transport(
                    provider_code,
                    "mock provider rejected create_payment_intent",
                ));
            }
            let native_id = format!("mock-prepay-{provider_code}-1");
            let payload = if provider_code == "alipay" {
                json!({
                    "sdk_invoke_params": {
                        "orderStr": "mock-alipay-order-str",
                        "appId": "mock-alipay-app"
                    }
                })
            } else {
                json!({
                    "sdk_invoke_params": {
                        "appId": "wx-mock-app",
                        "timeStamp": "1",
                        "nonceStr": "mock-nonce",
                        "package": "prepay_id=mock-prepay-1",
                        "signType": "RSA",
                        "paySign": "mock-signature"
                    }
                })
            };
            Ok(PaymentProviderOperationOutcome {
                provider_code: provider_code.to_owned(),
                native_id: Some(native_id),
                raw_status: Some("pending".to_owned()),
                payload,
            })
        })
    }

    fn query_payment_intent<'a>(
        &'a self,
        _request: PaymentQueryPaymentIntentRequest,
    ) -> PaymentAdapterFuture<'a, PaymentProviderOperationOutcome> {
        self.state.query_calls.fetch_add(1, Ordering::SeqCst);
        let status = {
            let value = self.state.query_status.lock().expect("query status lock").clone();
            if value.is_empty() {
                "processing".to_owned()
            } else {
                value
            }
        };
        let provider_code = self.provider_code();
        Box::pin(async move {
            let mut outcome = operation_outcome(provider_code, &status, "mock-payment-1");
            if status.eq_ignore_ascii_case("success") {
                outcome.payload = json!({
                    "status": status,
                    "amount": { "total": 2999, "currency": "CNY" },
                });
            }
            Ok(outcome)
        })
    }

    fn cancel_payment_intent<'a>(
        &'a self,
        _request: PaymentCancelPaymentIntentRequest,
    ) -> PaymentAdapterFuture<'a, PaymentProviderOperationOutcome> {
        self.state.cancel_calls.fetch_add(1, Ordering::SeqCst);
        let provider_code = self.provider_code();
        Box::pin(async move { Ok(operation_outcome(provider_code, "closed", "mock-payment-1")) })
    }

    fn create_refund<'a>(
        &'a self,
        request: sdkwork_payment_providers::PaymentCreateRefundRequest,
    ) -> PaymentAdapterFuture<'a, PaymentProviderOperationOutcome> {
        self.state.refund_calls.fetch_add(1, Ordering::SeqCst);
        self.state.refund_known.store(true, Ordering::SeqCst);
        let failed = self.state.fail_refund.load(Ordering::SeqCst);
        let refund_no = request.refund_no.unwrap_or_else(|| "mock-refund".to_owned());
        let provider_code = self.provider_code();
        Box::pin(async move {
            let status = if failed { "closed" } else { "success" };
            Ok(operation_outcome(
                provider_code,
                status,
                &format!("mock-refund-{refund_no}"),
            ))
        })
    }

    fn query_refund<'a>(
        &'a self,
        _request: PaymentQueryRefundRequest,
    ) -> PaymentAdapterFuture<'a, PaymentProviderOperationOutcome> {
        let known = self.state.refund_known.load(Ordering::SeqCst);
        let provider_code = self.provider_code();
        let not_found_message = if provider_code == "alipay" {
            "HTTP 400: ACQ.TRADE_NOT_EXIST (mock refund not created yet)"
        } else {
            "HTTP 404: RESOURCE_NOT_EXISTS (mock refund not created yet)"
        };
        Box::pin(async move {
            if !known {
                return Err(ProviderError::transport(provider_code, not_found_message));
            }
            Ok(operation_outcome(provider_code, "success", "mock-refund-1"))
        })
    }

    fn verify_webhook<'a>(
        &'a self,
        _request: PaymentVerifyWebhookRequest,
    ) -> PaymentAdapterFuture<'a, PaymentWebhookVerificationOutcome> {
        let verified = !self.state.reject_webhook.load(Ordering::SeqCst);
        Box::pin(async move {
            Ok(PaymentWebhookVerificationOutcome {
                verified,
                provider_event_id: None,
            })
        })
    }

    fn normalize_webhook<'a>(
        &'a self,
        request: sdkwork_payment_providers::PaymentNormalizeWebhookRequest,
    ) -> PaymentAdapterFuture<'a, PaymentNormalizedWebhookEvent> {
        let provider_code = self.provider_code();
        Box::pin(async move {
            let payload: Value = serde_json::from_slice(&request.body).unwrap_or_else(|_| json!({}));
            let event_id = payload
                .get("eventId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let out_trade_no = payload
                .get("outTradeNo")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let payment_status = payload
                .get("paymentStatus")
                .or_else(|| payload.get("status"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let event_type = payment_status.as_ref().map(|status| {
                if provider_code == "alipay" {
                    status.clone()
                } else {
                    format!("payment.{status}")
                }
            });
            Ok(PaymentNormalizedWebhookEvent {
                provider_code: provider_code.to_owned(),
                event_type,
                provider_event_id: event_id,
                out_trade_no,
                payment_status,
                payload,
            })
        })
    }
}

struct RecordingPointsCreditPort {
    calls: Arc<AtomicUsize>,
}

impl AccountPointsCreditPort for RecordingPointsCreditPort {
    fn credit_points_recharge<'a>(
        &'a self,
        _request: PointsRechargeCreditRequest,
    ) -> AccountPointsCreditFuture<'a, PointsRechargeCreditOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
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

struct RegressionFixture {
    pool: PgPool,
    schema: String,
    state: Arc<MockProviderState>,
    registry: Arc<PaymentProviderRegistry>,
    credentials: ProviderCredentialBundle,
}

impl RegressionFixture {
    fn webhook_ports(&self, points_credit_calls: Arc<AtomicUsize>) -> ProviderWebhookPorts {
        ProviderWebhookPorts {
            credit_port: Arc::new(RecordingPointsCreditPort {
                calls: points_credit_calls,
            }),
            account_value_ledger_port: Arc::new(NoopAccountValueLedgerPort),
            coupon_redemption_port: Arc::new(NoopCouponRedemptionPort),
            membership_port: Arc::new(NoopMembershipPurchaseFulfillmentPort),
            app_template_port: Arc::new(NoopAppTemplatePurchaseFulfillmentPort),
            physical_goods_port: Arc::new(UnavailablePhysicalGoodsFulfillmentPort),
            virtual_goods_port: Arc::new(UnavailableVirtualGoodsFulfillmentPort),
            promotion_discount_port: Arc::new(NoopPromotionDiscountPort),
        }
    }

    fn notify_ports(&self) -> StorePaymentNotifyPorts {
        StorePaymentNotifyPorts::postgres(
            self.pool.clone(),
            self.credentials.clone(),
            self.registry.clone(),
        )
    }

    fn payment_store(&self) -> Arc<dyn sdkwork_routes_order_app_api::OwnerOrderPaymentStore> {
        enriched_postgres_owner_order_payments(
            self.pool.clone(),
            self.registry.clone(),
            self.credentials.clone(),
        )
    }

    async fn drop_schema(self) {
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP SCHEMA IF EXISTS {} CASCADE",
            self.schema
        )))
        .execute(&self.pool)
        .await;
    }
}

async fn connect_schema(base: &str, schema: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(4)
        .after_connect({
            let schema = schema.to_owned();
            move |connection, _| {
                let schema = schema.clone();
                Box::pin(async move {
                    sqlx::query(sqlx::AssertSqlSafe(format!(
                        "SET search_path TO {schema}, public"
                    )))
                    .execute(connection)
                    .await?;
                    Ok(())
                })
            }
        })
        .connect(base)
        .await
        .expect("connect order payment regression postgres")
}

async fn fixture(label: &str) -> Option<RegressionFixture> {
    let base = std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())?;
    install_payment_cipher();
    let schema = format!("order_pay_reg_{}_{}", std::process::id(), label);
    let pool = connect_schema(&base, &schema).await;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&pool)
    .await
    .expect("drop stale regression schema");
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&pool)
        .await
        .expect("create regression schema");
    sqlx::raw_sql(sqlx::AssertSqlSafe(include_str!(
        "../../../../sdkwork-payment/database/ddl/baseline/postgres/0001_payment_baseline.sql"
    )))
    .execute(&pool)
    .await
    .expect("apply payment baseline");
    sqlx::raw_sql(sqlx::AssertSqlSafe(include_str!(
        "../../../database/ddl/baseline/postgres/0001_order_baseline.sql"
    )))
    .execute(&pool)
    .await
    .expect("apply order baseline");

    let state = Arc::new(MockProviderState::default());
    let providers: [Arc<dyn PaymentProviderAdapter>; 2] = [
        Arc::new(MockProvider::wechat(state.clone())),
        Arc::new(MockProvider::alipay(state.clone())),
    ];
    let registry = Arc::new(PaymentProviderRegistry::from_adapters(providers));
    let credentials = ProviderCredentialBundle {
        stripe: None,
        alipay: None,
        wechat_pay: None,
        paypal: None,
        adyen: None,
        webhook_base_url: Some("https://pay.regression.test".to_owned()),
        test_support_registry: Some((*registry).clone()),
    };
    let fixture = RegressionFixture {
        pool,
        schema,
        state,
        registry,
        credentials,
    };
    seed_payment_route(&fixture.pool).await;
    Some(fixture)
}

async fn seed_payment_route(pool: &PgPool) {
    for sql in [
        "INSERT INTO commerce_payment_provider_account \
            (id, tenant_id, organization_id, account_no, provider_code, merchant_id, environment, \
             settlement_currency, secret_ref, status, metadata) \
         VALUES ('pa-mock', '910001', '0', 'account-mock', 'wechat_pay', 'merchant-mock', \
             'production', 'CNY', 'database:primary_secret', 'active', '{}'::jsonb)",
        "INSERT INTO commerce_payment_merchant \
            (id, tenant_id, organization_id, provider_account_id, provider_code, merchant_no, \
             account_mode, display_name, environment, status) \
         VALUES ('merchant-mock', '910001', '0', 'pa-mock', 'wechat_pay', 'merchant-mock', \
             'direct', 'Regression Merchant', 'production', 'active')",
        "INSERT INTO commerce_payment_app_identity \
            (id, tenant_id, organization_id, provider_code, provider_app_id, app_kind, \
             source_kind, source_id, display_name, status) \
         VALUES ('papp-mock', '910001', '0', 'wechat_pay', 'wx-mock-app', 'mobile_app', \
             'deploy_application', 'deploy-app-regression', 'Regression App', 'active')",
        "INSERT INTO commerce_payment_merchant_app_binding \
            (id, tenant_id, organization_id, app_identity_id, merchant_id, status, \
             confirmation_status, confirmed_at, confirmed_by) \
         VALUES ('binding-mock', '910001', '0', 'papp-mock', 'merchant-mock', 'active', \
             'confirmed', NOW(), 'regression')",
        "INSERT INTO commerce_payment_binding_product (binding_id, product_code, priority, status) \
         VALUES ('binding-mock', 'wechat_pay', 1, 'active')",
        "INSERT INTO commerce_payment_method \
            (id, tenant_id, organization_id, method_key, display_name, provider_code, status, \
             sort_order, scope, currency_code, idempotency_key) \
         VALUES ('method-mock', '910001', '0', 'wechat_pay', 'Mock WeChat Pay', 'wechat_pay', \
             'active', 1, 'tenant', 'CNY', 'method-mock-idem')",
        "INSERT INTO commerce_payment_channel \
            (id, tenant_id, organization_id, channel_no, provider_account_id, method_id, \
             provider_code, scene_code, currency_code, status, priority, sort_order) \
         VALUES ('channel-mock', '910001', '0', 'CH-MOCK', 'pa-mock', 'method-mock', \
             'wechat_pay', 'app', 'CNY', 'active', 1, 1)",
        "INSERT INTO commerce_payment_channel \
            (id, tenant_id, organization_id, channel_no, provider_account_id, method_id, \
             provider_code, scene_code, currency_code, status, priority, sort_order) \
         VALUES ('channel-mock-usd', '910001', '0', 'CH-MOCK-USD', 'pa-mock', 'method-mock', \
             'wechat_pay', 'app', 'USD', 'active', 2, 2)",
    ] {
        sqlx::query(sql).execute(pool).await.expect("seed payment route");
    }
}

async fn seed_recharge_package(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO commerce_recharge_package \
            (id, tenant_id, organization_id, external_id, package_no, sku_id, name, \
             price_amount, currency_code, bonus_points, discount, status, sort_weight, \
             request_no, idempotency_key, created_at, updated_at) \
         VALUES ('pkg-mock', '910001', '0', 1, 'pkg-mock', 'sku-mock', 'Regression recharge', \
             CAST('2999' AS NUMERIC), 'CNY', 0, 100, 'active', 1, 'req-pkg-mock', \
             'idem-pkg-mock', NOW(), NOW())",
    )
    .execute(pool)
    .await
    .expect("seed recharge package");
}

async fn seed_second_merchant(pool: &PgPool) {
    for sql in [
        "INSERT INTO commerce_payment_merchant \
            (id, tenant_id, organization_id, provider_account_id, provider_code, merchant_no, \
             account_mode, display_name, environment, status) \
         VALUES ('merchant-mock-2', '910001', '0', 'pa-mock', 'wechat_pay', 'merchant-mock-2', \
             'direct', 'Second Regression Merchant', 'production', 'active')",
        "INSERT INTO commerce_payment_merchant_app_binding \
            (id, tenant_id, organization_id, app_identity_id, merchant_id, status, \
             confirmation_status, confirmed_at, confirmed_by) \
         VALUES ('binding-mock-2', '910001', '0', 'papp-mock', 'merchant-mock-2', 'active', \
             'confirmed', NOW(), 'regression')",
        "INSERT INTO commerce_payment_binding_product (binding_id, product_code, priority, status) \
         VALUES ('binding-mock-2', 'wechat_pay', 1, 'active')",
    ] {
        sqlx::query(sql).execute(pool).await.expect("seed second merchant");
    }
}

async fn seed_channel_payment_identity(pool: &PgPool) {
    for sql in [
        "INSERT INTO commerce_payment_app_identity \
            (id, tenant_id, organization_id, provider_code, provider_app_id, app_kind, \
             source_kind, source_id, display_name, status) \
         VALUES ('papp-channel', '910001', '0', 'wechat_pay', 'wx-channel-app', \
             'official_account', 'iam_resource_account', 'iam-channel-account', \
             'Channel Identity', 'active')",
        "INSERT INTO commerce_payment_merchant_app_binding \
            (id, tenant_id, organization_id, app_identity_id, merchant_id, status, \
             confirmation_status, confirmed_at, confirmed_by) \
         VALUES ('binding-channel', '910001', '0', 'papp-channel', 'merchant-mock', \
             'active', 'confirmed', NOW(), 'regression')",
        "INSERT INTO commerce_payment_binding_product (binding_id, product_code, priority, status) \
         VALUES ('binding-channel', 'wechat_pay', 2, 'active')",
    ] {
        sqlx::query(sql).execute(pool).await.expect("seed channel identity");
    }
}

async fn seed_alipay_route(pool: &PgPool) {
    for sql in [
        "INSERT INTO commerce_payment_provider_account \
            (id, tenant_id, organization_id, account_no, provider_code, merchant_id, environment, \
             settlement_currency, secret_ref, status, metadata) \
         VALUES ('pa-alipay-mock', '910001', '0', 'account-alipay-mock', 'alipay', \
             'merchant-alipay-mock', 'production', 'CNY', 'database:primary_secret', \
             'active', '{}'::jsonb)",
        "INSERT INTO commerce_payment_method \
            (id, tenant_id, organization_id, method_key, display_name, provider_code, status, \
             sort_order, scope, currency_code, idempotency_key) \
         VALUES ('method-alipay-mock', '910001', '0', 'alipay', 'Mock Alipay', 'alipay', \
             'active', 2, 'tenant', 'CNY', 'method-alipay-mock-idem')",
        "INSERT INTO commerce_payment_channel \
            (id, tenant_id, organization_id, channel_no, provider_account_id, method_id, \
             provider_code, scene_code, currency_code, status, priority, sort_order) \
         VALUES ('channel-alipay-mock', '910001', '0', 'CH-ALIPAY-MOCK', 'pa-alipay-mock', \
             'method-alipay-mock', 'alipay', 'app', 'CNY', 'active', 1, 1)",
    ] {
        sqlx::query(sql).execute(pool).await.expect("seed alipay route");
    }
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn expires_iso() -> String {
    (Utc::now() + Duration::minutes(30)).to_rfc3339_opts(SecondsFormat::Micros, true)
}

async fn create_points_order(fix: &RegressionFixture) -> String {
    seed_recharge_package(&fix.pool).await;
    let id = "order-regression-points";
    let command = CreatePointsRechargeOrderCommand::new(
        TENANT,
        Some(ORG),
        OWNER,
        CommerceMoney::new("2999").expect("amount"),
        "CNY",
        "wechat_pay",
        id,
        "item-regression-points",
        "intent-regression-points",
        "attempt-regression-points",
        "NO-REGRESSION-POINTS",
        "TRADE-REGRESSION-POINTS",
        &now_iso(),
        &expires_iso(),
        "idem-regression-points",
        Some("pkg-mock"),
        None,
        Some("app"),
    )
    .expect("points recharge command");
    let store = PostgresCommerceRechargeStore::new(fix.pool.clone());
    let outcome = store
        .create_points_recharge_order(command)
        .await
        .expect("create points recharge order");
    assert!(outcome.success);
    outcome.order_id
}

async fn seed_payable_order(fix: &RegressionFixture, order_id: &str, subject: &str) {
    sqlx::query(
        "INSERT INTO commerce_order \
            (id, tenant_id, organization_id, owner_user_id, order_no, status, payment_status, \
             fulfillment_status, refund_status, subject, currency_code, request_no, \
             idempotency_key, created_at, updated_at, expired_at) \
         VALUES ($1, $2, $3, $4, $5, 'pending_payment', 'pending', 'unfulfilled', 'none', $6, \
             'CNY', $7, $8, NOW(), NOW(), CAST($9 AS TIMESTAMPTZ))",
    )
    .bind(order_id)
    .bind(TENANT)
    .bind(ORG)
    .bind(OWNER)
    .bind(format!("NO-{order_id}"))
    .bind(subject)
    .bind(format!("req-{order_id}"))
    .bind(format!("idem-order-{order_id}"))
    .bind(expires_iso())
    .execute(&fix.pool)
    .await
    .expect("seed payable order");
    sqlx::query(
        "INSERT INTO commerce_order_amount_breakdown \
            (id, tenant_id, organization_id, order_id, order_item_id, allocation_type, \
             original_amount, discount_amount, payable_amount, currency_code, created_at) \
         VALUES ($1, $2, $3, $4, NULL, 'order_total', CAST('2999' AS NUMERIC), \
             CAST('0' AS NUMERIC), CAST('2999' AS NUMERIC), 'CNY', NOW())",
    )
    .bind(format!("amount-{order_id}"))
    .bind(TENANT)
    .bind(ORG)
    .bind(order_id)
    .execute(&fix.pool)
    .await
    .expect("seed payable order amount");
}

async fn pay_order(
    fix: &RegressionFixture,
    order_id: &str,
    idempotency_key: &str,
) -> Result<sdkwork_order_service::PayOwnerOrderOutcome, CommerceServiceError> {
    pay_order_with_metadata(
        fix,
        order_id,
        idempotency_key,
        json!({
            "paymentCallerAppId": CALLER_APP,
            "openid": "mock-openid",
        }),
    )
    .await
}

async fn pay_order_with_metadata(
    fix: &RegressionFixture,
    order_id: &str,
    idempotency_key: &str,
    metadata: Value,
) -> Result<sdkwork_order_service::PayOwnerOrderOutcome, CommerceServiceError> {
    pay_order_with_metadata_and_method(fix, order_id, idempotency_key, "wechat_pay", metadata).await
}

async fn pay_order_with_metadata_and_method(
    fix: &RegressionFixture,
    order_id: &str,
    idempotency_key: &str,
    payment_method: &str,
    metadata: Value,
) -> Result<sdkwork_order_service::PayOwnerOrderOutcome, CommerceServiceError> {
    let command = PayOwnerOrderCommand::new(PayOwnerOrderCommandInput {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORG.to_owned()),
        owner_user_id: OWNER.to_owned(),
        order_id: order_id.to_owned(),
        payment_method: payment_method.to_owned(),
        payment_scene: Some("app".to_owned()),
        payment_attempt_callback_payload: None,
        payment_metadata: metadata,
        request_no: format!("req-{idempotency_key}"),
        idempotency_key: idempotency_key.to_owned(),
    })?;
    fix.payment_store().pay_owner_order(command).await
}

async fn run_compensation(
    fix: &RegressionFixture,
) -> (PaymentCompensationRunSummary, Arc<AtomicUsize>) {
    let payments = PostgresCommerceOwnerOrderPaymentStore::new(fix.pool.clone());
    let orders = PostgresCommerceOrderStore::new(fix.pool.clone());
    let recharge = PostgresCommerceRechargeStore::new(fix.pool.clone());
    let credit_calls = Arc::new(AtomicUsize::new(0));
    let credit = RecordingPointsCreditPort {
        calls: credit_calls.clone(),
    };
    let account_value_ledger = NoopAccountValueLedgerPort;
    let coupon = NoopCouponRedemptionPort;
    let membership = NoopMembershipPurchaseFulfillmentPort;
    let app_template = NoopAppTemplatePurchaseFulfillmentPort;
    let physical = UnavailablePhysicalGoodsFulfillmentPort;
    let virtual_goods = UnavailableVirtualGoodsFulfillmentPort;
    let promotion = NoopPromotionDiscountPort;
    let ports = OwnerOrderSettlementPorts {
        payment_store: &payments,
        order_state_store: &orders,
        recharge_store: &recharge,
        account_value_store: &recharge,
        credit_port: &credit,
        account_value_ledger_port: &account_value_ledger,
        coupon_redemption_port: &coupon,
        membership_port: &membership,
        app_template_port: &app_template,
        physical_goods_port: &physical,
        virtual_goods_port: &virtual_goods,
        promotion_discount_port: &promotion,
    };
    let config = PaymentCompensationPassConfig {
        tenant_id: Some(TENANT.to_owned()),
        organization_id: Some(ORG.to_owned()),
        batch_size: 50,
        min_age_seconds: 60,
    };
    let summary = run_payment_compensation_pass(&fix.pool, &fix.credentials, ports, &config)
        .await
        .expect("compensation pass");
    (summary, credit_calls)
}

async fn deliver_webhook(
    fix: &RegressionFixture,
    framework: &ProviderWebhookFramework,
    out_trade_no: &str,
    event_id: &str,
    status: &str,
) -> axum::http::StatusCode {
    deliver_webhook_response(fix, framework, out_trade_no, event_id, status)
        .await
        .0
}

async fn deliver_webhook_response(
    fix: &RegressionFixture,
    framework: &ProviderWebhookFramework,
    out_trade_no: &str,
    event_id: &str,
    status: &str,
) -> (axum::http::StatusCode, String) {
    deliver_webhook_amount_response(fix, framework, out_trade_no, event_id, status, 2999).await
}

async fn deliver_webhook_amount_response(
    fix: &RegressionFixture,
    framework: &ProviderWebhookFramework,
    out_trade_no: &str,
    event_id: &str,
    status: &str,
    amount_minor: i64,
) -> (axum::http::StatusCode, String) {
    deliver_webhook_provider_response(
        fix,
        framework,
        "wechat_pay",
        out_trade_no,
        event_id,
        status,
        amount_minor,
    )
    .await
}

async fn deliver_webhook_provider_response(
    fix: &RegressionFixture,
    framework: &ProviderWebhookFramework,
    provider_code: &str,
    out_trade_no: &str,
    event_id: &str,
    status: &str,
    amount_minor: i64,
) -> (axum::http::StatusCode, String) {
    let major_amount = format!("{}.{:02}", amount_minor / 100, amount_minor % 100);
    let body = Bytes::from(
        serde_json::to_vec(&json!({
            "eventId": event_id,
            "outTradeNo": out_trade_no,
            "paymentStatus": status,
            "providerEventId": event_id,
            "amount": { "total": amount_minor, "currency": "CNY" },
            "total_amount": major_amount,
        }))
        .expect("webhook body"),
    );
    let response = framework
        .receive(
            None,
            &fix.notify_ports(),
            provider_code,
            &[],
            &body,
            WebhookFamilyPolicy::All,
        )
        .await;
    let response_status = response.status();
    let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    (
        response_status,
        String::from_utf8_lossy(&response_body).into_owned(),
    )
}

#[tokio::test]
async fn points_recharge_order_pays_through_mock_provider_then_settles_once() {
    let Some(fix) = fixture("points_success").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-points-success")
        .await
        .expect("pay points recharge order");
    assert_eq!(
        outcome.payment_params.get("nextAction").map(String::as_str),
        Some("jsapi")
    );
    assert_eq!(outcome.payment_params.get("providerCode").map(String::as_str), Some("wechat_pay"));
    let replay = pay_order(&fix, &order_id, "pay-points-success")
        .await
        .expect("idempotent owner payment replay");
    assert_eq!(replay.payment_id, outcome.payment_id);
    assert_eq!(replay.out_trade_no, outcome.out_trade_no);

    let attempt: (String, String, String, String, String) = sqlx::query_as(
        "SELECT app_identity_id, provider_app_id, merchant_id, provider_account_id, payment_product \
         FROM commerce_payment_attempt WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("payment attempt snapshot");
    assert_eq!(attempt.0, PAYMENT_APP_ID);
    assert_eq!(attempt.1, PROVIDER_APP_ID);
    assert_eq!(attempt.2, MERCHANT_ID);
    assert_eq!(attempt.3, PROVIDER_ACCOUNT_ID);
    assert_eq!(attempt.4, "wechat_pay");
    assert!(fix.state.create_calls.load(Ordering::SeqCst) >= 1);

    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls.clone()),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    assert!(deliver_webhook(&fix, &framework, &outcome.out_trade_no, "evt-points-ok", "SUCCESS")
        .await
        .is_success());
    let fulfillment: (String, String, String) = sqlx::query_as(
        "SELECT status, payment_status, fulfillment_status FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after success");
    assert_eq!(fulfillment.1, "success");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 1);

    assert!(deliver_webhook(&fix, &framework, &outcome.out_trade_no, "evt-points-ok", "SUCCESS")
        .await
        .is_success());
    assert_eq!(
        credit_calls.load(Ordering::SeqCst),
        1,
        "redelivered provider success must not grant points twice"
    );
    assert!(deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-points-ok-new-event-id",
        "SUCCESS",
    )
    .await
    .is_success());
    assert_eq!(
        credit_calls.load(Ordering::SeqCst),
        1,
        "a second event id for the same paid attempt must not grant points twice"
    );
    fix.drop_schema().await;
}

#[tokio::test]
async fn provider_create_failure_leaves_the_order_payable_and_a_retry_succeeds() {
    let Some(fix) = fixture("create_retry").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    fix.state.fail_create.store(true, Ordering::SeqCst);
    let failed = pay_order(&fix, &order_id, "pay-points-retry").await;
    assert!(failed.is_err(), "provider failure must not report success");
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after provider failure");
    assert_ne!(payment_status, "success");

    fix.state.fail_create.store(false, Ordering::SeqCst);
    let retried = pay_order(&fix, &order_id, "pay-points-retry")
        .await
        .expect("same idempotent pay retry after provider recovery");
    assert_eq!(retried.order_id, order_id);
    assert_eq!(
        retried.payment_params.get("nextAction").map(String::as_str),
        Some("jsapi")
    );
    fix.drop_schema().await;
}

#[tokio::test]
async fn failed_provider_notification_does_not_fulfil_the_order() {
    let Some(fix) = fixture("notify_failed").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-points-failed")
        .await
        .expect("pay order");
    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls.clone()),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    let (status_code, response_body) = deliver_webhook_response(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-points-failed",
        "PAYERROR",
    )
    .await;
    assert!(
        status_code.is_success(),
        "failed notification should be acknowledged, got {status_code}: {response_body}"
    );
    let (payment_status, status): (String, String) = sqlx::query_as(
        "SELECT COALESCE(payment_status, ''), status FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after failed callback");
    assert_ne!(payment_status, "success");
    assert_ne!(status, "fulfilled");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 0);
    fix.drop_schema().await;
}

#[tokio::test]
async fn every_order_subject_can_enter_the_same_mock_provider_payment_flow() {
    let Some(fix) = fixture("order_subjects").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let subjects = [
        "product",
        "virtual_goods",
        "membership",
        "app_template",
        "account_recharge_package",
        "coupon_recharge",
        "local_service",
        "professional_service",
        "demand_claim",
        "token_bank_recharge",
        "token_bank_plan_purchase",
        "token_bank_plan_renewal",
        "points_recharge",
        "external",
        "unknown_subject",
    ];
    for (index, subject) in subjects.iter().enumerate() {
        let order_id = format!("order-subject-{index}");
        seed_payable_order(&fix, &order_id, subject).await;
        let outcome = pay_order(&fix, &order_id, &format!("pay-subject-{index}"))
            .await
            .unwrap_or_else(|error| panic!("pay order subject {subject}: {error:?}"));
        assert_eq!(outcome.order_id, order_id);
        assert_eq!(
            outcome.payment_params.get("nextAction").map(String::as_str),
            Some("jsapi"),
            "subject {subject} must reach the same mock provider checkout"
        );
        let snapshot: String = sqlx::query_scalar(
            "SELECT COALESCE(provider_app_id, '') FROM commerce_payment_attempt \
             WHERE order_id = $1 AND deleted_at IS NULL",
        )
        .bind(&order_id)
        .fetch_one(&fix.pool)
        .await
        .expect("subject payment snapshot");
        assert_eq!(snapshot, PROVIDER_APP_ID, "subject {subject} snapshot");
    }
    assert_eq!(
        fix.state.create_calls.load(Ordering::SeqCst),
        subjects.len(),
        "every order subject must call the mock provider exactly once at first payment"
    );
    fix.drop_schema().await;
}

#[tokio::test]
async fn cancelling_an_unpaid_order_closes_the_provider_attempt() {
    let Some(fix) = fixture("cancel_unpaid").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    pay_order(&fix, &order_id, "pay-cancel")
        .await
        .expect("pay order before cancel");
    let cancel = CancelOwnerOrderCommand::new(
        TENANT,
        Some(ORG),
        OWNER,
        &order_id,
        Some("regression buyer cancel"),
    )
    .expect("cancel command");
    fix.payment_store()
        .cancel_owner_order_payments(cancel.clone())
        .await
        .expect("cancel owner order payments");
    PostgresCommerceOrderStore::new(fix.pool.clone())
        .cancel_owner_order(cancel)
        .await
        .expect("cancel owner order");

    assert!(fix.state.cancel_calls.load(Ordering::SeqCst) >= 1);
    let (order_status, attempt_status): (String, String) = sqlx::query_as(
        "SELECT o.status, a.status FROM commerce_order o \
         JOIN commerce_payment_attempt a ON a.order_id = o.id \
         WHERE o.id = $1 AND a.deleted_at IS NULL",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order and attempt after cancel");
    assert_eq!(order_status, "cancelled");
    assert!(
        matches!(attempt_status.as_str(), "closed" | "canceled"),
        "provider attempt must be closed, got {attempt_status}"
    );
    fix.drop_schema().await;
}

#[tokio::test]
async fn rejected_webhook_signature_is_retried_and_only_the_verified_delivery_settles() {
    let Some(fix) = fixture("bad_signature").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-bad-signature")
        .await
        .expect("pay order");
    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls.clone()),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );

    fix.state.reject_webhook.store(true, Ordering::SeqCst);
    let rejected = deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-bad-signature",
        "SUCCESS",
    )
    .await;
    assert!(rejected.is_client_error(), "forged callback must be rejected: {rejected}");
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after forged callback");
    assert_eq!(payment_status, "pending");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 0);

    fix.state.reject_webhook.store(false, Ordering::SeqCst);
    assert!(deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-good-signature",
        "SUCCESS",
    )
    .await
    .is_success());
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after verified callback");
    assert_eq!(payment_status, "success");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 1);
    fix.drop_schema().await;
}

#[tokio::test]
async fn paid_order_refunds_through_the_mock_provider_idempotently() {
    let Some(fix) = fixture("refund_success").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-refund")
        .await
        .expect("pay order for refund");
    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    assert!(deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-refund-paid",
        "SUCCESS",
    )
    .await
    .is_success());

    let adapter = StorePaymentRefundExecutorAdapter::postgres_with_credentials(
        fix.pool.clone(),
        fix.credentials.clone(),
    );
    let request = PaymentRefundExecutionRequest {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORG.to_owned()),
        owner_user_id: OWNER.to_owned(),
        refund_request_id: "refund-regression-request".to_owned(),
        original_order_id: order_id.clone(),
        payment_attempt_id: None,
        purpose: PaymentRefundPurpose::OrderRefund,
        amount: CommerceMoney::new("500").expect("refund amount"),
        currency_code: "CNY".to_owned(),
        request_no: "refund-regression-request".to_owned(),
        idempotency_key: "refund-regression-idem".to_owned(),
    };
    let first = adapter
        .execute_provider_refund(request.clone())
        .await
        .expect("first refund");
    let replay = adapter
        .execute_provider_refund(request)
        .await
        .expect("replayed refund");
    assert!(first.accepted);
    assert_eq!(first.status, "succeeded");
    assert_eq!(first.provider_reference_id, replay.provider_reference_id);
    assert_eq!(replay.status, "succeeded");
    let refund_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_refund WHERE order_id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("refund count");
    assert_eq!(refund_count, 1);
    assert_eq!(fix.state.refund_calls.load(Ordering::SeqCst), 1);
    fix.drop_schema().await;
}

#[tokio::test]
async fn failed_refund_is_recorded_and_can_be_recovered_without_a_second_provider_submission() {
    let Some(fix) = fixture("refund_failure_recovery").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-refund-failure")
        .await
        .expect("pay order for failed refund");
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(Arc::new(AtomicUsize::new(0))),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    assert!(deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-refund-failure-paid",
        "SUCCESS",
    )
    .await
    .is_success());

    let adapter = StorePaymentRefundExecutorAdapter::postgres_with_credentials(
        fix.pool.clone(),
        fix.credentials.clone(),
    );
    let request = PaymentRefundExecutionRequest {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORG.to_owned()),
        owner_user_id: OWNER.to_owned(),
        refund_request_id: "refund-regression-failure".to_owned(),
        original_order_id: order_id.clone(),
        payment_attempt_id: None,
        purpose: PaymentRefundPurpose::OrderRefund,
        amount: CommerceMoney::new("500").expect("refund amount"),
        currency_code: "CNY".to_owned(),
        request_no: "refund-regression-failure".to_owned(),
        idempotency_key: "refund-regression-failure-idem".to_owned(),
    };
    fix.state.fail_refund.store(true, Ordering::SeqCst);
    let failed = adapter
        .execute_provider_refund(request.clone())
        .await
        .expect("provider rejected refund is a recorded outcome");
    assert!(failed.accepted);
    assert_eq!(failed.status, "failed");
    let failed_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_refund WHERE order_id = $1 AND status = 'failed'",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("failed refund count");
    assert_eq!(failed_count, 1);

    fix.state.fail_refund.store(false, Ordering::SeqCst);
    let recovered = adapter
        .execute_provider_refund(request)
        .await
        .expect("refund recovery through provider query");
    assert_eq!(recovered.status, "succeeded");
    assert_eq!(
        fix.state.refund_calls.load(Ordering::SeqCst),
        1,
        "recovery must resolve the existing provider refund, not submit a second one"
    );
    fix.drop_schema().await;
}

#[tokio::test]
async fn compensation_recovers_a_pending_payment_by_querying_the_mock_provider() {
    let Some(fix) = fixture("compensation_query").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    pay_order(&fix, &order_id, "pay-compensation")
        .await
        .expect("pay order before compensation");
    fix.state.set_query_status("success");
    sqlx::query(
        "UPDATE commerce_payment_attempt \
         SET created_at = NOW() - INTERVAL '5 minutes', \
             updated_at = NOW() - INTERVAL '5 minutes' \
         WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(&order_id)
    .execute(&fix.pool)
    .await
    .expect("age payment attempt for compensation");

    let (summary, credit_calls) = run_compensation(&fix).await;
    assert_eq!(summary.errors, 0);
    assert_eq!(summary.claimed_payment_attempts, 1);
    assert_eq!(summary.payment_events_applied, 1);
    assert!(fix.state.query_calls.load(Ordering::SeqCst) >= 1);
    assert_eq!(credit_calls.load(Ordering::SeqCst), 1);
    let (attempt_status, payment_status): (String, String) = sqlx::query_as(
        "SELECT a.status, o.payment_status FROM commerce_payment_attempt a \
         JOIN commerce_order o ON o.id = a.order_id \
         WHERE a.order_id = $1 AND a.deleted_at IS NULL",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("attempt and order after compensation");
    assert_eq!(attempt_status, "succeeded");
    assert_eq!(payment_status, "success");
    fix.drop_schema().await;
}

#[tokio::test]
async fn provider_success_with_the_wrong_amount_is_rejected_before_fulfilment() {
    let Some(fix) = fixture("wrong_amount").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-wrong-amount")
        .await
        .expect("pay order");
    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls.clone()),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    let (status, body) = deliver_webhook_amount_response(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-wrong-amount",
        "SUCCESS",
        100,
    )
    .await;
    assert!(
        status.is_success(),
        "wrong amount is acknowledged for forensics without settlement, got {status}: {body}"
    );
    let (webhook_status, last_error): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error FROM commerce_payment_webhook_event \
         WHERE payload -> 'normalized' ->> 'providerEventId' = 'evt-wrong-amount'",
    )
    .fetch_one(&fix.pool)
    .await
    .expect("wrong amount webhook event");
    assert_eq!(webhook_status, "dead");
    assert!(last_error
        .as_deref()
        .is_some_and(|error| error.contains("payment_amount_mismatch")));
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after wrong amount");
    assert_eq!(payment_status, "pending");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 0);
    fix.drop_schema().await;
}

#[tokio::test]
async fn expired_and_terminal_orders_never_reach_the_provider() {
    let Some(fix) = fixture("payable_guard").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    sqlx::query(
        "UPDATE commerce_order SET expired_at = NOW() - INTERVAL '1 minute' WHERE id = $1",
    )
    .bind(&order_id)
    .execute(&fix.pool)
    .await
    .expect("expire order");
    let expired = pay_order(&fix, &order_id, "pay-expired")
        .await
        .expect_err("expired order must be rejected");
    assert!(
        expired.message().contains("not pending payment"),
        "unexpected expired-order error: {expired:?}"
    );
    assert_eq!(fix.state.create_calls.load(Ordering::SeqCst), 0);

    sqlx::query(
        "UPDATE commerce_order \
         SET expired_at = CAST($2 AS TIMESTAMPTZ), status = 'paid', payment_status = 'success' \
         WHERE id = $1",
    )
    .bind(&order_id)
    .bind(expires_iso())
    .execute(&fix.pool)
    .await
    .expect("make order terminal");
    let terminal = pay_order(&fix, &order_id, "pay-terminal")
        .await
        .expect_err("terminal order must be rejected");
    assert!(
        terminal.message().contains("not pending payment"),
        "unexpected terminal-order error: {terminal:?}"
    );
    assert_eq!(fix.state.create_calls.load(Ordering::SeqCst), 0);
    fix.drop_schema().await;
}

#[tokio::test]
async fn multiple_merchants_require_an_explicit_merchant_selection() {
    let Some(fix) = fixture("merchant_ambiguity").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    seed_second_merchant(&fix.pool).await;
    let ambiguous_order = "order-ambiguous-merchant";
    seed_payable_order(&fix, ambiguous_order, "points_recharge").await;
    let ambiguous = pay_order(&fix, ambiguous_order, "pay-ambiguous")
        .await
        .expect_err("two active bindings for one product must be ambiguous");
    assert!(
        ambiguous.message().contains("multiple merchants")
            || ambiguous.message().contains("multiple"),
        "unexpected ambiguity error: {ambiguous:?}"
    );
    assert_eq!(fix.state.create_calls.load(Ordering::SeqCst), 0);

    let selected_order = "order-selected-merchant";
    seed_payable_order(&fix, selected_order, "points_recharge").await;
    pay_order_with_metadata(
        &fix,
        selected_order,
        "pay-selected-merchant",
        json!({
            "paymentCallerAppId": CALLER_APP,
            "paymentMerchantId": "merchant-mock-2",
        }),
    )
    .await
    .expect("explicit merchant selection must resolve the binding");
    let snapshot: (String, String) = sqlx::query_as(
        "SELECT merchant_id, provider_app_id FROM commerce_payment_attempt \
         WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(selected_order)
    .fetch_one(&fix.pool)
    .await
    .expect("selected merchant snapshot");
    assert_eq!(snapshot.0, "merchant-mock-2");
    assert_eq!(snapshot.1, PROVIDER_APP_ID);
    fix.drop_schema().await;
}

#[tokio::test]
async fn another_deploy_app_cannot_use_this_apps_payment_identity() {
    let Some(fix) = fixture("identity_ownership").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let denied = pay_order_with_metadata(
        &fix,
        &order_id,
        "pay-other-app",
        json!({
            "paymentCallerAppId": "another-deploy-app",
            "openid": "other-app-openid",
        }),
    )
    .await
    .expect_err("another Deploy application must not borrow this payment identity");
    assert!(
        denied.message().contains("association")
            || denied.message().contains("payment-app-to-merchant"),
        "unexpected ownership error: {denied:?}"
    );
    assert_eq!(fix.state.create_calls.load(Ordering::SeqCst), 0);
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after foreign-app payment attempt");
    assert_eq!(payment_status, "pending");
    fix.drop_schema().await;
}

#[tokio::test]
async fn callback_currency_mismatch_is_recorded_without_settlement() {
    let Some(fix) = fixture("wrong_currency").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = "order-wrong-currency";
    seed_payable_order(&fix, order_id, "points_recharge").await;
    for sql in [
        "UPDATE commerce_order SET currency_code = 'USD' WHERE id = 'order-wrong-currency'",
        "UPDATE commerce_order_amount_breakdown SET currency_code = 'USD' \
         WHERE order_id = 'order-wrong-currency'",
    ] {
        sqlx::query(sql).execute(&fix.pool).await.expect("switch order to USD");
    }
    let outcome = pay_order(&fix, order_id, "pay-wrong-currency")
        .await
        .expect("pay USD order");
    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls.clone()),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    let (status, body) = deliver_webhook_amount_response(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-wrong-currency",
        "SUCCESS",
        2999,
    )
    .await;
    assert!(status.is_success(), "unexpected status {status}: {body}");
    let (webhook_status, last_error): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error FROM commerce_payment_webhook_event \
         WHERE payload -> 'normalized' ->> 'providerEventId' = 'evt-wrong-currency'",
    )
    .fetch_one(&fix.pool)
    .await
    .expect("wrong currency webhook event");
    assert_eq!(webhook_status, "dead");
    assert!(
        last_error
            .as_deref()
            .is_some_and(|error| error.to_ascii_lowercase().contains("currency")),
        "expected a currency mismatch reason, got {last_error:?}"
    );
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("USD order after wrong-currency callback");
    assert_eq!(payment_status, "pending");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 0);
    fix.drop_schema().await;
}

#[tokio::test]
async fn refund_above_paid_amount_or_in_the_wrong_currency_never_reaches_the_provider() {
    let Some(fix) = fixture("refund_bounds").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-refund-bounds")
        .await
        .expect("pay order");
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(Arc::new(AtomicUsize::new(0))),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    assert!(deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-refund-bounds-paid",
        "SUCCESS",
    )
    .await
    .is_success());
    let adapter = StorePaymentRefundExecutorAdapter::postgres_with_credentials(
        fix.pool.clone(),
        fix.credentials.clone(),
    );
    let base = PaymentRefundExecutionRequest {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORG.to_owned()),
        owner_user_id: OWNER.to_owned(),
        refund_request_id: "refund-bounds-request".to_owned(),
        original_order_id: order_id.clone(),
        payment_attempt_id: None,
        purpose: PaymentRefundPurpose::OrderRefund,
        amount: CommerceMoney::new("3000").expect("over-refund amount"),
        currency_code: "CNY".to_owned(),
        request_no: "refund-bounds-request".to_owned(),
        idempotency_key: "refund-bounds-idem".to_owned(),
    };
    let over = adapter
        .execute_provider_refund(base.clone())
        .await
        .expect_err("refund above paid amount must be rejected");
    assert!(
        over.message().contains("refund"),
        "unexpected over-refund error: {over:?}"
    );
    let mut wrong_currency = base;
    wrong_currency.refund_request_id = "refund-wrong-currency".to_owned();
    wrong_currency.request_no = "refund-wrong-currency".to_owned();
    wrong_currency.idempotency_key = "refund-wrong-currency-idem".to_owned();
    wrong_currency.amount = CommerceMoney::new("500").expect("refund amount");
    wrong_currency.currency_code = "USD".to_owned();
    let currency = adapter
        .execute_provider_refund(wrong_currency)
        .await
        .expect_err("refund currency must match the captured currency");
    assert!(
        currency.message().contains("currency")
            || currency.message().contains("payment attempt"),
        "unexpected wrong-currency refund error: {currency:?}"
    );
    assert_eq!(fix.state.refund_calls.load(Ordering::SeqCst), 0);
    let refund_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_refund WHERE order_id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("refund count after rejected bounds");
    assert_eq!(refund_count, 0);
    fix.drop_schema().await;
}

#[tokio::test]
async fn compensation_leaves_a_pending_query_pending_and_cancels_a_closed_query() {
    let Some(fix_pending) = fixture("compensation_pending").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let pending_order = create_points_order(&fix_pending).await;
    pay_order(&fix_pending, &pending_order, "pay-compensation-pending")
        .await
        .expect("pay pending order");
    fix_pending.state.set_query_status("notpay");
    sqlx::query(
        "UPDATE commerce_payment_attempt \
         SET created_at = NOW() - INTERVAL '5 minutes', \
             updated_at = NOW() - INTERVAL '5 minutes' \
         WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(&pending_order)
    .execute(&fix_pending.pool)
    .await
    .expect("age pending attempt");
    let (pending_summary, pending_credit_calls) = run_compensation(&fix_pending).await;
    assert_eq!(pending_summary.errors, 0);
    assert_eq!(pending_summary.claimed_payment_attempts, 1);
    assert_eq!(pending_summary.payments_still_pending, 1);
    assert_eq!(pending_credit_calls.load(Ordering::SeqCst), 0);
    let pending_payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&pending_order)
    .fetch_one(&fix_pending.pool)
    .await
    .expect("pending order after compensation");
    assert_eq!(pending_payment_status, "pending");
    fix_pending.drop_schema().await;

    let Some(fix_closed) = fixture("compensation_closed").await else {
        return;
    };
    let closed_order = create_points_order(&fix_closed).await;
    pay_order(&fix_closed, &closed_order, "pay-compensation-closed")
        .await
        .expect("pay closing order");
    fix_closed.state.set_query_status("closed");
    sqlx::query(
        "UPDATE commerce_payment_attempt \
         SET created_at = NOW() - INTERVAL '5 minutes', \
             updated_at = NOW() - INTERVAL '5 minutes' \
         WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(&closed_order)
    .execute(&fix_closed.pool)
    .await
    .expect("age closing attempt");
    let (closed_summary, closed_credit_calls) = run_compensation(&fix_closed).await;
    assert_eq!(closed_summary.errors, 0);
    assert_eq!(closed_summary.claimed_payment_attempts, 1);
    assert_eq!(closed_credit_calls.load(Ordering::SeqCst), 0);
    let (attempt_status, order_status, payment_status): (String, String, String) = sqlx::query_as(
        "SELECT a.status, o.status, COALESCE(o.payment_status, '') \
         FROM commerce_payment_attempt a JOIN commerce_order o ON o.id = a.order_id \
         WHERE a.order_id = $1 AND a.deleted_at IS NULL",
    )
    .bind(&closed_order)
    .fetch_one(&fix_closed.pool)
    .await
    .expect("closed order after compensation");
    assert_eq!(attempt_status, "canceled");
    assert_eq!(order_status, "cancelled");
    assert_eq!(payment_status, "canceled");
    fix_closed.drop_schema().await;
}

#[tokio::test]
async fn caller_owned_deploy_identity_wins_over_a_channel_identity_for_the_same_merchant() {
    let Some(fix) = fixture("identity_priority").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    seed_channel_payment_identity(&fix.pool).await;
    let order_id = create_points_order(&fix).await;
    pay_order(&fix, &order_id, "pay-identity-priority")
        .await
        .expect("own Deploy identity must win over channel identity");
    let snapshot: (String, String) = sqlx::query_as(
        "SELECT app_identity_id, provider_app_id FROM commerce_payment_attempt \
         WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("priority snapshot");
    assert_eq!(snapshot.0, PAYMENT_APP_ID);
    assert_eq!(snapshot.1, PROVIDER_APP_ID);
    fix.drop_schema().await;
}

#[tokio::test]
async fn payment_product_not_bound_to_the_identity_is_rejected_before_provider_call() {
    let Some(fix) = fixture("unbound_product").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    sqlx::query(
        "UPDATE commerce_payment_binding_product SET status = 'inactive' \
         WHERE binding_id = 'binding-mock' AND product_code = 'wechat_pay'",
    )
    .execute(&fix.pool)
    .await
    .expect("disable bound product");
    let rejected = pay_order(&fix, &order_id, "pay-unbound-product")
        .await
        .expect_err("an inactive payment product binding must not be used");
    assert!(
        rejected.message().contains("association")
            || rejected.message().contains("payment-app-to-merchant"),
        "unexpected product-unbound error: {rejected:?}"
    );
    assert_eq!(fix.state.create_calls.load(Ordering::SeqCst), 0);
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("order after unbound product");
    assert_eq!(payment_status, "pending");
    fix.drop_schema().await;
}

#[tokio::test]
async fn partial_refunds_cannot_exceed_the_remaining_paid_amount_or_change_idempotency() {
    let Some(fix) = fixture("refund_remaining").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order(&fix, &order_id, "pay-refund-remaining")
        .await
        .expect("pay order");
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(Arc::new(AtomicUsize::new(0))),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    assert!(deliver_webhook(
        &fix,
        &framework,
        &outcome.out_trade_no,
        "evt-refund-remaining-paid",
        "SUCCESS",
    )
    .await
    .is_success());
    let adapter = StorePaymentRefundExecutorAdapter::postgres_with_credentials(
        fix.pool.clone(),
        fix.credentials.clone(),
    );
    let first_request = PaymentRefundExecutionRequest {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORG.to_owned()),
        owner_user_id: OWNER.to_owned(),
        refund_request_id: "refund-partial-first".to_owned(),
        original_order_id: order_id.clone(),
        payment_attempt_id: None,
        purpose: PaymentRefundPurpose::OrderRefund,
        amount: CommerceMoney::new("500").expect("partial amount"),
        currency_code: "CNY".to_owned(),
        request_no: "refund-partial-first".to_owned(),
        idempotency_key: "refund-partial-first-idem".to_owned(),
    };
    let first = adapter
        .execute_provider_refund(first_request.clone())
        .await
        .expect("first partial refund");
    assert_eq!(first.status, "succeeded");

    let mut changed = first_request;
    changed.amount = CommerceMoney::new("600").expect("changed amount");
    let changed_error = adapter
        .execute_provider_refund(changed)
        .await
        .expect_err("same idempotency key with a different amount must conflict");
    assert!(
        changed_error.message().contains("idempotency")
            || changed_error.message().contains("match"),
        "unexpected changed-idempotency error: {changed_error:?}"
    );

    let over_remaining = PaymentRefundExecutionRequest {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORG.to_owned()),
        owner_user_id: OWNER.to_owned(),
        refund_request_id: "refund-partial-over-remaining".to_owned(),
        original_order_id: order_id.clone(),
        payment_attempt_id: None,
        purpose: PaymentRefundPurpose::OrderRefund,
        amount: CommerceMoney::new("2500").expect("over remaining amount"),
        currency_code: "CNY".to_owned(),
        request_no: "refund-partial-over-remaining".to_owned(),
        idempotency_key: "refund-partial-over-remaining-idem".to_owned(),
    };
    let over = adapter
        .execute_provider_refund(over_remaining)
        .await
        .expect_err("a cumulative refund above the paid amount must conflict");
    assert!(
        over.message().contains("remaining") || over.message().contains("exceeds"),
        "unexpected cumulative-refund error: {over:?}"
    );
    let refund_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_refund WHERE order_id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("refund count after cumulative bound");
    assert_eq!(refund_count, 1);
    assert_eq!(fix.state.refund_calls.load(Ordering::SeqCst), 1);
    fix.drop_schema().await;
}

#[tokio::test]
async fn alipay_mock_provider_completes_payment_and_webhook_settlement() {
    let Some(fix) = fixture("alipay_provider").await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping regression");
        return;
    };
    seed_alipay_route(&fix.pool).await;
    let order_id = create_points_order(&fix).await;
    let outcome = pay_order_with_metadata_and_method(
        &fix,
        &order_id,
        "pay-alipay",
        "alipay",
        json!({ "paymentCallerAppId": CALLER_APP }),
    )
    .await
    .expect("pay via mock Alipay");
    assert_eq!(
        outcome.payment_params.get("providerCode").map(String::as_str),
        Some("alipay")
    );
    let attempt: (String, String) = sqlx::query_as(
        "SELECT provider_code, COALESCE(provider_account_id, '') \
         FROM commerce_payment_attempt WHERE order_id = $1 AND deleted_at IS NULL",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("alipay attempt snapshot");
    assert_eq!(attempt.0, "alipay");
    assert_eq!(attempt.1, "pa-alipay-mock");

    let credit_calls = Arc::new(AtomicUsize::new(0));
    let framework = ProviderWebhookFramework::new(
        fix.pool.clone(),
        fix.webhook_ports(credit_calls.clone()),
        sdkwork_order_service::default_payment_notify_handler_registry(),
        Arc::new(DefaultRefundNotifyHandlerRegistry::default()),
    );
    let (status, body) = deliver_webhook_provider_response(
        &fix,
        &framework,
        "alipay",
        &outcome.out_trade_no,
        "evt-alipay-success",
        "TRADE_SUCCESS",
        2999,
    )
    .await;
    assert!(status.is_success(), "alipay webhook failed: {status}: {body}");
    let payment_status: String = sqlx::query_scalar(
        "SELECT COALESCE(payment_status, '') FROM commerce_order WHERE id = $1",
    )
    .bind(&order_id)
    .fetch_one(&fix.pool)
    .await
    .expect("alipay order payment status");
    assert_eq!(payment_status, "success");
    assert_eq!(credit_calls.load(Ordering::SeqCst), 1);
    fix.drop_schema().await;
}
