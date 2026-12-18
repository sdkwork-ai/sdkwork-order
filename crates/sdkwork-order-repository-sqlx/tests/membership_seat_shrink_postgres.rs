//! Live-PostgreSQL contract for paid team seat shrink orchestration.
//!
//! Run:
//! `SDKWORK_DATABASE_TEST_POSTGRES_URL=... cargo test -p
//! sdkwork-order-repository-sqlx --test membership_seat_shrink_postgres -- --ignored --test-threads=1`

use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_repository_sqlx::PostgresCommerceMembershipOrderStore;
use sdkwork_order_service::{
    membership_seat_shrink_refund_psp_idempotency_key, membership_seat_shrink_refund_request_id,
    AccountValueFuture, CreateMembershipSeatShrinkRequestCommand, MembershipSeatShrinkFuture,
    MembershipSeatShrinkPort, MembershipSeatShrinkReceipt, MembershipSeatShrinkRequest,
    PaymentExecutorOutcome, PaymentRefundExecutionRequest, PaymentRefundExecutorPort,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;

static SCHEMA_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const TENANT: &str = "100001";
const ORGANIZATION: &str = "900001";
const OWNER: &str = "42";
const REQUESTED_AT: &str = "2028-01-11T00:00:00.000000Z";

fn database_url() -> String {
    std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL").unwrap_or_else(|_| {
        "postgresql://sdkwork_ai_dev:sdkworkdev123@127.0.0.1:5432/sdkwork_ai_dev".to_owned()
    })
}

async fn isolated_pool() -> PgPool {
    let url = database_url();
    let schema = format!(
        "order_membership_shrink_{}_{}_{}",
        std::process::id(),
        SCHEMA_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        chrono::Utc::now().timestamp_micros()
    );
    let admin = PgPool::connect(url.trim())
        .await
        .expect("connect test database");
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .expect("create isolated schema");
    let options = PgConnectOptions::from_str(url.trim())
        .expect("parse database URL")
        .options([("search_path", schema.as_str())]);
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .expect("connect isolated schema");
    sqlx::raw_sql(include_str!(
        "../../../database/ddl/baseline/postgres/0001_order_baseline.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply order baseline");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/postgres/0038_membership_team_term_quote.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply order team quote migration");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/postgres/0039_membership_seat_shrink_requests.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply order seat shrink migration");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/postgres/0040_membership_seat_shrink_refund_execution.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply order seat shrink refund execution migration");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/postgres/0041_membership_seat_shrink_multi_period.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply order seat shrink multi-period refund migration");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-payment/database/ddl/baseline/postgres/0001_payment_baseline.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply payment baseline for captured payment evidence");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-membership/database/ddl/baseline/postgres/0001_membership_baseline.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership baseline for paid-order evidence");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-membership/database/migrations/postgres/0004_membership_team_seats.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership team seats migration");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-membership/database/migrations/postgres/0005_membership_team_organization_binding.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership organization binding migration");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-membership/database/migrations/postgres/0017_membership_team_term.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership team term migration");
    pool
}

#[derive(Default)]
struct FakeShrinkPort {
    calls: Mutex<Vec<MembershipSeatShrinkRequest>>,
    fail_next: AtomicBool,
    obligations_at_call: Mutex<Vec<i64>>,
    pool: Option<PgPool>,
    previous_seats: AtomicI64,
}

impl FakeShrinkPort {
    fn with_pool(pool: PgPool) -> Self {
        Self {
            pool: Some(pool),
            calls: Mutex::new(Vec::new()),
            fail_next: AtomicBool::new(false),
            obligations_at_call: Mutex::new(Vec::new()),
            previous_seats: AtomicI64::new(10),
        }
    }
}

impl MembershipSeatShrinkPort for FakeShrinkPort {
    fn shrink_team_subscription<'a>(
        &'a self,
        command: MembershipSeatShrinkRequest,
    ) -> MembershipSeatShrinkFuture<'a, MembershipSeatShrinkReceipt> {
        Box::pin(async move {
            if let Some(pool) = &self.pool {
                let count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation WHERE tenant_id = $1",
                )
                .bind(TENANT)
                .fetch_one(pool)
                .await
                .expect("observe refund obligations before membership commit");
                self.obligations_at_call
                    .lock()
                    .expect("obligation observations lock")
                    .push(count);
            }
            self.calls
                .lock()
                .expect("shrink port calls lock")
                .push(command.clone());
            if self.fail_next.swap(false, Ordering::Relaxed) {
                return Err(CommerceServiceError::storage(
                    "simulated membership shrink commit failure",
                ));
            }
            let previous_seats = self.previous_seats.load(Ordering::Relaxed);
            Ok(MembershipSeatShrinkReceipt {
                shrink_id: Some("membership-shrink-receipt-1".to_owned()),
                subscription_id: command.subscription_id,
                previous_seats,
                occupied_seats: 4,
                floor_seats: 3,
                target_seats: command.target_seats,
                version: command.expected_version + 1,
                accepted_at: command.accepted_at,
                replayed: false,
                no_op: command.target_seats == previous_seats,
                credit_cap_posting_id: None,
                handling_ref: command.handling_ref.clone(),
                future_periods: command.future_periods.clone(),
            })
        })
    }
}

#[derive(Default)]
struct FakeRefundExecutorPort {
    calls: Mutex<Vec<PaymentRefundExecutionRequest>>,
    fail_next_ambiguous: AtomicBool,
    processing_next: AtomicBool,
    deterministic_failure: AtomicBool,
    fail_on_call: AtomicU64,
}

impl FakeRefundExecutorPort {
    fn calls(&self) -> Vec<PaymentRefundExecutionRequest> {
        self.calls
            .lock()
            .expect("refund executor calls lock")
            .clone()
    }
}

impl PaymentRefundExecutorPort for FakeRefundExecutorPort {
    fn execute_provider_refund<'a>(
        &'a self,
        request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        Box::pin(async move {
            let call_number = {
                let mut calls = self.calls.lock().expect("refund executor calls lock");
                calls.push(request.clone());
                calls.len() as u64
            };
            if self.fail_on_call.load(Ordering::Relaxed) == call_number {
                return Err(CommerceServiceError::unsupported_capability(
                    "simulated deterministic PSP rejection on a later paid order line",
                ));
            }
            if self.fail_next_ambiguous.swap(false, Ordering::Relaxed) {
                return Err(CommerceServiceError::storage(
                    "simulated ambiguous PSP timeout",
                ));
            }
            if self.deterministic_failure.swap(false, Ordering::Relaxed) {
                return Err(CommerceServiceError::unsupported_capability(
                    "simulated deterministic PSP rejection",
                ));
            }
            let reference = format!("psp-refund-{}", request.refund_request_id);
            let status = if self.processing_next.swap(false, Ordering::Relaxed) {
                "processing"
            } else {
                "succeeded"
            };
            Ok(PaymentExecutorOutcome {
                accepted: true,
                replayed: false,
                provider_reference_id: Some(reference),
                status: status.to_owned(),
            })
        })
    }
}

