//! PostgreSQL contract test for the after-sales idempotency boundary.
//!
//! `commerce_after_sales_request.idempotency_key` used to have a non-unique
//! index, so concurrent identical submissions could both create a case. The
//! database now owns the invariant with a partial unique index on
//! `(tenant_id, order_id, idempotency_key)`; the repository must treat the
//! losing unique violation as an idempotent replay and return the persisted
//! case.
//!
//! Requires `SDKWORK_DATABASE_TEST_POSTGRES_URL`; skips cleanly when unset.

use sdkwork_order_repository_sqlx::{
    order_points_recharge_e2e_postgres_pool_from_env, PostgresCommerceOrderStore,
};
use sdkwork_order_service::CreateAfterSalesRequestCommand;

const TENANT: &str = "tenant-after-sales-idempotency";
const ORGANIZATION: &str = "org-1";
const OWNER: &str = "owner-1";
const ORDER_ID: &str = "order-after-sales-idempotency-1";
const IDEMPOTENCY_KEY: &str = "after-sales-idempotency-key-1";

async fn cleanup(pool: &sqlx::PgPool) {
    for statement in [
        "DELETE FROM commerce_after_sales_event WHERE tenant_id = 'tenant-after-sales-idempotency'",
        "DELETE FROM commerce_after_sales_request_item WHERE tenant_id = 'tenant-after-sales-idempotency'",
        "DELETE FROM commerce_after_sales_request WHERE tenant_id = 'tenant-after-sales-idempotency'",
        "DELETE FROM commerce_order_amount_breakdown WHERE tenant_id = 'tenant-after-sales-idempotency'",
        "DELETE FROM commerce_order WHERE tenant_id = 'tenant-after-sales-idempotency'",
    ] {
        let _ = sqlx::query(statement).execute(pool).await;
    }
}

async fn seed_paid_order(pool: &sqlx::PgPool) {
    // The shared e2e schema can retain rows for this order from an interrupted
    // earlier run; replace them instead of silently keeping a broken breakdown.
    let _ = sqlx::query("DELETE FROM commerce_order_amount_breakdown WHERE order_id = $1")
        .bind(ORDER_ID)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM commerce_order_item WHERE order_id = $1")
        .bind(ORDER_ID)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM commerce_order WHERE id = $1")
        .bind(ORDER_ID)
        .execute(pool)
        .await;
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
             currency_code, payment_status, fulfillment_status, refund_status, request_no,
             idempotency_key, created_at, paid_at, updated_at)
        VALUES
            ($1, $2, $3, $4, 'ORDER-AFTER-SALES-1', 'paid', 'physical_goods', 'CNY',
             'success', 'fulfilled', 'none', 'request-after-sales-1',
             'order-after-sales-1', NOW(), NOW(), NOW())
        "#,
    )
    .bind(ORDER_ID)
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(OWNER)
    .execute(pool)
    .await
    .expect("seed paid order");

    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown
            (id, tenant_id, organization_id, order_id, allocation_type, original_amount,
             discount_amount, payable_amount, currency_code, created_at)
        VALUES
            ('order-after-sales-1-amount', $1, $2, $3, 'order_total', 500, 0, 500, 'CNY', NOW())
        "#,
    )
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(ORDER_ID)
    .execute(pool)
    .await
    .expect("seed order amount breakdown");
}

fn command() -> CreateAfterSalesRequestCommand {
    CreateAfterSalesRequestCommand {
        after_sales_type: "refund".to_owned(),
        currency_code: Some("CNY".to_owned()),
        description: Some("concurrent idempotency contract test".to_owned()),
        idempotency_key: IDEMPOTENCY_KEY.to_owned(),
        items: Vec::new(),
        order_id: ORDER_ID.to_owned(),
        organization_id: Some(ORGANIZATION.to_owned()),
        owner_user_id: OWNER.to_owned(),
        reason_code: "damaged".to_owned(),
        request_no: "AS-REQ-IDEMPOTENCY-1".to_owned(),
        requested_amount: Some("500".to_owned()),
        tenant_id: TENANT.to_owned(),
    }
}

#[tokio::test]
async fn concurrent_identical_requests_replay_one_case_and_the_database_rejects_duplicates() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    cleanup(&pool).await;
    seed_paid_order(&pool).await;
    let store = PostgresCommerceOrderStore::new(pool.clone());

    let (first, second) = tokio::join!(
        store.create_after_sales_request(command()),
        store.create_after_sales_request(command())
    );
    let first = first.expect("first identical submission");
    let second = second.expect("second identical submission must replay, not duplicate");
    assert_eq!(
        first.after_sales_request_id, second.after_sales_request_id,
        "concurrent identical requests must resolve to one after-sales case"
    );

    let row_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM commerce_after_sales_request WHERE tenant_id = $1 AND order_id = $2 AND idempotency_key = $3",
    )
    .bind(TENANT)
    .bind(ORDER_ID)
    .bind(IDEMPOTENCY_KEY)
    .fetch_one(&pool)
    .await
    .expect("count after-sales cases");
    assert_eq!(
        1, row_count,
        "the unique boundary must hold exactly one case"
    );

    // Directly prove the invariant is owned by the database, not only by the
    // repository read-before-insert check: a different primary key with the
    // same idempotency boundary must be rejected.
    let duplicate = sqlx::query(
        r#"
        INSERT INTO commerce_after_sales_request
            (id, tenant_id, organization_id, after_sales_no, order_id, owner_user_id,
             after_sales_type, status, refund_status, return_status, exchange_status,
             reason_code, description, requested_amount, approved_amount, currency_code,
             requested_by_type, requested_by, request_no, idempotency_key, created_at, updated_at)
        VALUES
            ('after-sales-request-duplicate', $1, $2, 'AS-DUPLICATE', $3, $4, 'refund',
             'submitted', 'none', 'none', 'none', 'damaged', NULL, 500, 0, 'CNY',
             'buyer', $4, 'AS-REQ-DUPLICATE', $5, NOW(), NOW())
        "#,
    )
    .bind(TENANT)
    .bind(ORGANIZATION)
    .bind(ORDER_ID)
    .bind(OWNER)
    .bind(IDEMPOTENCY_KEY)
    .execute(&pool)
    .await;
    let error = duplicate.expect_err("a duplicate idempotency boundary must be rejected");
    assert!(
        matches!(
            &error,
            sqlx::Error::Database(database)
                if database.code().is_some_and(|code| code == "23505")
        ),
        "expected a unique violation, got {error}"
    );

    cleanup(&pool).await;
}
