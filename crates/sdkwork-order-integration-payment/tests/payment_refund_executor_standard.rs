use sdkwork_contract_service::CommerceMoney;
use sdkwork_order_integration_payment::StorePaymentRefundExecutorAdapter;
use sdkwork_order_service::{
    PaymentRefundExecutionRequest, PaymentRefundExecutorPort, PaymentRefundPurpose,
};
use sdkwork_payment_repository_sqlx::{claim_due_refunds_postgres, PostgresCommerceRefundStore};
use sdkwork_payment_service::{CreateOwnerRefundCommand, RefundPurpose};
use sqlx::{postgres::PgPoolOptions, Row};

fn postgres_url() -> Option<String> {
    std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[tokio::test]
async fn sandbox_refund_executor_creates_payment_refund_and_returns_payment_reference() {
    // 服务端测试必须使用 PostgreSQL（DATABASE_SPEC：authoritative-server）
    let Some((pool, schema)) = payment_refund_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_paid_sandbox_order(&pool).await;
    let adapter = StorePaymentRefundExecutorAdapter::postgres(pool.clone());

    let outcome = adapter
        .execute_provider_refund(PaymentRefundExecutionRequest {
            tenant_id: "tenant-1".to_owned(),
            organization_id: Some("org-1".to_owned()),
            owner_user_id: "user-1".to_owned(),
            refund_request_id: "refund-request-1".to_owned(),
            original_order_id: "order-1".to_owned(),
            payment_attempt_id: None,
            purpose: PaymentRefundPurpose::OrderRefund,
            amount: CommerceMoney::new("500").expect("amount"),
            currency_code: "USD".to_owned(),
            request_no: "refund-request-1".to_owned(),
            idempotency_key: "refund-exec-idem-1".to_owned(),
        })
        .await
        .expect("refund execution");

    assert!(outcome.accepted);
    assert_eq!(outcome.status, "succeeded");
    let provider_reference_id = outcome
        .provider_reference_id
        .as_deref()
        .expect("provider reference");

    let row = sqlx::query(
        r#"
        SELECT id, order_id, payment_attempt_id, CAST(amount AS TEXT) AS amount,
               currency_code, status, idempotency_key
        FROM commerce_refund
        WHERE id = $1
        "#,
    )
    .bind(provider_reference_id)
    .fetch_one(&pool)
    .await
    .expect("refund row");
    assert_eq!(row.get::<String, _>("order_id"), "order-1");
    assert_eq!(
        row.get::<String, _>("payment_attempt_id"),
        "payment-attempt-1"
    );
    assert_eq!(row.get::<String, _>("amount"), "500.00");
    assert_eq!(row.get::<String, _>("currency_code"), "USD");
    assert_eq!(row.get::<String, _>("status"), "succeeded");
    assert_eq!(
        row.get::<String, _>("idempotency_key"),
        "refund-exec-idem-1"
    );
    drop_payment_refund_schema(&pool, &schema).await;
}

#[tokio::test]
async fn sandbox_refund_executor_reuses_payment_refund_for_same_idempotency_key() {
    // 服务端测试必须使用 PostgreSQL（DATABASE_SPEC：authoritative-server）
    let Some((pool, schema)) = payment_refund_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_paid_sandbox_order(&pool).await;
    let adapter = StorePaymentRefundExecutorAdapter::postgres(pool.clone());
    let request = PaymentRefundExecutionRequest {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        refund_request_id: "refund-request-1".to_owned(),
        original_order_id: "order-1".to_owned(),
        payment_attempt_id: None,
        purpose: PaymentRefundPurpose::OrderRefund,
        amount: CommerceMoney::new("500").expect("amount"),
        currency_code: "USD".to_owned(),
        request_no: "refund-request-1".to_owned(),
        idempotency_key: "refund-exec-idem-1".to_owned(),
    };

    let first = adapter
        .execute_provider_refund(request.clone())
        .await
        .expect("first refund");
    let second = adapter
        .execute_provider_refund(request)
        .await
        .expect("replayed refund");

    assert_eq!(first.provider_reference_id, second.provider_reference_id);
    assert_eq!(first.status, "succeeded");
    assert_eq!(second.status, "succeeded");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM commerce_refund")
        .fetch_one(&pool)
        .await
        .expect("refund count");
    assert_eq!(count, 1);
    drop_payment_refund_schema(&pool, &schema).await;
}

#[tokio::test]
async fn rejects_entitlement_refunds_before_creating_or_submitting_a_provider_refund() {
    let Some((pool, schema)) = payment_refund_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_paid_sandbox_order(&pool).await;
    sqlx::query("UPDATE commerce_order SET subject = 'subscription' WHERE id = 'order-1'")
        .execute(&pool)
        .await
        .expect("mark entitlement order");
    let adapter = StorePaymentRefundExecutorAdapter::postgres(pool.clone());
    let error = adapter
        .execute_provider_refund(PaymentRefundExecutionRequest {
            tenant_id: "tenant-1".to_owned(),
            organization_id: Some("org-1".to_owned()),
            owner_user_id: "user-1".to_owned(),
            refund_request_id: "refund-request-1".to_owned(),
            original_order_id: "order-1".to_owned(),
            payment_attempt_id: None,
            purpose: PaymentRefundPurpose::OrderRefund,
            amount: CommerceMoney::new("500").expect("amount"),
            currency_code: "USD".to_owned(),
            request_no: "refund-request-1".to_owned(),
            idempotency_key: "refund-exec-idem-1".to_owned(),
        })
        .await
        .expect_err("entitlement refund must be rejected");
    assert_eq!(error.code(), "unsupported-capability");
    let refunds: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM commerce_refund")
        .fetch_one(&pool)
        .await
        .expect("refund count");
    assert_eq!(refunds, 0);
    drop_payment_refund_schema(&pool, &schema).await;
}

#[tokio::test]
async fn payment_repository_rejects_subscription_item_despite_non_subscription_payment_evidence() {
    let Some((pool, schema)) = payment_refund_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_paid_sandbox_order(&pool).await;
    sqlx::query(
        "UPDATE commerce_payment_attempt SET callback_payload = '{\"targetAsset\":\"token_bank\"}' WHERE id = 'payment-attempt-1'",
    )
    .execute(&pool)
    .await
    .expect("seed non-subscription payment evidence");
    sqlx::query(
        "INSERT INTO commerce_order_item (id, tenant_id, organization_id, order_id, sku_snapshot_json) VALUES ('item-1', 'tenant-1', 'org-1', 'order-1', '{\"targetAsset\":\"subscription\"}')",
    )
    .execute(&pool)
    .await
    .expect("seed subscription order item");
    let command = CreateOwnerRefundCommand::new_with_currency(
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-1",
        Some("payment-attempt-1"),
        Some("500"),
        Some("USD"),
        Some("order_refund_request"),
        "refund-request-1",
        "refund-direct-idem-1",
    )
    .expect("refund command");

    let error = PostgresCommerceRefundStore::new(pool.clone())
        .create_owner_refund(command)
        .await
        .expect_err("direct payment refund must not bypass entitlement protection");
    assert_eq!(error.code(), "unsupported-capability");
    let refunds: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM commerce_refund")
        .fetch_one(&pool)
        .await
        .expect("refund count");
    assert_eq!(refunds, 0);
    sqlx::query(
        "INSERT INTO commerce_refund (id, tenant_id, organization_id, order_id, payment_attempt_id, refund_no, amount, currency_code, status, requested_by_type, request_no, idempotency_key, created_at, updated_at) VALUES ('legacy-refund', 'tenant-1', 'org-1', 'order-1', 'payment-attempt-1', 'RF-LEGACY', 500, 'USD', 'submitted', 'operator', 'legacy-request', 'legacy-idem', '1971-01-01T00:00:00Z', '1971-01-01T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("seed legacy entitlement refund");
    let error = PostgresCommerceRefundStore::new(pool.clone())
        .mark_owner_refund_provider_submission_processing(
            "tenant-1",
            Some("org-1"),
            "legacy-refund",
            "operator",
            Some("operator-1"),
            "retry-request",
            "retry-idem",
        )
        .await
        .expect_err("legacy entitlement refund must not be submitted without reversal");
    assert_eq!(error.code(), "unsupported-capability");
    let status: String =
        sqlx::query_scalar("SELECT status FROM commerce_refund WHERE id = 'legacy-refund'")
            .fetch_one(&pool)
            .await
            .expect("legacy refund status");
    assert_eq!(status, "submitted");
    let now_seconds = sqlx::query_scalar::<_, i64>("SELECT EXTRACT(EPOCH FROM NOW())::BIGINT")
        .fetch_one(&pool)
        .await
        .expect("database timestamp");
    let claimed = claim_due_refunds_postgres(&pool, "tenant-1", Some("org-1"), 10, now_seconds, 0)
        .await
        .expect("claim due refunds");
    assert!(claimed.is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM commerce_refund WHERE id = 'legacy-refund'"
        )
        .fetch_one(&pool)
        .await
        .expect("legacy refund status"),
        "submitted"
    );
    sqlx::query("UPDATE commerce_refund SET status = 'processing' WHERE id = 'legacy-refund'")
        .execute(&pool)
        .await
        .expect("mark prior provider submission");
    let claimed = claim_due_refunds_postgres(&pool, "tenant-1", Some("org-1"), 10, now_seconds, 0)
        .await
        .expect("reconcile prior provider submission");
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, "legacy-refund");
    drop_payment_refund_schema(&pool, &schema).await;
}