async fn seed_paid_team_order(
    pool: &PgPool,
    order_id: &str,
    subscription_id: &str,
    period_id: &str,
    prior_refund_minor: &str,
) {
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, paid_at, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, 'paid', 'membership', 'CNY', 'succeeded',
             '2028-01-01T00:00:10.000000Z', '2028-01-01T00:00:00.000000Z',
             '2028-01-01T00:00:00.000000Z')
        "#,
    )
    .bind(order_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(format!("order-no-{order_id}"))
    .execute(pool)
    .await
    .expect("seed paid membership order");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type,
             original_amount, discount_amount, payable_amount, currency_code, created_at)
        VALUES
            ($1, $2, $3, $4, 'order_total', 10000, 0, 10000, 'CNY', NOW())
        "#,
    )
    .bind(format!("breakdown-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("seed paid order total snapshot");
    sqlx::query(
        r#"
        INSERT INTO commerce_payment_attempt
            (id, tenant_id, organization_id, owner_user_id, payment_intent_id, order_id,
             payment_method, provider_code, out_trade_no, amount, currency_code, status,
             provider_transaction_id, idempotency_key, created_at, updated_at, deleted_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, 'wechat_pay', 'sandbox', $7, 10000, 'CNY', 'succeeded',
             $8, $9, NOW(), NOW(), NULL)
        "#,
    )
    .bind(format!("attempt-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(format!("intent-{order_id}"))
    .bind(order_id)
    .bind(format!("trade-{order_id}"))
    .bind(format!("provider-txn-{order_id}"))
    .bind(format!("attempt-key-{order_id}"))
    .execute(pool)
    .await
    .expect("seed captured payment attempt");
    sqlx::query(
        r#"
        INSERT INTO membership_subscription
            (id, tenant_id, organization_id, category, subscription_no, subject_type, subject_id,
             owner_user_id, plan_id, package_id, current_period_id, source_order_id, status,
             starts_at, expires_at, seats_purchased, seats_used, organization_binding_status,
             created_at, updated_at)
        VALUES
            ($1, $2, $3, 'token', $4, 'organization', $3,
             $5, 'plan-team', 'package-team', $6, $7, 'active',
             '2028-01-01T00:00:00.000000Z', '2028-01-31T00:00:00.000000Z',
             10, 4, 'bound', NOW(), NOW())
        "#,
    )
    .bind(subscription_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(format!("sub-no-{subscription_id}"))
    .bind(OWNER)
    .bind(period_id)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("seed paid team subscription");
    sqlx::query(
        r#"
        INSERT INTO membership_period
            (id, tenant_id, organization_id, category, period_no, subscription_id, subject_type,
             subject_id, plan_id, starts_at, ends_at, status, source_order_id, created_at, updated_at)
        VALUES
            ($1, $2, $3, 'token', $4, $5, 'organization', $3, 'plan-team',
             '2028-01-01T00:00:00.000000Z', '2028-01-31T00:00:00.000000Z',
             'active', $6, NOW(), NOW())
        "#,
    )
    .bind(period_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(format!("period-no-{period_id}"))
    .bind(subscription_id)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("seed paid team period");
    sqlx::query(
        r#"
        INSERT INTO membership_team_term
            (id, uuid, tenant_id, organization_id, subscription_id, period_id,
             source_order_id, source_order_line_id, source_requested_at,
             seat_unit_price_minor, currency_code, seat_floor, seat_ceiling,
             pricing_source, captured_at, version, created_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, $7, $8,
             '2028-01-01T00:00:00.000000Z', 1000, 'CNY', 3, 200,
             'test_snapshot', '2028-01-01T00:00:00.000000Z', 1, NOW())
        "#,
    )
    .bind(format!("term-{period_id}"))
    .bind(format!("term-uuid-{period_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(subscription_id)
    .bind(period_id)
    .bind(order_id)
    .bind(format!("line-{order_id}"))
    .execute(pool)
    .await
    .expect("seed frozen team term");
    sqlx::query(
        r#"
        INSERT INTO membership_purchase_fulfillment
            (id, tenant_id, organization_id, owner_user_id, order_id, order_no, action,
             package_id, seats, paid_amount, currency_code, subscription_id, period_id,
             request_no, idempotency_key, paid_at, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, 'purchase', 701, 10, 10000, 'CNY',
             $7, $8, $9, $10, '2028-01-01T00:00:10.000000Z', NOW(), NOW())
        "#,
    )
    .bind(format!("fulfillment-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(order_id)
    .bind(format!("order-no-{order_id}"))
    .bind(subscription_id)
    .bind(period_id)
    .bind(format!("request-{order_id}"))
    .bind(format!("fulfillment-key-{order_id}"))
    .execute(pool)
    .await
    .expect("seed paid team fulfillment");
    if prior_refund_minor != "0" {
        sqlx::query(
            r#"
            INSERT INTO commerce_order_refund_request
                (id, tenant_id, organization_id, request_no, original_order_id,
                 owner_user_id, target_asset, amount, currency_code, status,
                 idempotency_key, created_at, updated_at)
            VALUES
                ($1, $2, $3, $4, $5, $6, 'cash', CAST($7 AS NUMERIC), 'CNY', 'completed',
                 $8, NOW(), NOW())
            "#,
        )
        .bind(format!("prior-refund-{order_id}"))
        .bind(TENANT)
        .bind(ORGANIZATION)
        .bind(format!("refund-no-{order_id}"))
        .bind(order_id)
        .bind(OWNER)
        .bind(prior_refund_minor)
        .bind(format!("refund-key-{order_id}"))
        .execute(pool)
        .await
        .expect("seed prior nonfailed refund");
    }
}

fn command(
    subscription_id: &str,
    target: i64,
    key: &str,
    at: &str,
) -> CreateMembershipSeatShrinkRequestCommand {
    CreateMembershipSeatShrinkRequestCommand {
        tenant_id: TENANT.to_owned(),
        organization_id: Some(ORGANIZATION.to_owned()),
        owner_user_id: OWNER.to_owned(),
        subscription_id: subscription_id.to_owned(),
        expected_version: 0,
        target_seats: target,
        idempotency_key: key.to_owned(),
        requested_at: at.to_owned(),
    }
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn paid_seat_shrink_freezes_partial_refund_after_membership_and_replays_without_duplicates() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-1",
        "sub-shrink-1",
        "period-shrink-1",
        "1000",
    )
    .await;
    let store = PostgresCommerceMembershipOrderStore::new(pool.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    let first = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-1", 6, "shrink-request-1", REQUESTED_AT),
            &port,
        )
        .await
        .expect("create partial refund obligation after membership shrink");
    assert_eq!(first.status, "refund_obligation_pending");
    assert_eq!(first.subscription_version_after, 1);
    assert_eq!(
        first.membership_shrink_id.as_deref(),
        Some("membership-shrink-receipt-1")
    );
    let quote = first.refund_quote.as_ref().expect("frozen refund quote");
    assert_eq!(quote.paid_amount_minor, 10_000);
    assert_eq!(quote.prior_refunds_minor, 1_000);
    assert_eq!(quote.refundable_before_minor, 9_000);
    assert_eq!(quote.removed_seats, 4);
    assert_eq!(quote.previous_seats, 10);
    assert_eq!(quote.target_seats, 6);
    assert_eq!(quote.remaining_micros, 20 * 86_400 * 1_000_000);
    assert_eq!(quote.period_micros, 30 * 86_400 * 1_000_000);
    assert_eq!(quote.quoted_refund_minor, 2_400);
    assert!(quote.quoted_refund_minor <= quote.paid_amount_minor - quote.prior_refunds_minor);
    assert_eq!(first.refund_status.as_deref(), Some("pending_psp"));
    assert_eq!(
        port.obligations_at_call
            .lock()
            .expect("obligation observations lock")
            .as_slice(),
        &[0],
        "refund obligation must not exist before the membership receipt"
    );
    let psp_calls: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_refund_request WHERE original_order_id = 'source-order-1'",
    )
    .fetch_one(&pool)
    .await
    .expect("PSP refund rows");
    assert_eq!(
        psp_calls, 2,
        "the seeded prior refund plus one dedicated seat-shrink request exist"
    );
    let dedicated: (String, String, String, String, String, String) = sqlx::query_as(
        r#"
        SELECT purpose, target_asset, status, membership_seat_shrink_request_id,
               membership_seat_refund_obligation_id, CAST(amount AS TEXT)
        FROM commerce_order_refund_request
        WHERE original_order_id = 'source-order-1' AND purpose = 'membership_seat_shrink'
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("dedicated seat shift refund request");
    assert_eq!(dedicated.0, "membership_seat_shrink");
    assert_eq!(dedicated.1, "subscription");
    assert_eq!(dedicated.2, "requested");
    assert_eq!(dedicated.3, first.request_id);
    assert_eq!(
        dedicated.4,
        first.refund_obligation_id.clone().expect("obligation id")
    );
    assert_eq!(dedicated.5, "2400");
    let psp_reference: Option<String> = sqlx::query_scalar(
        "SELECT psp_refund_reference FROM commerce_membership_seat_refund_obligation WHERE request_id = $1",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("obligation psp reference");
    assert!(
        psp_reference.is_none(),
        "no PSP call was made without a configured refund executor"
    );

    let replay = store
        .create_membership_seat_shrink_request_with_port(
            command(
                "sub-shrink-1",
                6,
                "shrink-request-1",
                "2028-01-20T00:00:00.000000Z",
            ),
            &port,
        )
        .await
        .expect("idempotent replay");
    assert!(replay.replayed);
    assert_eq!(replay.request_id, first.request_id);
    assert_eq!(replay.refund_quote, first.refund_quote);
    assert_eq!(replay.refund_obligation_id, first.refund_obligation_id);
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_shrink_request), (SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation)",
    )
    .fetch_one(&pool)
    .await
    .expect("shrink and refund obligation counts");
    assert_eq!(counts, (1, 1));

    let conflict = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-1", 5, "shrink-request-1", REQUESTED_AT),
            &port,
        )
        .await
        .expect_err("same idempotency key with a different target must conflict");
    assert!(conflict
        .message()
        .contains("team_seat_shrink_idempotency_conflict"));
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn membership_failure_leaves_only_a_frozen_quote_and_retry_uses_the_same_shrink() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-2",
        "sub-shrink-2",
        "period-shrink-2",
        "1000",
    )
    .await;
    let store = PostgresCommerceMembershipOrderStore::new(pool.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.fail_next.store(true, Ordering::Relaxed);
    let failed = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-2", 6, "shrink-request-2", REQUESTED_AT),
            &port,
        )
        .await
        .expect_err("simulated membership failure");
    assert!(failed
        .message()
        .contains("simulated membership shrink commit failure"));
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_shrink_request WHERE status = 'membership_failed'), (SELECT COUNT(*) FROM commerce_membership_seat_refund_quote), (SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation)",
    )
    .fetch_one(&pool)
    .await
    .expect("failed shrink counts");
    assert_eq!(
        counts,
        (1, 1, 0),
        "failed membership commit must not create a refund obligation"
    );
    let replay_at_failed = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-2", 6, "shrink-request-2", REQUESTED_AT),
            &port,
        )
        .await
        .expect("retry after membership failure");
    assert_eq!(replay_at_failed.status, "refund_obligation_pending");
    let calls = port.calls.lock().expect("shrink calls lock");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].idempotency_key, calls[1].idempotency_key);
    assert_eq!(calls[0].accepted_at, calls[1].accepted_at);
    assert_eq!(calls[0].target_seats, 6);
    assert_eq!(
        replay_at_failed
            .refund_quote
            .as_ref()
            .expect("quote")
            .quoted_refund_minor,
        2400
    );
    let counts_after: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_shrink_request), (SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation)",
    )
    .fetch_one(&pool)
    .await
    .expect("shrink and refund obligation counts after retry");
    assert_eq!(counts_after, (1, 1));
}

