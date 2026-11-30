//! PostgreSQL-gated coupon-granted subscription refund tests.
//!
//! A coupon redemption order (`subject = coupon_recharge`, item snapshot
//! `couponBenefit.kind = subscription`) captures no money: the coupon grants the
//! subscription itself. Refunding it must reverse the promotion coupon
//! redemption, reverse an order-side asset credit only when the benefit
//! credited one, revoke the membership coupon subscription and its grants, and
//! terminalize the refund request/owner order/audit in one transaction.
//!
//! The order repository owns the order tables; the promotion and membership
//! tables are owned by their own modules, so this suite asserts the exact
//! boundary calls (order, identity, reason) with recording fake ports. The real
//! promotion reversal SQL and membership revoke SQL are covered by their owning
//! repositories' live PostgreSQL suites.
//!
//! Requires `SDKWORK_DATABASE_TEST_POSTGRES_URL`; skips cleanly when unset.

use std::sync::Mutex;

use sdkwork_contract_service::{CommerceMoney, CommerceServiceError};
use sdkwork_order_repository_sqlx::{
    order_points_recharge_e2e_postgres_pool_from_env, PostgresCommerceRechargeStore,
};
use sdkwork_order_service::{
    execute_account_value_request_review, AccountValueAssetCode, AccountValueFuture,
    AccountValueLedgerCommand, AccountValueLedgerOutcome, AccountValueLedgerPort,
    AccountValueOrderSubject, AccountValueRequestExecutionStore, AccountValueRequestReviewAction,
    AccountValueRequestView, CouponRedemptionReversalOutcome, CouponRedemptionReversalPort,
    CouponRedemptionReversalRequest, CouponSubscriptionRevokeOutcome, CouponSubscriptionRevokePort,
    CouponSubscriptionRevokeRequest, CreateOrderRefundRequestCommand,
    MembershipPurchaseFulfillmentFuture, MembershipPurchaseRefundCommand,
    MembershipPurchaseRefundOutcome, MembershipPurchaseRefundPort, OriginalOrderRefundBasis,
    PaymentExecutorOutcome, PaymentPayoutExecutionRequest, PaymentPayoutExecutorPort,
    PaymentRefundExecutionRequest, PaymentRefundExecutorPort, PhysicalInventoryMutationOutcome,
    PhysicalInventoryReservationPort, PhysicalPurchaseFuture, ReleasePhysicalOrderInventoryRequest,
    ReservePhysicalOrderInventoryRequest, ReviewAccountValueRequestCommand,
};
use sqlx::{PgPool, Row};

const TENANT: &str = "tenant-coupon-refund";
const ORGANIZATION: &str = "org-1";
const OWNER: &str = "user-1";

/// These tests share one tenant and deterministic order ids in a shared e2e
/// schema; their cleanup deletes overlapping rows, so they run serially.
static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Copy)]
struct CouponFixture {
    order_id: &'static str,
    request_id: &'static str,
}

const REFUND: CouponFixture = CouponFixture {
    order_id: "order-coupon-refund-pg",
    request_id: "refund-coupon-refund-pg",
};

const PARTIAL: CouponFixture = CouponFixture {
    order_id: "order-coupon-refund-partial-pg",
    request_id: "refund-coupon-refund-partial-pg",
};

async fn cleanup(pool: &PgPool, fixture: &CouponFixture) {
    for statement in [
        "DELETE FROM commerce_order_refund_request WHERE original_order_id = $1",
        "DELETE FROM commerce_refund WHERE order_id = $1",
        "DELETE FROM commerce_order_event WHERE order_id = $1",
        "DELETE FROM commerce_payment_attempt WHERE order_id = $1",
        "DELETE FROM commerce_order_item WHERE order_id = $1",
        "DELETE FROM commerce_order_amount_breakdown WHERE order_id = $1",
        "DELETE FROM commerce_order WHERE id = $1",
    ] {
        let _ = sqlx::query(statement)
            .bind(fixture.order_id)
            .execute(pool)
            .await;
    }
}

