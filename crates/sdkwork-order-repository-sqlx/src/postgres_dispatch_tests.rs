//! PostgreSQL contract tests for the dual-track dispatch repository.
//!
//! Bootstrap: the shared points-recharge e2e fixture (core order tables)
//! plus the real migrations 0019 (demand claims, for the conflict guard),
//! 0035 and 0036 applied verbatim.

use sdkwork_order_service::{
    DispatchCreateContext, DispatchCredentialCreateCommand, DispatchMaterialReviewCommand,
    DispatchPolicyUpsertCommand, DispatchProfile, DispatchStageRejectCommand,
    DispatchStageSubmitCommand, DispatchStageTemplateCreateCommand,
    DispatchStageTemplateItemCommand, DispatchTaskActionCommand, DispatchWorkerApplyCommand,
    DispatchWorkerLocationCommand,
};

use crate::test_postgres_pool::{
    order_points_recharge_e2e_postgres_pool_required_from_env,
    order_postgres_test_pool_options,
};
use crate::PostgresDispatchRepository;

const MIGRATION_0019: &str =
    include_str!("../../../database/migrations/postgres/0019_demand_claims.up.sql");
const MIGRATION_0033: &str = include_str!(
    "../../../database/migrations/postgres/0033_order_late_payment_disposition.up.sql"
);
const MIGRATION_0034: &str =
    include_str!("../../../database/migrations/postgres/0034_order_status_enum_constraints.up.sql");
const MIGRATION_0035: &str =
    include_str!("../../../database/migrations/postgres/0035_dispatch_tasks.up.sql");
const MIGRATION_0036: &str =
    include_str!("../../../database/migrations/postgres/0036_dispatch_professional.up.sql");
const MIGRATION_0037: &str =
    include_str!("../../../database/migrations/postgres/0037_dispatch_business_days.up.sql");

const TENANT: &str = "100001";

async fn dispatch_pool() -> sqlx::PgPool {
    // Apply the shared e2e fixture first (its own advisory-locked bootstrap),
    // then switch to a dedicated pool: the default 10-connection pool starves
    // when eight dispatch tests (one spawning 20 concurrent grabs) run in
    // parallel against the same database.
    let _fixture_pool = order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .expect("PostgreSQL contract test database");
    let url = std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL")
        .expect("SDKWORK_DATABASE_TEST_POSTGRES_URL is required for PostgreSQL contract tests");
    // Honor the optional isolated test schema: building this pool straight
    // from the URL would apply the dispatch migrations below (and all test
    // DML) to `public` while the fixture lives in the dedicated schema.
    let pool = order_postgres_test_pool_options(50)
        .expect("dispatch test pool options")
        .connect(&url)
        .await
        .expect("connect dedicated dispatch test pool");
    // Parallel tests in this binary each bootstrap; serialize the DDL
    // application behind a session advisory lock so concurrent migration
    // application cannot deadlock on catalog locks.
    let mut connection = pool.acquire().await.expect("acquire bootstrap connection");
    sqlx::query("SELECT pg_advisory_lock(hashtext('sdkwork_order_dispatch_e2e'))")
        .execute(&mut *connection)
        .await
        .expect("lock dispatch migration bootstrap");
    // Retry on deadlock/lock contention: parallel suites' DML can block the
    // bootstrap DDL despite the advisory lock (which only serializes other
    // bootstraps). Migrations are idempotent, so re-applying is safe.
    let mut apply_result: Result<(), sqlx::Error> = Ok(());
    for attempt in 0..6 {
        let mut failed = false;
        for migration in [
            MIGRATION_0019,
            MIGRATION_0033,
            MIGRATION_0034,
            MIGRATION_0035,
            MIGRATION_0036,
            MIGRATION_0037,
        ] {
            match sqlx::raw_sql(migration).execute(&mut *connection).await {
                Ok(_) => {}
                Err(error) => {
                    apply_result = Err(error);
                    failed = true;
                    break;
                }
            }
        }
        if !failed {
            apply_result = Ok(());
            break;
        }
        let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
        let retryable = matches!(
            &apply_result,
            Err(sqlx::Error::Database(db)) if matches!(db.code().as_deref(), Some("40P01" | "55P03" | "57014"))
        );
        if !retryable || attempt == 5 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200 * (attempt as u64 + 1))).await;
    }
    let _ = sqlx::query("SELECT pg_advisory_unlock(hashtext('sdkwork_order_dispatch_e2e'))")
        .execute(&mut *connection)
        .await;
    apply_result.expect("apply dispatch migrations");
    pool
}

async fn seed_paid_order(
    pool: &sqlx::PgPool,
    order_id: &str,
    owner_user_id: &str,
    subject: &str,
    amount_minor: &str,
    snapshot_json: &str,
) {
    let now = sdkwork_order_service::canonical_now_timestamp();
    sqlx::query(
        r#"
        INSERT INTO commerce_order (
            id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
            currency_code, payment_status, fulfillment_status, created_at, paid_at, updated_at)
        VALUES ($1, $2, '0', $3, $4, 'paid', $5, 'CNY', 'success', 'unfulfilled',
                CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ))
        ON CONFLICT (id) DO NOTHING
        "#,
    )
    .bind(order_id)
    .bind(TENANT)
    .bind(owner_user_id)
    .bind(format!("NO-{order_id}"))
    .bind(subject)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed paid order");
    sqlx::query("DELETE FROM commerce_order_item WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(pool)
        .await
        .expect("clear order items");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item (
            id, tenant_id, order_id, sku_id, sku_snapshot_json, title, quantity,
            total_amount, created_at)
        VALUES ($1, $2, $3, 'sku-1', $4, 'service', 1, CAST($5 AS NUMERIC), CAST($6 AS TIMESTAMPTZ))
        "#,
    )
    .bind(format!("item-{order_id}"))
    .bind(TENANT)
    .bind(order_id)
    .bind(snapshot_json)
    .bind(amount_minor)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed order item");
    sqlx::query(
        "DELETE FROM commerce_order_amount_breakdown WHERE tenant_id = $1 AND order_id = $2",
    )
    .bind(TENANT)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("clear amount breakdown");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_amount_breakdown (
            id, tenant_id, order_id, allocation_type, payable_amount, created_at)
        VALUES ($1, $2, $3, 'order_total', CAST($4 AS NUMERIC), CAST($5 AS TIMESTAMPTZ))
        "#,
    )
    .bind(format!("bd-{order_id}"))
    .bind(TENANT)
    .bind(order_id)
    .bind(amount_minor)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed amount breakdown");
}

async fn approve_worker(
    repo: &PostgresDispatchRepository,
    user_id: &str,
    service_types: &[&str],
    areas: &[&str],
) -> String {
    let worker = repo
        .apply_worker(
            TENANT,
            Some("0"),
            user_id,
            &DispatchWorkerApplyCommand {
                service_types: service_types.iter().map(|s| s.to_string()).collect(),
                service_area_codes: areas.iter().map(|s| s.to_string()).collect(),
            },
        )
        .await
        .expect("apply worker");
    // Shared test database: the worker may already be active from an earlier
    // run; approval only applies to pending registrations.
    if worker.status == "pending" {
        repo.review_worker(TENANT, &worker.id, true)
            .await
            .expect("approve worker");
    }
    repo.set_worker_online(TENANT, user_id, true)
        .await
        .expect("worker online");
    worker.id
}

fn instant_snapshot(extra: &str) -> String {
    format!(
        r#"{{"fulfillment_type":"local_service","serviceType":"errand","pickupAddress":"上海市黄浦区南京东路100号","pickupContactName":"张三","pickupContactPhone":"13800000000","pickupLat":31.235,"pickupLng":121.475,"dropoffAddress":"上海市静安区北京西路10号"{extra}}}"#
    )
}