fn member_store(
    pool: PgPool,
    executor: Arc<FakeRefundExecutorPort>,
) -> PostgresCommerceMembershipOrderStore {
    PostgresCommerceMembershipOrderStore::with_partial_refund_executor(pool, executor)
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn paid_seat_shrink_executes_one_frozen_partial_refund_and_never_compensates_full_purchase() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-10",
        "sub-shrink-10",
        "period-shrink-10",
        "1000",
    )
    .await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    let outcome = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-10", 6, "shrink-request-10", REQUESTED_AT),
            &port,
        )
        .await
        .expect("execute dedicated partial refund after membership shrink");
    assert_eq!(outcome.status, "refunded");
    assert_eq!(outcome.refund_status.as_deref(), Some("completed"));
    let quote = outcome.refund_quote.as_ref().expect("frozen refund quote");
    assert_eq!(quote.quoted_refund_minor, 2_400);
    assert_eq!(quote.paid_amount_minor, 10_000);
    assert_eq!(quote.prior_refunds_minor, 1_000);
    assert!(quote.quoted_refund_minor <= quote.paid_amount_minor - quote.prior_refunds_minor);

    let calls = executor.calls();
    assert_eq!(
        calls.len(),
        1,
        "exactly one PSP partial refund is submitted"
    );
    let expected_request_id = membership_seat_shrink_refund_request_id(&outcome.request_id);
    assert_eq!(calls[0].refund_request_id, expected_request_id);
    assert_eq!(calls[0].original_order_id, "source-order-10");
    assert_eq!(
        calls[0].payment_attempt_id.as_deref(),
        Some("attempt-source-order-10")
    );
    assert_eq!(calls[0].amount.as_str(), "2400");
    assert_eq!(calls[0].currency_code, "CNY");
    assert_eq!(
        calls[0].idempotency_key,
        membership_seat_shrink_refund_psp_idempotency_key(&expected_request_id)
    );

    let request: (String, String, String, String, Option<String>, String) = sqlx::query_as(
        r#"
        SELECT status, CAST(amount AS TEXT), currency_code, target_asset,
               provider_reference_id, membership_seat_shrink_request_id
        FROM commerce_order_refund_request
        WHERE id = $1 AND purpose = 'membership_seat_shrink'
        "#,
    )
    .bind(&expected_request_id)
    .fetch_one(&pool)
    .await
    .expect("dedicated seat shrink refund request");
    assert_eq!(request.0, "refunded");
    assert_eq!(request.1, "2400");
    assert_eq!(request.2, "CNY");
    assert_eq!(request.3, "subscription");
    assert_eq!(
        request.4.as_deref(),
        Some(format!("psp-refund-{expected_request_id}").as_str())
    );
    assert_eq!(request.5, outcome.request_id);

    let obligation: (String, String, String, Option<String>, i32) = sqlx::query_as(
        r#"
        SELECT status, CAST(amount_minor AS TEXT), psp_idempotency_key,
               psp_refund_reference, attempts
        FROM commerce_membership_seat_refund_obligation
        WHERE request_id = $1
        "#,
    )
    .bind(&outcome.request_id)
    .fetch_one(&pool)
    .await
    .expect("completed seat shrink refund obligation");
    assert_eq!(obligation.0, "completed");
    assert_eq!(obligation.1, "2400");
    assert_eq!(obligation.2, calls[0].idempotency_key);
    assert_eq!(
        obligation.3.as_deref(),
        Some(format!("psp-refund-{expected_request_id}").as_str())
    );
    assert_eq!(obligation.4, 1);

    // The same idempotency key is a no-op replay: no second PSP submission and
    // no second shrink.
    let replay = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-10", 6, "shrink-request-10", REQUESTED_AT),
            &port,
        )
        .await
        .expect("idempotent replay after executed refund");
    assert!(replay.replayed);
    assert_eq!(replay.status, "refunded");
    assert_eq!(executor.calls().len(), 1);
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
    let dedicated_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_refund_request WHERE original_order_id = 'source-order-10' AND purpose = 'membership_seat_shrink'",
    )
    .fetch_one(&pool)
    .await
    .expect("dedicated request count");
    assert_eq!(dedicated_count, 1);
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn ambiguous_partial_refund_retry_reuses_the_same_psp_idempotency_key() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-11",
        "sub-shrink-11",
        "period-shrink-11",
        "0",
    )
    .await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    executor.fail_next_ambiguous.store(true, Ordering::Relaxed);
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    let first = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-11", 6, "shrink-request-11", REQUESTED_AT),
            &port,
        )
        .await
        .expect("ambiguous PSP failure keeps the shrink receipt and pending refund");
    assert_eq!(first.status, "refund_obligation_pending");
    assert_eq!(first.refund_status.as_deref(), Some("submitted"));
    let expected_request_id = membership_seat_shrink_refund_request_id(&first.request_id);
    let request_status: String =
        sqlx::query_scalar("SELECT status FROM commerce_order_refund_request WHERE id = $1")
            .bind(&expected_request_id)
            .fetch_one(&pool)
            .await
            .expect("refund request status");
    assert_eq!(request_status, "provider_refund_processing");
    let obligation_status: String = sqlx::query_scalar(
        "SELECT status FROM commerce_membership_seat_refund_obligation WHERE request_id = $1",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("obligation status");
    assert_eq!(obligation_status, "submitted");

    let retried = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-11", 6, "shrink-request-11", REQUESTED_AT),
            &port,
        )
        .await
        .expect("retry resumes the same refund identity");
    assert_eq!(retried.status, "refunded");
    assert_eq!(retried.refund_status.as_deref(), Some("completed"));
    let calls = executor.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].idempotency_key, calls[1].idempotency_key);
    assert_eq!(calls[0].refund_request_id, calls[1].refund_request_id);
    assert_eq!(calls[0].refund_request_id, expected_request_id);
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
    let replay = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-11", 6, "shrink-request-11", REQUESTED_AT),
            &port,
        )
        .await
        .expect("replay after success");
    assert_eq!(replay.status, "refunded");
    assert_eq!(
        executor.calls().len(),
        2,
        "a succeeded refund is never resubmitted"
    );
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn processing_provider_replay_settles_the_same_partial_refund() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-12",
        "sub-shrink-12",
        "period-shrink-12",
        "0",
    )
    .await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    executor.processing_next.store(true, Ordering::Relaxed);
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    let first = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-12", 6, "shrink-request-12", REQUESTED_AT),
            &port,
        )
        .await
        .expect("processing partial refund remains pending");
    assert_eq!(first.status, "refund_obligation_pending");
    assert_eq!(first.refund_status.as_deref(), Some("submitted"));
    let expected_request_id = membership_seat_shrink_refund_request_id(&first.request_id);
    let expected_reference = format!("psp-refund-{expected_request_id}");
    let (request_status, provider_reference): (String, Option<String>) = sqlx::query_as(
        "SELECT status, provider_reference_id FROM commerce_order_refund_request WHERE id = $1",
    )
    .bind(&expected_request_id)
    .fetch_one(&pool)
    .await
    .expect("processing refund request");
    assert_eq!(request_status, "provider_refund_processing");
    assert_eq!(
        provider_reference.as_deref(),
        Some(expected_reference.as_str())
    );
    let obligation_status: String = sqlx::query_scalar(
        "SELECT status FROM commerce_membership_seat_refund_obligation WHERE request_id = $1",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("processing obligation");
    assert_eq!(obligation_status, "submitted");

    let retried = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-12", 6, "shrink-request-12", REQUESTED_AT),
            &port,
        )
        .await
        .expect("provider replay settles the request");
    assert_eq!(retried.status, "refunded");
    assert_eq!(retried.refund_status.as_deref(), Some("completed"));
    let calls = executor.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].idempotency_key, calls[1].idempotency_key);
    let (obligation_status, obligation_reference): (String, Option<String>) = sqlx::query_as(
        "SELECT status, psp_refund_reference FROM commerce_membership_seat_refund_obligation WHERE request_id = $1",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("settled obligation");
    assert_eq!(obligation_status, "completed");
    assert_eq!(
        obligation_reference.as_deref(),
        Some(expected_reference.as_str())
    );
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn deterministic_partial_refund_failure_is_retryable_with_the_same_identity() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-13",
        "sub-shrink-13",
        "period-shrink-13",
        "0",
    )
    .await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    executor
        .deterministic_failure
        .store(true, Ordering::Relaxed);
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    let first = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-13", 6, "shrink-request-13", REQUESTED_AT),
            &port,
        )
        .await
        .expect("deterministic PSP failure leaves a retryable pending shrink");
    assert_eq!(first.status, "refund_obligation_pending");
    assert_eq!(first.refund_status.as_deref(), Some("failed"));
    let expected_request_id = membership_seat_shrink_refund_request_id(&first.request_id);
    let request_status: String =
        sqlx::query_scalar("SELECT status FROM commerce_order_refund_request WHERE id = $1")
            .bind(&expected_request_id)
            .fetch_one(&pool)
            .await
            .expect("failed refund request");
    assert_eq!(request_status, "provider_refund_failed");
    let (obligation_status, last_error): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error FROM commerce_membership_seat_refund_obligation WHERE request_id = $1",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("failed obligation");
    assert_eq!(obligation_status, "failed");
    assert!(last_error
        .as_deref()
        .unwrap_or_default()
        .contains("simulated deterministic PSP rejection"));

    let retried = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-13", 6, "shrink-request-13", REQUESTED_AT),
            &port,
        )
        .await
        .expect("retry after deterministic failure");
    assert_eq!(retried.status, "refunded");
    assert_eq!(retried.refund_status.as_deref(), Some("completed"));
    let calls = executor.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].idempotency_key, calls[1].idempotency_key);
    assert_eq!(calls[0].refund_request_id, expected_request_id);
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn missing_captured_payment_fails_typed_before_the_membership_shrink() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-14",
        "sub-shrink-14",
        "period-shrink-14",
        "0",
    )
    .await;
    sqlx::query("DELETE FROM commerce_payment_attempt WHERE order_id = 'source-order-14'")
        .execute(&pool)
        .await
        .expect("remove captured payment attempt");
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    let error = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-14", 6, "shrink-request-14", REQUESTED_AT),
            &port,
        )
        .await
        .expect_err("missing captured payment must fail closed");
    assert!(error
        .message()
        .contains("membership_seat_shrink_payment_missing"));
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 0);
    assert!(executor.calls().is_empty());
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_shrink_request), (SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation), (SELECT COUNT(*) FROM commerce_order_refund_request WHERE purpose = 'membership_seat_shrink')",
    )
    .fetch_one(&pool)
    .await
    .expect("no shrink or refund rows after missing payment");
    assert_eq!(counts, (0, 0, 0));
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn execution_rechecks_captured_paid_minus_prior_refunds_bound() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-15",
        "sub-shrink-15",
        "period-shrink-15",
        "1000",
    )
    .await;
    let port = FakeShrinkPort::with_pool(pool.clone());
    let no_executor = PostgresCommerceMembershipOrderStore::new(pool.clone());
    let first = no_executor
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-15", 6, "shrink-request-15", REQUESTED_AT),
            &port,
        )
        .await
        .expect("freeze quote and dedicated refund request");
    assert_eq!(first.refund_status.as_deref(), Some("pending_psp"));
    let expected_request_id = membership_seat_shrink_refund_request_id(&first.request_id);

    // A later nonfailed refund consumed the remaining capacity after the quote
    // was frozen: 10_000 captured - (1_000 + 7_000) = 2_000 < 2_400 promised.
    sqlx::query(
        r#"
        INSERT INTO commerce_order_refund_request
            (id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
             target_asset, amount, currency_code, status, idempotency_key, created_at, updated_at)
        VALUES
            ('late-prior-refund-15', $1, $2, 'late-refund-no-15', 'source-order-15', $3,
             'cash', CAST('7000' AS NUMERIC), 'CNY', 'completed', 'late-refund-key-15', NOW(), NOW())
        "#,
    )
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .execute(&pool)
    .await
    .expect("insert later prior refund");

    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let outcome = store
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-15", 6, "shrink-request-15", REQUESTED_AT),
            &port,
        )
        .await
        .expect("over-bound partial refund leaves the obligation pending");
    assert_eq!(outcome.status, "refund_obligation_pending");
    assert_eq!(outcome.refund_status.as_deref(), Some("pending_psp"));
    assert!(executor.calls().is_empty());
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
    let request_status: String =
        sqlx::query_scalar("SELECT status FROM commerce_order_refund_request WHERE id = $1")
            .bind(&expected_request_id)
            .fetch_one(&pool)
            .await
            .expect("blocked refund request remains retryable");
    assert_eq!(request_status, "requested");
    let obligation_status: String = sqlx::query_scalar(
        "SELECT status FROM commerce_membership_seat_refund_obligation WHERE request_id = $1",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("blocked obligation status");
    assert_eq!(obligation_status, "pending_psp");
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn concurrent_retry_submits_one_psp_refund_identity() {
    let pool = isolated_pool().await;
    seed_paid_team_order(
        &pool,
        "source-order-16",
        "sub-shrink-16",
        "period-shrink-16",
        "0",
    )
    .await;
    let port = FakeShrinkPort::with_pool(pool.clone());
    let no_executor = PostgresCommerceMembershipOrderStore::new(pool.clone());
    let first = no_executor
        .create_membership_seat_shrink_request_with_port(
            command("sub-shrink-16", 6, "shrink-request-16", REQUESTED_AT),
            &port,
        )
        .await
        .expect("prepare pending dedicated partial refund");
    assert_eq!(first.refund_status.as_deref(), Some("pending_psp"));
    let expected_request_id = membership_seat_shrink_refund_request_id(&first.request_id);

    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let (left, right) = tokio::join!(
        store.create_membership_seat_shrink_request_with_port(
            command("sub-shrink-16", 6, "shrink-request-16", REQUESTED_AT),
            &port,
        ),
        store.create_membership_seat_shrink_request_with_port(
            command("sub-shrink-16", 6, "shrink-request-16", REQUESTED_AT),
            &port,
        )
    );
    let left = left.expect("concurrent retry left");
    let right = right.expect("concurrent retry right");
    assert_eq!(left.status, "refunded");
    assert_eq!(right.status, "refunded");
    let calls = executor.calls();
    assert!(!calls.is_empty());
    assert!(calls.len() <= 2);
    for call in &calls {
        assert_eq!(call.refund_request_id, expected_request_id);
        assert_eq!(
            call.idempotency_key,
            membership_seat_shrink_refund_psp_idempotency_key(&expected_request_id)
        );
    }
    let dedicated_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_refund_request WHERE original_order_id = 'source-order-16' AND purpose = 'membership_seat_shrink'",
    )
    .fetch_one(&pool)
    .await
    .expect("single dedicated refund request after concurrent retry");
    assert_eq!(dedicated_count, 1);
    let obligation: (String, String) = sqlx::query_as(
        "SELECT o.status, r.status FROM commerce_membership_seat_refund_obligation o JOIN commerce_order_refund_request r ON r.id = $2 WHERE o.request_id = $1",
    )
    .bind(&first.request_id)
    .bind(&expected_request_id)
    .fetch_one(&pool)
    .await
    .expect("settled concurrent refund");
    assert_eq!(obligation.0, "completed");
    assert_eq!(obligation.1, "refunded");
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
}

