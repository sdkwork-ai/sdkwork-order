//! User-visible record lists must default to newest first.
//!
//! `orders.admin.list`, `orders.admin.events.list` and `backend.refundRequests.list`
//! are the three order-module lists the enterprise console calls. The other
//! record lists asserted here back the order/trade/dispatch console surfaces:
//! after-sales events, shipment packages and tracking events, demand claims and
//! their events. Package display order (sort_weight), facets and ranking lists
//! are intentionally not part of this contract.
//!
//! Requires `SDKWORK_DATABASE_TEST_POSTGRES_URL`; skips cleanly when unset.

use sdkwork_order_repository_sqlx::{
    order_points_recharge_e2e_postgres_pool_from_env, PostgresCommerceOrderStore,
    PostgresCommerceRechargeStore, PostgresDemandClaimRepository,
};
use sdkwork_order_service::{
    AccountValueOrderSubject, AccountValueRequestListQuery, AfterSalesEventListQuery,
    DemandClaimListQuery, DemandClaimViewerRole, OrderManagementEventListQuery,
    OrderManagementListQuery, ShipmentPackageListQuery,
    ShipmentPackageManagementListQuery, ShipmentTrackingEventListQuery,
    ShipmentTrackingEventManagementListQuery,
};
use sqlx::PgPool;

const TENANT: &str = "tenant-record-list-default-order";

const AFTER_SALES_MIGRATION: &str = include_str!(
    "../../../database/migrations/postgres/0008_after_sales_and_shipment_tables.up.sql"
);
const AFTER_SALES_REFUND_LINK_MIGRATION: &str =
    include_str!("../../../database/migrations/postgres/0024_after_sales_refund_link.up.sql");
const DEMAND_CLAIMS_MIGRATION: &str =
    include_str!("../../../database/migrations/postgres/0019_demand_claims.up.sql");
const DEMAND_CLAIM_APP_FORMS_MIGRATION: &str =
    include_str!("../../../database/migrations/postgres/0020_demand_claim_app_forms.up.sql");

/// Serialize the tests in this binary: they share one test database and each
/// owns the same tenant namespace cleanup.
static RECORD_LIST_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn fixture_pool() -> Option<PgPool> {
    order_points_recharge_e2e_postgres_pool_from_env().await
}

