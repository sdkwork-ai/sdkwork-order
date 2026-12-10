//! Late-payment disposition queue against PostgreSQL.
//!
//! A payment confirmed after its order reached a negative terminal state is
//! money already collected. These tests pin the queue behaviour that keeps that
//! money inside a reconciliation loop: claim, lease, release, and terminal
//! resolution.
//!
//! The pool is taken from the fail-closed helper, never the `_from_env`
//! variant: that one converts a missing URL *and* a broken migration into
//! `None`, so a test that returns early on `None` passes green while asserting
//! nothing. A contract test that can silently assert nothing is worse than no
//! test at all.

use sdkwork_order_repository_sqlx::order_payment_settlement::LatePaymentDispositionTask;
use sdkwork_order_repository_sqlx::order_points_recharge_e2e_postgres_pool_required_from_env;
use sdkwork_order_repository_sqlx::PostgresCommerceOrderStore;
use sqlx::PgPool;

const TENANT: &str = "100001";
const ORGANIZATION: &str = "0";
const OWNER: &str = "late-payment-owner";

async fn seed_late_payment(pool: &PgPool, order_id: &str, amount: Option<i64>) {
    sqlx::query("DELETE FROM commerce_order_late_payment WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(pool)
        .await
        .expect("clear late payment fixture");
    sqlx::query(
        "DELETE FROM commerce_order_amount_breakdown WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(TENANT)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("clear breakdown fixture");
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, created_at, updated_at)
        VALUES ($1, $2, $3, $4, $5, 'cancelled', 'membership', 'CNY', 'success', NOW(), NOW())
        ON CONFLICT (id) DO NOTHING
        "#,
    )
    .bind(order_id)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .bind(format!("NO-{order_id}"))
    .execute(pool)
    .await
    .expect("seed cancelled order");
    if let Some(amount) = amount {
        sqlx::query(
            r#"
            INSERT INTO commerce_order_amount_breakdown
                (id, tenant_id, organization_id, order_id, allocation_type, original_amount,
                 discount_amount, payable_amount, currency_code, created_at)
            VALUES ($1, $2, $3, $4, 'order_total',
                    CAST($5 AS NUMERIC), CAST(0 AS NUMERIC), CAST($5 AS NUMERIC), 'CNY', NOW())
            "#,
        )
        .bind(format!("{order_id}-amount"))
        .bind(TENANT)
        .bind(ORGANIZATION)
        .bind(order_id)
        .bind(amount.to_string())
        .execute(pool)
        .await
        .expect("seed breakdown");
    }
    sqlx::query(
        r#"
        INSERT INTO commerce_order_late_payment
            (tenant_id, organization_id, order_id, owner_user_id, payment_attempt_id,
             out_trade_no, payment_status, order_status, collected_amount, currency_code,
             settlement_amount_source, disposition, next_attempt_at, created_at, updated_at)
        SELECT CAST($1 AS TEXT), CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT),
               'pa-fixture', 'otn-fixture', 'success', 'cancelled',
               CASE WHEN b.payable_amount IS NOT NULL THEN b.payable_amount END,
               CASE WHEN b.payable_amount IS NOT NULL THEN b.currency_code END,
               CASE WHEN b.payable_amount IS NOT NULL THEN 'order_total' ELSE 'unresolved' END,
               'pending',
               CAST('2026-12-06T00:00:00Z' AS TIMESTAMPTZ),
               CAST('2026-12-06T00:00:00Z' AS TIMESTAMPTZ),
               CAST('2026-12-06T00:00:00Z' AS TIMESTAMPTZ)
        FROM (SELECT 1) AS anchor
        LEFT JOIN LATERAL (
            SELECT CAST(a.payable_amount AS NUMERIC) AS payable_amount,
                   COALESCE(NULLIF(a.currency_code, ''), 'CNY') AS currency_code
            FROM commerce_order_amount_breakdown a
            WHERE a.tenant_id = CAST($1 AS TEXT) AND a.order_id = CAST($3 AS TEXT)
              AND a.allocation_type = 'order_total'
            ORDER BY a.id LIMIT 1
        ) AS b ON TRUE
        ON CONFLICT (tenant_id, organization_id, order_id) DO NOTHING
        "#,
    )
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(order_id)
    .bind(OWNER)
    .execute(pool)
    .await
    .expect("enqueue late payment disposition");
}

