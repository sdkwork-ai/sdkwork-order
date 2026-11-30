//! PostgreSQL-gated membership entitlement refund tests.
//!
//! A membership/subscription order has no account-value asset to hold: the
//! order refund workflow must bound the refund by the captured amount, let the
//! provider refund run first, and then compensate the membership entitlement
//! through `MembershipPurchaseRefundPort` with the same identity the PSP refund
//! webhook uses. The refund-request transition, the owner-order refund state and
//! the refund/entitlement audit events commit together.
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

const TENANT: &str = "tenant-membership-refund";
const ORGANIZATION: &str = "org-1";
const OWNER: &str = "user-1";

/// These tests share one tenant and deterministic order ids in a shared e2e
/// schema; their cleanup deletes overlapping rows, so they run serially.
static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct MembershipFixture {
    order_id: &'static str,
    request_id: &'static str,
    action: &'static str,
    seat_quantity: i64,
    paid_amount: i64,
}

const PURCHASE: MembershipFixture = MembershipFixture {
    order_id: "order-membership-refund-pg",
    request_id: "refund-membership-refund-pg",
    action: "purchase",
    seat_quantity: 1,
    paid_amount: 6500,
};

const ADD_SEATS: MembershipFixture = MembershipFixture {
    order_id: "order-membership-add-seats-pg",
    request_id: "refund-membership-add-seats-pg",
    action: "add_seats",
    seat_quantity: 3,
    paid_amount: 19_500,
};

async fn cleanup(pool: &PgPool, fixture: &MembershipFixture) {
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

async fn seed_membership_order(
    pool: &PgPool,
    fixture: &MembershipFixture,
) -> Result<(), sqlx::Error> {
    cleanup(pool, fixture).await;
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, payment_status,
             fulfillment_status, refund_status, subject, currency_code, membership_action,
             request_no, idempotency_key, created_at, paid_at, updated_at)
        VALUES
            ($1, $2, $3, $4, 'MB-REFUND-PG', 'paid', 'success', 'fulfilled', 'none',
             'membership', 'CNY', $5, 'MB-REFUND-PG-REQ', 'MB-REFUND-PG-IDEM',
             NOW(), NOW(), NOW())
        "#,
    )
    .bind(fixture.order_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(fixture.action)
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, organization_id, order_id, sku_id, sku_snapshot_json, title,
             quantity, unit_price_amount, total_amount, fulfillment_status, refund_status,
             created_at)
        VALUES
            ($1, $2, $3, $4, 'package-21', $5, 'Membership plan', $6,
             CAST($7 AS NUMERIC), CAST($8 AS NUMERIC), 'fulfilled',
             'none', NOW())
        "#,
    )
    .bind(format!("item-{}", fixture.order_id))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(fixture.order_id)
    .bind(
        serde_json::json!({
            "packageId": "21",
            "quantity": fixture.seat_quantity,
            "action": fixture.action,
        })
        .to_string(),
    )
    .bind(fixture.seat_quantity)
    .bind(fixture.paid_amount.to_string())
    .bind(fixture.paid_amount.to_string())
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type, original_amount,
             discount_amount, payable_amount, currency_code, created_at)
        VALUES
            ($1, $2, $3, $4, 'order_total', CAST($5 AS NUMERIC), 0,
             CAST($5 AS NUMERIC), 'CNY', NOW())
        "#,
    )
    .bind(format!("breakdown-{}", fixture.order_id))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(fixture.order_id)
    .bind(fixture.paid_amount.to_string())
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO commerce_payment_attempt
            (id, tenant_id, organization_id, owner_user_id, order_id, status, amount,
             currency_code, paid_at, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, 'succeeded', CAST($6 AS NUMERIC), 'CNY', NOW(), NOW(), NOW())
        "#,
    )
    .bind(format!("attempt-{}", fixture.order_id))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(fixture.order_id)
    .bind(fixture.paid_amount.to_string())
    .execute(pool)
    .await?;
    Ok(())
}