/// Seeds a coupon-granted subscription order: the coupon redemption API creates
/// it with a zero captured amount, `payment_status = succeeded` (no provider
/// payment), and an item snapshot that proves the subscription coupon benefit.
async fn seed_coupon_order(pool: &PgPool, fixture: &CouponFixture) -> Result<(), sqlx::Error> {
    cleanup(pool, fixture).await;
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, payment_status,
             fulfillment_status, refund_status, subject, currency_code, request_no,
             idempotency_key, created_at, paid_at, updated_at)
        VALUES
            ($1, $2, $3, $4, 'CP-REFUND-PG', 'paid', 'succeeded', 'fulfilled', 'none',
             'coupon_recharge', 'CNY', 'CP-REFUND-PG-REQ', 'CP-REFUND-PG-IDEM',
             NOW(), NOW(), NOW())
        "#,
    )
    .bind(fixture.order_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, organization_id, order_id, sku_id, sku_snapshot_json, title,
             quantity, unit_price_amount, total_amount, fulfillment_status, refund_status,
             created_at)
        VALUES
            ($1, $2, $3, $4, 'coupon-SUB-1', $5, 'Coupon subscription', 1,
             0, 0, 'fulfilled', 'none', NOW())
        "#,
    )
    .bind(format!("item-{}", fixture.order_id))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(fixture.order_id)
    .bind(
        serde_json::json!({
            "subject": "coupon_recharge",
            "targetAsset": "subscription",
            "assetCode": "subscription",
            "grantAmount": "1000",
            "couponCode": "SUB-1",
            "couponBenefit": {
                "kind": "subscription",
                "targetAsset": "subscription",
                "productId": "product-1",
                "skuId": "sku-1",
                "packageId": 21,
                "period": "month",
                "durationDays": 30,
                "dailyQuota": 10,
                "totalQuota": 1000
            },
            "paymentRequired": false
        })
        .to_string(),
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type, original_amount,
             discount_amount, payable_amount, currency_code, created_at)
        VALUES
            ($1, $2, $3, $4, 'order_total', 0, 0, 0, 'CNY', NOW())
        "#,
    )
    .bind(format!("breakdown-{}", fixture.order_id))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(fixture.order_id)
    .execute(pool)
    .await?;
    Ok(())
}

fn refund_command(fixture: &CouponFixture, amount: &str) -> CreateOrderRefundRequestCommand {
    let mut command = CreateOrderRefundRequestCommand::new(
        TENANT,
        Some(ORGANIZATION),
        OWNER,
        fixture.request_id,
        fixture.order_id,
        AccountValueAssetCode::Subscription,
        CommerceMoney::new(amount).expect("refund amount"),
        "CNY",
        &format!("create-{}", fixture.request_id),
    )
    .expect("refund request command");
    command.request_no = format!("REQ-{}", fixture.request_id);
    command.reason_code = Some("member_request".to_owned());
    command
}

fn approve_command(
    fixture: &CouponFixture,
    action: AccountValueRequestReviewAction,
) -> ReviewAccountValueRequestCommand {
    ReviewAccountValueRequestCommand::new(
        TENANT,
        Some(ORGANIZATION),
        AccountValueOrderSubject::RefundRequest,
        fixture.request_id,
        action,
        Some("operator_approved"),
        Some("approved by operator"),
        &format!("{}-{}", action.as_str(), fixture.request_id),
        &format!("review:{}:{}", fixture.request_id, action.as_str()),
    )
    .expect("review command")
}

async fn run_refund(
    pool: &PgPool,
    fixture: &CouponFixture,
    coupon: &RecordingCouponReversalPort,
    revoke: &RecordingCouponRevokePort,
    action: AccountValueRequestReviewAction,
) -> Result<AccountValueRequestView, CommerceServiceError> {
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    execute_account_value_request_review(
        &store,
        &UnavailableLedgerPort,
        &UnavailableRefundExecutorPort,
        &NoopPayoutExecutorPort,
        &NoopInventoryPort,
        &NoopMembershipRefundPort,
        coupon,
        revoke,
        approve_command(fixture, action),
    )
    .await
}