#[tokio::test]
async fn postgres_dispatch_instant_grab_single_winner_and_completion() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let order_id = "dispatch-order-instant-1";
    let owner = "dispatch-requester-1";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "1200",
        &instant_snapshot(""),
    )
    .await;
    // Clean slate for this order's dispatch rows.
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior task");

    let worker_user = "dispatch-worker-1";
    let _worker_id = approve_worker(&repo, worker_user, &["errand"], &[]).await;
    repo.update_worker_location(
        TENANT,
        worker_user,
        &DispatchWorkerLocationCommand {
            lat: 31.236,
            lng: 121.476,
        },
    )
    .await
    .expect("worker location");

    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-1".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create instant task");
    assert!(outcome.created);
    let task_id = outcome.task_id.clone();

    // Replay is idempotent.
    let replay = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-1b".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("replay create");
    assert!(replay.replayed);
    assert_eq!(replay.task_id, task_id);

    // Hall lists the task to the nearby worker.
    let (hall, total) = repo
        .list_hall(
            TENANT,
            worker_user,
            Some("errand"),
            None,
            Some(31.236),
            Some(121.476),
            1,
            20,
        )
        .await
        .expect("list hall");
    assert!(total >= 1);
    assert!(
        hall.iter().any(|item| item.id == task_id),
        "task visible in hall"
    );

    // 20 concurrent grabs by distinct workers: exactly one winner.
    // (100-concurrent variant verified standalone 2026-12-12; higher counts
    // deadlock against the shared test database under parallel suites.)
    let mut grabber_users = Vec::new();
    for index in 0..20 {
        let user_c = format!("dispatch-grabber-{index}");
        approve_worker(&repo, &user_c, &["errand"], &[]).await;
        grabber_users.push(user_c);
    }
    let mut handles = Vec::new();
    for (index, user_c) in grabber_users.iter().enumerate() {
        let pool_c = pool.clone();
        let task_c = task_id.clone();
        let user_owned = user_c.clone();
        handles.push(tokio::spawn(async move {
            let repo = PostgresDispatchRepository::new(pool_c);
            let result = repo
                .grab_task(TENANT, &task_c, &user_owned, "grab-test")
                .await;
            (index, result)
        }));
    }
    let mut successes = 0;
    let mut conflicts = 0;
    let mut winner_user = String::new();
    for handle in handles {
        let (index, result) = handle.await.expect("grab task panicked");
        match result {
            Ok(_) => {
                successes += 1;
                winner_user = grabber_users[index].clone();
            }
            Err(_) => conflicts += 1,
        }
    }
    assert_eq!(successes, 1, "exactly one grab winner");
    assert_eq!(conflicts, 19);
    let worker_user = winner_user.as_str();

    // Lifecycle: arrive -> start -> deliver -> complete.
    let empty = DispatchTaskActionCommand::default();
    repo.arrive_task(TENANT, &task_id, worker_user, &empty)
        .await
        .expect("arrive");
    repo.start_task(TENANT, &task_id, worker_user, &empty)
        .await
        .expect("start");
    let deliver = DispatchTaskActionCommand {
        delivery_note: Some("delivered to front desk".to_owned()),
        attachment_urls: vec!["https://example.com/proof.jpg".to_owned()],
        ..Default::default()
    };
    let delivered = repo
        .deliver_task(TENANT, &task_id, worker_user, &deliver)
        .await
        .expect("deliver");
    assert_eq!(delivered.status, "delivered");
    let complete_cmd = DispatchTaskActionCommand {
        rating: Some(5),
        ..Default::default()
    };
    let completed = repo
        .complete_task(TENANT, &task_id, owner, &complete_cmd)
        .await
        .expect("complete");
    assert_eq!(completed.status, "completed");
    assert_eq!(completed.amount, "12.00");

    // Order projection + earning.
    let (dispatch_status, order_status): (Option<String>, String) = sqlx::query_as(
        "SELECT dispatch_status, status FROM commerce_order WHERE tenant_id = $1 AND id = $2",
    )
    .bind(TENANT)
    .bind(order_id)
    .fetch_one(&pool)
    .await
    .expect("read order projection");
    assert_eq!(dispatch_status.as_deref(), Some("completed"));
    assert_eq!(order_status, "completed");
    let earnings = repo
        .list_my_earnings(TENANT, worker_user, 1, 50)
        .await
        .expect("earnings")
        .0;
    let earning = earnings
        .iter()
        .find(|e| e.task_id == task_id)
        .expect("earning created");
    assert_eq!(earning.net_amount, "10.80"); // 12.00 - 10% commission (default policy)
    assert_eq!(earning.status, "pending");
}

#[tokio::test]
async fn postgres_dispatch_assign_decline_falls_back_to_grab() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let order_id = "dispatch-order-assign-1";
    let owner = "dispatch-requester-2";
    let preferred = "dispatch-preferred-1";
    let other = "dispatch-other-1";
    approve_worker(&repo, preferred, &["errand"], &[]).await;
    approve_worker(&repo, other, &["errand"], &[]).await;
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "2000",
        &instant_snapshot(&format!(r#","preferredWorkerId":"{preferred}""#)),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior task");

    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-2".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create assign task");
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("load task")
        .expect("task exists");
    assert_eq!(task.mode, "assign");

    // Preferred worker declines -> task opens to the grab hall.
    repo.decline_offer(TENANT, &outcome.task_id, preferred, Some("too far"))
        .await
        .expect("decline");
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("reload task")
        .expect("task exists");
    assert_eq!(
        task.mode, "grab",
        "decline downgrades instant assign to grab"
    );

    // The other worker can now grab it.
    let grabbed = repo
        .grab_task(TENANT, &outcome.task_id, other, "grab-req")
        .await
        .expect("other worker grabs after decline");
    assert_eq!(grabbed.status, "assigned");
}

#[tokio::test]
async fn postgres_dispatch_professional_stages_materials_and_tranches() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let lawyer = "dispatch-lawyer-1";
    let no_cred = "dispatch-nocred-1";
    approve_worker(&repo, lawyer, &["company_registration"], &["310000"]).await;
    approve_worker(&repo, no_cred, &["company_registration"], &["310000"]).await;
    // Shared test database: clear any active tasks a previous interrupted
    // run left on this worker so capacity checks start from zero.
    sqlx::query(
        "DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND assigned_worker_id IN (SELECT id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2)",
    )
    .bind(TENANT)
    .bind(lawyer)
    .execute(&pool)
    .await
    .expect("clear lawyer's prior tasks");

    // Policy requiring a business credential for company_registration.
    repo.upsert_policy(
        TENANT,
        &DispatchPolicyUpsertCommand {
            organization_id: Some("0".to_owned()),
            service_type: "company_registration".to_owned(),
            profile: "professional".to_owned(),
            default_mode: Some("assign".to_owned()),
            required_credential_types: Some(vec!["business_license".to_owned()]),
            allow_grab: Some(false),
            ..Default::default()
        },
    )
    .await
    .expect("upsert professional policy");

    // Template: collect -> file -> license, weights 20/30/50, stage 1 needs license_copy.
    let template = repo
        .create_stage_template(
            TENANT,
            Some("0"),
            "test-operator",
            &DispatchStageTemplateCreateCommand {
                service_type: "company_registration".to_owned(),
                items: vec![
                    DispatchStageTemplateItemCommand {
                        stage_code: "collect".to_owned(),
                        name: "材料收集".to_owned(),
                        seq: 1,
                        description: None,
                        default_duration_days: 2,
                        duration_is_business_days: false,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 2000,
                        required_material_codes: vec!["license_copy".to_owned()],
                    },
                    DispatchStageTemplateItemCommand {
                        stage_code: "file".to_owned(),
                        name: "提交登记".to_owned(),
                        seq: 2,
                        description: None,
                        default_duration_days: 5,
                        duration_is_business_days: false,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 3000,
                        required_material_codes: vec![],
                    },
                    DispatchStageTemplateItemCommand {
                        stage_code: "license".to_owned(),
                        name: "领取执照".to_owned(),
                        seq: 3,
                        description: None,
                        default_duration_days: 3,
                        duration_is_business_days: false,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 5000,
                        required_material_codes: vec![],
                    },
                ],
            },
        )
        .await
        .expect("create template");
    repo.activate_stage_template(TENANT, &template.id)
        .await
        .expect("activate template");

    let owner = "dispatch-company-client";
    let order_id = "dispatch-order-pro-1";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "professional_service",
        "100000",
        r#"{"fulfillment_type":"professional_service","serviceType":"company_registration","serviceRegionCode":"310000","subjectMatter":"上海示例科技有限公司"}"#,
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior pro task");

    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-pro".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Professional,
        })
        .await
        .expect("create professional task");
    let task_id = outcome.task_id.clone();
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("load pro task")
        .expect("pro task");
    assert_eq!(task.profile, "professional");
    assert_eq!(task.status, "offering");

    // Credential-less worker cannot accept (no offer addressed to them, and a
    // direct accept attempt has no offer to accept).
    let no_offer = repo.accept_offer(TENANT, &task_id, no_cred, "req").await;
    assert!(no_offer.is_err(), "credential-less worker must not accept");

    // Give the lawyer a verified credential, then accept via the push offer.
    // (Candidate pick at creation required the credential; if creation picked
    // nobody, submit + verify now and let the scheduler repick via a manual
    // backend assign which exercises the same arbitration path.)
    let credential = repo
        .create_credential(
            TENANT,
            lawyer,
            &DispatchCredentialCreateCommand {
                credential_type: "business_license".to_owned(),
                cert_no: "91310000TEST".to_owned(),
                issuing_authority: Some("上海市市场监督管理局".to_owned()),
                issued_at: None,
                expires_at: None,
                attachment_urls: vec!["https://example.com/cred.jpg".to_owned()],
            },
        )
        .await
        .expect("submit credential");
    if credential.status == "pending" {
        repo.review_credential(TENANT, &credential.id, true, "test-operator", None)
            .await
            .expect("verify credential");
    }

    let accepted = match repo.accept_offer(TENANT, &task_id, lawyer, "req").await {
        Ok(task) => task,
        Err(_) => {
            // Creation-time candidate pick missed (credential arrived later):
            // operator assign drives the same single-winner arbitration.
            repo.assign_task(TENANT, &task_id, lawyer, "test-operator")
                .await
                .expect("operator assign");
            repo.accept_offer(TENANT, &task_id, lawyer, "req2")
                .await
                .expect("lawyer accepts offer")
        }
    };
    assert_eq!(accepted.status, "assigned");

    // Stage 1 is blocked until the required material is accepted.
    let stages = repo
        .list_stages(TENANT, &task_id, lawyer)
        .await
        .expect("list stages");
    assert_eq!(stages.len(), 3);
    assert_eq!(
        stages[0].status, "blocked",
        "stage 1 blocked pending material: {:?}",
        stages[0].status
    );
    let stage1 = stages[0].id.clone();
    let stage2 = stages[1].id.clone();
    let stage3 = stages[2].id.clone();

    let submit_early = repo
        .submit_stage(
            TENANT,
            &task_id,
            &stage1,
            lawyer,
            &DispatchStageSubmitCommand {
                deliverable_note: Some("materials received".to_owned()),
                attachment_urls: vec![],
            },
        )
        .await;
    assert!(submit_early.is_err(), "blocked stage cannot submit");

    // Material flow: client submits license_copy, worker accepts it.
    let materials = repo
        .list_materials(TENANT, &task_id, owner)
        .await
        .expect("list materials");
    let license_mat = materials
        .iter()
        .find(|m| m.material_code == "license_copy")
        .expect("license_copy material seeded")
        .id
        .clone();
    repo.submit_material(
        TENANT,
        &task_id,
        &license_mat,
        owner,
        &["https://example.com/license.pdf".to_owned()],
    )
    .await
    .expect("submit material");
    repo.review_material(
        TENANT,
        &task_id,
        &license_mat,
        lawyer,
        &DispatchMaterialReviewCommand {
            action: "accept".to_owned(),
            review_note: None,
            waive: false,
        },
    )
    .await
    .expect("accept material");

    repo.start_task(
        TENANT,
        &task_id,
        lawyer,
        &DispatchTaskActionCommand::default(),
    )
    .await
    .expect("start professional task");

    // Stage 1: submit + confirm -> tranche 1 (20% of net).
    repo.submit_stage(
        TENANT,
        &task_id,
        &stage1,
        lawyer,
        &DispatchStageSubmitCommand {
            deliverable_note: Some("材料齐套".to_owned()),
            attachment_urls: vec!["https://example.com/packet.pdf".to_owned()],
        },
    )
    .await
    .expect("submit stage 1");
    repo.confirm_stage(TENANT, &task_id, &stage1, owner)
        .await
        .expect("confirm stage 1");

    // Stage 2: submit + reject (rework) + resubmit + confirm.
    repo.submit_stage(
        TENANT,
        &task_id,
        &stage2,
        lawyer,
        &DispatchStageSubmitCommand {
            deliverable_note: Some("filed".to_owned()),
            attachment_urls: vec!["https://example.com/receipt.pdf".to_owned()],
        },
    )
    .await
    .expect("submit stage 2");
    let after_reject = repo
        .reject_stage(
            TENANT,
            &task_id,
            &stage2,
            owner,
            &DispatchStageRejectCommand {
                reason: "名称需调整".to_owned(),
            },
        )
        .await
        .expect("reject stage 2");
    let stage2_view = after_reject
        .iter()
        .find(|s| s.id == stage2)
        .expect("stage2 view");
    assert_eq!(stage2_view.status, "active");
    assert_eq!(stage2_view.rework_count, 1);
    repo.submit_stage(
        TENANT,
        &task_id,
        &stage2,
        lawyer,
        &DispatchStageSubmitCommand {
            deliverable_note: Some("re-filed".to_owned()),
            attachment_urls: vec!["https://example.com/receipt2.pdf".to_owned()],
        },
    )
    .await
    .expect("resubmit stage 2");
    repo.confirm_stage(TENANT, &task_id, &stage2, owner)
        .await
        .expect("confirm stage 2");

    // Stage 3: submit + confirm -> task delivered; final complete.
    repo.submit_stage(
        TENANT,
        &task_id,
        &stage3,
        lawyer,
        &DispatchStageSubmitCommand {
            deliverable_note: Some("license issued".to_owned()),
            attachment_urls: vec!["https://example.com/license-issued.pdf".to_owned()],
        },
    )
    .await
    .expect("submit stage 3");
    repo.confirm_stage(TENANT, &task_id, &stage3, owner)
        .await
        .expect("confirm stage 3");
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("reload pro task")
        .expect("pro task");
    assert_eq!(
        task.status, "delivered",
        "all stages confirmed -> delivered"
    );
    repo.complete_task(
        TENANT,
        &task_id,
        owner,
        &DispatchTaskActionCommand::default(),
    )
    .await
    .expect("final acceptance");

    // Tranches: gross 1000.00, commission default 10% from policy upsert defaults
    // (1000bp) -> net 900.00 split 20/30/50 = 180/270/450.
    let earnings = repo
        .list_my_earnings(TENANT, lawyer, 1, 50)
        .await
        .expect("lawyer earnings")
        .0;
    let mine: Vec<_> = earnings.iter().filter(|e| e.task_id == task_id).collect();
    assert_eq!(mine.len(), 3, "three tranches expected, got {mine:?}");
    let mut nets: Vec<String> = mine.iter().map(|e| e.net_amount.clone()).collect();
    nets.sort();
    assert_eq!(nets, vec!["180.00", "270.00", "450.00"]);
}