/// Seeds a committed team seat-shrink receipt, its frozen actual-paid-limited
/// partial-refund quote/obligation and the linked dedicated order refund
/// request. The captured payment attempt and the frozen quote match exactly.
async fn seed_dedicated_seat_shrink_refund(pool: &sqlx::PgPool) {
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, paid_at, expired_at, created_at, updated_at)
        VALUES
            ('order-seat', 'tenant-1', 'org-1', 'user-1', 'ORDER-SEAT', 'paid',
             'membership', 'USD', 'paid', NOW(), NOW() + INTERVAL '30 days', NOW(), NOW())
        "#,
    )
    .execute(pool)
    .await
    .expect("seed paid membership order");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type, payable_amount,
             discount_amount, currency_code, created_at)
        VALUES
            ('breakdown-seat', 'tenant-1', 'org-1', 'order-seat', 'order_total',
             '1000', '0', 'USD', NOW())
        "#,
    )
    .execute(pool)
    .await
    .expect("seed membership order total");
    sqlx::query(
        r#"
        INSERT INTO commerce_payment_attempt
            (id, tenant_id, organization_id, owner_user_id, payment_intent_id, order_id,
             attempt_no, payment_method, provider_code, out_trade_no, amount, currency_code,
             status, callback_payload, paid_at, request_no, idempotency_key, created_at, updated_at)
        VALUES
            ('payment-attempt-seat', 'tenant-1', 'org-1', 'user-1', 'payment-intent-seat',
             'order-seat', 'PAY-ATTEMPT-SEAT', 'sandbox', 'sandbox', 'OUT-TRADE-SEAT', '1000',
             'USD', 'succeeded', '{}', NOW(), 'pay-request-seat', 'pay-idem-seat',
             NOW(), NOW())
        "#,
    )
    .execute(pool)
    .await
    .expect("seed captured payment attempt");
    sqlx::query(
        r#"
        INSERT INTO commerce_membership_seat_shrink_request
            (id, tenant_id, organization_id, owner_user_id, subscription_id, expected_version,
             target_seats, idempotency_key, request_fingerprint, requested_at, status,
             membership_shrink_id, membership_receipt_json, previous_seats, occupied_seats,
             floor_seats, subscription_version_after, last_error, created_at, updated_at)
        VALUES
            ('shrink-seat-1', 'tenant-1', 'org-1', 'user-1', 'sub-seat-1', 0, 6,
             'shrink-key-seat-1', 'fingerprint-seat-1', NOW(), 'refund_obligation_pending',
             'mbr-shrink-seat-1', '{}'::jsonb, 10, 4, 3, 1, NULL, NOW(), NOW())
        "#,
    )
    .execute(pool)
    .await
    .expect("seed committed seat shrink receipt");
    sqlx::query(
        r#"
        INSERT INTO commerce_membership_seat_refund_quote
            (request_id, tenant_id, organization_id, owner_user_id, source_order_id,
             currency_code, paid_amount_minor, prior_refunds_minor, refundable_before_minor,
             previous_seats, target_seats, removed_seats, period_starts_at, period_ends_at,
             period_micros, remaining_micros, policy_version, quoted_refund_minor, created_at,
             payment_attempt_id, payment_method, provider_code, captured_amount_minor,
             captured_currency_code)
        VALUES
            ('shrink-seat-1', 'tenant-1', 'org-1', 'user-1', 'order-seat', 'USD', 1000, 0,
             1000, 10, 6, 4, NOW() - INTERVAL '10 days', NOW() + INTERVAL '20 days',
             2592000000000, 1728000000000, 'seat-shrink-prorated-v1', 600, NOW(),
             'payment-attempt-seat', 'sandbox', 'sandbox', 1000, 'USD')
        "#,
    )
    .execute(pool)
    .await
    .expect("seed frozen partial refund quote");
    sqlx::query(
        r#"
        INSERT INTO commerce_membership_seat_refund_obligation
            (id, tenant_id, organization_id, owner_user_id, request_id, source_order_id,
             amount_minor, currency_code, purpose, status, psp_request_id, psp_refund_reference,
             idempotency_key, attempts, last_error, created_at, updated_at, payment_attempt_id,
             payment_method, provider_code, captured_amount_minor, captured_currency_code,
             psp_idempotency_key)
        VALUES
            ('membership-seat-refund-shrink-seat-1', 'tenant-1', 'org-1', 'user-1',
             'shrink-seat-1', 'order-seat', 600, 'USD', 'membership_seat_shrink', 'submitted',
             NULL, NULL, 'membership-seat-refund:shrink-seat-1', 1, NULL, NOW(), NOW(),
             'payment-attempt-seat', 'sandbox', 'sandbox', 1000, 'USD',
             'refund-request:payment-refund:membership-seat-shrink-refund-shrink-seat-1')
        "#,
    )
    .execute(pool)
    .await
    .expect("seed dedicated seat shrink refund obligation");
    sqlx::query(
        r#"
        INSERT INTO commerce_membership_seat_refund_quote_line
            (id, request_id, line_no, tenant_id, organization_id, owner_user_id,
             period_id, period_kind, period_starts_at, period_ends_at, source_order_id,
             source_order_item_id, source_action, seats_basis, paid_amount_minor,
             prior_refunds_minor, refundable_before_minor, removed_seats_applied,
             coverage_starts_at, coverage_ends_at, coverage_micros, remaining_micros,
             currency_code, payment_attempt_id, payment_method, provider_code,
             captured_amount_minor, captured_currency_code, quoted_refund_minor,
             policy_version, created_at)
        VALUES
            ('membership-seat-refund-line-shrink-seat-1-0', 'shrink-seat-1', 0,
             'tenant-1', 'org-1', 'user-1', 'period-seat-1', 'current',
             NOW() - INTERVAL '10 days', NOW() + INTERVAL '20 days', 'order-seat',
             NULL, 'purchase', 10, 1000, 0, 1000, 4,
             NOW() - INTERVAL '10 days', NOW() + INTERVAL '20 days',
             2592000000000, 1728000000000, 'USD', 'payment-attempt-seat',
             'sandbox', 'sandbox', 1000, 'USD', 600, 'seat-shrink-prorated-v1', NOW())
        "#,
    )
    .execute(pool)
    .await
    .expect("seed dedicated seat shrink refund quote line");
    sqlx::query(
        "UPDATE commerce_membership_seat_refund_obligation \
         SET quote_line_id = 'membership-seat-refund-line-shrink-seat-1-0', \
             period_id = 'period-seat-1' \
         WHERE id = 'membership-seat-refund-shrink-seat-1'",
    )
    .execute(pool)
    .await
    .expect("link dedicated seat shrink refund obligation to its quote line");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_refund_request
            (id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
             target_asset, amount, currency_code, provider_amount, provider_currency_code,
             status, reason_code, reason_detail, review_comment, provider_reference_id,
             account_effect_reference_id, idempotency_key, created_at, updated_at, purpose,
             membership_seat_shrink_request_id, membership_seat_refund_obligation_id)
        VALUES
            ('membership-seat-shrink-refund-shrink-seat-1', 'tenant-1', 'org-1',
             'membership-seat-shrink-refund-shrink-seat-1', 'order-seat', 'user-1',
             'subscription', CAST('600' AS NUMERIC), 'USD', CAST('600' AS NUMERIC), 'USD',
             'provider_refund_processing', 'membership_seat_shrink',
             'dedicated team seat shrink partial refund', NULL, NULL, NULL,
             'membership-seat-refund:shrink-seat-1', NOW(), NOW(), 'membership_seat_shrink',
             'shrink-seat-1', 'membership-seat-refund-shrink-seat-1')
        "#,
    )
    .execute(pool)
    .await
    .expect("seed dedicated seat shrink order refund request");
}