#[tokio::test]
async fn coupon_granted_subscription_refund_reverses_coupon_and_revokes_subscription_once() {
    let _serial = TEST_LOCK.lock().await;
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_coupon_order(&pool, &REFUND)
        .await
        .expect("seed coupon order");
    let store = PostgresCommerceRechargeStore::new(pool.clone());

    let basis = store
        .load_original_order_refund_basis(TENANT, Some(ORGANIZATION), REFUND.order_id)
        .await
        .expect("coupon refund basis");
    match basis {
        OriginalOrderRefundBasis::CouponGrantedSubscription(entitlement) => {
            assert_eq!(entitlement.paid_amount, 0);
            assert_eq!(entitlement.currency_code, "CNY");
        }
        other => panic!("coupon order must resolve a coupon-granted basis, got {other:?}"),
    }

    store
        .create_order_refund_request(refund_command(&REFUND, "0"))
        .await
        .expect("coupon refund request creation");

    let coupon = RecordingCouponReversalPort::default();
    let revoke = RecordingCouponRevokePort::default();
    let view = run_refund(
        &pool,
        &REFUND,
        &coupon,
        &revoke,
        AccountValueRequestReviewAction::Approve,
    )
    .await
    .expect("coupon-granted subscription refund execution");
    assert_eq!(view.status, "refunded");
    assert_eq!(
        view.provider_reference_id.as_deref(),
        Some(REFUND.request_id),
        "a zero-captured coupon refund settles on the refund request identity"
    );

    let reversals = coupon.commands();
    assert_eq!(reversals.len(), 1, "promotion reversal runs once");
    assert_eq!(reversals[0].order_id, REFUND.order_id);
    assert_eq!(
        reversals[0].idempotency_key,
        format!("coupon-redemption-reversal:{}", REFUND.request_id)
    );
    assert_eq!(
        reversals[0].request_no, "CP-REFUND-PG-REQ",
        "the owning-module request number is the original order's request number"
    );

    let revokes = revoke.commands();
    assert_eq!(revokes.len(), 1, "membership revoke runs once");
    assert_eq!(revokes[0].order_id, REFUND.order_id);
    assert_eq!(
        revokes[0].idempotency_key,
        format!("membership-coupon-revoke:{}", REFUND.request_id)
    );
    assert_eq!(revokes[0].request_no, "CP-REFUND-PG-REQ");

    let request = sqlx::query(
        "SELECT status, provider_reference_id FROM commerce_order_refund_request WHERE id = $1",
    )
    .bind(REFUND.request_id)
    .fetch_one(&pool)
    .await
    .expect("refund request row");
    assert_eq!(request.try_get::<String, _>("status").unwrap(), "refunded");
    assert_eq!(
        request
            .try_get::<Option<String>, _>("provider_reference_id")
            .unwrap()
            .as_deref(),
        Some(REFUND.request_id)
    );
    let order_refund_status: String =
        sqlx::query_scalar("SELECT refund_status FROM commerce_order WHERE id = $1")
            .bind(REFUND.order_id)
            .fetch_one(&pool)
            .await
            .expect("order refund status");
    assert_eq!(order_refund_status, "refunded");
    assert_eq!(
        audit_event_count(&pool, REFUND.order_id, "refund_succeeded").await,
        1
    );
    assert_eq!(
        audit_event_count(&pool, REFUND.order_id, "entitlement_refund_succeeded").await,
        1
    );

    let payload: String = sqlx::query_scalar(
        "SELECT payload_json FROM commerce_order_event WHERE order_id = $1 AND event_type = 'entitlement_refund_succeeded'",
    )
    .bind(REFUND.order_id)
    .fetch_one(&pool)
    .await
    .expect("entitlement audit payload");
    let payload: serde_json::Value = serde_json::from_str(&payload).expect("audit payload json");
    assert_eq!(payload["refundKind"], "coupon_granted_subscription");
    assert_eq!(payload["couponReversal"]["userCouponId"], "coupon-wallet-1");
    assert_eq!(payload["couponReversal"]["restoredStatus"], "voided");
    assert_eq!(
        payload["couponReversal"]["subscriptionId"],
        "subscription-coupon-1"
    );
    assert_eq!(payload["couponReversal"]["revokedGrantCount"], 2);
    assert_eq!(payload["couponReversal"]["assetReversed"], false);

    // A retried approval settles from the terminal request and never calls the
    // promotion reversal or the membership revoke again.
    let replay = run_refund(
        &pool,
        &REFUND,
        &coupon,
        &revoke,
        AccountValueRequestReviewAction::Retry,
    )
    .await
    .expect("settled coupon refund replay");
    assert_eq!(replay.status, "refunded");
    assert_eq!(coupon.commands().len(), 1);
    assert_eq!(revoke.commands().len(), 1);
    assert_eq!(
        audit_event_count(&pool, REFUND.order_id, "entitlement_refund_succeeded").await,
        1
    );
    cleanup(&pool, &REFUND).await;
}