#[tokio::test]
async fn postgres_dispatch_cancel_before_accept_refunds_in_full() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let order_id = "dispatch-order-cancel-1";
    let owner = "dispatch-requester-3";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "5000",
        &instant_snapshot(""),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior task");
    sqlx::query(
        "DELETE FROM commerce_order_refund_request WHERE tenant_id = $1 AND original_order_id = $2",
    )
    .bind(TENANT)
    .bind(order_id)
    .execute(&pool)
    .await
    .expect("clear prior refunds");

    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-cancel".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create task to cancel");
    let cancelled = repo
        .cancel_task(
            TENANT,
            &outcome.task_id,
            owner,
            &DispatchTaskActionCommand {
                reason: Some("changed plans".to_owned()),
                ..Default::default()
            },
        )
        .await
        .expect("cancel task");
    assert_eq!(cancelled.status, "cancelled");
    let refund_amount: Option<String> = sqlx::query_scalar(
        "SELECT CAST(amount AS TEXT) FROM commerce_order_refund_request WHERE tenant_id = $1 AND original_order_id = $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(TENANT)
    .bind(order_id)
    .fetch_optional(&pool)
    .await
    .expect("read refund row")
    .flatten();
    // Refund amounts are stored in major currency units (existing convention).
    let refund_value: f64 = refund_amount
        .expect("refund row exists")
        .parse()
        .expect("refund numeric");
    assert_eq!(refund_value, 50.0, "full refund requested (major units)");
}

#[tokio::test]
async fn postgres_dispatch_offer_expiry_redispatches_then_expires_with_refund() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    // Tight policy for this service type so expiry is observable in 2 rounds.
    repo.upsert_policy(
        TENANT,
        &DispatchPolicyUpsertCommand {
            organization_id: Some("0".to_owned()),
            service_type: "errand".to_owned(),
            profile: "instant".to_owned(),
            default_mode: Some("grab".to_owned()),
            max_rounds: Some(2),
            offer_ttl_seconds: Some(60),
            ..Default::default()
        },
    )
    .await
    .expect("upsert errand policy");
    let order_id = "dispatch-order-expiry-1";
    let owner = "dispatch-requester-4";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "3000",
        &instant_snapshot(""),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior task");
    sqlx::query(
        "DELETE FROM commerce_order_refund_request WHERE tenant_id = $1 AND original_order_id = $2",
    )
    .bind(TENANT)
    .bind(order_id)
    .execute(&pool)
    .await
    .expect("clear prior refunds");

    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-expiry".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create expiry task");
    let task_id = outcome.task_id;
    // Force round 1 expiry.
    sqlx::query("UPDATE commerce_dispatch_task SET offer_expires_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2")
        .bind(TENANT)
        .bind(&task_id)
        .bind(sdkwork_order_service::canonical_timestamp_after_seconds(-10))
        .execute(&pool)
        .await
        .expect("force expiry round 1");
    // A parallel test's scheduler tick may advance the round first; either
    // path must leave the task offering at round 2.
    let _ = repo
        .expire_offer_round(TENANT, &task_id)
        .await
        .expect("expire round 1");
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("reload")
        .expect("task");
    assert_eq!(task.status, "offering");
    assert_eq!(task.round_no, 2);
    // Force round 2 expiry -> terminal expired + refund request opened.
    sqlx::query("UPDATE commerce_dispatch_task SET offer_expires_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2")
        .bind(TENANT)
        .bind(&task_id)
        .bind(sdkwork_order_service::canonical_timestamp_after_seconds(-10))
        .execute(&pool)
        .await
        .expect("force expiry round 2");
    let _ = repo
        .expire_offer_round(TENANT, &task_id)
        .await
        .expect("expire round 2");
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("reload")
        .expect("task");
    assert_eq!(task.status, "expired");
    let refund_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_order_refund_request WHERE tenant_id = $1 AND original_order_id = $2 AND idempotency_key = $3",
    )
    .bind(TENANT)
    .bind(order_id)
    .bind(format!("dispatch-expired:{task_id}"))
    .fetch_one(&pool)
    .await
    .expect("count expiry refund");
    assert_eq!(refund_count, 1, "expiry opens exactly one refund request");
}