fn dedicated_seat_shrink_refund_request() -> PaymentRefundExecutionRequest {
    PaymentRefundExecutionRequest {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        refund_request_id: "membership-seat-shrink-refund-shrink-seat-1".to_owned(),
        original_order_id: "order-seat".to_owned(),
        payment_attempt_id: Some("payment-attempt-seat".to_owned()),
        purpose: PaymentRefundPurpose::MembershipSeatShrink,
        amount: CommerceMoney::new("600").expect("amount"),
        currency_code: "USD".to_owned(),
        request_no: "membership-seat-shrink-refund-shrink-seat-1".to_owned(),
        idempotency_key:
            "refund-request:payment-refund:membership-seat-shrink-refund-shrink-seat-1".to_owned(),
    }
}

#[tokio::test]
async fn dedicated_membership_seat_shrink_partial_refund_reaches_the_provider() {
    let Some((pool, schema)) = payment_refund_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_dedicated_seat_shrink_refund(&pool).await;
    let adapter = StorePaymentRefundExecutorAdapter::postgres(pool.clone());
    let request = dedicated_seat_shrink_refund_request();
    let outcome = adapter
        .execute_provider_refund(request.clone())
        .await
        .expect("dedicated seat shrink partial refund must pass the entitlement guard");
    assert!(outcome.accepted);
    assert_eq!(outcome.status, "succeeded");
    let reference = outcome
        .provider_reference_id
        .clone()
        .expect("provider refund reference");
    let row = sqlx::query(
        r#"
        SELECT CAST(amount AS BIGINT) AS amount, currency_code, status, payment_attempt_id,
               refund_purpose, idempotency_key, request_no
        FROM commerce_refund
        WHERE id = $1
        "#,
    )
    .bind(&reference)
    .fetch_one(&pool)
    .await
    .expect("dedicated partial refund row");
    assert_eq!(row.get::<i64, _>("amount"), 600);
    assert_eq!(row.get::<String, _>("currency_code"), "USD");
    assert_eq!(row.get::<String, _>("status"), "succeeded");
    assert_eq!(
        row.get::<String, _>("payment_attempt_id"),
        "payment-attempt-seat"
    );
    assert_eq!(
        row.get::<String, _>("refund_purpose"),
        "membership_seat_shrink"
    );
    assert_eq!(
        row.get::<String, _>("idempotency_key"),
        "refund-request:payment-refund:membership-seat-shrink-refund-shrink-seat-1"
    );
    assert_eq!(
        row.get::<String, _>("request_no"),
        "membership-seat-shrink-refund-shrink-seat-1"
    );

    // Provider replay with the same identity returns the same refund record; a
    // second refund row is never created.
    let replay = adapter
        .execute_provider_refund(request)
        .await
        .expect("dedicated partial refund replay");
    assert_eq!(
        replay.provider_reference_id.as_deref(),
        Some(reference.as_str())
    );
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM commerce_refund WHERE order_id = 'order-seat'")
            .fetch_one(&pool)
            .await
            .expect("dedicated refund count");
    assert_eq!(count, 1);
    drop_payment_refund_schema(&pool, &schema).await;
}