fn task_for(order_id: &str) -> LatePaymentDispositionTask {
    LatePaymentDispositionTask {
        tenant_id: TENANT.to_owned(),
        organization_id: ORGANIZATION.to_owned(),
        order_id: order_id.to_owned(),
        owner_user_id: OWNER.to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
        order_status: "cancelled".to_owned(),
        collected_amount: None,
        currency_code: None,
        settlement_amount_source: "order_total".to_owned(),
        disposition: "pending".to_owned(),
        attempts: 1,
    }
}

#[tokio::test]
async fn late_payment_is_queued_leased_once_and_resolved_with_evidence() {
    let pool = order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .expect("PostgreSQL contract test database");
    let store = PostgresCommerceOrderStore::new(pool.clone());
    let order_id = "late-payment-contract-1";
    seed_late_payment(&pool, order_id, Some(9900)).await;

    // The collected amount comes from the order's captured total.
    let claimed = store
        .claim_late_payment_dispositions("2026-12-06T00:00:00Z", "2026-12-06T00:10:00Z", 100)
        .await
        .expect("claim late payment dispositions");
    let task = claimed
        .iter()
        .find(|task| task.order_id == order_id)
        .expect("the queued disposition is claimed");
    assert_eq!(task.collected_amount, Some(9900));
    assert_eq!(task.currency_code.as_deref(), Some("CNY"));
    assert_eq!(task.settlement_amount_source, "order_total");

    // An active lease hides the row from a concurrent worker.
    let second = store
        .claim_late_payment_dispositions("2026-12-06T00:05:00Z", "2026-12-06T00:15:00Z", 100)
        .await
        .expect("second claim");
    assert!(
        second.iter().all(|other| other.order_id != order_id),
        "a leased disposition must not be claimed twice"
    );

    // Claimable again once the lease lapses: the queue self-heals.
    let third = store
        .claim_late_payment_dispositions("2026-12-06T00:20:00Z", "2026-12-06T00:30:00Z", 100)
        .await
        .expect("third claim");
    let retaken = third
        .iter()
        .find(|other| other.order_id == order_id)
        .expect("an expired lease is claimable again");
    assert_eq!(
        retaken.attempts,
        task.attempts + 1,
        "each claim counts one attempt"
    );

    // Resolution is terminal and records its evidence.
    store
        .resolve_late_payment_disposition(&task, "refund_issued", r#"{"refundId":"refund-late-1"}"#)
        .await
        .expect("resolve late payment disposition");
    let resolved = store
        .claim_late_payment_dispositions("2026-12-06T00:40:00Z", "2026-12-06T00:50:00Z", 100)
        .await
        .expect("claim after resolve");
    assert!(
        resolved.iter().all(|other| other.order_id != order_id),
        "a resolved disposition leaves the queue"
    );

    sqlx::query("DELETE FROM commerce_order_late_payment WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("cleanup");
}

#[tokio::test]
async fn late_payment_without_a_captured_total_is_queued_as_unresolved() {
    let pool = order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .expect("PostgreSQL contract test database");
    let store = PostgresCommerceOrderStore::new(pool.clone());
    let order_id = "late-payment-contract-unresolved";
    seed_late_payment(&pool, order_id, None).await;

    let claimed = store
        .claim_late_payment_dispositions("2026-12-06T00:00:00Z", "2026-12-06T00:10:00Z", 100)
        .await
        .expect("claim unresolved disposition");
    let task = claimed
        .iter()
        .find(|task| task.order_id == order_id)
        .expect("an unpriceable late payment is still queued, never dropped");
    assert_eq!(task.collected_amount, None);
    assert_eq!(task.settlement_amount_source, "unresolved");

    // A failing worker releases with backoff instead of spinning.
    store
        .release_late_payment_disposition(&task, "2026-12-07T00:00:00Z", "provider timeout", false)
        .await
        .expect("release disposition");
    let immediate = store
        .claim_late_payment_dispositions("2026-12-06T01:00:00Z", "2026-12-06T01:10:00Z", 100)
        .await
        .expect("claim within backoff");
    assert!(
        immediate.iter().all(|other| other.order_id != order_id),
        "backoff keeps a failing row out of the next pass"
    );

    sqlx::query("DELETE FROM commerce_order_late_payment WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("cleanup");
}