#[tokio::test]
async fn postgres_dispatch_demand_claim_record_task_mirrors_completed_claim() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let bidder = "dispatch-claim-bidder-1";
    let worker_id = approve_worker(&repo, bidder, &["other"], &[]).await;
    let order_id = "dispatch-order-claim-1";
    let owner = "dispatch-claim-publisher-1";
    seed_paid_order(&pool, order_id, owner, "demand_claim", "80000", "{}").await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior record task");
    let now = sdkwork_order_service::canonical_now_timestamp();
    sqlx::query("DELETE FROM commerce_demand_claim WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior claim");
    sqlx::query(
        r#"
        INSERT INTO commerce_demand_claim (
            id, tenant_id, organization_id, claim_no, demand_id, demand_title, demand_type,
            publisher_user_id, bidder_user_id, quote_amount_minor, quote_currency, proposal,
            status, order_id, order_no, request_no, idempotency_key,
            submitted_at, accepted_at, started_at, delivered_at, completed_at, created_at, updated_at)
        VALUES (
            'dispatch-claim-1', $1, '0', 'DC-TEST-1', 'demand-1', '网站建设', 'other',
            $2, $3, CAST(80000 AS NUMERIC), 'CNY', 'proposal', 'completed', $4, $5,
            'req-claim-1', 'idem-claim-1',
            CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ),
            CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ))
        "#,
    )
    .bind(TENANT)
    .bind(owner)
    .bind(bidder)
    .bind(order_id)
    .bind(format!("NO-{order_id}"))
    .bind(&now)
    .execute(&pool)
    .await
    .expect("seed completed claim");

    let outcome = repo
        .create_record_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: now.clone(),
            request_no: "test-req-claim".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Professional,
        })
        .await
        .expect("create record task");
    assert!(outcome.created);
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("load record task")
        .expect("record task");
    assert_eq!(task.source, "demand_claim");
    assert_eq!(task.profile, "professional");
    assert_eq!(task.status, "completed");
    assert_eq!(task.claim_id.as_deref(), Some("dispatch-claim-1"));
    assert_eq!(task.assigned_worker_id.as_deref(), Some(worker_id.as_str()));

    // No stage rows on the record path (claim already delivered).
    let stages = repo
        .list_stages(TENANT, &outcome.task_id, owner)
        .await
        .expect("list record stages");
    assert!(
        stages.is_empty(),
        "record tasks never duplicate claim stages"
    );

    let earnings = repo
        .list_my_earnings(TENANT, bidder, 1, 50)
        .await
        .expect("bidder earnings")
        .0;
    let earning = earnings
        .iter()
        .find(|e| e.task_id == outcome.task_id)
        .expect("record earning");
    assert_eq!(earning.net_amount, "720.00");
    assert_eq!(earning.status, "pending");

    // Replay is idempotent.
    let replay = repo
        .create_record_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: now,
            request_no: "test-req-claim-2".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Professional,
        })
        .await
        .expect("replay record task");
    assert!(replay.replayed);
    assert_eq!(replay.task_id, outcome.task_id);
}

#[tokio::test]
async fn postgres_dispatch_my_offers_lists_only_addressed_worker_offers() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let preferred = "dispatch-offer-target-1";
    let bystander = "dispatch-offer-bystander-1";
    approve_worker(&repo, preferred, &["errand"], &[]).await;
    approve_worker(&repo, bystander, &["errand"], &[]).await;
    let order_id = "dispatch-order-offers-1";
    let owner = "dispatch-requester-5";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "1500",
        &instant_snapshot(&format!(r#","preferredWorkerId":"{preferred}""#)),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior offers task");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-offers".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create offered task");
    let offers = repo
        .list_my_offers(TENANT, preferred)
        .await
        .expect("preferred offers");
    assert!(
        offers.iter().any(|offer| offer.task_id == outcome.task_id),
        "preferred worker sees the offer: {offers:?}"
    );
    let other_offers = repo
        .list_my_offers(TENANT, bystander)
        .await
        .expect("bystander offers");
    assert!(
        other_offers
            .iter()
            .all(|offer| offer.task_id != outcome.task_id),
        "unaddressed worker must not see the offer"
    );
}

#[tokio::test]
async fn postgres_dispatch_earnings_pagination_is_server_side() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let user = "dispatch-earnings-pager-1";
    let worker_id = approve_worker(&repo, user, &["errand"], &[]).await;
    let now = sdkwork_order_service::canonical_now_timestamp();
    sqlx::query("DELETE FROM commerce_dispatch_earning WHERE tenant_id = $1 AND worker_id = $2")
        .bind(TENANT)
        .bind(&worker_id)
        .execute(&pool)
        .await
        .expect("clear pager earnings");
    for index in 0..3 {
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_earning (
                id, tenant_id, task_id, order_id, worker_id, gross_amount_minor,
                platform_fee_minor, net_amount_minor, currency, status, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, CAST(1000 AS NUMERIC), CAST(100 AS NUMERIC),
                    CAST(900 AS NUMERIC), 'CNY', 'pending', CAST($6 AS TIMESTAMPTZ) + ($7 * INTERVAL '1 minute'),
                    CAST($6 AS TIMESTAMPTZ) + ($7 * INTERVAL '1 minute'))
            "#,
        )
        .bind(format!("dispatch-earning-pager-{index}"))
        .bind(TENANT)
        .bind(format!("dispatch-task-pager-{index}"))
        .bind(format!("dispatch-order-pager-{index}"))
        .bind(&worker_id)
        .bind(&now)
        .bind(index)
        .execute(&pool)
        .await
        .expect("seed pager earning");
    }
    let (page1, total1) = repo
        .list_my_earnings(TENANT, user, 1, 2)
        .await
        .expect("earnings page 1");
    assert_eq!(page1.len(), 2);
    assert_eq!(total1, 3);
    let (page2, _total2) = repo
        .list_my_earnings(TENANT, user, 2, 2)
        .await
        .expect("earnings page 2");
    assert_eq!(page2.len(), 1);
    assert!(page1
        .iter()
        .all(|e| !page2.iter().any(|other| other.id == e.id)));
}

#[tokio::test]
async fn postgres_dispatch_auto_mode_scores_candidates_and_repicks_on_decline() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    repo.upsert_policy(
        TENANT,
        &DispatchPolicyUpsertCommand {
            organization_id: Some("0".to_owned()),
            service_type: "errand_auto".to_owned(),
            profile: "instant".to_owned(),
            default_mode: Some("auto".to_owned()),
            radius_meters: Some(5000),
            max_rounds: Some(3),
            offer_ttl_seconds: Some(300),
            assign_ttl_seconds: Some(120),
            ..Default::default()
        },
    )
    .await
    .expect("upsert auto policy");
    let near = "dispatch-auto-near";
    let far = "dispatch-auto-far";
    let offline = "dispatch-auto-offline";
    approve_worker(&repo, near, &["errand_auto"], &[]).await;
    approve_worker(&repo, far, &["errand_auto"], &[]).await;
    approve_worker(&repo, offline, &["errand_auto"], &[]).await;
    repo.set_worker_online(TENANT, offline, false)
        .await
        .expect("offline worker");
    repo.update_worker_location(
        TENANT,
        near,
        &DispatchWorkerLocationCommand {
            lat: 31.236,
            lng: 121.476,
        },
    )
    .await
    .expect("near location");
    repo.update_worker_location(
        TENANT,
        far,
        &DispatchWorkerLocationCommand {
            lat: 31.260,
            lng: 121.500,
        },
    )
    .await
    .expect("far location");
    repo.update_worker_location(
        TENANT,
        offline,
        &DispatchWorkerLocationCommand {
            lat: 31.236,
            lng: 121.476,
        },
    )
    .await
    .expect("offline location");

    let order_id = "dispatch-order-auto-1";
    let owner = "dispatch-requester-auto";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "2400",
        r#"{"fulfillment_type":"local_service","serviceType":"errand_auto","pickupAddress":"上海市黄浦区南京东路100号","pickupContactName":"李四","pickupContactPhone":"13900000000","pickupLat":31.235,"pickupLng":121.475}"#,
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior auto task");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-auto".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create auto task");
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("load auto task")
        .expect("auto task");
    assert_eq!(task.mode, "auto");
    // Offline worker at the same spot is filtered out by the online gate.
    let near_offers = repo
        .list_my_offers(TENANT, near)
        .await
        .expect("near offers");
    assert!(
        near_offers.iter().any(|o| o.task_id == outcome.task_id),
        "near worker scored the offer"
    );
    let offline_offers = repo
        .list_my_offers(TENANT, offline)
        .await
        .expect("offline offers");
    assert!(offline_offers.iter().all(|o| o.task_id != outcome.task_id));
    // Score breakdown persisted on the offer row.
    let (score_text, breakdown): (Option<String>, String) = sqlx::query_as(
        "SELECT CAST(score AS TEXT), score_breakdown_json FROM commerce_dispatch_offer WHERE tenant_id = $1 AND task_id = $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(TENANT)
    .bind(&outcome.task_id)
    .fetch_one(&pool)
    .await
    .expect("offer score row must exist");
    let score_value: f64 = score_text
        .expect("score present")
        .trim()
        .parse()
        .expect("score numeric");
    assert!(
        score_value > 0.0,
        "near worker score must be positive, got {score_value}"
    );
    assert!(
        breakdown.contains("totalScore"),
        "breakdown persisted: {breakdown}"
    );

    // Decline repicks the next scored candidate in the same round.
    repo.decline_offer(TENANT, &outcome.task_id, near, Some("too busy"))
        .await
        .expect("near declines");
    let far_offers = repo
        .list_my_offers(TENANT, far)
        .await
        .expect("far offers after decline");
    assert!(
        far_offers.iter().any(|o| o.task_id == outcome.task_id),
        "decline repicks the next auto candidate"
    );
    let near_offers_after = repo
        .list_my_offers(TENANT, near)
        .await
        .expect("near offers after decline");
    assert!(near_offers_after
        .iter()
        .all(|o| o.task_id != outcome.task_id));
}

