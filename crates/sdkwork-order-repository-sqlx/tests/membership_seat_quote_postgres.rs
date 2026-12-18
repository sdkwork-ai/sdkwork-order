//! Live-PostgreSQL contract for the immutable remaining-term seat quote.
//!
//! Run:
//! `SDKWORK_DATABASE_TEST_POSTGRES_URL=... cargo test -p
//! sdkwork-order-repository-sqlx --test membership_seat_quote_postgres -- --ignored`

use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use sdkwork_order_repository_sqlx::PostgresCommerceMembershipOrderStore;
use sdkwork_order_service::CreateMembershipOrderCommand;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;

static SCHEMA_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn database_url() -> String {
    std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL").unwrap_or_else(|_| {
        "postgresql://sdkwork_ai_dev:sdkworkdev123@127.0.0.1:5432/sdkwork_ai_dev".to_owned()
    })
}

async fn isolated_store() -> (PgPool, PostgresCommerceMembershipOrderStore) {
    let url = database_url();
    let schema = format!(
        "order_membership_quote_{}_{}_{}",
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
        "../../../../sdkwork-membership/database/ddl/baseline/postgres/0001_membership_baseline.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership baseline for its read contract");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-membership/database/migrations/postgres/0014_membership_team_seat_suspension.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership seat suspension migration");
    sqlx::raw_sql(include_str!(
        "../../../../sdkwork-membership/database/migrations/postgres/0017_membership_team_term.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply membership term migration");

    sqlx::query(
        r#"
        INSERT INTO membership_package_group
            (id, tenant_id, organization_id, category, audience, external_id, group_no, name,
             billing_cycle, duration_days, sort_weight, status, created_at, updated_at)
        VALUES ('phase1-group', '100001', '0', 'token', 'team', 601, 'phase1-group',
                'Phase 1 Team', 'month', 30, 0, 'active', NOW(), NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed package group");
    sqlx::query(
        r#"
        INSERT INTO membership_package
            (id, tenant_id, organization_id, category, audience, external_id, package_no,
             package_group_id, plan_id, name, price_amount, currency_code, price_unit,
             sku_id, seat_min, seat_max, seat_points_amount, point_amount, discount, duration_days,
             recurrence_cycle, sort_weight, status, created_at, updated_at)
        VALUES ('phase1-package', '100001', '0', 'token', 'team', 701, 'phase1-package',
                'phase1-group', 'phase1-plan', 'Phase 1 Team', '99.00', 'CNY', 'seat',
                'sku-phase1-team', 3, 50, 1000, 0, 100, 30, 'month', 0, 'active', NOW(), NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed package");
    sqlx::query(
        r#"
        INSERT INTO membership_subscription
            (id, tenant_id, organization_id, category, subscription_no, subject_type, subject_id,
             owner_user_id, plan_id, package_id, current_period_id, source_order_id, status,
             starts_at, expires_at, seats_purchased, seats_used, created_at, updated_at)
        VALUES ('phase1-subscription', '100001', '900001', 'token', 'phase1-subscription',
                'organization', '900001', '42', 'phase1-plan', 'phase1-package',
                'phase1-period', 'phase1-source-order', 'active',
                '2028-02-01T00:00:00Z', '2028-03-02T00:00:00Z', 10, 4, NOW(), NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed subscription");
    sqlx::query(
        r#"
        INSERT INTO membership_period
            (id, tenant_id, organization_id, category, period_no, subscription_id, subject_type,
             subject_id, plan_id, starts_at, ends_at, status, source_order_id, created_at, updated_at)
        VALUES ('phase1-period', '100001', '900001', 'token', 'phase1-period',
                'phase1-subscription', 'organization', '900001', 'phase1-plan',
                '2028-02-01T00:00:00Z', '2028-03-02T00:00:00Z', 'active',
                'phase1-source-order', NOW(), NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed period");
    sqlx::query(
        r#"
        INSERT INTO membership_team_term
            (id, uuid, tenant_id, organization_id, subscription_id, period_id,
             source_order_id, source_order_line_id, source_requested_at,
             seat_unit_price_minor, currency_code, seat_floor, seat_ceiling,
             seat_credit_monthly_amount, seat_credit_policy_version,
             pricing_source, captured_at, version, created_at)
        VALUES ('phase1-term', 'phase1-term-uuid', '100001', '900001',
                'phase1-subscription', 'phase1-period', 'phase1-source-order',
                'phase1-source-line', '2028-02-01T00:00:00Z', 9900, 'CNY', 3, 50,
                NULL, NULL, 'test_snapshot', '2028-02-01T00:00:00Z', 1, NOW())
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed team term");
    let store = PostgresCommerceMembershipOrderStore::new(pool.clone());
    (pool, store)
}

fn command(order_id: &str, requested_at: &str, idempotency_key: &str) -> CreateMembershipOrderCommand {
    CreateMembershipOrderCommand::new(
        "100001",
        Some("900001"),
        "42",
        "701",
        "add_seats",
        "wechat_pay",
        "wechat_native",
        order_id,
        &format!("{order_id}-line"),
        &format!("NO-{order_id}"),
        &format!("OUT-{order_id}"),
        requested_at,
        "2028-02-20T00:00:00Z",
        idempotency_key,
        None,
        None,
        None,
        None,
        4,
    )
    .expect("valid expansion order")
}

#[tokio::test]
#[ignore = "requires SDKWORK_DATABASE_TEST_POSTGRES_URL"]
async fn quote_uses_exact_microseconds_and_replays_without_a_second_order() {
    let (pool, store) = isolated_store().await;
    let requested_at = "2028-02-15T12:34:56.123456Z";
    let first_command = command("phase1-expansion-order", requested_at, "phase1-idem");
    let outcome = store
        .create_membership_order(first_command.clone())
        .await
        .expect("create prorated seat order");
    assert_eq!(outcome.amount.as_str(), "20428");
    let requested: chrono::DateTime<chrono::Utc> =
        chrono::DateTime::parse_from_rfc3339(requested_at)
            .expect("request timestamp")
            .with_timezone(&chrono::Utc);
    let start = chrono::DateTime::parse_from_rfc3339("2028-02-01T00:00:00.000000Z")
        .expect("term start")
        .with_timezone(&chrono::Utc);
    let end = chrono::DateTime::parse_from_rfc3339("2028-03-02T00:00:00.000000Z")
        .expect("term end")
        .with_timezone(&chrono::Utc);
    let total = (end - start).num_microseconds().expect("term microseconds");
    let remaining = (end - requested)
        .num_microseconds()
        .expect("remaining microseconds");
    let numerator = 9900i128 * 4 * i128::from(remaining);
    let expected = (numerator + i128::from(total) - 1) / i128::from(total);
    assert_eq!(outcome.amount.as_str(), expected.to_string());

    let (stored_requested, total_micros, remaining_micros, quote_amount, currency): (
        chrono::DateTime<chrono::Utc>,
        i64,
        i64,
        i64,
        String,
    ) = sqlx::query_as(
        r#"
        SELECT requested_at, total_time_micros, remaining_time_micros,
               quoted_amount_minor, currency_code
        FROM commerce_membership_seat_quote
        WHERE order_id = 'phase1-expansion-order'
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("load quote");
    assert_eq!(stored_requested, requested);
    assert_eq!(total_micros, total);
    assert_eq!(remaining_micros, remaining);
    assert_eq!(quote_amount, expected as i64);
    assert_eq!(currency, "CNY");
    let stored_order_requested: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT requested_at FROM commerce_order WHERE id = 'phase1-expansion-order'")
            .fetch_one(&pool)
            .await
            .expect("load order requested_at");
    assert_eq!(stored_order_requested, requested);

    sqlx::query("UPDATE membership_package SET price_amount = '199.00' WHERE id = 'phase1-package'")
        .execute(&pool)
        .await
        .expect("change mutable catalog price after quote");
    let mut second = command(
        "phase1-expansion-order-two",
        requested_at,
        "phase1-idem-two",
    );
    second.quantity = 2;
    let second_outcome = store
        .create_membership_order(second)
        .await
        .expect("create second prorated order");
    assert_eq!(
        second_outcome.amount.as_str(),
        "10214",
        "the later order still uses the frozen term unit price, not the changed catalog"
    );
    let mut long_window = command(
        "phase1-expansion-order-long-window",
        requested_at,
        "phase1-idem-long-window",
    );
    long_window.expire_at = "2028-03-20T00:00:00Z".to_owned();
    long_window.quantity = 1;
    store
        .create_membership_order(long_window)
        .await
        .expect("the order payment window is capped at the term end");
    let expires_at_term_end: bool = sqlx::query_scalar(
        r#"
        SELECT o.expired_at = q.period_ends_at
        FROM commerce_order o
        JOIN commerce_membership_seat_quote q
          ON q.tenant_id = o.tenant_id AND q.order_id = o.id
        WHERE o.id = 'phase1-expansion-order-long-window'
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("compare capped order expiry with term end");
    assert!(expires_at_term_end);

    let replay = store
        .create_membership_order(first_command)
        .await
        .expect("replay order creation");
    assert_eq!(replay.order_id, outcome.order_id);
    let order_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order WHERE idempotency_key = 'phase1-idem'",
    )
    .fetch_one(&pool)
    .await
    .expect("count replayed orders");
    assert_eq!(order_count, 1);
}