#[tokio::test]
async fn generic_membership_refund_remains_rejected_despite_dedicated_evidence() {
    let Some((pool, schema)) = payment_refund_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    seed_dedicated_seat_shrink_refund(&pool).await;
    let store = PostgresCommerceRefundStore::new(pool.clone());

    // Same membership order, same amount and attempt, but generic purpose: the
    // existing entitlement-refund rejection must still win.
    let generic = CreateOwnerRefundCommand::new_with_currency(
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-seat",
        Some("payment-attempt-seat"),
        Some("600"),
        Some("USD"),
        Some("order_refund_request"),
        "generic-membership-refund-request",
        "refund-request:payment-refund:generic-membership-refund",
    )
    .expect("generic refund command");
    let error = store
        .create_owner_refund(generic)
        .await
        .expect_err("generic membership refund must stay rejected");
    assert_eq!(error.code(), "unsupported-capability");

    // Dedicated purpose without the linked proof must also fail closed.
    let unproven = CreateOwnerRefundCommand::new_with_currency(
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-seat",
        Some("payment-attempt-seat"),
        Some("600"),
        Some("USD"),
        Some("membership_seat_shrink"),
        "not-a-linked-seat-shrink-refund",
        "refund-request:payment-refund:not-a-linked-seat-shrink-refund",
    )
    .expect("unproven dedicated refund command")
    .with_refund_purpose(RefundPurpose::MembershipSeatShrink);
    let error = store
        .create_owner_refund(unproven)
        .await
        .expect_err("unproven dedicated purpose must fail closed");
    assert_eq!(error.code(), "conflict");

    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM commerce_refund WHERE order_id = 'order-seat'")
            .fetch_one(&pool)
            .await
            .expect("no generic or unproven refund row");
    assert_eq!(count, 0);
    drop_payment_refund_schema(&pool, &schema).await;
}