/// Seeds the provider refund the synchronous refund executor creates, keyed by
/// the deterministic execution idempotency key the refund request owns.
async fn seed_linked_provider_refund(
    pool: &PgPool,
    fixture: &MembershipFixture,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO commerce_refund
            (id, tenant_id, organization_id, order_id, payment_attempt_id, refund_no, amount,
             currency_code, status, request_no, idempotency_key, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, CAST($7 AS NUMERIC), 'CNY', 'succeeded', $8, $9, NOW(), NOW())
        "#,
    )
    .bind(provider_refund_id(fixture.request_id))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(fixture.order_id)
    .bind(format!("attempt-{}", fixture.order_id))
    .bind(provider_refund_no(fixture.request_id))
    .bind(fixture.paid_amount.to_string())
    .bind(format!("{}-req", provider_refund_id(fixture.request_id)))
    .bind(format!(
        "refund-request:payment-refund:{}",
        fixture.request_id
    ))
    .execute(pool)
    .await?;
    Ok(())
}

fn provider_refund_id(request_id: &str) -> String {
    format!("payment-refund-{request_id}")
}

fn provider_refund_no(request_id: &str) -> String {
    format!("RF-{request_id}")
}

fn refund_command(fixture: &MembershipFixture) -> CreateOrderRefundRequestCommand {
    let mut command = CreateOrderRefundRequestCommand::new(
        TENANT,
        Some(ORGANIZATION),
        OWNER,
        fixture.request_id,
        fixture.order_id,
        AccountValueAssetCode::Subscription,
        CommerceMoney::new(&fixture.paid_amount.to_string()).expect("paid amount"),
        "CNY",
        &format!("create-{}", fixture.request_id),
    )
    .expect("refund request command");
    command.request_no = format!("REQ-{}", fixture.request_id);
    command.reason_code = Some("member_request".to_owned());
    command
}

fn approve_command(fixture: &MembershipFixture) -> ReviewAccountValueRequestCommand {
    ReviewAccountValueRequestCommand::new(
        TENANT,
        Some(ORGANIZATION),
        AccountValueOrderSubject::RefundRequest,
        fixture.request_id,
        AccountValueRequestReviewAction::Approve,
        Some("operator_approved"),
        Some("approved by operator"),
        &format!("approve-{}", fixture.request_id),
        &format!("review:{}:approve", fixture.request_id),
    )
    .expect("review command")
}

async fn run_refund(
    pool: &PgPool,
    fixture: &MembershipFixture,
    membership: &RecordingMembershipRefundPort,
) -> Result<AccountValueRequestView, CommerceServiceError> {
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    execute_account_value_request_review(
        &store,
        &NoopLedgerPort,
        &FakeRefundExecutorPort,
        &NoopPayoutExecutorPort,
        &NoopInventoryPort,
        membership,
        &UnavailableCouponReversalPort,
        &UnavailableCouponRevokePort,
        approve_command(fixture),
    )
    .await
}