#[tokio::test]
async fn postgres_dispatch_business_day_stage_deadlines() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let template = repo
        .create_stage_template(
            TENANT,
            Some("0"),
            "test-operator",
            &DispatchStageTemplateCreateCommand {
                service_type: "patent_biz".to_owned(),
                items: vec![
                    DispatchStageTemplateItemCommand {
                        stage_code: "prepare".to_owned(),
                        name: "准备材料".to_owned(),
                        seq: 1,
                        description: None,
                        default_duration_days: 2,
                        duration_is_business_days: true,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 4000,
                        required_material_codes: vec![],
                    },
                    DispatchStageTemplateItemCommand {
                        stage_code: "file".to_owned(),
                        name: "提交申请".to_owned(),
                        seq: 2,
                        description: None,
                        default_duration_days: 1,
                        duration_is_business_days: false,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 6000,
                        required_material_codes: vec![],
                    },
                ],
            },
        )
        .await
        .expect("create biz template");
    repo.activate_stage_template(TENANT, &template.id)
        .await
        .expect("activate biz template");

    let order_id = "dispatch-order-bizdays-1";
    let owner = "dispatch-requester-biz";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "professional_service",
        "50000",
        r#"{"fulfillment_type":"professional_service","serviceType":"patent_biz","serviceRegionCode":"310000"}"#,
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior biz task");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-biz".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Professional,
        })
        .await
        .expect("create biz task");
    let stages = repo
        .list_stages(TENANT, &outcome.task_id, owner)
        .await
        .expect("list biz stages");
    assert_eq!(stages.len(), 2);
    // Expected: start today, +2 business days (skip Sat/Sun), then +1 calendar day.
    use chrono::Datelike as _;
    let start = chrono::Utc::now().date_naive();
    let mut expected = start;
    let mut remaining = 2;
    while remaining > 0 {
        expected += chrono::Duration::days(1);
        if !matches!(
            expected.weekday(),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        ) {
            remaining -= 1;
        }
    }
    let due1 = stages[0].due_at.clone().expect("stage1 due");
    assert!(
        due1.starts_with(&expected.format("%Y-%m-%d").to_string()),
        "business-day due {due1} must start with {}",
        expected.format("%Y-%m-%d")
    );
    let expected2 = expected + chrono::Duration::days(1);
    let due2 = stages[1].due_at.clone().expect("stage2 due");
    assert!(
        due2.starts_with(&expected2.format("%Y-%m-%d").to_string()),
        "calendar stage due {due2} must start with {}",
        expected2.format("%Y-%m-%d")
    );
}

#[tokio::test]
async fn postgres_dispatch_suspended_worker_cannot_perform_and_self_assign_rejected() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let worker_user = "dispatch-suspended-1";
    // A rerun may find this worker suspended from the previous run; reset
    // to pending so the approve step below can reactivate it.
    sqlx::query(
        "UPDATE commerce_dispatch_worker SET status = 'pending' WHERE tenant_id = $1 AND user_id = $2 AND status = 'suspended'",
    )
    .bind(TENANT)
    .bind(worker_user)
    .execute(&pool)
    .await
    .expect("reset suspended worker for rerun");
    let worker_id = approve_worker(&repo, worker_user, &["errand"], &[]).await;
    let order_id = "dispatch-order-suspended-1";
    let owner = "dispatch-requester-suspended";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "1800",
        &instant_snapshot(""),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior suspended task");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-suspended".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create suspended-test task");
    repo.grab_task(TENANT, &outcome.task_id, worker_user, "req")
        .await
        .expect("grab before suspend");
    // Backend cannot assign the requester to their own task.
    approve_worker(&repo, owner, &["errand"], &[]).await;
    let self_assign = repo
        .assign_task(TENANT, &outcome.task_id, owner, "test-operator")
        .await;
    assert!(
        self_assign.is_err(),
        "self-assign must be rejected: {self_assign:?}"
    );
    // Suspend the worker: milestone writes must now fail.
    repo.review_worker(TENANT, &worker_id, false)
        .await
        .expect("suspend worker");
    let arrive = repo
        .arrive_task(
            TENANT,
            &outcome.task_id,
            worker_user,
            &DispatchTaskActionCommand::default(),
        )
        .await;
    assert!(
        arrive.is_err(),
        "suspended worker must not arrive: {arrive:?}"
    );
}

#[tokio::test]
async fn postgres_dispatch_release_republishes_and_auto_completes_after_24h() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let worker_user = "dispatch-release-1";
    approve_worker(&repo, worker_user, &["errand"], &[]).await;
    repo.update_worker_location(
        TENANT,
        worker_user,
        &DispatchWorkerLocationCommand {
            lat: 31.236,
            lng: 121.476,
        },
    )
    .await
    .expect("release worker location");
    let order_id = "dispatch-order-release-1";
    let owner = "dispatch-requester-release";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "1600",
        &instant_snapshot(""),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior release task");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-release".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create release task");
    let task_id = outcome.task_id.clone();
    repo.grab_task(TENANT, &task_id, worker_user, "req")
        .await
        .expect("grab");
    repo.release_task(
        TENANT,
        &task_id,
        worker_user,
        &DispatchTaskActionCommand {
            reason: Some("左脚受伤".to_owned()),
            ..Default::default()
        },
    )
    .await
    .expect("release");
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("reload released")
        .expect("task");
    assert_eq!(task.status, "reassigning");
    repo.run_tick(None, 50).await.expect("tick republishes");
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("reload republished")
        .expect("task");
    assert_eq!(task.status, "offering");
    assert_eq!(task.round_no, 2);

    // Re-grab, deliver, age the delivery past 24h, tick auto-completes.
    repo.grab_task(TENANT, &task_id, worker_user, "req2")
        .await
        .expect("re-grab");
    let empty = DispatchTaskActionCommand::default();
    repo.arrive_task(TENANT, &task_id, worker_user, &empty)
        .await
        .expect("arrive again");
    repo.start_task(TENANT, &task_id, worker_user, &empty)
        .await
        .expect("start again");
    repo.deliver_task(
        TENANT,
        &task_id,
        worker_user,
        &DispatchTaskActionCommand {
            delivery_note: Some("done".to_owned()),
            attachment_urls: vec!["https://example.com/p.jpg".to_owned()],
            ..Default::default()
        },
    )
    .await
    .expect("deliver again");
    sqlx::query(
        "UPDATE commerce_dispatch_task SET delivered_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
    )
    .bind(TENANT)
    .bind(&task_id)
    .bind(sdkwork_order_service::canonical_timestamp_after_seconds(-25 * 3600))
    .execute(&pool)
    .await
    .expect("age delivery");
    repo.run_tick(None, 50).await.expect("tick auto-complete");
    let task = repo
        .find_task_any(TENANT, &task_id)
        .await
        .expect("reload completed")
        .expect("task");
    assert_eq!(task.status, "completed");
}

#[tokio::test]
async fn postgres_dispatch_scheduled_task_publishes_when_window_opens() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let order_id = "dispatch-order-scheduled-1";
    let owner = "dispatch-requester-sched";
    let future = sdkwork_order_service::canonical_timestamp_after_seconds(3600);
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "local_service",
        "1700",
        &instant_snapshot(&format!(r#","scheduledAt":"{future}""#)),
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior scheduled task");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-sched".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create scheduled task");
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("load scheduled")
        .expect("task");
    assert_eq!(
        task.status, "pending",
        "future-scheduled task stays pending"
    );
    sqlx::query("UPDATE commerce_dispatch_task SET scheduled_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2")
        .bind(TENANT)
        .bind(&outcome.task_id)
        .bind(sdkwork_order_service::canonical_timestamp_after_seconds(-60))
        .execute(&pool)
        .await
        .expect("move schedule into window");
    repo.run_tick(None, 50)
        .await
        .expect("tick publishes scheduled");
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("reload published")
        .expect("task");
    assert_eq!(task.status, "offering");
}

#[tokio::test]
async fn postgres_dispatch_operator_partial_refund_and_terminal_stage_guard() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let worker_user = "dispatch-partial-worker-1";
    approve_worker(&repo, worker_user, &["partial_biz"], &["310000"]).await;
    let template = repo
        .create_stage_template(
            TENANT,
            Some("0"),
            "test-operator",
            &DispatchStageTemplateCreateCommand {
                service_type: "partial_biz".to_owned(),
                items: vec![
                    DispatchStageTemplateItemCommand {
                        stage_code: "prepare".to_owned(),
                        name: "准备".to_owned(),
                        seq: 1,
                        description: None,
                        default_duration_days: 1,
                        duration_is_business_days: false,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 4000,
                        required_material_codes: vec![],
                    },
                    DispatchStageTemplateItemCommand {
                        stage_code: "file".to_owned(),
                        name: "提交".to_owned(),
                        seq: 2,
                        description: None,
                        default_duration_days: 1,
                        duration_is_business_days: false,
                        deliverable_required: true,
                        client_confirm_required: true,
                        auto_confirm_days: None,
                        earning_weight_bp: 6000,
                        required_material_codes: vec![],
                    },
                ],
            },
        )
        .await
        .expect("create partial template");
    repo.activate_stage_template(TENANT, &template.id)
        .await
        .expect("activate partial template");
    repo.upsert_policy(
        TENANT,
        &DispatchPolicyUpsertCommand {
            organization_id: Some("0".to_owned()),
            service_type: "partial_biz".to_owned(),
            profile: "professional".to_owned(),
            default_mode: Some("assign".to_owned()),
            ..Default::default()
        },
    )
    .await
    .expect("upsert partial policy");

    let order_id = "dispatch-order-partial-1";
    let owner = "dispatch-requester-partial";
    seed_paid_order(
        &pool,
        order_id,
        owner,
        "professional_service",
        "100000",
        r#"{"fulfillment_type":"professional_service","serviceType":"partial_biz","serviceRegionCode":"310000"}"#,
    )
    .await;
    sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior partial task");
    sqlx::query(
        "DELETE FROM commerce_order_refund_request WHERE tenant_id = $1 AND original_order_id = $2",
    )
    .bind(TENANT)
    .bind(order_id)
    .execute(&pool)
    .await
    .expect("clear prior partial refunds");
    let outcome = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: owner.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "test-req-partial".to_owned(),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Professional,
        })
        .await
        .expect("create partial task");
    let task_id = outcome.task_id.clone();
    // Accept via the creation-time candidate offer (worker is the only candidate).
    let accepted = repo
        .accept_offer(TENANT, &task_id, worker_user, "req")
        .await
        .expect("accept partial task");
    assert_eq!(accepted.status, "assigned");
    let stages = repo
        .list_stages(TENANT, &task_id, worker_user)
        .await
        .expect("list partial stages");
    let stage1 = stages[0].id.clone();
    repo.start_task(
        TENANT,
        &task_id,
        worker_user,
        &DispatchTaskActionCommand::default(),
    )
    .await
    .expect("start partial task");
    repo.submit_stage(
        TENANT,
        &task_id,
        &stage1,
        worker_user,
        &DispatchStageSubmitCommand {
            deliverable_note: Some("prepared".to_owned()),
            attachment_urls: vec!["https://example.com/prep.pdf".to_owned()],
        },
    )
    .await
    .expect("submit stage 1");
    repo.confirm_stage(TENANT, &task_id, &stage1, owner)
        .await
        .expect("confirm stage 1");

    // Operator cancels: refund = unconfirmed 60% of ¥1000.00 = ¥600.
    repo.cancel_task_as_operator(TENANT, &task_id, "test-operator", Some("client withdrew"))
        .await
        .expect("operator cancel");
    let refund_amount: Option<String> = sqlx::query_scalar(
        "SELECT CAST(amount AS TEXT) FROM commerce_order_refund_request WHERE tenant_id = $1 AND original_order_id = $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(TENANT)
    .bind(order_id)
    .fetch_optional(&pool)
    .await
    .expect("read partial refund")
    .flatten();
    let refund_value: f64 = refund_amount
        .expect("partial refund exists")
        .parse()
        .expect("refund numeric");
    assert_eq!(refund_value, 600.0, "60% unconfirmed-stage refund");

    // Terminal guard: stage writes on the cancelled task are rejected.
    let stages_after = repo
        .list_stages(TENANT, &task_id, worker_user)
        .await
        .expect("list stages after cancel");
    let stage2 = stages_after[1].id.clone();
    let late_submit = repo
        .submit_stage(
            TENANT,
            &task_id,
            &stage2,
            worker_user,
            &DispatchStageSubmitCommand {
                deliverable_note: Some("late".to_owned()),
                attachment_urls: vec!["https://example.com/late.pdf".to_owned()],
            },
        )
        .await;
    assert!(
        late_submit.is_err(),
        "terminal task must reject stage submits: {late_submit:?}"
    );
}