async fn apply_migrations(pool: &PgPool, migrations: &[&'static str]) {
    let mut connection = pool.acquire().await.expect("acquire migration connection");
    sqlx::query(
        "SELECT pg_advisory_lock(hashtext('sdkwork_order_dispatch_e2e'))",
    )
    .execute(&mut *connection)
    .await
    .expect("lock record-list migration bootstrap");
    for migration in migrations {
        sqlx::raw_sql(*migration)
            .execute(&mut *connection)
            .await
            .expect("apply record-list migration");
    }
    sqlx::query(
        "SELECT pg_advisory_unlock(hashtext('sdkwork_order_dispatch_e2e'))",
    )
    .execute(&mut *connection)
    .await
    .expect("unlock record-list migration bootstrap");
}

async fn delete_tenant_rows(pool: &PgPool, statements: &[&'static str]) {
    for statement in statements {
        sqlx::query(*statement)
            .bind(TENANT)
            .execute(pool)
            .await
            .expect("clean record-list test rows");
    }
}

#[tokio::test]
async fn console_order_lists_default_to_newest_with_id_tiebreak() {
    let Some(pool) = fixture_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    let _guard = RECORD_LIST_TEST_LOCK.lock().await;
    delete_tenant_rows(
        &pool,
        &[
            "DELETE FROM commerce_order_event WHERE tenant_id = $1",
            "DELETE FROM commerce_order_refund_request WHERE tenant_id = $1",
            "DELETE FROM commerce_order_amount_breakdown WHERE tenant_id = $1",
            "DELETE FROM commerce_order_item WHERE tenant_id = $1",
            "DELETE FROM commerce_order WHERE tenant_id = $1",
        ],
    )
    .await;
    // The management list projection carries the partner snapshot columns
    // introduced after the minimal e2e fixture. They are additive here so the
    // shared fixture stays valid for every repository test.
    for alteration in [
        "ALTER TABLE commerce_order ADD COLUMN IF NOT EXISTS partner_id TEXT",
        "ALTER TABLE commerce_order ADD COLUMN IF NOT EXISTS partner_snapshot_json TEXT",
    ] {
        sqlx::query(alteration)
            .execute(&pool)
            .await
            .expect("align order fixture with management list projection");
    }

    for (id, created_at) in [
        ("RL-O-A", "2026-01-01T00:00:00Z"),
        ("RL-O-C", "2026-01-02T00:00:00Z"),
        ("RL-O-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_order (
                id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
                currency_code, created_at, updated_at)
            VALUES ($1, $2, '0', 'order-owner', $1, 'paid', 'record-list-test', 'CNY',
                    CAST($3 AS TIMESTAMPTZ), CAST($3 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .execute(&pool)
        .await
        .expect("seed order");
    }
    for (id, created_at) in [
        ("RL-E-A", "2026-01-01T00:00:00Z"),
        ("RL-E-C", "2026-01-02T00:00:00Z"),
        ("RL-E-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_order_event (
                id, tenant_id, organization_id, event_no, order_id, event_type, from_status,
                to_status, actor_type, actor_id, message, idempotency_key, created_at)
            VALUES ($1, $2, '0', $1, 'RL-O-B', 'status_changed', NULL, 'paid', 'system',
                    NULL, NULL, $1, CAST($3 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .execute(&pool)
        .await
        .expect("seed order event");
    }
    for (id, created_at) in [
        ("RL-R-A", "2026-01-01T00:00:00Z"),
        ("RL-R-C", "2026-01-02T00:00:00Z"),
        ("RL-R-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_order_refund_request (
                id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
                target_asset, amount, currency_code, status, idempotency_key, created_at,
                updated_at)
            VALUES ($1, $2, '0', $1, 'RL-O-B', 'order-owner', 'token_bank', 100, 'CNY',
                    'requested', $1, CAST($3 AS TIMESTAMPTZ), CAST($3 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .execute(&pool)
        .await
        .expect("seed refund request");
    }

    let store = PostgresCommerceOrderStore::new(pool.clone());
    let first_page = store
        .list_management_orders(
            OrderManagementListQuery::new(TENANT, None, None, None, Some(1), Some(2))
                .expect("order list query"),
        )
        .await
        .expect("list management orders");
    let first_ids: Vec<&str> = first_page
        .items
        .iter()
        .map(|item| item.order_id.as_str())
        .collect();
    assert_eq!(first_ids, ["RL-O-C", "RL-O-B"]);
    assert_eq!(first_page.total, 3);
    let second_page = store
        .list_management_orders(
            OrderManagementListQuery::new(TENANT, None, None, None, Some(2), Some(2))
                .expect("order list query"),
        )
        .await
        .expect("list management orders page 2");
    assert_eq!(
        second_page
            .items
            .iter()
            .map(|item| item.order_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-O-A"],
        "offset continuation must follow the same newest-first order"
    );

    let events = store
        .list_management_order_events(
            OrderManagementEventListQuery::new(
                TENANT,
                None,
                "RL-O-B",
                Some(1),
                Some(20),
            )
            .expect("event list query"),
        )
        .await
        .expect("list order events");
    assert_eq!(
        events.items.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(),
        ["RL-E-C", "RL-E-B", "RL-E-A"]
    );

    let refunds = PostgresCommerceRechargeStore::new(pool.clone())
        .list_order_refund_requests(AccountValueRequestListQuery {
            tenant_id: TENANT.to_owned(),
            organization_id: None,
            owner_user_id: None,
            subject: Some(AccountValueOrderSubject::RefundRequest),
            status: None,
            page: 1,
            page_size: 20,
        })
        .await
        .expect("list refund requests");
    assert_eq!(
        refunds
            .items
            .iter()
            .map(|item| item.request_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-R-C", "RL-R-B", "RL-R-A"]
    );
}

#[tokio::test]
async fn after_sales_and_shipment_record_lists_default_to_newest() {
    let Some(pool) = fixture_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    let _guard = RECORD_LIST_TEST_LOCK.lock().await;
    apply_migrations(
        &pool,
        &[AFTER_SALES_MIGRATION, AFTER_SALES_REFUND_LINK_MIGRATION],
    )
    .await;
    delete_tenant_rows(
        &pool,
        &[
            "DELETE FROM commerce_shipment_tracking_event WHERE tenant_id = $1",
            "DELETE FROM commerce_shipment_package WHERE tenant_id = $1",
            "DELETE FROM commerce_shipment WHERE tenant_id = $1",
            "DELETE FROM commerce_after_sales_event WHERE tenant_id = $1",
            "DELETE FROM commerce_after_sales_request WHERE tenant_id = $1",
            "DELETE FROM commerce_fulfillment_order WHERE tenant_id = $1",
            "DELETE FROM commerce_order WHERE tenant_id = $1",
        ],
    )
    .await;

    sqlx::query(
        r#"
        INSERT INTO commerce_order (
            id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
            currency_code, created_at, updated_at)
        VALUES ('RL-S-O', $1, '0', 'ship-owner', 'RL-S-O', 'paid', 'record-list-test',
                'CNY', CAST('2026-01-01T00:00:00Z' AS TIMESTAMPTZ),
                CAST('2026-01-01T00:00:00Z' AS TIMESTAMPTZ))
        "#,
    )
    .bind(TENANT)
    .execute(&pool)
    .await
    .expect("seed shipment order");
    sqlx::query(
        r#"
        INSERT INTO commerce_fulfillment_order (
            id, tenant_id, organization_id, fulfillment_no, order_id, fulfillment_type,
            status, created_at, updated_at)
        VALUES ('RL-F-1', $1, '0', 'RL-F-1', 'RL-S-O', 'physical', 'pending',
                CAST('2026-01-01T00:00:00Z' AS TIMESTAMPTZ),
                CAST('2026-01-01T00:00:00Z' AS TIMESTAMPTZ))
        "#,
    )
    .bind(TENANT)
    .execute(&pool)
    .await
    .expect("seed fulfillment");
    sqlx::query(
        r#"
        INSERT INTO commerce_shipment (
            id, tenant_id, organization_id, shipment_no, fulfillment_id, carrier_code,
            tracking_no, status, created_at, updated_at)
        VALUES ('RL-SH-1', $1, '0', 'RL-SH-1', 'RL-F-1', 'sf', 'TRACK-1', 'created',
                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')
        "#,
    )
    .bind(TENANT)
    .execute(&pool)
    .await
    .expect("seed shipment");
    for (id, created_at) in [
        ("RL-P-A", "2026-01-01T00:00:00Z"),
        ("RL-P-C", "2026-01-02T00:00:00Z"),
        ("RL-P-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_shipment_package (
                id, tenant_id, organization_id, shipment_id, package_no, package_type,
                tracking_no, status, created_at)
            VALUES ($1, $2, '0', 'RL-SH-1', $1, 'standard', NULL, 'created',
                    CAST($3 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .execute(&pool)
        .await
        .expect("seed shipment package");
    }
    for (id, event_time) in [
        ("RL-T-A", "2026-01-01T00:00:00Z"),
        ("RL-T-C", "2026-01-02T00:00:00Z"),
        ("RL-T-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_shipment_tracking_event (
                id, tenant_id, organization_id, shipment_id, tracking_event_no, event_type,
                event_status, event_time, location_text, created_at)
            VALUES ($1, $2, '0', 'RL-SH-1', $1, 'in_transit', NULL, $3, NULL,
                    CAST($4 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(event_time)
        .bind(event_time)
        .execute(&pool)
        .await
        .expect("seed tracking event");
    }
    sqlx::query(
        r#"
        INSERT INTO commerce_after_sales_request (
            id, tenant_id, organization_id, after_sales_no, order_id, owner_user_id,
            after_sales_type, status, refund_status, return_status, exchange_status,
            reason_code, description, requested_amount, approved_amount, currency_code,
            requested_by_type, requested_by, request_no, idempotency_key, created_at,
            updated_at)
        VALUES ('RL-AS-1', $1, '0', 'RL-AS-1', 'RL-S-O', 'ship-owner', 'refund',
                'submitted', 'none', 'none', 'none', 'quality', '', '100', '0', 'CNY',
                'buyer', 'ship-owner', 'RL-AS-1', 'RL-AS-1',
                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')
        "#,
    )
    .bind(TENANT)
    .execute(&pool)
    .await
    .expect("seed after-sales request");
    for (id, created_at) in [
        ("RL-AE-A", "2026-01-01T00:00:00Z"),
        ("RL-AE-C", "2026-01-02T00:00:00Z"),
        ("RL-AE-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_after_sales_event (
                id, tenant_id, organization_id, after_sales_id, event_no, event_type,
                from_status, to_status, actor_type, actor_id, request_id, idempotency_key,
                created_at)
            VALUES ($1, $2, '0', 'RL-AS-1', $1, 'status_changed', NULL, 'submitted',
                    'buyer', 'ship-owner', NULL, $1, CAST($3 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .execute(&pool)
        .await
        .expect("seed after-sales event");
    }

    let store = PostgresCommerceOrderStore::new(pool.clone());
    let after_sales_events = store
        .list_after_sales_events(
            AfterSalesEventListQuery::new(
                TENANT,
                None,
                "ship-owner",
                "RL-AS-1",
                Some(1),
                Some(20),
            )
            .expect("after-sales event query"),
        )
        .await
        .expect("list after-sales events");
    assert_eq!(
        after_sales_events
            .items
            .iter()
            .map(|event| event.event_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-AE-C", "RL-AE-B", "RL-AE-A"]
    );

    let owner_packages = store
        .list_owner_shipment_packages(
            ShipmentPackageListQuery::new(
                TENANT,
                None,
                "ship-owner",
                "RL-SH-1",
                Some(1),
                Some(20),
            )
            .expect("owner package query"),
        )
        .await
        .expect("list owner shipment packages");
    assert_eq!(
        owner_packages
            .items
            .iter()
            .map(|item| item.package_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-P-C", "RL-P-B", "RL-P-A"]
    );
    let management_packages = store
        .list_management_shipment_packages(
            ShipmentPackageManagementListQuery::new(
                TENANT,
                Some("0"),
                "RL-SH-1",
                Some(1),
                Some(20),
            )
            .expect("management package query"),
        )
        .await
        .expect("list management shipment packages");
    assert_eq!(
        management_packages
            .items
            .iter()
            .map(|item| item.package_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-P-C", "RL-P-B", "RL-P-A"]
    );

    let owner_events = store
        .list_owner_shipment_tracking_events(
            ShipmentTrackingEventListQuery::new(
                TENANT,
                None,
                "ship-owner",
                "RL-SH-1",
                Some(1),
                Some(20),
            )
            .expect("owner tracking query"),
        )
        .await
        .expect("list owner tracking events");
    assert_eq!(
        owner_events
            .items
            .iter()
            .map(|item| item.event_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-T-C", "RL-T-B", "RL-T-A"],
        "tracking events keep the true event time as the sort key, newest first"
    );
    let management_events = store
        .list_management_shipment_tracking_events(
            ShipmentTrackingEventManagementListQuery::new(
                TENANT,
                Some("0"),
                "RL-SH-1",
                Some(1),
                Some(20),
            )
            .expect("management tracking query"),
        )
        .await
        .expect("list management tracking events");
    assert_eq!(
        management_events
            .items
            .iter()
            .map(|item| item.event_id.as_str())
            .collect::<Vec<_>>(),
        ["RL-T-C", "RL-T-B", "RL-T-A"]
    );
}

#[tokio::test]
async fn demand_claim_record_lists_default_to_newest_created_at() {
    let Some(pool) = fixture_pool().await else {
        eprintln!("SKIP: SDKWORK_DATABASE_TEST_POSTGRES_URL is not configured");
        return;
    };
    let _guard = RECORD_LIST_TEST_LOCK.lock().await;
    apply_migrations(
        &pool,
        &[DEMAND_CLAIMS_MIGRATION, DEMAND_CLAIM_APP_FORMS_MIGRATION],
    )
    .await;
    delete_tenant_rows(
        &pool,
        &[
            "DELETE FROM commerce_demand_claim_event WHERE tenant_id = $1",
            "DELETE FROM commerce_demand_claim WHERE tenant_id = $1",
        ],
    )
    .await;
    for (id, created_at, updated_at) in [
        ("RL-DC-A", "2026-01-01T00:00:00Z", "2026-01-05T00:00:00Z"),
        ("RL-DC-C", "2026-01-02T00:00:00Z", "2026-01-03T00:00:00Z"),
        ("RL-DC-B", "2026-01-02T00:00:00Z", "2026-01-04T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_demand_claim (
                id, tenant_id, organization_id, claim_no, demand_id, demand_title, demand_type,
                publisher_user_id, bidder_user_id, quote_amount_minor, quote_currency, proposal,
                status, request_no, idempotency_key, submitted_at, created_at, updated_at)
            VALUES ($1, $2, '0', $1, $1, 'record-list-test', 'other', 'claim-publisher',
                    'claim-bidder', 100, 'CNY', 'proposal', 'submitted', $1, $1,
                    CAST($3 AS TIMESTAMPTZ), CAST($3 AS TIMESTAMPTZ),
                    CAST($4 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .bind(updated_at)
        .execute(&pool)
        .await
        .expect("seed demand claim");
    }
    for (id, created_at) in [
        ("RL-DCE-A", "2026-01-01T00:00:00Z"),
        ("RL-DCE-C", "2026-01-02T00:00:00Z"),
        ("RL-DCE-B", "2026-01-02T00:00:00Z"),
    ] {
        sqlx::query(
            r#"
            INSERT INTO commerce_demand_claim_event (
                id, tenant_id, claim_id, event_no, event_type, from_status, to_status,
                actor_type, actor_id, message, idempotency_key, created_at)
            VALUES ($1, $2, 'RL-DC-A', $1, 'status_changed', NULL, 'submitted', 'bidder',
                    'claim-bidder', NULL, $1, CAST($3 AS TIMESTAMPTZ))
            "#,
        )
        .bind(id)
        .bind(TENANT)
        .bind(created_at)
        .execute(&pool)
        .await
        .expect("seed demand claim event");
    }

    let repository = PostgresDemandClaimRepository::new(pool.clone());
    let (claims, total) = repository
        .list_claims(&DemandClaimListQuery {
            tenant_id: TENANT.to_owned(),
            organization_id: None,
            viewer_user_id: "claim-bidder".to_owned(),
            role: DemandClaimViewerRole::Provider,
            status: None,
            status_group: None,
            demand_id: None,
            page: 1,
            page_size: 20,
        })
        .await
        .expect("list demand claims");
    assert_eq!(total, 3);
    assert_eq!(
        claims.iter().map(|claim| claim.id.as_str()).collect::<Vec<_>>(),
        ["RL-DC-C", "RL-DC-B", "RL-DC-A"],
        "claims use created_at, not updated_at, for the default order"
    );

    let events = repository
        .list_events(TENANT, None, "RL-DC-A", 200)
        .await
        .expect("list demand claim events");
    assert_eq!(
        events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(),
        ["RL-DCE-C", "RL-DCE-B", "RL-DCE-A"]
    );
}

#[test]
fn dispatch_record_lists_encode_newest_first_defaults() {
    let source = include_str!("../src/postgres_dispatch.rs").replace("\r\n", "\n");
    for expected in [
        "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $7 OFFSET $8",
        "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $6 OFFSET $7",
        "ORDER BY o.created_at DESC, o.id DESC",
        "ORDER BY {order_expr} t.created_at DESC, t.id DESC",
        "ORDER BY created_at DESC, id DESC",
    ] {
        assert!(
            source.contains(expected),
            "dispatch record list default drifted: missing `{expected}`"
        );
    }
    for forbidden in [
        "ORDER BY t.updated_at DESC, t.id DESC",
        "ORDER BY o.created_at ASC, o.id ASC",
        "ORDER BY {order_expr} t.created_at ASC, t.id ASC",
        "ORDER BY created_at ASC, id ASC",
        "ORDER BY o.created_at ASC, o.id ASC",
    ] {
        assert!(
            !source.contains(forbidden),
            "dispatch record list still uses old order: `{forbidden}`"
        );
    }
    // The credential review and worker inbox queries are constants concatenated
    // in one string; assert the exact tails separately.
    assert!(source.contains(
        "FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND worker_id = $2 ORDER BY created_at DESC, id DESC"
    ));
    assert!(source.contains(
        "FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND status = 'pending' ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3"
    ));
    assert!(source.contains(
        "FROM commerce_dispatch_material\nWHERE tenant_id = $1 AND task_id = $2\nORDER BY created_at DESC, id DESC"
    ));
}

#[test]
fn dispatch_non_record_list_orderings_are_preserved() {
    let source = include_str!("../src/postgres_dispatch.rs");
    for preserved in [
        "ORDER BY seq ASC, id ASC",
        "ORDER BY service_type ASC, version DESC, id ASC",
        "ORDER BY service_type ASC, organization_id ASC, id ASC",
        "ORDER BY rating DESC, completed_count DESC, credit_score DESC, id ASC",
    ] {
        assert!(
            source.contains(preserved),
            "non-record configured/ranked order must be preserved: `{preserved}`"
        );
    }

    let packages = include_str!("../src/postgres_account_value.rs");
    assert!(packages.contains("ORDER BY sort_weight ASC, id ASC"));
    assert!(packages.contains("ORDER BY sort_weight ASC, plan_code ASC"));
    let recharge = include_str!("../src/postgres_recharge.rs");
    assert!(recharge.contains("ORDER BY scope_rank ASC, sort_weight ASC, currency_code ASC, price_amount ASC, id ASC"));
    let carriers = include_str!("../src/postgres_carrier.rs");
    assert!(carriers.contains("ORDER BY sort_order ASC, carrier_code ASC, id ASC"));
    let management = include_str!("../src/postgres_management.rs");
    assert!(management.contains("ORDER BY bucket_count DESC, o.scene_code ASC"));
    assert!(management.contains("ORDER BY bucket_count DESC, tag.value ASC"));
}