#[tokio::test]
async fn membership_purchase_refund_compensates_the_entitlement_once_after_the_provider_refund() {
    let _serial = TEST_LOCK.lock().await;
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_membership_order(&pool, &PURCHASE)
        .await
        .expect("seed membership order");
    seed_linked_provider_refund(&pool, &PURCHASE)
        .await
        .expect("seed linked provider refund");
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    store
        .create_order_refund_request(refund_command(&PURCHASE))
        .await
        .expect("membership refund request creation");

    let membership = RecordingMembershipRefundPort::default();
    let view = run_refund(&pool, &PURCHASE, &membership)
        .await
        .expect("membership refund execution");
    assert_eq!(view.status, "refunded");
    assert_eq!(
        view.provider_reference_id.as_deref(),
        Some(provider_refund_id(PURCHASE.request_id).as_str())
    );

    let commands = membership.commands();
    assert_eq!(commands.len(), 1, "entitlement compensation runs once");
    assert_eq!(
        commands[0].refund_id,
        provider_refund_id(PURCHASE.request_id)
    );
    assert_eq!(
        commands[0].refund_no,
        provider_refund_no(PURCHASE.request_id)
    );
    assert_eq!(commands[0].order_id, PURCHASE.order_id);
    assert_eq!(commands[0].amount, PURCHASE.paid_amount);
    assert_eq!(commands[0].currency_code, "CNY");
    assert_eq!(
        commands[0].idempotency_key,
        format!(
            "membership-refund:{}",
            provider_refund_id(PURCHASE.request_id)
        )
    );

    let request = sqlx::query(
        "SELECT status, provider_reference_id FROM commerce_order_refund_request WHERE id = $1",
    )
    .bind(PURCHASE.request_id)
    .fetch_one(&pool)
    .await
    .expect("refund request row");
    assert_eq!(request.try_get::<String, _>("status").unwrap(), "refunded");
    assert_eq!(
        request
            .try_get::<Option<String>, _>("provider_reference_id")
            .unwrap()
            .as_deref(),
        Some(provider_refund_id(PURCHASE.request_id).as_str())
    );
    let order_refund_status: String =
        sqlx::query_scalar("SELECT refund_status FROM commerce_order WHERE id = $1")
            .bind(PURCHASE.order_id)
            .fetch_one(&pool)
            .await
            .expect("order refund status");
    assert_eq!(order_refund_status, "refunded");
    assert_eq!(
        audit_event_count(&pool, PURCHASE.order_id, "refund_succeeded").await,
        1
    );
    assert_eq!(
        audit_event_count(&pool, PURCHASE.order_id, "entitlement_refund_succeeded").await,
        1
    );

    // A retried approval settles from the terminal request and never calls the
    // membership compensation again.
    let replay = run_refund(&pool, &PURCHASE, &membership)
        .await
        .expect("settled membership refund replay");
    assert_eq!(replay.status, "refunded");
    assert_eq!(membership.commands().len(), 1);
    assert_eq!(
        audit_event_count(&pool, PURCHASE.order_id, "entitlement_refund_succeeded").await,
        1
    );
    cleanup(&pool, &PURCHASE).await;
}

#[tokio::test]
async fn membership_add_seats_refund_resolves_the_basis_and_compensates_the_seat_order() {
    let _serial = TEST_LOCK.lock().await;
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_membership_order(&pool, &ADD_SEATS)
        .await
        .expect("seed add_seats order");
    seed_linked_provider_refund(&pool, &ADD_SEATS)
        .await
        .expect("seed linked provider refund");
    let store = PostgresCommerceRechargeStore::new(pool.clone());

    let basis = store
        .load_original_order_refund_basis(TENANT, Some(ORGANIZATION), ADD_SEATS.order_id)
        .await
        .expect("add_seats refund basis");
    match basis {
        OriginalOrderRefundBasis::PaidMembership(entitlement) => {
            assert_eq!(entitlement.paid_amount, ADD_SEATS.paid_amount);
            assert_eq!(entitlement.currency_code, "CNY");
            assert_eq!(entitlement.membership_action.as_deref(), Some("add_seats"));
            assert_eq!(entitlement.seat_quantity, Some(ADD_SEATS.seat_quantity));
        }
        other => panic!("add_seats order must resolve a paid membership basis, got {other:?}"),
    }

    store
        .create_order_refund_request(refund_command(&ADD_SEATS))
        .await
        .expect("add_seats refund request creation");
    let membership = RecordingMembershipRefundPort::default();
    let view = run_refund(&pool, &ADD_SEATS, &membership)
        .await
        .expect("add_seats refund execution");
    assert_eq!(view.status, "refunded");

    let commands = membership.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].order_id, ADD_SEATS.order_id);
    assert_eq!(commands[0].amount, ADD_SEATS.paid_amount);
    assert_eq!(
        commands[0].idempotency_key,
        format!(
            "membership-refund:{}",
            provider_refund_id(ADD_SEATS.request_id)
        )
    );
    cleanup(&pool, &ADD_SEATS).await;
}