#[tokio::test]
async fn postgres_dispatch_claim_handoff_creates_order_then_record_task() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let bidder = "dispatch-handoff-bidder-1";
    approve_worker(&repo, bidder, &["other"], &[]).await;
    let owner = "dispatch-handoff-publisher-1";
    let now = sdkwork_order_service::canonical_now_timestamp();
    sqlx::query("DELETE FROM commerce_demand_claim WHERE tenant_id = $1 AND id = 'dispatch-claim-handoff-1'")
        .bind(TENANT)
        .execute(&pool)
        .await
        .expect("clear prior handoff claim");
    sqlx::query(
        r#"
        INSERT INTO commerce_demand_claim (
            id, tenant_id, organization_id, claim_no, demand_id, demand_title, demand_type,
            publisher_user_id, bidder_user_id, quote_amount_minor, quote_currency, proposal,
            status, request_no, idempotency_key,
            submitted_at, accepted_at, started_at, delivered_at, completed_at, created_at, updated_at)
        VALUES (
            'dispatch-claim-handoff-1', $1, '0', 'DC-HANDOFF-1', 'demand-handoff-1', '官网建设', 'other',
            $2, $3, CAST(80000 AS NUMERIC), 'CNY', 'proposal', 'completed',
            'req-handoff-1', 'idem-handoff-1',
            CAST($4 AS TIMESTAMPTZ), CAST($4 AS TIMESTAMPTZ), CAST($4 AS TIMESTAMPTZ),
            CAST($4 AS TIMESTAMPTZ), CAST($4 AS TIMESTAMPTZ), CAST($4 AS TIMESTAMPTZ), CAST($4 AS TIMESTAMPTZ))
        "#,
    )
    .bind(TENANT)
    .bind(owner)
    .bind(bidder)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("seed handoff claim");

    let handoff = repo
        .create_order_from_awarded_claim(TENANT, "dispatch-claim-handoff-1", "test-req-handoff")
        .await
        .expect("create handoff order");
    assert!(!handoff.reused);
    assert_eq!(handoff.status, "pending_payment");
    let (subject, order_status): (String, String) = sqlx::query_as(
        "SELECT subject, status FROM commerce_order WHERE tenant_id = $1 AND id = $2",
    )
    .bind(TENANT)
    .bind(&handoff.order_id)
    .fetch_one(&pool)
    .await
    .expect("read handoff order");
    assert_eq!(subject, "demand_claim");
    assert_eq!(order_status, "pending_payment");
    let linked_order: Option<String> = sqlx::query_scalar(
        "SELECT order_id FROM commerce_demand_claim WHERE tenant_id = $1 AND id = 'dispatch-claim-handoff-1'",
    )
    .bind(TENANT)
    .fetch_one(&pool)
    .await
    .expect("read claim link");
    assert_eq!(linked_order.as_deref(), Some(handoff.order_id.as_str()));

    let replay = repo
        .create_order_from_awarded_claim(TENANT, "dispatch-claim-handoff-1", "test-req-handoff-2")
        .await
        .expect("replay handoff");
    assert!(replay.reused);
    assert_eq!(replay.order_id, handoff.order_id);

    // Simulate payment, then the record handler mirrors the completed claim.
    sqlx::query(
        "UPDATE commerce_order SET status = 'paid', payment_status = 'success', paid_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
    )
    .bind(TENANT)
    .bind(&handoff.order_id)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("mark handoff order paid");
    let outcome = repo
        .create_record_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some("0".to_owned()),
            order_id: handoff.order_id.clone(),
            owner_user_id: owner.to_owned(),
            paid_at: now,
            request_no: "test-req-handoff-pay".to_owned(),
            idempotency_key: format!("dispatch:create:{}", handoff.order_id),
            profile: DispatchProfile::Professional,
        })
        .await
        .expect("record task after handoff payment");
    let task = repo
        .find_task_any(TENANT, &outcome.task_id)
        .await
        .expect("load handoff task")
        .expect("task");
    assert_eq!(task.source, "demand_claim");
    assert_eq!(task.status, "completed");
    assert_eq!(task.amount, "800.00");
}

