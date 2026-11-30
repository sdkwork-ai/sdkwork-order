use sdkwork_order_service::CreateMembershipOrderCommand;

use crate::test_postgres_pool::order_points_recharge_e2e_postgres_pool_required_from_env;
use crate::PostgresCommerceMembershipOrderStore;

#[tokio::test]
async fn postgres_concurrent_membership_purchase_intent_has_one_active_order() {
    let pool = order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .expect("PostgreSQL contract test database");
    let owner_user_id = "membership-concurrency-user";
    sqlx::query(
        "DELETE FROM commerce_order WHERE tenant_id = $1 AND organization_id = $2 AND owner_user_id = $3 AND subject = 'membership'",
    )
    .bind("100001")
    .bind("0")
    .bind(owner_user_id)
    .execute(&pool)
    .await
    .expect("clear membership concurrency fixture");

    let mut tasks = Vec::with_capacity(20);
    for index in 0..20 {
        let store = PostgresCommerceMembershipOrderStore::new(pool.clone());
        let command = CreateMembershipOrderCommand::new(
            "100001",
            Some("0"),
            owner_user_id,
            "201",
            "purchase",
            "wechat_pay",
            "wechat_native",
            &format!("membership-postgres-order-{index}"),
            &format!("membership-postgres-item-{index}"),
            &format!("MB-PG-{index}"),
            &format!("MEMBERSHIP-PG-{index}"),
            "2026-07-26T14:00:00Z",
            "2099-07-26T14:30:00Z",
            &format!("membership-postgres-idempotency-{index}"),
            Some(&format!("membership-postgres-client-{index}")),
            Some("postgres-concurrency-test"),
            None,
            None,
            1,
        )
        .expect("membership concurrency command");
        tasks.push(tokio::spawn(async move {
            store.create_membership_order(command).await
        }));
    }

    let mut winner_id = None;
    for task in tasks {
        let outcome = task
            .await
            .expect("membership concurrency task")
            .expect("membership concurrency create");
        match winner_id.as_ref() {
            Some(expected) => assert_eq!(&outcome.order_id, expected),
            None => winner_id = Some(outcome.order_id),
        }
    }

    let active_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM commerce_order
        WHERE tenant_id = $1
          AND organization_id = $2
          AND owner_user_id = $3
          AND subject = 'membership'
          AND status IN ('draft', 'pending', 'pending_payment', 'unpaid', 'wait_pay', 'created')
        "#,
    )
    .bind("100001")
    .bind("0")
    .bind(owner_user_id)
    .fetch_one(&pool)
    .await
    .expect("count active membership purchase intents");
    assert_eq!(active_count, 1);
}

#[tokio::test]
async fn postgres_membership_recharge_uses_catalog_price_and_replays_idempotently() {
    let pool = order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .expect("PostgreSQL contract test database");
    let owner_user_id = "membership-recharge-user";
    sqlx::query(
        "DELETE FROM commerce_order WHERE tenant_id = $1 AND organization_id = $2 AND owner_user_id = $3 AND subject = 'membership'",
    )
    .bind("100001")
    .bind("0")
    .bind(owner_user_id)
    .execute(&pool)
    .await
    .expect("clear membership recharge fixture");

    let command = CreateMembershipOrderCommand::new(
        "100001",
        Some("0"),
        owner_user_id,
        "201",
        "recharge",
        "wechat_pay",
        "wechat_native",
        "membership-recharge-postgres-order",
        "membership-recharge-postgres-item",
        "MB-RECHARGE-PG",
        "MEMBERSHIP-RECHARGE-PG",
        "2026-07-26T14:00:00Z",
        "2099-07-26T14:30:00Z",
        "membership-recharge-postgres-idempotency",
        Some("membership-recharge-postgres-client"),
        Some("postgres-recharge-test"),
        Some(500),
        None,
        1,
    )
    .expect("membership recharge command");
    let store = PostgresCommerceMembershipOrderStore::new(pool.clone());
    let outcome = store
        .create_membership_order(command.clone())
        .await
        .expect("server-priced membership recharge");
    assert_eq!(outcome.package_id, "201");
    // The catalog stores "68.00" (major units); the order amount is normalized
    // to integer minor units.
    assert_eq!(outcome.amount.as_str(), "6800");
    assert_eq!(outcome.duration_days, 0);

    let snapshot_grant: String = sqlx::query_scalar(
        "SELECT sku_snapshot_json::jsonb ->> 'grantQuantity' FROM commerce_order_item WHERE id = $1",
    )
    .bind(&command.order_item_id)
    .fetch_one(&pool)
    .await
    .expect("read persisted recharge grant");
    assert_eq!(snapshot_grant, "500");

    let replay = store
        .create_membership_order(command.clone())
        .await
        .expect("identical membership recharge replay");
    assert_eq!(replay.order_id, outcome.order_id);
    assert_eq!(replay.amount.as_str(), outcome.amount.as_str());

    let mut changed = command;
    changed.grant_quantity = Some(501);
    let error = store
        .create_membership_order(changed)
        .await
        .expect_err("changed grant must not reuse the paid order intent");
    assert_eq!(
        error.kind(),
        &sdkwork_contract_service::CommerceServiceErrorKind::Validation
    );
    assert!(error.message().contains("server package rule"));
}