// ---------------------------------------------------------------------------
// Multi-period / multi-order seat shrink coverage
// ---------------------------------------------------------------------------

const MULTI_REQUESTED_AT: &str = "2028-01-21T00:00:00.000000Z";

async fn seed_order_capture(pool: &PgPool, order_id: &str, paid_amount: i64, currency: &str) {
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, paid_at, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, 'paid', 'membership', $6, 'succeeded',
             '2028-01-01T00:00:10.000000Z', '2028-01-01T00:00:00.000000Z',
             '2028-01-01T00:00:00.000000Z')
        "#,
    )
    .bind(order_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(format!("order-no-{order_id}"))
    .bind(currency)
    .execute(pool)
    .await
    .expect("seed paid multi-period membership order");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type,
             original_amount, discount_amount, payable_amount, currency_code, created_at)
        VALUES
            ($1, $2, $3, $4, 'order_total', $5, 0, $5, $6, NOW())
        "#,
    )
    .bind(format!("breakdown-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(order_id)
    .bind(paid_amount)
    .bind(currency)
    .execute(pool)
    .await
    .expect("seed paid order total snapshot");
    sqlx::query(
        r#"
        INSERT INTO commerce_payment_attempt
            (id, tenant_id, organization_id, owner_user_id, payment_intent_id, order_id,
             payment_method, provider_code, out_trade_no, amount, currency_code, status,
             provider_transaction_id, idempotency_key, created_at, updated_at, deleted_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, 'wechat_pay', 'sandbox', $7, $8, $9, 'succeeded',
             $10, $11, NOW(), NOW(), NULL)
        "#,
    )
    .bind(format!("attempt-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(format!("intent-{order_id}"))
    .bind(order_id)
    .bind(format!("trade-{order_id}"))
    .bind(paid_amount)
    .bind(currency)
    .bind(format!("provider-txn-{order_id}"))
    .bind(format!("attempt-key-{order_id}"))
    .execute(pool)
    .await
    .expect("seed captured payment attempt");
}

async fn seed_period_base_evidence(
    pool: &PgPool,
    subscription_id: &str,
    period_id: &str,
    order_id: &str,
    action: &str,
    starts_at: &str,
    ends_at: &str,
    seats: i64,
    paid_amount: i64,
    currency: &str,
    period_status: &str,
) {
    sqlx::query(
        r#"
        INSERT INTO membership_period
            (id, tenant_id, organization_id, category, period_no, subscription_id,
             subject_type, subject_id, plan_id, starts_at, ends_at, status,
             source_order_id, created_at, updated_at)
        VALUES
            ($1, $2, $3, 'token', $1, $4, 'organization', $3, 'plan-team',
             CAST($5 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ), $7, $8, NOW(), NOW())
        "#,
    )
    .bind(period_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(subscription_id)
    .bind(starts_at)
    .bind(ends_at)
    .bind(period_status)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("seed multi-period paid period");
    sqlx::query(
        r#"
        INSERT INTO membership_team_term
            (id, uuid, tenant_id, organization_id, subscription_id, period_id,
             source_order_id, source_order_line_id, source_requested_at,
             seat_unit_price_minor, currency_code, seat_floor, seat_ceiling,
             pricing_source, captured_at, version, created_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, $7, $8, CAST($9 AS TIMESTAMPTZ),
             1000, $10, 3, 200, 'test_snapshot', CAST($9 AS TIMESTAMPTZ), 1, NOW())
        "#,
    )
    .bind(format!("term-{period_id}"))
    .bind(format!("term-uuid-{period_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(subscription_id)
    .bind(period_id)
    .bind(order_id)
    .bind(format!("line-{order_id}"))
    .bind(starts_at)
    .bind(currency)
    .execute(pool)
    .await
    .expect("seed frozen multi-period team term");
    sqlx::query(
        r#"
        INSERT INTO membership_purchase_fulfillment
            (id, tenant_id, organization_id, owner_user_id, order_id, order_no, action,
             package_id, seats, paid_amount, currency_code, subscription_id, period_id,
             request_no, idempotency_key, paid_at, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, $7, 701, $8, $9, $10, $11, $12,
             $13, $14, CAST($15 AS TIMESTAMPTZ), NOW(), NOW())
        "#,
    )
    .bind(format!("fulfillment-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(order_id)
    .bind(format!("order-no-{order_id}"))
    .bind(action)
    .bind(seats)
    .bind(paid_amount)
    .bind(currency)
    .bind(subscription_id)
    .bind(period_id)
    .bind(format!("request-{order_id}"))
    .bind(format!("fulfillment-key-{order_id}"))
    .bind(starts_at)
    .execute(pool)
    .await
    .expect("seed paid period fulfillment");
}

/// Seeds one paid current period, one paid add_seats expansion inside it and
/// one paid future renewal period. Returns (subscription, current order,
/// expansion order, future renewal order).
async fn seed_multi_period_subscription(
    pool: &PgPool,
    prefix: &str,
    future_seats: i64,
    future_paid: i64,
) -> (String, String, String, String) {
    let subscription_id = format!("sub-{prefix}");
    let current_order = format!("order-{prefix}-current");
    let expansion_order = format!("order-{prefix}-expansion");
    let future_order = format!("order-{prefix}-renewal");
    let current_period = format!("period-{prefix}-current");
    let future_period = format!("period-{prefix}-future");
    const CURRENT_START: &str = "2028-01-01T00:00:00.000000Z";
    const CURRENT_END: &str = "2028-01-31T00:00:00.000000Z";
    const FUTURE_END: &str = "2028-03-01T00:00:00.000000Z";
    const SUBSCRIPTION_EXPIRES: &str = "2028-03-01T00:00:00.000000Z";
    const EXPANSION_MULTI_REQUESTED_AT: &str = "2028-01-11T00:00:00.000000Z";

    seed_order_capture(pool, &current_order, 10000, "CNY").await;
    seed_order_capture(pool, &expansion_order, 3334, "CNY").await;
    seed_order_capture(pool, &future_order, future_paid, "CNY").await;
    sqlx::query(
        r#"
        INSERT INTO membership_subscription
            (id, tenant_id, organization_id, category, subscription_no, subject_type, subject_id,
             owner_user_id, plan_id, package_id, current_period_id, source_order_id, status,
             starts_at, expires_at, seats_purchased, seats_used, organization_binding_status,
             created_at, updated_at)
        VALUES
            ($1, $2, $3, 'token', $4, 'organization', $3,
             $5, 'plan-team', 'package-team', $6, $7, 'active',
             CAST($8 AS TIMESTAMPTZ), CAST($9 AS TIMESTAMPTZ),
             15, 4, 'bound', NOW(), NOW())
        "#,
    )
    .bind(&subscription_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(format!("sub-no-{subscription_id}"))
    .bind(OWNER)
    .bind(&current_period)
    .bind(&current_order)
    .bind(CURRENT_START)
    .bind(SUBSCRIPTION_EXPIRES)
    .execute(pool)
    .await
    .expect("seed multi-period team subscription");
    seed_period_base_evidence(
        pool,
        &subscription_id,
        &current_period,
        &current_order,
        "purchase",
        CURRENT_START,
        CURRENT_END,
        10,
        10000,
        "CNY",
        "active",
    )
    .await;
    seed_period_base_evidence(
        pool,
        &subscription_id,
        &future_period,
        &future_order,
        "renew",
        CURRENT_END,
        FUTURE_END,
        future_seats,
        future_paid,
        "CNY",
        "pending_activation",
    )
    .await;

    // Paid add_seats expansion quoted against the frozen current term: 5 seats
    // for the 20 remaining days of a 30-day period at 1000 minor/seat.
    let total_micros: i64 = 30 * 86_400 * 1_000_000;
    let remaining_micros: i64 = 20 * 86_400 * 1_000_000;
    sqlx::query(
        r#"
        INSERT INTO commerce_membership_seat_quote
            (id, tenant_id, organization_id, owner_user_id, order_id, order_item_id,
             subscription_id, period_id, subscription_version, term_version,
             period_starts_at, period_ends_at, requested_at, term_unit_price_minor,
             currency_code, added_seats, total_time_micros, remaining_time_micros,
             formula_version, quoted_amount_minor, valid_until, created_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, $7, $8, 0, 1,
             CAST($9 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ),
             CAST($11 AS TIMESTAMPTZ), 1000, 'CNY', 5, $12, $13,
             'seat-proration-v1', 3334, CAST($10 AS TIMESTAMPTZ), NOW())
        "#,
    )
    .bind(format!("quote-{prefix}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(&expansion_order)
    .bind(format!("item-{prefix}"))
    .bind(&subscription_id)
    .bind(&current_period)
    .bind(CURRENT_START)
    .bind(CURRENT_END)
    .bind(EXPANSION_MULTI_REQUESTED_AT)
    .bind(total_micros)
    .bind(remaining_micros)
    .execute(pool)
    .await
    .expect("seed frozen add_seats quote");
    sqlx::query(
        r#"
        INSERT INTO membership_purchase_fulfillment
            (id, tenant_id, organization_id, owner_user_id, order_id, order_no, action,
             package_id, seats, paid_amount, currency_code, subscription_id, period_id,
             request_no, idempotency_key, paid_at, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, 'add_seats', 701, 5, 3334, 'CNY', $7, NULL,
             $8, $9, CAST($10 AS TIMESTAMPTZ), NOW(), NOW())
        "#,
    )
    .bind(format!("fulfillment-{expansion_order}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(&expansion_order)
    .bind(format!("order-no-{expansion_order}"))
    .bind(&subscription_id)
    .bind(format!("request-{expansion_order}"))
    .bind(format!("fulfillment-key-{expansion_order}"))
    .bind(EXPANSION_MULTI_REQUESTED_AT)
    .execute(pool)
    .await
    .expect("seed paid add_seats fulfillment");
    (
        subscription_id,
        current_order,
        expansion_order,
        future_order,
    )
}

async fn seed_prior_generic_refund(pool: &PgPool, order_id: &str, amount: &str) {
    sqlx::query(
        r#"
        INSERT INTO commerce_order_refund_request
            (id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
             target_asset, amount, currency_code, status, idempotency_key, created_at, updated_at)
        VALUES
            ($1, $2, $3, $4, $5, $6, 'cash', CAST($7 AS NUMERIC), 'CNY', 'completed',
             $8, NOW(), NOW())
        "#,
    )
    .bind(format!("prior-refund-{order_id}"))
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(format!("prior-refund-no-{order_id}"))
    .bind(order_id)
    .bind(OWNER)
    .bind(amount)
    .bind(format!("prior-refund-key-{order_id}"))
    .execute(pool)
    .await
    .expect("seed prior nonfailed generic refund");
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn multi_period_renewal_and_expansion_allocates_each_paid_order_and_refunds_future_full_period(
) {
    let pool = isolated_pool().await;
    let (subscription_id, current_order, expansion_order, future_order) =
        seed_multi_period_subscription(&pool, "multi-a", 15, 15000).await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.previous_seats.store(15, Ordering::Relaxed);
    let outcome = store
        .create_membership_seat_shrink_request_with_port(
            command(&subscription_id, 12, "shrink-multi-a", MULTI_REQUESTED_AT),
            &port,
        )
        .await
        .expect("multi-period shrink freezes and executes one refund per paid order");
    assert_eq!(outcome.status, "refunded");
    assert_eq!(outcome.refund_status.as_deref(), Some("completed"));
    let quote = outcome
        .refund_quote
        .as_ref()
        .expect("multi-period frozen quote");
    assert_eq!(quote.lines.len(), 3);
    assert_eq!(quote.previous_seats, 15);
    assert_eq!(quote.removed_seats, 3);
    assert_eq!(quote.paid_amount_minor, 28_334);
    assert_eq!(quote.prior_refunds_minor, 0);
    assert_eq!(quote.refundable_before_minor, 28_334);
    assert_eq!(quote.quoted_refund_minor, 3_999);
    assert_eq!(
        quote
            .lines
            .iter()
            .map(|line| line.quoted_refund_minor)
            .sum::<i64>(),
        quote.quoted_refund_minor,
        "the aggregate quote is exactly the sum of its provenance lines"
    );
    let future = quote
        .lines
        .iter()
        .find(|line| line.period_kind == "future")
        .expect("future prepaid period line");
    assert_eq!(future.source_order_id, future_order);
    assert_eq!(future.source_action, "renew");
    assert_eq!(future.seats_basis, 15);
    assert_eq!(future.removed_seats_applied, 3);
    assert_eq!(future.paid_amount_minor, 15_000);
    assert_eq!(
        future.quoted_refund_minor, 3_000,
        "full future prepaid period"
    );
    assert_eq!(future.remaining_micros, future.coverage_micros);
    let current_base = quote
        .lines
        .iter()
        .find(|line| line.source_order_id == current_order)
        .expect("current paid purchase line");
    assert_eq!(current_base.source_action, "purchase");
    assert_eq!(current_base.seats_basis, 15);
    assert_eq!(current_base.removed_seats_applied, 3);
    assert_eq!(current_base.coverage_micros, 30 * 86_400 * 1_000_000);
    assert_eq!(current_base.remaining_micros, 10 * 86_400 * 1_000_000);
    assert_eq!(current_base.quoted_refund_minor, 666);
    let expansion = quote
        .lines
        .iter()
        .find(|line| line.source_order_id == expansion_order)
        .expect("paid add_seats expansion line");
    assert_eq!(expansion.source_action, "add_seats");
    assert_eq!(expansion.seats_basis, 15);
    assert_eq!(expansion.removed_seats_applied, 3);
    assert_eq!(expansion.coverage_micros, 20 * 86_400 * 1_000_000);
    assert_eq!(expansion.remaining_micros, 10 * 86_400 * 1_000_000);
    assert_eq!(expansion.quoted_refund_minor, 333);
    assert_eq!(outcome.refund_obligation_ids.len(), 3);

    let calls = executor.calls();
    assert_eq!(
        calls.len(),
        3,
        "one dedicated partial refund per paid order"
    );
    let mut call_ids = calls
        .iter()
        .map(|call| call.refund_request_id.clone())
        .collect::<Vec<_>>();
    call_ids.sort();
    call_ids.dedup();
    assert_eq!(call_ids.len(), 3);
    let mut amounts = calls
        .iter()
        .map(|call| call.amount.as_str().to_owned())
        .collect::<Vec<_>>();
    amounts.sort();
    assert_eq!(amounts, vec!["3000", "333", "666"]);
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation WHERE request_id = $1), (SELECT COUNT(*) FROM commerce_order_refund_request WHERE membership_seat_shrink_request_id = $1 AND purpose = 'membership_seat_shrink')",
    )
    .bind(&outcome.request_id)
    .fetch_one(&pool)
    .await
    .expect("three obligations and three dedicated refund requests");
    assert_eq!(counts, (3, 3));
    let incomplete: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation WHERE request_id = $1 AND status <> 'completed'",
    )
    .bind(&outcome.request_id)
    .fetch_one(&pool)
    .await
    .expect("all obligations completed");
    assert_eq!(incomplete, 0);
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn future_period_uses_its_own_seat_basis_and_prior_nonfailed_refunds_cap_each_order() {
    let pool = isolated_pool().await;
    let (subscription_id, _current_order, _expansion_order, future_order) =
        seed_multi_period_subscription(&pool, "multi-c", 10, 10000).await;
    seed_prior_generic_refund(&pool, &future_order, "8000").await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.previous_seats.store(15, Ordering::Relaxed);
    let outcome = store
        .create_membership_seat_shrink_request_with_port(
            command(&subscription_id, 12, "shrink-multi-c", MULTI_REQUESTED_AT),
            &port,
        )
        .await
        .expect("multi-period shrink honors the per-order paid-minus-refunds cap");
    let quote = outcome.refund_quote.as_ref().expect("frozen quote");
    let future = quote
        .lines
        .iter()
        .find(|line| line.period_kind == "future")
        .expect("future period line");
    assert_eq!(quote.previous_seats, 15);
    assert_eq!(
        future.seats_basis, 10,
        "future period keeps its own paid seat basis"
    );
    assert_eq!(
        future.removed_seats_applied, 0,
        "a target above the future paid seat basis removes no future-paid seats"
    );
    assert_eq!(future.paid_amount_minor, 10_000);
    assert_eq!(future.prior_refunds_minor, 8_000);
    assert_eq!(future.refundable_before_minor, 2_000);
    assert_eq!(future.quoted_refund_minor, 0);
    assert_eq!(quote.quoted_refund_minor, 999);
    assert_eq!(quote.prior_refunds_minor, 8_000);
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn later_shrink_operation_subtracts_prior_allocations_and_never_exceeds_captured_paid() {
    let pool = isolated_pool().await;
    let (subscription_id, current_order, expansion_order, future_order) =
        seed_multi_period_subscription(&pool, "multi-d", 10, 10000).await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.previous_seats.store(15, Ordering::Relaxed);
    let first = store
        .create_membership_seat_shrink_request_with_port(
            command(&subscription_id, 6, "shrink-multi-d-1", MULTI_REQUESTED_AT),
            &port,
        )
        .await
        .expect("first multi-period shrink");
    let first_quote = first.refund_quote.as_ref().expect("first quote");
    assert_eq!(first_quote.quoted_refund_minor, 7_000);
    assert_eq!(first.status, "refunded");
    sqlx::query(
        "UPDATE membership_subscription SET seats_purchased = 6, version = 1 WHERE id = $1",
    )
    .bind(&subscription_id)
    .execute(&pool)
    .await
    .expect("apply first shrink to the seeded subscription");
    port.previous_seats.store(6, Ordering::Relaxed);

    let mut second_command = command(&subscription_id, 4, "shrink-multi-d-2", MULTI_REQUESTED_AT);
    second_command.expected_version = 1;
    let second = store
        .create_membership_seat_shrink_request_with_port(second_command, &port)
        .await
        .expect("second multi-period shrink");
    let second_quote = second.refund_quote.as_ref().expect("second quote");
    assert_eq!(second_quote.previous_seats, 6);
    assert_eq!(second_quote.removed_seats, 2);
    assert_eq!(second_quote.quoted_refund_minor, 7_277);
    let line_for = |quote: &sdkwork_order_service::MembershipSeatRefundQuote, order: &str| {
        quote
            .lines
            .iter()
            .find(|line| line.source_order_id == order)
            .unwrap_or_else(|| panic!("line for order {order}"))
            .quoted_refund_minor
    };
    assert_eq!(
        line_for(first_quote, &current_order) + line_for(second_quote, &current_order),
        2_888
    );
    assert_eq!(
        line_for(first_quote, &expansion_order) + line_for(second_quote, &expansion_order),
        1_389
    );
    assert_eq!(
        line_for(first_quote, &future_order) + line_for(second_quote, &future_order),
        10_000
    );
    for (order, paid) in [
        (&current_order, 10_000i64),
        (&expansion_order, 3_334),
        (&future_order, 10_000),
    ] {
        let allocated: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM commerce_membership_seat_refund_obligation WHERE tenant_id = $1 AND source_order_id = $2 AND status <> 'failed'",
        )
        .bind(TENANT)
        .bind(order)
        .fetch_one(&pool)
        .await
        .expect("allocated seat-shrink refunds for one paid order");
        assert!(
            allocated <= paid,
            "order {order} allocated {allocated} exceeds captured paid {paid}"
        );
    }
    let obligation_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation WHERE tenant_id = $1",
    )
    .bind(TENANT)
    .fetch_one(&pool)
    .await
    .expect("obligation count across both shrink operations");
    assert_eq!(obligation_count, 6);
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 2);
    assert_eq!(executor.calls().len(), 6);
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn missing_or_ambiguous_future_payment_rejects_before_any_membership_shrink() {
    let pool = isolated_pool().await;
    let (subscription_id, _current_order, _expansion_order, future_order) =
        seed_multi_period_subscription(&pool, "multi-e", 15, 15000).await;
    sqlx::query("DELETE FROM commerce_payment_attempt WHERE order_id = $1")
        .bind(&future_order)
        .execute(&pool)
        .await
        .expect("remove future captured payment attempt");
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.previous_seats.store(15, Ordering::Relaxed);
    let error = store
        .create_membership_seat_shrink_request_with_port(
            command(
                &subscription_id,
                12,
                "shrink-multi-e-missing",
                MULTI_REQUESTED_AT,
            ),
            &port,
        )
        .await
        .expect_err("a missing future captured payment must reject before shrink");
    assert!(error
        .message()
        .contains("membership_seat_shrink_payment_missing"));
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 0);
    assert!(executor.calls().is_empty());
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_shrink_request), (SELECT COUNT(*) FROM commerce_membership_seat_refund_quote), (SELECT COUNT(*) FROM commerce_membership_seat_refund_quote_line), (SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation)",
    )
    .fetch_one(&pool)
    .await
    .expect("no shrink quote or obligation rows after missing payment");
    assert_eq!(counts, (0, 0, 0, 0));

    let pool = isolated_pool().await;
    let (subscription_id, _current_order, _expansion_order, future_order) =
        seed_multi_period_subscription(&pool, "multi-e2", 15, 15000).await;
    sqlx::query(
        r#"
        INSERT INTO commerce_payment_attempt
            (id, tenant_id, organization_id, owner_user_id, payment_intent_id, order_id,
             payment_method, provider_code, out_trade_no, amount, currency_code, status,
             provider_transaction_id, idempotency_key, created_at, updated_at, deleted_at)
        SELECT $1, tenant_id, organization_id, owner_user_id, $2, order_id,
               payment_method, provider_code, $3, amount, currency_code, 'succeeded',
               $4, $5, NOW(), NOW(), NULL
        FROM commerce_payment_attempt
        WHERE order_id = $6
        "#,
    )
    .bind(format!("attempt-second-{future_order}"))
    .bind(format!("intent-second-{future_order}"))
    .bind(format!("trade-second-{future_order}"))
    .bind(format!("provider-txn-second-{future_order}"))
    .bind(format!("attempt-key-second-{future_order}"))
    .bind(&future_order)
    .execute(&pool)
    .await
    .expect("seed a second succeeded capture for the future order");
    let executor = Arc::new(FakeRefundExecutorPort::default());
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.previous_seats.store(15, Ordering::Relaxed);
    let error = store
        .create_membership_seat_shrink_request_with_port(
            command(
                &subscription_id,
                12,
                "shrink-multi-e-ambiguous",
                MULTI_REQUESTED_AT,
            ),
            &port,
        )
        .await
        .expect_err("multiple succeeded captures must reject before shrink");
    assert!(error
        .message()
        .contains("membership_seat_shrink_payment_ambiguous"));
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 0);
    assert!(executor.calls().is_empty());
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM commerce_membership_seat_shrink_request), (SELECT COUNT(*) FROM commerce_membership_seat_refund_quote_line)",
    )
    .fetch_one(&pool)
    .await
    .expect("no shrink rows after ambiguous payment");
    assert_eq!(counts, (0, 0));
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn psp_partial_failure_leaves_per_line_obligations_and_retry_resumes_the_same_keys() {
    let pool = isolated_pool().await;
    let (subscription_id, current_order, expansion_order, future_order) =
        seed_multi_period_subscription(&pool, "multi-f", 15, 15000).await;
    let executor = Arc::new(FakeRefundExecutorPort::default());
    executor.fail_on_call.store(2, Ordering::Relaxed);
    let store = member_store(pool.clone(), executor.clone());
    let port = FakeShrinkPort::with_pool(pool.clone());
    port.previous_seats.store(15, Ordering::Relaxed);
    let first = store
        .create_membership_seat_shrink_request_with_port(
            command(&subscription_id, 12, "shrink-multi-f", MULTI_REQUESTED_AT),
            &port,
        )
        .await
        .expect("partial PSP failure is durably observable");
    assert_eq!(first.status, "refund_obligation_pending");
    assert_eq!(first.refund_status.as_deref(), Some("failed"));
    let statuses: Vec<(String, String)> = sqlx::query_as(
        r#"
        SELECT l.source_order_id, o.status
        FROM commerce_membership_seat_refund_obligation o
        JOIN commerce_membership_seat_refund_quote_line l
          ON l.tenant_id = o.tenant_id AND l.id = o.quote_line_id
        WHERE o.request_id = $1
        ORDER BY l.line_no
        "#,
    )
    .bind(&first.request_id)
    .fetch_all(&pool)
    .await
    .expect("per-order obligation statuses after partial failure");
    assert_eq!(
        statuses,
        vec![
            (current_order.clone(), "completed".to_owned()),
            (future_order.clone(), "failed".to_owned()),
            (expansion_order.clone(), "pending_psp".to_owned()),
        ]
    );
    let first_calls = executor.calls();
    assert_eq!(first_calls.len(), 2);

    let retried = store
        .create_membership_seat_shrink_request_with_port(
            command(&subscription_id, 12, "shrink-multi-f", MULTI_REQUESTED_AT),
            &port,
        )
        .await
        .expect("retry resumes the same per-line refund identities");
    assert_eq!(retried.status, "refunded");
    assert_eq!(retried.refund_status.as_deref(), Some("completed"));
    let calls = executor.calls();
    assert_eq!(calls.len(), 4);
    assert_eq!(
        calls[1].refund_request_id, calls[2].refund_request_id,
        "the failed paid-order line is retried with the same refund request identity"
    );
    assert_eq!(calls[1].idempotency_key, calls[2].idempotency_key);
    let mut distinct = calls
        .iter()
        .map(|call| call.refund_request_id.clone())
        .collect::<Vec<_>>();
    distinct.sort();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        3,
        "no duplicate refund request per paid order"
    );
    let incomplete: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_membership_seat_refund_obligation WHERE request_id = $1 AND status <> 'completed'",
    )
    .bind(&first.request_id)
    .fetch_one(&pool)
    .await
    .expect("all obligations eventually completed");
    assert_eq!(incomplete, 0);
    assert_eq!(port.calls.lock().expect("shrink calls lock").len(), 1);
}