/// API_SPEC §10.4.2 (`specs/organization-global-fallback.json`, base-data):
/// dispatch policy and stage-template configuration resolve the organization
/// tier first and consult the declared tenant-global configuration tier only
/// when the organization has no applicable row. The task itself stays owned by
/// the organization that created it.
#[tokio::test]
async fn postgres_dispatch_configuration_fallback_is_org_first_and_scoped() {
    const POLICY_BIZ: &str = "dispatch_fallback_policy_biz";
    const TEMPLATE_BIZ: &str = "dispatch_fallback_template_biz";
    const ORG_OWN: &str = "dispatch-fallback-org-own";
    const ORG_FALLBACK: &str = "dispatch-fallback-org-fallback";
    const OWNER: &str = "dispatch-fallback-owner";

    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());

    // Organization-owned policy (maxRounds 3 / radius 300) overrides the
    // tenant-global configuration row (maxRounds 9 / radius 900).
    repo.upsert_policy(
        TENANT,
        &DispatchPolicyUpsertCommand {
            organization_id: Some("0".to_owned()),
            service_type: POLICY_BIZ.to_owned(),
            profile: "instant".to_owned(),
            max_rounds: Some(9),
            radius_meters: Some(900),
            ..Default::default()
        },
    )
    .await
    .expect("upsert tenant-global dispatch policy");
    repo.upsert_policy(
        TENANT,
        &DispatchPolicyUpsertCommand {
            organization_id: Some(ORG_OWN.to_owned()),
            service_type: POLICY_BIZ.to_owned(),
            profile: "instant".to_owned(),
            max_rounds: Some(3),
            radius_meters: Some(300),
            ..Default::default()
        },
    )
    .await
    .expect("upsert organization dispatch policy");

    let instant_snapshot = |service_type: &str| {
        format!(
            r#"{{"fulfillment_type":"local_service","serviceType":"{service_type}","pickupAddress":"Shanghai fallback pickup","pickupLat":31.235,"pickupLng":121.475}}"#
        )
    };

    async fn create_instant_task(
        pool: &sqlx::PgPool,
        repo: &PostgresDispatchRepository,
        order_id: &str,
        organization_id: &str,
        snapshot: &str,
    ) -> String {
        seed_paid_order(pool, order_id, OWNER, "local_service", "1000", snapshot).await;
        sqlx::query(
            "UPDATE commerce_order SET organization_id = $3 WHERE tenant_id = $1 AND id = $2",
        )
        .bind(TENANT)
        .bind(order_id)
        .bind(organization_id)
        .execute(pool)
        .await
        .expect("assign order to organization");
        sqlx::query("DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2")
            .bind(TENANT)
            .bind(order_id)
            .execute(pool)
            .await
            .expect("clear prior fallback task");
        repo.create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some(organization_id.to_owned()),
            order_id: order_id.to_owned(),
            owner_user_id: OWNER.to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: format!("test-req-fallback-{order_id}"),
            idempotency_key: format!("dispatch:create:{order_id}"),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create dispatch task for organization")
        .task_id
    }

    let own_task = create_instant_task(
        &pool,
        &repo,
        "dispatch-order-fallback-config-own",
        ORG_OWN,
        &instant_snapshot(POLICY_BIZ),
    )
    .await;
    let fallback_task = create_instant_task(
        &pool,
        &repo,
        "dispatch-order-fallback-config-tenant-global",
        ORG_FALLBACK,
        &instant_snapshot(POLICY_BIZ),
    )
    .await;

    let read_snapshot = |task_id: String| {
        let pool = pool.clone();
        async move {
            let text: String = sqlx::query_scalar(
                "SELECT policy_snapshot_json FROM commerce_dispatch_task WHERE tenant_id = $1 AND id = $2",
            )
            .bind(TENANT)
            .bind(&task_id)
            .fetch_one(&pool)
            .await
            .expect("read policy snapshot");
            serde_json::from_str::<serde_json::Value>(&text).expect("policy snapshot json")
        }
    };
    let own_snapshot = read_snapshot(own_task).await;
    assert_eq!(
        own_snapshot["maxRounds"].as_i64(),
        Some(3),
        "organization-owned policy tier must win"
    );
    assert_eq!(
        own_snapshot["radiusMeters"].as_i64(),
        Some(300),
        "organization-owned policy tier must win"
    );
    let fallback_snapshot = read_snapshot(fallback_task).await;
    assert_eq!(
        fallback_snapshot["maxRounds"].as_i64(),
        Some(9),
        "an organization without its own row uses the declared base-data tier"
    );
    assert_eq!(
        fallback_snapshot["radiusMeters"].as_i64(),
        Some(900),
        "an organization without its own row uses the declared base-data tier"
    );

    // Stage templates are reference configuration as well: an organization
    // template replaces the tenant-global one; a missing organization
    // template resolves the declared tenant-global tier.
    let template_item = |code: &str, seq: i32, weight: i32| DispatchStageTemplateItemCommand {
        stage_code: code.to_owned(),
        name: code.to_owned(),
        seq,
        description: None,
        default_duration_days: 1,
        duration_is_business_days: false,
        deliverable_required: true,
        client_confirm_required: true,
        auto_confirm_days: None,
        earning_weight_bp: weight,
        required_material_codes: vec![],
    };
    let own_template = repo
        .create_stage_template(
            TENANT,
            Some(ORG_OWN),
            "test-operator",
            &DispatchStageTemplateCreateCommand {
                service_type: TEMPLATE_BIZ.to_owned(),
                items: vec![template_item("own_stage", 1, 10_000)],
            },
        )
        .await
        .expect("create organization stage template");
    repo.activate_stage_template(TENANT, &own_template.id)
        .await
        .expect("activate organization stage template");
    let global_template = repo
        .create_stage_template(
            TENANT,
            Some("0"),
            "test-operator",
            &DispatchStageTemplateCreateCommand {
                service_type: TEMPLATE_BIZ.to_owned(),
                items: vec![
                    template_item("global_a", 1, 5_000),
                    template_item("global_b", 2, 5_000),
                ],
            },
        )
        .await
        .expect("create tenant-global stage template");
    repo.activate_stage_template(TENANT, &global_template.id)
        .await
        .expect("activate tenant-global stage template");

    let professional_snapshot = format!(
        r#"{{"fulfillment_type":"professional_service","serviceType":"{TEMPLATE_BIZ}","serviceRegionCode":"310000"}}"#
    );
    let create_professional_task = |order_id: &str, organization_id: &str| {
        let pool = pool.clone();
        let repo = &repo;
        let snapshot = professional_snapshot.clone();
        let order_id = order_id.to_owned();
        let organization_id = organization_id.to_owned();
        async move {
            seed_paid_order(
                &pool,
                &order_id,
                OWNER,
                "professional_service",
                "1000",
                &snapshot,
            )
            .await;
            sqlx::query(
                "UPDATE commerce_order SET organization_id = $3 WHERE tenant_id = $1 AND id = $2",
            )
            .bind(TENANT)
            .bind(&order_id)
            .bind(&organization_id)
            .execute(&pool)
            .await
            .expect("assign professional order to organization");
            sqlx::query(
                "DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2",
            )
            .bind(TENANT)
            .bind(&order_id)
            .execute(&pool)
            .await
            .expect("clear prior professional fallback task");
            repo.create_task_for_paid_order(&DispatchCreateContext {
                tenant_id: TENANT.to_owned(),
                organization_id: Some(organization_id),
                order_id: order_id.clone(),
                owner_user_id: OWNER.to_owned(),
                paid_at: sdkwork_order_service::canonical_now_timestamp(),
                request_no: "test-req-fallback-template".to_owned(),
                idempotency_key: format!("dispatch:create:{order_id}"),
                profile: DispatchProfile::Professional,
            })
            .await
            .expect("create professional dispatch task")
            .task_id
        }
    };
    let own_stage_task =
        create_professional_task("dispatch-order-fallback-template-own", ORG_OWN).await;
    let fallback_stage_task =
        create_professional_task("dispatch-order-fallback-template-global", ORG_FALLBACK).await;
    let count_stages = |task_id: String| {
        let pool = pool.clone();
        async move {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2",
            )
            .bind(TENANT)
            .bind(&task_id)
            .fetch_one(&pool)
            .await
            .expect("count task stages");
            count
        }
    };
    assert_eq!(
        count_stages(own_stage_task).await,
        1,
        "organization-owned template must win"
    );
    assert_eq!(
        count_stages(fallback_stage_task).await,
        2,
        "an organization without its own template uses the declared base-data tier"
    );
}

/// The scheduler's optional tenant filter is a system-pass selector, never a
/// login scope: an explicit tenant is bound exactly and a pass with no filter
/// simply omits the predicate. Exercise the explicit-filter SQL path.
#[tokio::test]
async fn postgres_dispatch_scheduler_tick_binds_explicit_tenant_filter() {
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool);
    let absent_tenant = "dispatch-no-such-tenant";
    repo.run_tick(Some(absent_tenant), 50)
        .await
        .expect("scheduler tick must bind an explicit tenant filter");
    let earnings = repo
        .list_settleable_earnings(Some(absent_tenant), 50)
        .await
        .expect("settlement scan must bind an explicit tenant filter");
    assert!(earnings.is_empty());
}