#[tokio::test]
async fn coupon_refund_membership_failure_stays_resumable_and_records_the_applied_facts() {
    let _serial = TEST_LOCK.lock().await;
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_coupon_order(&pool, &PARTIAL)
        .await
        .expect("seed coupon order");
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    store
        .create_order_refund_request(refund_command(&PARTIAL, "0"))
        .await
        .expect("coupon refund request creation");

    let coupon = RecordingCouponReversalPort::default();
    let failing_revoke = RecordingCouponRevokePort::with_failure();
    let error = run_refund(
        &pool,
        &PARTIAL,
        &coupon,
        &failing_revoke,
        AccountValueRequestReviewAction::Approve,
    )
    .await
    .expect_err("membership revoke failure must fail closed");
    assert_eq!(error.message(), "membership coupon revoke failed");
    assert_eq!(coupon.commands().len(), 1, "promotion reversal already ran");

    let request_status: String =
        sqlx::query_scalar("SELECT status FROM commerce_order_refund_request WHERE id = $1")
            .bind(PARTIAL.request_id)
            .fetch_one(&pool)
            .await
            .expect("refund request status");
    assert_eq!(
        request_status, "provider_refund_processing",
        "the request must stay resumable, never refunded"
    );
    let order_refund_status: String =
        sqlx::query_scalar("SELECT refund_status FROM commerce_order WHERE id = $1")
            .bind(PARTIAL.order_id)
            .fetch_one(&pool)
            .await
            .expect("order refund status");
    assert_ne!(order_refund_status, "refunded");
    assert_eq!(
        audit_event_count(&pool, PARTIAL.order_id, "entitlement_refund_succeeded").await,
        0
    );
    assert_eq!(
        audit_event_count(&pool, PARTIAL.order_id, "entitlement_refund_progress").await,
        1
    );
    let progress_payload: String = sqlx::query_scalar(
        "SELECT payload_json FROM commerce_order_event WHERE order_id = $1 AND event_type = 'entitlement_refund_progress'",
    )
    .bind(PARTIAL.order_id)
    .fetch_one(&pool)
    .await
    .expect("progress audit payload");
    let progress_payload: serde_json::Value =
        serde_json::from_str(&progress_payload).expect("progress payload json");
    assert_eq!(progress_payload["stage"], "membership_coupon_revoke_failed");
    assert_eq!(
        progress_payload["couponReversal"]["userCouponId"],
        "coupon-wallet-1"
    );

    // Retry resumes on the same owning-module identities and settles once.
    let retry_revoke = RecordingCouponRevokePort::default();
    let view = run_refund(
        &pool,
        &PARTIAL,
        &coupon,
        &retry_revoke,
        AccountValueRequestReviewAction::Retry,
    )
    .await
    .expect("coupon refund retry");
    assert_eq!(view.status, "refunded");
    let reversals = coupon.commands();
    assert_eq!(reversals.len(), 2);
    assert_eq!(
        reversals[1].idempotency_key, reversals[0].idempotency_key,
        "the retry replays the promotion reversal identity"
    );
    assert_eq!(
        retry_revoke.commands()[0].idempotency_key,
        format!("membership-coupon-revoke:{}", PARTIAL.request_id)
    );
    assert_eq!(
        audit_event_count(&pool, PARTIAL.order_id, "entitlement_refund_succeeded").await,
        1
    );
    assert_eq!(
        audit_event_count(&pool, PARTIAL.order_id, "entitlement_refund_progress").await,
        1,
        "the progress evidence is written once per stage"
    );
    cleanup(&pool, &PARTIAL).await;
}

