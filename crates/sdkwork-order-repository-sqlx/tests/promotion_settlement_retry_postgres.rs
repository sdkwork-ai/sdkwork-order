use sdkwork_order_repository_sqlx::{
    order_points_recharge_e2e_postgres_pool_from_env, PostgresCommerceOrderStore,
};
use sdkwork_order_service::OwnerOrderPaymentStatePort;
use uuid::Uuid;

#[tokio::test]
async fn promotion_retry_claim_is_exclusive_and_completion_requires_the_lease() {
    if std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL").is_err() {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping promotion retry PG test");
        return;
    };
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        return;
    };
    let tenant = format!("promotion-retry-{}", Uuid::new_v4().simple());
    let order_a = format!("order-a-{}", Uuid::new_v4().simple());
    let order_b = format!("order-b-{}", Uuid::new_v4().simple());
    for order_id in [&order_a, &order_b] {
        sqlx::query(
            r#"
            INSERT INTO commerce_order_promotion_settlement_retry
                (tenant_id, organization_id, order_id, owner_user_id, attempts, next_attempt_at)
            VALUES ($1, '0', $2, 'owner', 1, '2026-11-30T11:59:00.000Z'::timestamptz)
            "#,
        )
        .bind(&tenant)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("seed promotion retry");
    }
    let store = PostgresCommerceOrderStore::new(pool.clone());
    let now = "2026-11-30T12:00:00.000Z";
    let lease = "2026-11-30T12:10:00.000Z";

    let first = store
        .claim_due_promotion_discount_retries(now, lease, 100)
        .await
        .expect("first claim");
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|task| task.next_attempt_at == lease));
    let concurrent = store
        .claim_due_promotion_discount_retries(now, lease, 100)
        .await
        .expect("concurrent claim");
    assert!(concurrent.is_empty());

    store
        .complete_promotion_discount_retry(
            &tenant,
            Some("0"),
            &order_a,
            "2026-11-30T12:05:00.000Z",
            None,
            None,
        )
        .await
        .expect("stale completion");
    let retained: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_a)
    .fetch_one(&pool)
    .await
    .expect("count retained task");
    assert_eq!(retained, 1);

    store
        .complete_promotion_discount_retry(&tenant, Some("0"), &order_a, lease, None, None)
        .await
        .expect("complete with lease");
    let removed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_a)
    .fetch_one(&pool)
    .await
    .expect("count removed task");
    assert_eq!(removed, 0);

    sqlx::query(
        "UPDATE commerce_order_promotion_settlement_retry SET next_attempt_at = '2026-11-30T11:59:00.000Z'::timestamptz WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_b)
    .execute(&pool)
    .await
    .expect("expire lease");
    let reclaimed = store
        .claim_due_promotion_discount_retries(now, "2026-11-30T12:20:00.000Z", 100)
        .await
        .expect("reclaim expired task");
    assert_eq!(reclaimed.len(), 1);
    store
        .complete_promotion_discount_retry(&tenant, Some("0"), &order_b, lease, None, None)
        .await
        .expect("late completion");
    let still_retained: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_b)
    .fetch_one(&pool)
    .await
    .expect("count reclaimed task");
    assert_eq!(still_retained, 1);
    store
        .complete_promotion_discount_retry(
            &tenant,
            Some("0"),
            &order_b,
            "2026-11-30T12:20:00.000Z",
            Some("2026-11-30T12:30:00.000Z"),
            Some("retry"),
        )
        .await
        .expect("reschedule with current lease");
    let attempts: i32 = sqlx::query_scalar(
        "SELECT attempts FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_b)
    .fetch_one(&pool)
    .await
    .expect("read retry attempts");
    assert_eq!(attempts, 2);

    store
        .fail_promotion_discount_retry(
            &tenant,
            Some("0"),
            &order_b,
            // The reschedule moved the claim lease to 12:30; a failure must be
            // reported against the current lease, not the expired one.
            "2026-11-30T12:30:00.000Z",
            "permanent promotion rejection",
        )
        .await
        .expect("fail with current lease");
    let (status, attempts, last_error): (String, i32, String) = sqlx::query_as(
        "SELECT status, attempts, last_error FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_b)
    .fetch_one(&pool)
    .await
    .expect("read terminal failure");
    assert_eq!(status, "failed");
    assert_eq!(attempts, 3);
    assert_eq!(last_error, "permanent promotion rejection");

    sqlx::query(
        "UPDATE commerce_order_promotion_settlement_retry SET next_attempt_at = '2026-11-30T11:59:00.000Z'::timestamptz WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_b)
    .execute(&pool)
    .await
    .expect("expire failed task");
    let failed = store
        .claim_due_promotion_discount_retries(now, "2026-11-30T12:40:00.000Z", 100)
        .await
        .expect("failed task claim");
    assert!(failed.is_empty());

    store
        .enqueue_promotion_discount_retry(
            &sdkwork_order_service::OrderPaymentSettlementAttempt {
                tenant_id: tenant.clone(),
                organization_id: Some("0".to_owned()),
                owner_user_id: "owner".to_owned(),
                order_id: order_b.clone(),
                payment_attempt_id: None,
                out_trade_no: None,
            },
            "new settlement failure",
        )
        .await
        .expect("reenqueue terminal task");
    let reset: String = sqlx::query_scalar(
        "SELECT status FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(&tenant)
    .bind(&order_b)
    .fetch_one(&pool)
    .await
    .expect("read reset status");
    assert_eq!(reset, "retrying");

    sqlx::query("DELETE FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1")
        .bind(&tenant)
        .execute(&pool)
        .await
        .expect("cleanup promotion retries");
}