/// Each call creates its own schema so the two tests (and every other binary
/// sharing the test database) never share reduced `commerce_*` tables in
/// `public`; `CREATE TABLE IF NOT EXISTS` migrations elsewhere then keep the
/// production shape instead of inheriting this fixture's subset.
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn payment_refund_pool() -> Option<(sqlx::PgPool, String)> {
    let url = postgres_url()?;
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("order_refund_{}_{seq}", std::process::id());
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .ok()?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin)
    .await
    .ok()?;
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .ok()?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .after_connect({
            let schema = schema.clone();
            move |connection, _| {
                let schema = schema.clone();
                Box::pin(async move {
                    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                        "SET search_path TO {schema}, public"
                    )))
                    .execute(connection)
                    .await?;
                    Ok(())
                })
            }
        })
        .connect(&url)
        .await
        .ok()?;
    for statement in split_sql_statements(PAYMENT_REFUND_SCHEMA) {
        sqlx::query(sqlx::AssertSqlSafe(statement.as_str()))
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("schema failed on `{statement}`: {error}"));
    }
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/postgres/0039_membership_seat_shrink_requests.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply seat shrink request schema");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/postgres/0040_membership_seat_shrink_refund_execution.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply seat shrink refund evidence schema");
    sqlx::raw_sql(PAYMENT_REFUND_QUOTE_LINE_COMPAT)
        .execute(&pool)
        .await
        .expect("apply seat shrink refund quote-line fixture");
    Some((pool, schema))
}