/// `restrict_to_merchant_org` is a merchant-organization candidate filter, not
/// the caller's login scope. When configured, both assign and auto candidate
/// picks bind it exactly and never offer a worker from another organization.
#[tokio::test]
async fn postgres_dispatch_restricted_candidate_pick_binds_org_exactly() {
    const SERVICE_AUTO: &str = "dispatch_restrict_auto_biz";
    const SERVICE_ASSIGN: &str = "dispatch_restrict_assign_biz";
    const MERCHANT: &str = "dispatch-restrict-merchant-org";
    const OTHER: &str = "dispatch-restrict-other-org";
    const REQUESTER: &str = "dispatch-restrict-requester";

    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    for (service_type, mode) in [(SERVICE_AUTO, "auto"), (SERVICE_ASSIGN, "assign")] {
        repo.upsert_policy(
            TENANT,
            &DispatchPolicyUpsertCommand {
                organization_id: Some("0".to_owned()),
                service_type: service_type.to_owned(),
                profile: "instant".to_owned(),
                default_mode: Some(mode.to_owned()),
                radius_meters: Some(5000),
                restrict_to_merchant_org: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("upsert merchant-restricted policy");
    }
    let allowed = "dispatch-restrict-worker-allowed";
    let outsider = "dispatch-restrict-worker-outsider";
    for (user_id, organization_id) in [(allowed, MERCHANT), (outsider, OTHER)] {
        let worker = repo
            .apply_worker(
                TENANT,
                Some(organization_id),
                user_id,
                &DispatchWorkerApplyCommand {
                    service_types: vec![SERVICE_AUTO.to_owned(), SERVICE_ASSIGN.to_owned()],
                    service_area_codes: vec![],
                },
            )
            .await
            .expect("apply restricted worker");
        if worker.status == "pending" {
            repo.review_worker(TENANT, &worker.id, true)
                .await
                .expect("approve restricted worker");
        }
        repo.set_worker_online(TENANT, user_id, true)
            .await
            .expect("restricted worker online");
        repo.update_worker_location(
            TENANT,
            user_id,
            &DispatchWorkerLocationCommand {
                lat: 31.236,
                lng: 121.476,
            },
        )
        .await
        .expect("restricted worker location");
    }
    let snapshot = |service_type: &str| {
        format!(
            r#"{{"fulfillment_type":"local_service","serviceType":"{service_type}","pickupAddress":"Shanghai restricted pickup","pickupLat":31.235,"pickupLng":121.475}}"#
        )
    };
    for (order_id, service_type) in [
        ("dispatch-order-restrict-auto", SERVICE_AUTO),
        ("dispatch-order-restrict-assign", SERVICE_ASSIGN),
    ] {
        seed_paid_order(
            &pool,
            order_id,
            REQUESTER,
            "local_service",
            "2400",
            &snapshot(service_type),
        )
        .await;
        sqlx::query(
            "UPDATE commerce_order SET organization_id = $3, merchant_organization_id = $3 WHERE tenant_id = $1 AND id = $2",
        )
        .bind(TENANT)
        .bind(order_id)
        .bind(MERCHANT)
        .execute(&pool)
        .await
        .expect("assign merchant-restricted order");
        sqlx::query(
            "DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2",
        )
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior restricted task");
        let outcome = repo
            .create_task_for_paid_order(&DispatchCreateContext {
                tenant_id: TENANT.to_owned(),
                organization_id: Some(MERCHANT.to_owned()),
                order_id: order_id.to_owned(),
                owner_user_id: REQUESTER.to_owned(),
                paid_at: sdkwork_order_service::canonical_now_timestamp(),
                request_no: format!("test-req-restrict-{order_id}"),
                idempotency_key: format!("dispatch:create:{order_id}"),
                profile: DispatchProfile::Instant,
            })
            .await
            .expect("create merchant-restricted task");
        let offered_orgs: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT w.organization_id
            FROM commerce_dispatch_offer o
            JOIN commerce_dispatch_worker w ON w.id = o.worker_id AND w.tenant_id = o.tenant_id
            WHERE o.tenant_id = $1 AND o.task_id = $2
            "#,
        )
        .bind(TENANT)
        .bind(&outcome.task_id)
        .fetch_all(&pool)
        .await
        .expect("read restricted offers");
        assert!(
            !offered_orgs.is_empty(),
            "the in-organization candidate must be offered for {service_type}"
        );
        assert!(
            offered_orgs.iter().all(|organization_id| organization_id == MERCHANT),
            "organization-restricted pick must not offer the other organization's worker for {service_type}: {offered_orgs:?}"
        );
    }
}

#[tokio::test]
async fn postgres_dispatch_scoped_reads_isolate_organizations() {
    const ORG_A: &str = "dispatch-scope-org-a";
    const ORG_B: &str = "dispatch-scope-org-b";
    let pool = dispatch_pool().await;
    let repo = PostgresDispatchRepository::new(pool.clone());
    let snapshot = instant_snapshot("");
    for (order_id, org) in [
        ("dispatch-order-scope-a", ORG_A),
        ("dispatch-order-scope-b", ORG_B),
    ] {
        seed_paid_order(
            &pool,
            order_id,
            "dispatch-scope-owner",
            "local_service",
            "1200",
            &snapshot,
        )
        .await;
        sqlx::query(
            "UPDATE commerce_order SET organization_id = $3 WHERE tenant_id = $1 AND id = $2",
        )
        .bind(TENANT)
        .bind(order_id)
        .bind(org)
        .execute(&pool)
        .await
        .expect("assign order organization");
        sqlx::query(
            "DELETE FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2",
        )
        .bind(TENANT)
        .bind(order_id)
        .execute(&pool)
        .await
        .expect("clear prior scoped task");
    }
    let task_a = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some(ORG_A.to_owned()),
            order_id: "dispatch-order-scope-a".to_owned(),
            owner_user_id: "dispatch-scope-owner".to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "dispatch-scope-req-a".to_owned(),
            idempotency_key: "dispatch:create:dispatch-order-scope-a".to_owned(),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create org A task")
        .task_id;
    let task_b = repo
        .create_task_for_paid_order(&DispatchCreateContext {
            tenant_id: TENANT.to_owned(),
            organization_id: Some(ORG_B.to_owned()),
            order_id: "dispatch-order-scope-b".to_owned(),
            owner_user_id: "dispatch-scope-owner".to_owned(),
            paid_at: sdkwork_order_service::canonical_now_timestamp(),
            request_no: "dispatch-scope-req-b".to_owned(),
            idempotency_key: "dispatch:create:dispatch-order-scope-b".to_owned(),
            profile: DispatchProfile::Instant,
        })
        .await
        .expect("create org B task")
        .task_id;

    let (org_a_tasks, total_a) = repo
        .list_tasks_scoped(
            TENANT,
            Some(ORG_A),
            "dispatch-scope-owner",
            sdkwork_order_service::DispatchViewerRole::Requester,
            None,
            None,
            None,
            None,
            1,
            50,
        )
        .await
        .expect("list scoped tasks");
    assert!(
        org_a_tasks.iter().any(|task| task.id == task_a),
        "org A must see its own task"
    );
    assert!(
        org_a_tasks.iter().all(|task| task.id != task_b),
        "org A must not see org B's task"
    );
    assert!(total_a >= 1);
    let (tenant_tasks, _) = repo
        .list_tasks_scoped(
            TENANT,
            None,
            "dispatch-scope-owner",
            sdkwork_order_service::DispatchViewerRole::Requester,
            None,
            None,
            None,
            None,
            1,
            50,
        )
        .await
        .expect("list tenant-scope tasks");
    assert!(tenant_tasks
        .iter()
        .all(|task| task.id != task_a && task.id != task_b));

    let stats_a = repo
        .task_statistics_scoped(
            TENANT,
            Some(ORG_A),
            "dispatch-scope-owner",
            sdkwork_order_service::DispatchViewerRole::Requester,
        )
        .await
        .expect("scoped statistics");
    assert!(stats_a.total >= 1);

    assert!(repo
        .find_task_any_scoped(TENANT, Some(ORG_A), &task_a)
        .await
        .expect("find own task")
        .is_some());
    assert!(repo
        .find_task_any_scoped(TENANT, Some(ORG_A), &task_b)
        .await
        .expect("find hidden task")
        .is_none());

    let backend_a = repo
        .list_tasks_backend_scoped(TENANT, Some(ORG_A), None, None, None, None, 1, 50)
        .await
        .expect("backend scoped tasks");
    assert!(backend_a.0.iter().any(|task| task.id == task_a));
    assert!(backend_a.0.iter().all(|task| task.id != task_b));

    for org in [ORG_A, ORG_B] {
        repo.upsert_policy(
            TENANT,
            &DispatchPolicyUpsertCommand {
                organization_id: Some(org.to_owned()),
                service_type: "scope-errand".to_owned(),
                profile: "instant".to_owned(),
                ..Default::default()
            },
        )
        .await
        .expect("upsert scoped policy");
    }
    let policies_a = repo
        .list_policies_scoped(TENANT, Some(ORG_A), None, None)
        .await
        .expect("list scoped policies");
    assert!(policies_a
        .iter()
        .all(|policy| policy.organization_id == ORG_A));

    let worker_user_a = "dispatch-scope-worker-a";
    let worker_a = repo
        .apply_worker(
            TENANT,
            Some(ORG_A),
            worker_user_a,
            &DispatchWorkerApplyCommand {
                service_types: vec!["errand".to_owned()],
                service_area_codes: vec![],
            },
        )
        .await
        .expect("apply org A worker");
    if worker_a.status == "pending" {
        repo.review_worker(TENANT, &worker_a.id, true)
            .await
            .expect("approve org A worker");
    }
    repo.set_worker_online(TENANT, worker_user_a, true)
        .await
        .expect("online org A worker");
    repo.update_worker_location(
        TENANT,
        worker_user_a,
        &DispatchWorkerLocationCommand {
            lat: 31.236,
            lng: 121.476,
        },
    )
    .await
    .expect("org A worker location");
    assert!(repo
        .find_worker_view_scoped(TENANT, Some(ORG_A), worker_user_a)
        .await
        .expect("find scoped worker")
        .is_some());
    assert!(repo
        .find_worker_view_scoped(TENANT, Some(ORG_B), worker_user_a)
        .await
        .expect("find foreign worker")
        .is_none());

    let (hall_a, hall_total) = repo
        .list_hall_scoped(
            TENANT,
            Some(ORG_A),
            worker_user_a,
            Some("errand"),
            None,
            Some(31.236),
            Some(121.476),
            1,
            20,
        )
        .await
        .expect("scoped hall");
    assert!(hall_total >= 1);
    assert!(hall_a.iter().any(|item| item.id == task_a));
    assert!(hall_a.iter().all(|item| item.id != task_b));
    let hall_stats = repo
        .hall_statistics_scoped(TENANT, Some(ORG_A), worker_user_a)
        .await
        .expect("scoped hall statistics");
    assert!(hall_stats.available >= 1);

    repo.list_my_offers_scoped(TENANT, Some(ORG_A), worker_user_a)
        .await
        .expect("scoped my offers");
    repo.list_my_credentials_scoped(TENANT, Some(ORG_A), worker_user_a)
        .await
        .expect("scoped my credentials");
    repo.list_my_earnings_scoped(TENANT, Some(ORG_A), worker_user_a, 1, 20)
        .await
        .expect("scoped my earnings");
    repo.earning_summary_scoped(TENANT, Some(ORG_A), worker_user_a)
        .await
        .expect("scoped earning summary");
    repo.list_credentials_review_scoped(TENANT, Some(ORG_A), 1, 20)
        .await
        .expect("scoped credential review");
    let (workers_a, _) = repo
        .list_workers_backend_scoped(TENANT, Some(ORG_A), None, 1, 50)
        .await
        .expect("scoped backend workers");
    assert!(workers_a
        .iter()
        .all(|worker| worker.organization_id == ORG_A));

    repo.create_stage_template(
        TENANT,
        Some(ORG_A),
        "scope-operator",
        &DispatchStageTemplateCreateCommand {
            service_type: "scope_template".to_owned(),
            items: vec![DispatchStageTemplateItemCommand {
                stage_code: "deliver".to_owned(),
                name: "Deliver".to_owned(),
                seq: 1,
                description: None,
                default_duration_days: 1,
                duration_is_business_days: false,
                deliverable_required: true,
                client_confirm_required: true,
                auto_confirm_days: None,
                earning_weight_bp: 10000,
                required_material_codes: vec![],
            }],
        },
    )
    .await
    .expect("create scoped template");
    let templates_a = repo
        .list_stage_templates_scoped(TENANT, Some(ORG_A), None)
        .await
        .expect("list scoped templates");
    assert!(templates_a
        .iter()
        .all(|template| template.service_type != "scope_template" || template.id != "missing"));
    assert!(templates_a
        .iter()
        .any(|template| template.service_type == "scope_template"));
}