#[tokio::test]
async fn membership_refund_creation_bounds_the_amount_and_requires_the_subscription_target() {
    let _serial = TEST_LOCK.lock().await;
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_membership_order(&pool, &PURCHASE)
        .await
        .expect("seed membership order");
    let store = PostgresCommerceRechargeStore::new(pool.clone());

    let mut partial = refund_command(&PURCHASE);
    partial.refund_request_id = "refund-membership-partial-pg".to_owned();
    partial.amount = CommerceMoney::new("6400").expect("amount");
    partial.idempotency_key = "create-membership-partial-pg".to_owned();
    let error = store
        .create_order_refund_request(partial)
        .await
        .expect_err("partial membership refund must be rejected at creation");
    assert_eq!(error.code(), "conflict");

    let mut wrong_asset = refund_command(&PURCHASE);
    wrong_asset.refund_request_id = "refund-membership-wrong-asset-pg".to_owned();
    wrong_asset.target_asset = AccountValueAssetCode::TokenBank;
    wrong_asset.idempotency_key = "create-membership-wrong-asset-pg".to_owned();
    let error = store
        .create_order_refund_request(wrong_asset)
        .await
        .expect_err("membership refund must target the subscription asset");
    assert_eq!(error.code(), "validation");

    cleanup(&pool, &PURCHASE).await;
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

#[derive(Default)]
struct RecordingMembershipRefundPort {
    commands: Mutex<Vec<MembershipPurchaseRefundCommand>>,
}

impl RecordingMembershipRefundPort {
    fn commands(&self) -> Vec<MembershipPurchaseRefundCommand> {
        self.commands
            .lock()
            .expect("membership commands lock")
            .clone()
    }
}

impl MembershipPurchaseRefundPort for RecordingMembershipRefundPort {
    fn compensate_paid_purchase<'a>(
        &'a self,
        command: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome> {
        self.commands
            .lock()
            .expect("membership commands lock")
            .push(command);
        Box::pin(async move {
            Ok(MembershipPurchaseRefundOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "compensated".to_owned(),
                compensation_id: "compensation-pg-1".to_owned(),
            })
        })
    }
}

struct FakeRefundExecutorPort;

impl PaymentRefundExecutorPort for FakeRefundExecutorPort {
    fn execute_provider_refund<'a>(
        &'a self,
        request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        let refund_id = provider_refund_id(&request.refund_request_id);
        Box::pin(async move {
            Ok(PaymentExecutorOutcome {
                accepted: true,
                replayed: false,
                provider_reference_id: Some(refund_id),
                status: "succeeded".to_owned(),
            })
        })
    }
}

struct NoopPayoutExecutorPort;

struct UnavailableCouponReversalPort;

impl CouponRedemptionReversalPort for UnavailableCouponReversalPort {
    fn reverse_coupon_redemption<'a>(
        &'a self,
        _request: CouponRedemptionReversalRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionReversalOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "paid membership refunds never reverse a coupon redemption",
            ))
        })
    }
}

struct UnavailableCouponRevokePort;

impl CouponSubscriptionRevokePort for UnavailableCouponRevokePort {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        _request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "paid membership refunds never revoke a coupon subscription",
            ))
        })
    }
}

impl PaymentPayoutExecutorPort for NoopPayoutExecutorPort {
    fn execute_provider_payout<'a>(
        &'a self,
        _request: PaymentPayoutExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "payout is not part of the membership refund test",
            ))
        })
    }
}

struct NoopLedgerPort;

impl AccountValueLedgerPort for NoopLedgerPort {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        _command: AccountValueLedgerCommand,
    ) -> AccountValueFuture<'a, AccountValueLedgerOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "membership refunds never touch the account ledger",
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