async fn drop_payment_refund_schema(pool: &sqlx::PgPool, schema: &str) {
    let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(pool)
    .await;
}

async fn seed_paid_sandbox_order(pool: &sqlx::PgPool) {
    let now = "2026-07-08T00:00:00Z";
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, paid_at, expired_at, created_at, updated_at)
        VALUES
            ('order-1', 'tenant-1', 'org-1', 'user-1', 'ORDER-1', 'paid',
             'token_bank_recharge', 'USD', 'paid', CAST($1 AS TIMESTAMPTZ),
             '2099-01-01T00:00:00Z'::timestamptz, CAST($2 AS TIMESTAMPTZ), CAST($3 AS TIMESTAMPTZ))
        "#,
    )
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .expect("seed order");

    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type, payable_amount,
             discount_amount, currency_code, created_at)
        VALUES
            ('breakdown-1', 'tenant-1', 'org-1', 'order-1', 'order_total',
             '1000', '0', 'USD', $1)
        "#,
    )
    .bind(now)
    .execute(pool)
    .await
    .expect("seed amount");

    sqlx::query(
        r#"
        INSERT INTO commerce_payment_attempt
            (id, tenant_id, organization_id, owner_user_id, payment_intent_id, order_id,
             attempt_no, payment_method, provider_code, out_trade_no, amount, currency_code,
             status, callback_payload, paid_at, request_no, idempotency_key, created_at, updated_at)
            VALUES
            ('payment-attempt-1', 'tenant-1', 'org-1', 'user-1', 'payment-intent-1', 'order-1',
             'PAY-ATTEMPT-1', 'sandbox', 'sandbox', 'OUT-TRADE-1', '1000', 'USD',
             'succeeded', '{}', CAST($1 AS TIMESTAMPTZ), 'pay-request-1', 'pay-idem-1',
             CAST($2 AS TIMESTAMPTZ), CAST($3 AS TIMESTAMPTZ))
        "#,
    )
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .expect("seed payment attempt");
}

