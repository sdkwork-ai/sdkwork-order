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

#[tokio::test]
async fn postgres_team_renew_and_upgrade_quantity_is_locked_to_the_current_seat_pool() {
    let pool = order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .expect("PostgreSQL contract test database");
    const OWNER: &str = "membership-renew-align-user";
    const ORGANIZATION: &str = "org-renew-align";
    const PACKAGE: &str = "202";

    sqlx::query(
        r#"
        INSERT INTO membership_package_group (
            id, tenant_id, organization_id, external_id, group_no, name,
            status, sort_weight, created_at, updated_at
        ) VALUES (
            '720003', '100001', '0', 3, 'team-monthly-align', 'Team Monthly Align',
            'active', 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
        ) ON CONFLICT (id) DO NOTHING
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed team package group");
    sqlx::query(
        r#"
        INSERT INTO membership_plan (
            id, tenant_id, organization_id, plan_no, name, audience, rank,
            status, created_at, updated_at
        ) VALUES (
            'team-monthly-align', '100001', '0', 'team-monthly-align',
            'Team Monthly Align', 'team', 1, 'active',
            CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
        ) ON CONFLICT (id) DO UPDATE SET
            tenant_id = EXCLUDED.tenant_id,
            organization_id = EXCLUDED.organization_id,
            plan_no = EXCLUDED.plan_no,
            name = EXCLUDED.name,
            audience = EXCLUDED.audience,
            rank = EXCLUDED.rank,
            status = 'active'
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed team plan");
    sqlx::query(
        r#"
        INSERT INTO membership_package (
            id, tenant_id, organization_id, audience, external_id, package_no,
            package_group_id, sku_id, name, price_amount, price_unit,
            seat_min, seat_max, plan_id, plan_version_id, currency_code,
            duration_days, sort_weight, status, created_at, updated_at
        ) VALUES (
            '720004', '100001', '0', 'team', 202, 'team-monthly-align',
            '720003', 'sku-team-monthly-align', 'Team Monthly Align', 6800, 'seat',
            1, 100, 'team-monthly-align', NULL, 'CNY',
            30, 1, 'active', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
        ) ON CONFLICT (id) DO UPDATE SET
            price_amount = EXCLUDED.price_amount,
            price_unit = EXCLUDED.price_unit,
            seat_min = EXCLUDED.seat_min,
            seat_max = EXCLUDED.seat_max,
            plan_id = EXCLUDED.plan_id,
            status = 'active'
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed team package");
    sqlx::query(
        r#"
        INSERT INTO membership_subscription (
            id, tenant_id, organization_id, subscription_no, subject_type,
            subject_id, owner_user_id, plan_id, package_id, status,
            starts_at, expires_at, seats_purchased, seats_used, seat_policy,
            organization_binding_status, created_at, updated_at
        ) VALUES (
            'subscription-team-renew-align', '100001', '0',
            'team-renew-align', 'organization', $1, $2, 'team-monthly-align',
            '720004', 'active', CURRENT_TIMESTAMP, '2099-01-01T00:00:00Z',
            7, 0, 'strict', 'bound', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
        ) ON CONFLICT (id) DO UPDATE SET
            tenant_id = EXCLUDED.tenant_id,
            organization_id = EXCLUDED.organization_id,
            subject_type = EXCLUDED.subject_type,
            subject_id = EXCLUDED.subject_id,
            owner_user_id = EXCLUDED.owner_user_id,
            plan_id = EXCLUDED.plan_id,
            package_id = EXCLUDED.package_id,
            status = 'active',
            starts_at = EXCLUDED.starts_at,
            expires_at = EXCLUDED.expires_at,
            seats_purchased = EXCLUDED.seats_purchased,
            seats_used = EXCLUDED.seats_used,
            seat_policy = EXCLUDED.seat_policy,
            organization_binding_status = 'bound'
        "#,
    )
    .bind(ORGANIZATION)
    .bind(OWNER)
    .execute(&pool)
    .await
    .expect("seed current team subscription");
    sqlx::query(
        "DELETE FROM commerce_order WHERE tenant_id = $1 AND organization_id = $2 AND owner_user_id = $3 AND subject = 'membership'",
    )
    .bind("100001")
    .bind(ORGANIZATION)
    .bind(OWNER)
    .execute(&pool)
    .await
    .expect("clear team renewal fixture orders");

    let store = PostgresCommerceMembershipOrderStore::new(pool.clone());
    let omitted = store
        .create_membership_order(
            CreateMembershipOrderCommand::new(
                "100001",
                Some(ORGANIZATION),
                OWNER,
                PACKAGE,
                "renew",
                "wechat_pay",
                "wechat_native",
                "membership-renew-omitted-order",
                "membership-renew-omitted-item",
                "MB-RENEW-OMITTED",
                "MEMBERSHIP-RENEW-OMITTED",
                "2026-07-26T14:00:00Z",
                "2099-07-26T14:30:00Z",
                "membership-renew-omitted-idempotency",
                Some("membership-renew-omitted-client"),
                Some("membership-renew-seat-lock-test"),
                None,
                None,
                1,
            )
            .expect("valid omitted-quantity renewal command")
            .with_omitted_quantity(),
        )
        .await
        .expect("omitted renewal quantity adopts the current seat pool");
    assert_eq!(omitted.quantity, 7);
    assert_eq!(omitted.amount.as_str(), "47600");
    let snapshot_quantity: String = sqlx::query_scalar(
        "SELECT sku_snapshot_json::jsonb ->> 'quantity' FROM commerce_order_item WHERE id = $1",
    )
    .bind("membership-renew-omitted-item")
    .fetch_one(&pool)
    .await
    .expect("read renewal snapshot quantity");
    assert_eq!(snapshot_quantity, "7");

    let matched = store
        .create_membership_order(
            CreateMembershipOrderCommand::new(
                "100001",
                Some(ORGANIZATION),
                OWNER,
                PACKAGE,
                "renew",
                "wechat_pay",
                "wechat_native",
                "membership-renew-matched-order",
                "membership-renew-matched-item",
                "MB-RENEW-MATCHED",
                "MEMBERSHIP-RENEW-MATCHED",
                "2026-07-26T14:00:00Z",
                "2099-07-26T14:30:00Z",
                "membership-renew-matched-idempotency",
                Some("membership-renew-matched-client"),
                Some("membership-renew-seat-lock-test"),
                None,
                None,
                7,
            )
            .expect("valid matching-quantity renewal command"),
        )
        .await
        .expect("an explicit quantity equal to the current pool is accepted");
    assert_eq!(matched.order_id, omitted.order_id);
    assert!(matched.reused);
    assert_eq!(matched.quantity, 7);

    let error = store
        .create_membership_order(
            CreateMembershipOrderCommand::new(
                "100001",
                Some(ORGANIZATION),
                OWNER,
                PACKAGE,
                "renew",
                "wechat_pay",
                "wechat_native",
                "membership-renew-mismatch-order",
                "membership-renew-mismatch-item",
                "MB-RENEW-MISMATCH",
                "MEMBERSHIP-RENEW-MISMATCH",
                "2026-07-26T14:00:00Z",
                "2099-07-26T14:30:00Z",
                "membership-renew-mismatch-idempotency",
                Some("membership-renew-mismatch-client"),
                Some("membership-renew-seat-lock-test"),
                None,
                None,
                8,
            )
            .expect("valid differing-quantity renewal command"),
        )
        .await
        .expect_err("a renewal must not expand the seat pool");
    assert_eq!(
        error.kind(),
        &sdkwork_contract_service::CommerceServiceErrorKind::Validation
    );
    assert!(error.message().contains("keep the current team seat count"));

    let upgraded = store
        .create_membership_order(
            CreateMembershipOrderCommand::new(
                "100001",
                Some(ORGANIZATION),
                OWNER,
                PACKAGE,
                "upgrade",
                "wechat_pay",
                "wechat_native",
                "membership-upgrade-omitted-order",
                "membership-upgrade-omitted-item",
                "MB-UPGRADE-OMITTED",
                "MEMBERSHIP-UPGRADE-OMITTED",
                "2026-07-26T14:00:00Z",
                "2099-07-26T14:30:00Z",
                "membership-upgrade-omitted-idempotency",
                Some("membership-upgrade-omitted-client"),
                Some("membership-renew-seat-lock-test"),
                None,
                None,
                1,
            )
            .expect("valid omitted-quantity upgrade command")
            .with_omitted_quantity(),
        )
        .await
        .expect("omitted upgrade quantity adopts the current seat pool");
    assert_eq!(upgraded.quantity, 7);
    assert_eq!(upgraded.amount.as_str(), "47600");

    let upgrade_error = store
        .create_membership_order(
            CreateMembershipOrderCommand::new(
                "100001",
                Some(ORGANIZATION),
                OWNER,
                PACKAGE,
                "upgrade",
                "wechat_pay",
                "wechat_native",
                "membership-upgrade-mismatch-order",
                "membership-upgrade-mismatch-item",
                "MB-UPGRADE-MISMATCH",
                "MEMBERSHIP-UPGRADE-MISMATCH",
                "2026-07-26T14:00:00Z",
                "2099-07-26T14:30:00Z",
                "membership-upgrade-mismatch-idempotency",
                Some("membership-upgrade-mismatch-client"),
                Some("membership-renew-seat-lock-test"),
                None,
                None,
                8,
            )
            .expect("valid differing-quantity upgrade command"),
        )
        .await
        .expect_err("an upgrade must not expand the seat pool");
    assert_eq!(
        upgrade_error.kind(),
        &sdkwork_contract_service::CommerceServiceErrorKind::Validation
    );
    assert!(upgrade_error
        .message()
        .contains("keep the current team seat count"));
}