#[tokio::test]
async fn coupon_refund_creation_bounds_the_captured_amount_and_requires_the_subscription_target() {
    let _serial = TEST_LOCK.lock().await;
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_coupon_order(&pool, &REFUND)
        .await
        .expect("seed coupon order");
    let store = PostgresCommerceRechargeStore::new(pool.clone());

    let mut partial = refund_command(&REFUND, "1");
    partial.refund_request_id = "refund-coupon-partial-pg".to_owned();
    partial.idempotency_key = "create-coupon-partial-pg".to_owned();
    let error = store
        .create_order_refund_request(partial)
        .await
        .expect_err("a coupon refund must equal the captured amount exactly");
    assert_eq!(error.code(), "conflict");

    let mut wrong_asset = refund_command(&REFUND, "0");
    wrong_asset.refund_request_id = "refund-coupon-wrong-asset-pg".to_owned();
    wrong_asset.target_asset = AccountValueAssetCode::TokenBank;
    wrong_asset.idempotency_key = "create-coupon-wrong-asset-pg".to_owned();
    let error = store
        .create_order_refund_request(wrong_asset)
        .await
        .expect_err("a coupon refund must target the subscription asset");
    assert_eq!(error.code(), "validation");

    cleanup(&pool, &REFUND).await;
}

async fn audit_event_count(pool: &PgPool, order_id: &str, event_type: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_event WHERE order_id = $1 AND event_type = $2",
    )
    .bind(order_id)
    .bind(event_type)
    .fetch_one(pool)
    .await
    .unwrap_or(0)
}

/// Records the promotion-owned reversal requests the refund workflow issues.
#[derive(Default)]
struct RecordingCouponReversalPort {
    commands: Mutex<Vec<CouponRedemptionReversalRequest>>,
}

impl RecordingCouponReversalPort {
    fn commands(&self) -> Vec<CouponRedemptionReversalRequest> {
        self.commands.lock().expect("coupon commands lock").clone()
    }
}

impl CouponRedemptionReversalPort for RecordingCouponReversalPort {
    fn reverse_coupon_redemption<'a>(
        &'a self,
        request: CouponRedemptionReversalRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionReversalOutcome> {
        self.commands
            .lock()
            .expect("coupon commands lock")
            .push(request.clone());
        Box::pin(async move {
            Ok(CouponRedemptionReversalOutcome {
                order_id: request.order_id,
                user_coupon_id: "coupon-wallet-1".to_owned(),
                coupon_code: "SUB-1".to_owned(),
                restored_status: "voided".to_owned(),
                restored_quantity: 1,
                benefit_kind: Some("subscription".to_owned()),
                granted_asset: Some(AccountValueAssetCode::Subscription),
                granted_amount: Some(CommerceMoney::new("1000").expect("granted amount")),
                granted_currency_code: None,
                replayed: false,
            })
        })
    }
}