fn split_sql_statements(sql: &str) -> Vec<String> {
    sql.split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .map(str::to_owned)
        .collect()
}

const PAYMENT_REFUND_SCHEMA: &str = r#"
DROP TABLE IF EXISTS commerce_payment_event;
DROP TABLE IF EXISTS commerce_refund_event;
DROP TABLE IF EXISTS commerce_refund;
DROP TABLE IF EXISTS commerce_payment_attempt;
DROP TABLE IF EXISTS commerce_payment_channel;
DROP TABLE IF EXISTS commerce_payment_notify_domain;
DROP TABLE IF EXISTS commerce_order_amount_breakdown;
DROP TABLE IF EXISTS commerce_order_item;
DROP TABLE IF EXISTS commerce_order;
CREATE TABLE commerce_order (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    owner_user_id TEXT NOT NULL,
    order_no TEXT NOT NULL,
    status TEXT NOT NULL,
    subject TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    merchant_organization_id TEXT,
    shop_id TEXT,
    shipping_address_snapshot_json TEXT,
    shop_snapshot_json TEXT,
    payment_status TEXT,
    fulfillment_status TEXT,
    refund_status TEXT,
    request_no TEXT,
    idempotency_key TEXT,
    request_fingerprint TEXT,
    purchase_intent_key TEXT,
    membership_action TEXT,
    paid_at TIMESTAMPTZ,
    cancelled_at TIMESTAMPTZ,
    expired_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- Order-owned refund request that proves the dedicated team seat-shrink
-- partial refund. 0040 adds `purpose` and the unique shrink/obligation links.
CREATE TABLE commerce_order_refund_request (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    request_no TEXT NOT NULL,
    original_order_id TEXT NOT NULL,
    owner_user_id TEXT NOT NULL,
    target_asset TEXT NOT NULL,
    amount NUMERIC(20,0) NOT NULL,
    currency_code TEXT NOT NULL,
    provider_amount NUMERIC(20,0),
    provider_currency_code TEXT,
    status TEXT NOT NULL DEFAULT 'requested',
    reason_code TEXT,
    reason_detail TEXT,
    review_comment TEXT,
    provider_reference_id TEXT,
    account_effect_reference_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE commerce_order_item (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    sku_snapshot_json JSONB NOT NULL DEFAULT '{}'::jsonb
);

CREATE TABLE commerce_order_amount_breakdown (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    allocation_type TEXT NOT NULL,
    payable_amount NUMERIC(20,0) NOT NULL,
    discount_amount NUMERIC(20,0) NOT NULL DEFAULT 0,
    currency_code TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE commerce_payment_attempt (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    owner_user_id TEXT NOT NULL,
    payment_intent_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    attempt_no TEXT,
    payment_method TEXT NOT NULL,
    provider_code TEXT NOT NULL,
    channel_id TEXT,
    provider_account_id TEXT,
    provider_app_id TEXT,
    app_identity_id TEXT,
    merchant_id TEXT,
    payment_product TEXT,
    out_trade_no TEXT,
    amount TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    status TEXT NOT NULL,
    callback_payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    paid_at TIMESTAMPTZ,
    request_no TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT
);

CREATE TABLE commerce_payment_channel (
    id TEXT NOT NULL PRIMARY KEY,
    provider_account_id TEXT
);

-- Refund submission resolves the tenant's refund notify domain before calling
-- the PSP (shared resolve_refund_notify_url_postgres). The fixture models that
-- read so the submission path reaches the provider instead of failing with a
-- missing-relation storage error that the adapter classifies as retryable.
CREATE TABLE commerce_payment_notify_domain (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    protocol TEXT NOT NULL DEFAULT 'https',
    hostname TEXT NOT NULL,
    port INTEGER,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    status TEXT NOT NULL DEFAULT 'active',
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ
);

CREATE TABLE commerce_refund (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    order_id TEXT NOT NULL,
    payment_attempt_id TEXT NOT NULL,
    refund_no TEXT NOT NULL,
    amount NUMERIC(18,2) NOT NULL,
    currency_code TEXT NOT NULL,
    status TEXT NOT NULL,
    refund_purpose TEXT NOT NULL DEFAULT 'order_refund',
    refund_reason_code TEXT,
    requested_by_type TEXT NOT NULL,
    requested_by TEXT,
    request_no TEXT,
    idempotency_key TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    deleted_at TEXT
);

CREATE UNIQUE INDEX ux_commerce_refund_idempotency
    ON commerce_refund (tenant_id, order_id, idempotency_key)
    WHERE deleted_at IS NULL;

CREATE TABLE commerce_refund_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    event_no TEXT NOT NULL,
    refund_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    actor_type TEXT NOT NULL,
    actor_id TEXT,
    request_id TEXT,
    idempotency_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

-- The refund executor delegates to the payment repository, which appends an
-- `commerce_payment_event` row inside the same transaction as every refund
-- transition. `amount` is BIGINT integer minor units, matching
-- `sdkwork-payment`'s `0001_payment_baseline.sql`.
CREATE TABLE commerce_payment_event (
    id TEXT NOT NULL PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    payment_intent_id TEXT NOT NULL,
    payment_attempt_id TEXT,
    refund_id TEXT,
    event_type TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    provider_code TEXT,
    provider_transaction_id TEXT,
    out_trade_no TEXT,
    amount BIGINT NOT NULL,
    currency_code TEXT NOT NULL,
    source TEXT NOT NULL,
    actor_id TEXT,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
"#;

/// Baseline-era seat-shrink quote-line columns expected by the current refund
/// evidence guard. Migrations 0039/0040 predate the quote-line extraction.
const PAYMENT_REFUND_QUOTE_LINE_COMPAT: &str = r#"
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD COLUMN IF NOT EXISTS quote_line_id TEXT,
    ADD COLUMN IF NOT EXISTS period_id TEXT;

CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_quote_line (
    id TEXT PRIMARY KEY,
    request_id TEXT NOT NULL,
    line_no INTEGER NOT NULL,
    tenant_id TEXT NOT NULL,
    organization_id TEXT NOT NULL DEFAULT '0',
    owner_user_id TEXT NOT NULL,
    period_id TEXT NOT NULL,
    period_kind TEXT NOT NULL,
    period_starts_at TIMESTAMPTZ NOT NULL,
    period_ends_at TIMESTAMPTZ NOT NULL,
    source_order_id TEXT NOT NULL,
    source_order_item_id TEXT,
    source_action TEXT NOT NULL,
    seats_basis BIGINT NOT NULL,
    paid_amount_minor BIGINT NOT NULL,
    prior_refunds_minor BIGINT NOT NULL,
    refundable_before_minor BIGINT NOT NULL,
    removed_seats_applied BIGINT NOT NULL,
    coverage_starts_at TIMESTAMPTZ NOT NULL,
    coverage_ends_at TIMESTAMPTZ NOT NULL,
    coverage_micros BIGINT NOT NULL,
    remaining_micros BIGINT NOT NULL,
    currency_code TEXT NOT NULL,
    payment_attempt_id TEXT,
    payment_method TEXT,
    provider_code TEXT,
    captured_amount_minor BIGINT,
    captured_currency_code TEXT,
    quoted_refund_minor BIGINT NOT NULL,
    policy_version TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);
"#;