/// Records the membership-owned revoke requests the refund workflow issues.
#[derive(Default)]
struct RecordingCouponRevokePort {
    commands: Mutex<Vec<CouponSubscriptionRevokeRequest>>,
    failure: Option<CommerceServiceError>,
}

impl RecordingCouponRevokePort {
    fn with_failure() -> Self {
        Self {
            commands: Mutex::new(Vec::new()),
            failure: Some(CommerceServiceError::conflict(
                "membership coupon revoke failed",
            )),
        }
    }

    fn commands(&self) -> Vec<CouponSubscriptionRevokeRequest> {
        self.commands.lock().expect("revoke commands lock").clone()
    }
}

impl CouponSubscriptionRevokePort for RecordingCouponRevokePort {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome> {
        self.commands
            .lock()
            .expect("revoke commands lock")
            .push(request);
        Box::pin(async move {
            if let Some(error) = self.failure.clone() {
                return Err(error);
            }
            Ok(CouponSubscriptionRevokeOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "revoked".to_owned(),
                revocation_id: "revocation-pg-1".to_owned(),
                subscription_id: "subscription-coupon-1".to_owned(),
                revoked_grant_count: 2,
            })
        })
    }
}

/// A coupon-granted refund must not place or settle any account hold.
struct UnavailableLedgerPort;

impl AccountValueLedgerPort for UnavailableLedgerPort {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        _command: AccountValueLedgerCommand,
    ) -> AccountValueFuture<'a, AccountValueLedgerOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "coupon-granted subscription refunds never touch the account ledger",
            ))
        })
    }
}

/// A zero-captured coupon order has no money to refund at the provider.
struct UnavailableRefundExecutorPort;

impl PaymentRefundExecutorPort for UnavailableRefundExecutorPort {
    fn execute_provider_refund<'a>(
        &'a self,
        _request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "a zero-captured coupon order moves no provider money",
            ))
        })
    }
}

struct NoopPayoutExecutorPort;

impl PaymentPayoutExecutorPort for NoopPayoutExecutorPort {
    fn execute_provider_payout<'a>(
        &'a self,
        _request: PaymentPayoutExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "payout is not part of the coupon refund test",
            ))
        })
    }
}

struct NoopMembershipRefundPort;

impl MembershipPurchaseRefundPort for NoopMembershipRefundPort {
    fn compensate_paid_purchase<'a>(
        &'a self,
        _command: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "a coupon-granted refund compensates through the revoke port",
            ))
        })
    }
}

#[derive(Default)]
struct NoopInventoryPort;

impl PhysicalInventoryReservationPort for NoopInventoryPort {
    fn reserve_physical_order_inventory<'a>(
        &'a self,
        _request: ReservePhysicalOrderInventoryRequest,
    ) -> PhysicalPurchaseFuture<'a, PhysicalInventoryMutationOutcome> {
        Box::pin(async move {
            Ok(PhysicalInventoryMutationOutcome {
                accepted: true,
                replayed: true,
            })
        })
    }

    fn release_physical_order_inventory<'a>(
        &'a self,
        _request: ReleasePhysicalOrderInventoryRequest,
    ) -> PhysicalPurchaseFuture<'a, PhysicalInventoryMutationOutcome> {
        Box::pin(async move {
            Ok(PhysicalInventoryMutationOutcome {
                accepted: true,
                replayed: true,
            })
        })
    }

    fn restock_consumed_order_inventory<'a>(
        &'a self,
        _request: ReleasePhysicalOrderInventoryRequest,
    ) -> PhysicalPurchaseFuture<'a, PhysicalInventoryMutationOutcome> {
        Box::pin(async move {
            Ok(PhysicalInventoryMutationOutcome {
                accepted: true,
                replayed: true,
            })
        })
    }

    fn sweep_expired_inventory_reservations<'a>(
        &'a self,
        _limit: i64,
    ) -> PhysicalPurchaseFuture<'a, i64> {
        Box::pin(async move { Ok(0) })
    }
}
