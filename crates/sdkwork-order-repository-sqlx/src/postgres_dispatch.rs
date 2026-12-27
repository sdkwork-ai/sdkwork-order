//! PostgreSQL repository for the dual-track dispatch capability.
//!
//! Owns the transactional orchestration both dispatch tracks share:
//! idempotent task creation from a paid order (payment-success handler),
//! single-winner grab/accept arbitration on the task row, lifecycle
//! transitions with their timeline events and order projections, the grab
//! hall, worker registry, policies, earnings, and (in the professional
//! section of this file) stage templates, stage instances, materials and
//! credentials. Domain types live in
//! `sdkwork_order_service::domain::dispatch`.

use chrono::Datelike;
use sdkwork_contract_service::{CommerceMoney, CommerceServiceError};
use sdkwork_order_service::{
    build_dispatch_no, dispatch_cancel_refund_idempotency_key, dispatch_create_idempotency_key,
    dispatch_minor_to_major, geohash_encode, haversine_meters, professional_refundable_minor,
    rough_area_label, split_dispatch_amount, stage_tranche_amount, validate_stage_template_command,
    AccountValueAssetCode, CreateOrderRefundRequestCommand, DispatchActorType,
    DispatchCreateContext, DispatchCreateOutcome, DispatchCredentialCreateCommand,
    DispatchCredentialView, DispatchEarningView, DispatchEventView, DispatchHallItemView,
    DispatchHallStatisticsView, DispatchMaterialReviewCommand, DispatchMaterialView,
    DispatchPolicyUpsertCommand, DispatchPolicyView, DispatchProfile, DispatchStageRejectCommand,
    DispatchStageSubmitCommand, DispatchStageTemplateCreateCommand, DispatchStageTemplateItemView,
    DispatchStageTemplateView, DispatchStageView, DispatchTaskAction, DispatchTaskActionCommand,
    DispatchTaskStatisticsView, DispatchTaskStatus, DispatchTaskStore, DispatchTaskView,
    DispatchViewerRole, DispatchWorkerApplyCommand, DispatchWorkerLocationCommand,
    DispatchWorkerUpdateCommand, DispatchWorkerView,
};
use sqlx::{PgPool, Postgres, Row, Transaction};

use crate::concrete_organization_scope;
use crate::postgres_recharge::PostgresCommerceRechargeStore;
use crate::sql_store_error::map_sqlx_store_error;
use crate::store_clock::now_canonical;

/// Canonical order-domain timestamp for new dispatch writes.
fn now_ts() -> String {
    now_canonical()
}

/// Whether a failed grab attempt hit transient PostgreSQL contention
/// (deadlock 40P01 or serialization failure 40001) and may be replayed.
/// The store-error mapping keeps the database message text, which carries
/// both conditions verbatim.
fn is_retryable_grab_contention(error: &CommerceServiceError) -> bool {
    let message = error.message().to_ascii_lowercase();
    message.contains("deadlock detected") || message.contains("could not serialize access")
}

const TASK_SELECT: &str = r#"
SELECT
    t.id, t.tenant_id, t.organization_id, t.dispatch_no, t.order_id, t.order_no,
    t.source, t.profile, t.service_type, t.mode, t.status, t.priority,
    t.requester_user_id, t.requester_org_id, t.claim_id, t.service_region_code,
    t.pickup_address, t.pickup_contact_name, t.pickup_contact_phone,
    CAST(t.pickup_lat AS TEXT) AS pickup_lat, CAST(t.pickup_lng AS TEXT) AS pickup_lng,
    t.dropoff_address, CAST(t.dropoff_lat AS TEXT) AS dropoff_lat,
    CAST(t.dropoff_lng AS TEXT) AS dropoff_lng,
    t.distance_meters, t.estimated_duration_minutes,
    TO_CHAR(t.scheduled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS scheduled_at,
    TO_CHAR(t.service_deadline_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS service_deadline_at,
    t.goods_note,
    CAST(t.amount_minor AS TEXT) AS amount_minor, t.currency,
    CAST(t.platform_fee_minor AS TEXT) AS platform_fee_minor,
    CAST(t.worker_earning_minor AS TEXT) AS worker_earning_minor,
    t.commission_rate_bp, t.policy_snapshot_json, t.round_no, t.max_rounds,
    TO_CHAR(t.offer_expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS offer_expires_at,
    t.assigned_worker_id, t.assigned_worker_org_id, t.assigned_offer_id,
    w.user_id AS assigned_user_id,
    CAST(w.rating AS TEXT) AS worker_rating, w.completed_count AS worker_completed_count,
    TO_CHAR(t.accepted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS accepted_at,
    TO_CHAR(t.arrived_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS arrived_at,
    TO_CHAR(t.started_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS started_at,
    TO_CHAR(t.delivered_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS delivered_at,
    TO_CHAR(t.completed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS completed_at,
    TO_CHAR(t.cancelled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS cancelled_at,
    t.cancel_reason, t.delivery_note, t.delivery_attachment_urls,
    t.version,
    TO_CHAR(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
    TO_CHAR(t.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
FROM commerce_dispatch_task t
LEFT JOIN commerce_dispatch_worker w ON w.id = t.assigned_worker_id
"#;

/// PostgreSQL-backed dispatch store.
pub struct PostgresDispatchRepository {
    pool: PgPool,
}

impl PostgresDispatchRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Create the dispatch task for one paid order (payment-success handler
    /// entry point). Idempotent by `(tenant_id, order_id)`: webhook replays
    /// return the existing task.
    pub async fn create_task_for_paid_order(
        &self,
        context: &DispatchCreateContext,
    ) -> Result<DispatchCreateOutcome, CommerceServiceError> {
        if let Some(existing) = self
            .find_task_id_by_order(&context.tenant_id, &context.order_id)
            .await?
        {
            return Ok(DispatchCreateOutcome {
                task_id: existing,
                created: false,
                replayed: true,
            });
        }

        let order = load_paid_order_facts(&self.pool, context).await?;
        let snapshot = parse_order_snapshot(&order);
        let now = now_ts();

        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin dispatch create transaction", e))?;
        let result =
            create_task_within_transaction(&mut transaction, context, &order, &snapshot, &now)
                .await;
        match result {
            Ok(outcome) => {
                transaction
                    .commit()
                    .await
                    .map_err(|e| map_sqlx_store_error("commit dispatch create", e))?;
                Ok(outcome)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                // Concurrent creator won the unique index: replay-safe read.
                if let Some(existing) = self
                    .find_task_id_by_order(&context.tenant_id, &context.order_id)
                    .await?
                {
                    return Ok(DispatchCreateOutcome {
                        task_id: existing,
                        created: false,
                        replayed: true,
                    });
                }
                Err(error)
            }
        }
    }

    async fn find_task_id_by_order(
        &self,
        tenant_id: &str,
        order_id: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let row = sqlx::query(
            "SELECT id FROM commerce_dispatch_task WHERE tenant_id = $1 AND order_id = $2",
        )
        .bind(tenant_id)
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find dispatch task by order", e))?;
        Ok(row.and_then(|row| row.try_get::<String, _>("id").ok()))
    }

    /// Load one task (any viewer; participant checks are the caller's job for
    /// the backend surface, this app-facing variant enforces participation).
    pub async fn find_task_for_viewer(
        &self,
        tenant_id: &str,
        task_id: &str,
        viewer_user_id: &str,
    ) -> Result<Option<DispatchTaskView>, CommerceServiceError> {
        let sql = format!("{TASK_SELECT} WHERE t.tenant_id = $1 AND t.id = $2");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(tenant_id)
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("find dispatch task", e))?;
        Ok(match row {
            Some(row) => {
                let view = map_task_view(&row, viewer_user_id);
                if view.role == "none" {
                    None
                } else {
                    Some(view)
                }
            }
            None => None,
        })
    }

    /// Load one task without participant filtering (backend surface and
    /// scheduler; caller enforces operator permission).
    pub async fn find_task_any(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<Option<DispatchTaskView>, CommerceServiceError> {
        let sql = format!("{TASK_SELECT} WHERE t.tenant_id = $1 AND t.id = $2");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(tenant_id)
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("find dispatch task (any)", e))?;
        Ok(row.map(|row| map_task_view(&row, "")))
    }

    /// Participant id + ownership facts for downstream guards.
    async fn load_task_facts(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<Option<TaskFacts>, CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT id, order_id, profile, service_type, mode, status,
                   requester_user_id, requester_org_id,
                   assigned_worker_id, assigned_offer_id,
                   CAST(amount_minor AS TEXT) AS amount_minor, currency,
                   CAST(worker_earning_minor AS TEXT) AS worker_earning_minor,
                   commission_rate_bp, policy_snapshot_json,
                   round_no, max_rounds, offer_ttl_seconds,
                   CAST(pickup_lat AS TEXT) AS pickup_lat,
                   CAST(pickup_lng AS TEXT) AS pickup_lng,
                   TO_CHAR(offer_expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS offer_expires_at,
                   TO_CHAR(scheduled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS scheduled_at,
                   version
            FROM commerce_dispatch_task
            WHERE tenant_id = $1 AND id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load dispatch task facts", e))?;
        Ok(row.map(|row| TaskFacts {
            id: string_cell(&row, "id"),
            order_id: string_cell(&row, "order_id"),
            profile: string_cell(&row, "profile"),
            service_type: string_cell(&row, "service_type"),
            mode: string_cell(&row, "mode"),
            status: string_cell(&row, "status"),
            requester_user_id: string_cell(&row, "requester_user_id"),
            requester_org_id: optional_cell(&row, "requester_org_id"),
            assigned_worker_id: optional_cell(&row, "assigned_worker_id"),
            amount_minor: string_cell(&row, "amount_minor"),
            currency: string_cell(&row, "currency"),
            commission_rate_bp: row
                .try_get::<i32, _>("commission_rate_bp")
                .unwrap_or_default(),
            policy_snapshot_json: string_cell(&row, "policy_snapshot_json"),
            round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
            max_rounds: row.try_get::<i32, _>("max_rounds").unwrap_or(5),
            offer_ttl_seconds: row.try_get::<i32, _>("offer_ttl_seconds").unwrap_or(300),
            offer_expires_at: optional_cell(&row, "offer_expires_at"),
            version: row.try_get::<i64, _>("version").unwrap_or(1),
        }))
    }

    /// List tasks for one viewer role (requester / assigned worker).
    pub async fn list_tasks(
        &self,
        tenant_id: &str,
        viewer_user_id: &str,
        role: DispatchViewerRole,
        status_filter: Option<&str>,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
        order_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchTaskView>, i64), CommerceServiceError> {
        if role == DispatchViewerRole::Worker {
            // No worker registration yet: empty page, not an error (UI tabs).
            let worker_id = self.find_worker_id(tenant_id, viewer_user_id).await?;
            let Some(worker_id) = worker_id else {
                return Ok((Vec::new(), 0));
            };
            return self
                .list_tasks_by_worker(
                    tenant_id,
                    &worker_id,
                    viewer_user_id,
                    status_filter,
                    profile_filter,
                    service_type_filter,
                    order_id_filter,
                    page,
                    page_size,
                )
                .await;
        }
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let where_clause = r#"
            t.tenant_id = $1 AND t.requester_user_id = $2
            AND ($3::text IS NULL OR t.status = ANY(string_to_array($3, ',')))
            AND ($4::text IS NULL OR t.profile = $4)
            AND ($5::text IS NULL OR t.service_type = $5)
            AND ($6::text IS NULL OR t.order_id = $6)
        "#;
        let list_sql = format!(
            "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $7 OFFSET $8"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(viewer_user_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch tasks (requester)", e))?;
        let count_sql = format!(
            "SELECT COUNT(*) AS total_items FROM commerce_dispatch_task t WHERE {where_clause}"
        );
        let total = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(viewer_user_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count dispatch tasks (requester)", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        Ok((
            rows.iter()
                .map(|row| map_task_view(row, viewer_user_id))
                .collect(),
            total,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn list_tasks_by_worker(
        &self,
        tenant_id: &str,
        worker_id: &str,
        viewer_user_id: &str,
        status_filter: Option<&str>,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
        order_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchTaskView>, i64), CommerceServiceError> {
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let where_clause = r#"
            t.tenant_id = $1 AND t.assigned_worker_id = $2
            AND ($3::text IS NULL OR t.status = ANY(string_to_array($3, ',')))
            AND ($4::text IS NULL OR t.profile = $4)
            AND ($5::text IS NULL OR t.service_type = $5)
            AND ($6::text IS NULL OR t.order_id = $6)
        "#;
        let list_sql = format!(
            "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $7 OFFSET $8"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(worker_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch tasks (worker)", e))?;
        let count_sql = format!(
            "SELECT COUNT(*) AS total_items FROM commerce_dispatch_task t WHERE {where_clause}"
        );
        let total = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(worker_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count dispatch tasks (worker)", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        Ok((
            rows.iter()
                .map(|row| map_task_view(row, viewer_user_id))
                .collect(),
            total,
        ))
    }

    /// Tab counters for the viewer's tasks.
    pub async fn task_statistics(
        &self,
        tenant_id: &str,
        viewer_user_id: &str,
        role: DispatchViewerRole,
    ) -> Result<DispatchTaskStatisticsView, CommerceServiceError> {
        let (predicate, param2): (&str, String) = match role {
            DispatchViewerRole::Worker => {
                let Some(worker_id) = self.find_worker_id(tenant_id, viewer_user_id).await? else {
                    return Ok(DispatchTaskStatisticsView::default());
                };
                ("tenant_id = $1 AND assigned_worker_id = $2", worker_id)
            }
            _ => (
                "tenant_id = $1 AND requester_user_id = $2",
                viewer_user_id.to_owned(),
            ),
        };
        let sql = format!(
            "SELECT status, COUNT(*) AS total_items FROM commerce_dispatch_task WHERE {predicate} GROUP BY status"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(tenant_id)
            .bind(&param2)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("dispatch task statistics", e))?;
        let mut stats = DispatchTaskStatisticsView::default();
        for row in &rows {
            let status = string_cell(row, "status");
            let count = row.try_get::<i64, _>("total_items").unwrap_or_default();
            match status.as_str() {
                "pending" => stats.pending += count,
                "offering" | "reassigning" => stats.offering += count,
                "assigned" | "arrived" => stats.assigned += count,
                "in_service" => stats.in_service += count,
                "delivered" => stats.delivered += count,
                "completed" | "settled" => stats.completed += count,
                "cancelled" | "expired" => stats.closed += count,
                _ => {}
            }
            stats.total += count;
        }
        Ok(stats)
    }

    /// Timeline, newest first.
    pub async fn list_events(
        &self,
        tenant_id: &str,
        task_id: &str,
        limit: i64,
    ) -> Result<Vec<DispatchEventView>, CommerceServiceError> {
        let rows = sqlx::query(
            r#"
            SELECT id, task_id, event_no, event_type, from_status, to_status,
                   actor_type, actor_id, message, payload_json,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at
            FROM commerce_dispatch_event
            WHERE tenant_id = $1 AND task_id = $2
            ORDER BY created_at DESC, id DESC
            LIMIT $3
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list dispatch events", e))?;
        Ok(rows.iter().map(map_event_view).collect())
    }
}

/// Facts of the paid order a dispatch task is created from.
struct PaidOrderFacts {
    order_no: Option<String>,
    currency_code: String,
    merchant_organization_id: Option<String>,
    amount_minor: i128,
    snapshot_json: Option<String>,
}

/// Service fields parsed from the order item SKU snapshot.
#[derive(Clone, Default)]
struct OrderSnapshot {
    service_type: Option<String>,
    pickup_address: Option<String>,
    pickup_contact_name: Option<String>,
    pickup_contact_phone: Option<String>,
    pickup_lat: Option<f64>,
    pickup_lng: Option<f64>,
    dropoff_address: Option<String>,
    dropoff_lat: Option<f64>,
    dropoff_lng: Option<f64>,
    scheduled_at: Option<String>,
    goods_note: Option<String>,
    preferred_worker_id: Option<String>,
    service_region_code: Option<String>,
}

/// Resolved dispatch policy facts (row or profile defaults).
#[derive(Clone)]
struct PolicyFacts {
    default_mode: String,
    radius_meters: i32,
    max_rounds: i32,
    offer_ttl_seconds: i32,
    assign_ttl_seconds: i32,
    commission_rate_bp: i32,
    min_credit_score: i32,
    max_concurrent_tasks: i32,
    allow_grab: bool,
    required_credential_types: Vec<String>,
    restrict_to_merchant_org: bool,
    stage_overdue_warn_hours: i32,
}

impl PolicyFacts {
    fn defaults(profile: DispatchProfile) -> Self {
        match profile {
            DispatchProfile::Instant => Self {
                default_mode: "grab".to_owned(),
                radius_meters: 3000,
                max_rounds: 5,
                offer_ttl_seconds: 300,
                assign_ttl_seconds: 120,
                commission_rate_bp: 1000,
                min_credit_score: 0,
                max_concurrent_tasks: 1,
                allow_grab: true,
                required_credential_types: Vec::new(),
                restrict_to_merchant_org: false,
                stage_overdue_warn_hours: 48,
            },
            DispatchProfile::Professional => Self {
                default_mode: "assign".to_owned(),
                radius_meters: 0,
                max_rounds: 5,
                offer_ttl_seconds: 259_200,
                assign_ttl_seconds: 259_200,
                commission_rate_bp: 1000,
                min_credit_score: 0,
                max_concurrent_tasks: 3,
                allow_grab: false,
                required_credential_types: Vec::new(),
                restrict_to_merchant_org: false,
                stage_overdue_warn_hours: 48,
            },
        }
    }
}

/// Minimal task facts for guard checks in action methods.
struct TaskFacts {
    id: String,
    order_id: String,
    profile: String,
    service_type: String,
    mode: String,
    status: String,
    requester_user_id: String,
    requester_org_id: Option<String>,
    assigned_worker_id: Option<String>,
    amount_minor: String,
    currency: String,
    commission_rate_bp: i32,
    policy_snapshot_json: String,
    round_no: i32,
    max_rounds: i32,
    offer_ttl_seconds: i32,
    offer_expires_at: Option<String>,
    version: i64,
}

async fn load_paid_order_facts(
    pool: &PgPool,
    context: &DispatchCreateContext,
) -> Result<PaidOrderFacts, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT o.order_no, o.subject, o.currency_code, o.merchant_organization_id,
               o.payment_status, o.status AS order_status,
               COALESCE(
                   (SELECT CAST(b.payable_amount AS TEXT) FROM commerce_order_amount_breakdown b
                     WHERE b.tenant_id = o.tenant_id
                       AND b.organization_id = o.organization_id
                       AND b.order_id = o.id
                       AND b.allocation_type = 'order_total' LIMIT 1),
                   (SELECT CAST(COALESCE(SUM(CAST(i.total_amount AS NUMERIC)), 0) AS TEXT)
                      FROM commerce_order_item i
                     WHERE i.tenant_id = o.tenant_id
                       AND i.organization_id = o.organization_id
                       AND i.order_id = o.id)
               ) AS amount_minor_text,
               (SELECT i.sku_snapshot_json FROM commerce_order_item i
                 WHERE i.tenant_id = o.tenant_id
                   AND i.organization_id = o.organization_id
                   AND i.order_id = o.id
                 ORDER BY i.created_at ASC, i.id ASC LIMIT 1) AS sku_snapshot_json
        FROM commerce_order o
        WHERE o.tenant_id = $1
          AND o.organization_id = CAST($2 AS TEXT)
          AND o.id = $3
        "#,
    )
    .bind(&context.tenant_id)
    .bind(concrete_organization_scope(
        context.organization_id.as_deref(),
    ))
    .bind(&context.order_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| map_sqlx_store_error("load paid order for dispatch", e))?
    .ok_or_else(|| CommerceServiceError::not_found("order not found for dispatch creation"))?;
    let payment_status = optional_cell(&row, "payment_status").unwrap_or_default();
    let order_status = string_cell(&row, "order_status");
    let paid = matches!(
        payment_status.to_ascii_lowercase().as_str(),
        "success" | "succeeded" | "paid"
    ) || matches!(
        order_status.as_str(),
        "paid" | "fulfilled" | "completed" | "shipped"
    );
    if !paid {
        return Err(CommerceServiceError::invalid_state(
            "dispatch tasks can only be created for paid orders",
        ));
    }
    let amount_text = string_cell(&row, "amount_minor_text");
    let amount_minor: i128 = amount_text
        .trim()
        .parse()
        .map_err(|_| CommerceServiceError::storage("order payable amount is not numeric"))?;
    Ok(PaidOrderFacts {
        order_no: optional_cell(&row, "order_no"),
        currency_code: {
            let value = optional_cell(&row, "currency_code").unwrap_or_default();
            if value.trim().is_empty() {
                "CNY".to_owned()
            } else {
                value
            }
        },
        merchant_organization_id: optional_cell(&row, "merchant_organization_id"),
        amount_minor,
        snapshot_json: optional_cell(&row, "sku_snapshot_json"),
    })
}

fn snapshot_str(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(ToOwned::to_owned)
    })
}

fn snapshot_f64(value: &serde_json::Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| {
        value.get(*key).and_then(|item| {
            item.as_f64().or_else(|| {
                item.as_str()
                    .and_then(|text| text.trim().parse::<f64>().ok())
            })
        })
    })
}

fn parse_order_snapshot(order: &PaidOrderFacts) -> OrderSnapshot {
    let raw = order.snapshot_json.as_deref().unwrap_or("{}");
    let value: serde_json::Value =
        serde_json::from_str(raw).unwrap_or(serde_json::Value::Object(Default::default()));
    OrderSnapshot {
        service_type: snapshot_str(&value, &["serviceType", "service_type"]),
        pickup_address: snapshot_str(&value, &["pickupAddress", "pickup_address"]),
        pickup_contact_name: snapshot_str(&value, &["pickupContactName", "pickup_contact_name"]),
        pickup_contact_phone: snapshot_str(&value, &["pickupContactPhone", "pickup_contact_phone"]),
        pickup_lat: snapshot_f64(&value, &["pickupLat", "pickup_lat"]),
        pickup_lng: snapshot_f64(&value, &["pickupLng", "pickup_lng"]),
        dropoff_address: snapshot_str(&value, &["dropoffAddress", "dropoff_address"]),
        dropoff_lat: snapshot_f64(&value, &["dropoffLat", "dropoff_lat"]),
        dropoff_lng: snapshot_f64(&value, &["dropoffLng", "dropoff_lng"]),
        scheduled_at: snapshot_str(&value, &["scheduledAt", "scheduled_at"]),
        goods_note: snapshot_str(
            &value,
            &["goodsNote", "goods_note", "subjectMatter", "subject_matter"],
        ),
        preferred_worker_id: snapshot_str(&value, &["preferredWorkerId", "preferred_worker_id"]),
        service_region_code: snapshot_str(&value, &["serviceRegionCode", "service_region_code"]),
    }
}

async fn load_policy_facts(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    organization_id: Option<&str>,
    service_type: &str,
    profile: DispatchProfile,
) -> Result<PolicyFacts, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT default_mode, radius_meters, max_rounds, offer_ttl_seconds,
               assign_ttl_seconds, commission_rate_bp, min_credit_score,
               max_concurrent_tasks, allow_grab, required_credential_types,
               restrict_to_merchant_org, stage_overdue_warn_hours
        FROM commerce_dispatch_policy
        WHERE tenant_id = $1 AND status = 'active' AND profile = $4
          AND service_type = $3
          AND (organization_id = $2 OR organization_id = '0')
        ORDER BY CASE WHEN organization_id = '0' THEN 1 ELSE 0 END
        LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(organization_id.unwrap_or("0"))
    .bind(service_type)
    .bind(profile.as_str())
    .fetch_optional(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("load dispatch policy", e))?;
    let Some(row) = row else {
        return Ok(PolicyFacts::defaults(profile));
    };
    let required: Vec<String> =
        serde_json::from_str(&string_cell(&row, "required_credential_types")).unwrap_or_default();
    Ok(PolicyFacts {
        default_mode: string_cell(&row, "default_mode"),
        radius_meters: row.try_get::<i32, _>("radius_meters").unwrap_or(3000),
        max_rounds: row.try_get::<i32, _>("max_rounds").unwrap_or(5),
        offer_ttl_seconds: row.try_get::<i32, _>("offer_ttl_seconds").unwrap_or(300),
        assign_ttl_seconds: row.try_get::<i32, _>("assign_ttl_seconds").unwrap_or(120),
        commission_rate_bp: row.try_get::<i32, _>("commission_rate_bp").unwrap_or(1000),
        min_credit_score: row.try_get::<i32, _>("min_credit_score").unwrap_or(0),
        max_concurrent_tasks: row.try_get::<i32, _>("max_concurrent_tasks").unwrap_or(1),
        allow_grab: row.try_get::<bool, _>("allow_grab").unwrap_or(true),
        required_credential_types: required,
        restrict_to_merchant_org: row
            .try_get::<bool, _>("restrict_to_merchant_org")
            .unwrap_or(false),
        stage_overdue_warn_hours: row
            .try_get::<i32, _>("stage_overdue_warn_hours")
            .unwrap_or(48),
    })
}

struct TemplateData {
    version: i32,
    items: Vec<TemplateItemData>,
}

#[derive(Clone)]
struct TemplateItemData {
    stage_code: String,
    name: String,
    seq: i32,
    default_duration_days: i32,
    duration_is_business_days: bool,
    earning_weight_bp: i32,
    required_material_codes: Vec<String>,
}

async fn load_active_template(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    organization_id: Option<&str>,
    service_type: &str,
) -> Result<Option<TemplateData>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT id, version FROM commerce_dispatch_stage_template
        WHERE tenant_id = $1 AND status = 'active' AND service_type = $3
          AND (organization_id = $2 OR organization_id = '0')
        ORDER BY CASE WHEN organization_id = '0' THEN 1 ELSE 0 END, version DESC
        LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(organization_id.unwrap_or("0"))
    .bind(service_type)
    .fetch_optional(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("load active stage template", e))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let template_id = string_cell(&row, "id");
    let version = row.try_get::<i32, _>("version").unwrap_or(1);
    let item_rows = sqlx::query(
        r#"
        SELECT stage_code, name, seq, default_duration_days, duration_is_business_days, earning_weight_bp, required_material_codes
        FROM commerce_dispatch_stage_template_item
        WHERE tenant_id = $1 AND template_id = $2
        ORDER BY seq ASC, id ASC
        "#,
    )
    .bind(tenant_id)
    .bind(&template_id)
    .fetch_all(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("load stage template items", e))?;
    let items = item_rows
        .iter()
        .map(|item| TemplateItemData {
            stage_code: string_cell(item, "stage_code"),
            name: string_cell(item, "name"),
            seq: item.try_get::<i32, _>("seq").unwrap_or(0),
            default_duration_days: item.try_get::<i32, _>("default_duration_days").unwrap_or(1),
            duration_is_business_days: item
                .try_get::<bool, _>("duration_is_business_days")
                .unwrap_or(false),
            earning_weight_bp: item.try_get::<i32, _>("earning_weight_bp").unwrap_or(0),
            required_material_codes: serde_json::from_str(&string_cell(
                item,
                "required_material_codes",
            ))
            .unwrap_or_default(),
        })
        .collect();
    Ok(Some(TemplateData { version, items }))
}

/// Credential recheck used by matching and arbitration: every required type
/// must have a verified, unexpired credential for the worker.
async fn worker_credentials_satisfied(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    worker_id: &str,
    required_types: &[String],
) -> Result<bool, CommerceServiceError> {
    if required_types.is_empty() {
        return Ok(true);
    }
    for credential_type in required_types {
        let count: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM commerce_dispatch_worker_credential
            WHERE tenant_id = $1 AND worker_id = $2 AND credential_type = $3
              AND status = 'verified'
              AND (expires_at IS NULL OR expires_at > CAST($4 AS TIMESTAMPTZ))
            "#,
        )
        .bind(tenant_id)
        .bind(worker_id)
        .bind(credential_type)
        .bind(now_ts())
        .fetch_one(&mut *connection)
        .await
        .map_err(|e| map_sqlx_store_error("check worker credential", e))?;
        if count == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn count_active_worker_tasks(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    worker_id: &str,
) -> Result<i64, CommerceServiceError> {
    sqlx::query_scalar(
        r#"
        SELECT COUNT(*) FROM commerce_dispatch_task
        WHERE tenant_id = $1 AND assigned_worker_id = $2
          AND status IN ('assigned', 'arrived', 'in_service')
        "#,
    )
    .bind(tenant_id)
    .bind(worker_id)
    .fetch_one(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("count active worker tasks", e))
}

/// Top-ranked eligible candidate for a professional assign round (instant
/// assign uses the preferred worker when present, then falls back to grab).
#[allow(clippy::too_many_arguments)]
async fn pick_candidate_worker(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    service_type: &str,
    requester_user_id: &str,
    restrict_org: Option<&str>,
    min_credit_score: i32,
    required_types: &[String],
    capacity: i32,
) -> Result<Option<(String, String, String)>, CommerceServiceError> {
    // `restrict_org` is an optional merchant-organization filter from the
    // dispatch policy, not the caller's login scope. When configured it is an
    // exact predicate; otherwise the statement carries no organization
    // predicate at all (it never uses a NULL branch to make scope optional).
    let organization_clause = if restrict_org.is_some() {
        "AND organization_id = $5"
    } else {
        ""
    };
    let sql = format!(
        r#"
        SELECT id, user_id, organization_id, rating, completed_count
        FROM commerce_dispatch_worker
        WHERE tenant_id = $1 AND status = 'active'
          AND $2 = ANY(service_types)
          AND user_id <> $3
          AND credit_score >= $4
          {organization_clause}
        ORDER BY rating DESC, completed_count DESC, credit_score DESC, id ASC
        LIMIT 20
        "#
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(tenant_id)
        .bind(service_type)
        .bind(requester_user_id)
        .bind(min_credit_score);
    if let Some(restrict_org) = restrict_org {
        query = query.bind(restrict_org);
    }
    let rows = query
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| map_sqlx_store_error("pick dispatch candidate", e))?;
    for row in &rows {
        let worker_id = string_cell(row, "id");
        if !worker_credentials_satisfied(connection, tenant_id, &worker_id, required_types).await? {
            continue;
        }
        let active = count_active_worker_tasks(connection, tenant_id, &worker_id).await?;
        if active >= i64::from(capacity.max(1)) {
            continue;
        }
        return Ok(Some((
            worker_id,
            string_cell(row, "user_id"),
            string_cell(row, "organization_id"),
        )));
    }
    Ok(None)
}

/// Configured holidays (YYYY-MM-DD) for business-day deadline math.
fn business_day_holidays() -> std::collections::HashSet<String> {
    std::env::var("SDKWORK_ORDER_DISPATCH_HOLIDAYS")
        .unwrap_or_default()
        .split(',')
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Advance `base` by `working_days` business days (Mon-Fri, excluding
/// configured holidays), preserving the time of day.
fn add_business_days_after(
    base: &str,
    working_days: i64,
    holidays: &std::collections::HashSet<String>,
) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(base) else {
        return base.to_owned();
    };
    let mut cursor = parsed.with_timezone(&chrono::Utc);
    let mut remaining = working_days.max(0);
    while remaining > 0 {
        cursor += chrono::Duration::days(1);
        let weekday = cursor.weekday();
        let is_weekend = matches!(weekday, chrono::Weekday::Sat | chrono::Weekday::Sun);
        let date_key = cursor.format("%Y-%m-%d").to_string();
        if !is_weekend && !holidays.contains(&date_key) {
            remaining -= 1;
        }
    }
    sdkwork_order_service::canonical_now_timestamp_from(cursor)
}

/// One weighted auto-dispatch candidate with its persisted score breakdown.
struct ScoredCandidate {
    worker: WorkerFacts,
    score: f64,
    breakdown: serde_json::Value,
}

#[allow(clippy::too_many_arguments)]
async fn pick_scored_candidate(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    service_type: &str,
    profile: DispatchProfile,
    requester_user_id: &str,
    restrict_org: Option<&str>,
    min_credit_score: i32,
    required_types: &[String],
    capacity: i32,
    center: Option<(f64, f64)>,
    radius_m: Option<f64>,
    region: Option<&str>,
    exclude_worker_ids: &[String],
    now: &str,
) -> Result<Option<ScoredCandidate>, CommerceServiceError> {
    let heartbeat_floor = timestamps_after_seconds(now, -120);
    let (delta_lat, delta_lng) = match (center, radius_m) {
        (Some((lat, _)), Some(radius)) => {
            let dlat = radius / 111_320.0;
            let dlng = radius / (111_320.0 * lat.to_radians().cos().max(0.2));
            (dlat, dlng)
        }
        _ => (0.0, 0.0),
    };
    let has_geo = center.is_some() && radius_m.unwrap_or(0.0) > 0.0;
    let geo_clause = if has_geo {
        "AND last_lat IS NOT NULL AND last_lng IS NOT NULL \
         AND last_lat BETWEEN $6 - $8 AND $6 + $8 \
         AND last_lng BETWEEN $7 - $9 AND $7 + $9"
    } else {
        ""
    };
    let region_clause = if region.is_some() {
        "AND $10::text = ANY(service_area_codes)"
    } else {
        ""
    };
    // Optional merchant-organization filter from the dispatch policy: bound
    // exactly when configured, absent from the statement otherwise.
    let organization_clause = if restrict_org.is_some() {
        "AND organization_id = $12"
    } else {
        ""
    };
    let sql = format!(
        r#"
        SELECT id, user_id, organization_id, CAST(rating AS TEXT) AS rating,
               completed_count, decline_count, cancel_count, credit_score, capacity,
               CAST(last_lat AS TEXT) AS last_lat, CAST(last_lng AS TEXT) AS last_lng
        FROM commerce_dispatch_worker
        WHERE tenant_id = $1 AND status = 'active' AND online_status = 'online'
          AND last_heartbeat_at IS NOT NULL AND last_heartbeat_at > CAST($11 AS TIMESTAMPTZ)
          AND $2 = ANY(service_types)
          AND user_id <> $3
          AND credit_score >= $4
          AND NOT (id = ANY($5::text[]))
          {geo_clause}
          {region_clause}
          {organization_clause}
        ORDER BY rating DESC, completed_count DESC, id ASC
        LIMIT 50
        "#
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(tenant_id)
        .bind(service_type)
        .bind(requester_user_id)
        .bind(min_credit_score)
        .bind(exclude_worker_ids);
    if has_geo {
        let (lat, lng) = center.unwrap_or_default();
        query = query.bind(lat).bind(lng).bind(delta_lat).bind(delta_lng);
    } else {
        query = query
            .bind(0.0_f64)
            .bind(0.0_f64)
            .bind(0.0_f64)
            .bind(0.0_f64);
    }
    query = query.bind(region).bind(&heartbeat_floor);
    if let Some(restrict_org) = restrict_org {
        query = query.bind(restrict_org);
    }
    let rows = query
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| map_sqlx_store_error("pick scored dispatch candidate", e))?;

    let (w_distance, w_acceptance, w_ontime, w_rating, w_load) = match profile {
        DispatchProfile::Instant => (0.40, 0.20, 0.20, 0.10, 0.10),
        DispatchProfile::Professional => (0.0, 0.25, 0.30, 0.20, 0.25),
    };
    let mut best: Option<ScoredCandidate> = None;
    for row in &rows {
        let worker_id = string_cell(row, "id");
        if !worker_credentials_satisfied(connection, tenant_id, &worker_id, required_types).await? {
            continue;
        }
        let worker_capacity = row.try_get::<i32, _>("capacity").unwrap_or(1);
        let effective_capacity = worker_capacity.min(capacity.max(1));
        let active = count_active_worker_tasks(connection, tenant_id, &worker_id).await?;
        if active >= i64::from(effective_capacity.max(1)) {
            continue;
        }
        let completed = row.try_get::<i64, _>("completed_count").unwrap_or(0);
        let declined = row.try_get::<i64, _>("decline_count").unwrap_or(0);
        let cancelled = row.try_get::<i64, _>("cancel_count").unwrap_or(0);
        let acceptance_rate = if completed + declined > 0 {
            completed as f64 / (completed + declined) as f64
        } else {
            0.5
        };
        let ontime_rate = if completed + cancelled > 0 {
            1.0 - cancelled as f64 / (completed + cancelled) as f64
        } else {
            0.5
        };
        let rating: f64 = string_cell(row, "rating").trim().parse().unwrap_or(0.0);
        let rating_score = (rating / 5.0).clamp(0.0, 1.0);
        let load_score = (1.0 - active as f64 / effective_capacity.max(1) as f64).clamp(0.0, 1.0);
        let (distance_score, distance_meters) = match (center, radius_m) {
            (Some((clat, clng)), Some(radius)) if radius > 0.0 => {
                let worker_lat: Option<f64> =
                    optional_cell(row, "last_lat").and_then(|value| value.trim().parse().ok());
                let worker_lng: Option<f64> =
                    optional_cell(row, "last_lng").and_then(|value| value.trim().parse().ok());
                match (worker_lat, worker_lng) {
                    (Some(wlat), Some(wlng)) => {
                        let distance = haversine_meters(clat, clng, wlat, wlng);
                        (
                            (1.0 - distance / radius).clamp(0.0, 1.0),
                            Some(distance.round() as i64),
                        )
                    }
                    _ => (0.0, None),
                }
            }
            _ => (0.5, None),
        };
        let total = w_distance * distance_score
            + w_acceptance * acceptance_rate
            + w_ontime * ontime_rate
            + w_rating * rating_score
            + w_load * load_score;
        let candidate = ScoredCandidate {
            worker: WorkerFacts {
                id: worker_id,
                organization_id: string_cell(row, "organization_id"),
            },
            score: total,
            breakdown: serde_json::json!({
                "distanceScore": distance_score,
                "distanceMeters": distance_meters,
                "acceptanceRate": acceptance_rate,
                "onTimeRate": ontime_rate,
                "ratingScore": rating_score,
                "loadScore": load_score,
                "totalScore": total,
            }),
        };
        if best
            .as_ref()
            .is_none_or(|current| candidate.score > current.score)
        {
            best = Some(candidate);
        }
    }
    Ok(best)
}

fn timestamps_after_seconds(base: &str, seconds: i64) -> String {
    match chrono::DateTime::parse_from_rfc3339(base) {
        Ok(parsed) => {
            let shifted = parsed.with_timezone(&chrono::Utc) + chrono::Duration::seconds(seconds);
            sdkwork_order_service::canonical_now_timestamp_from(shifted)
        }
        Err(_) => base.to_owned(),
    }
}

async fn insert_event_tx(
    transaction: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    task_id: &str,
    event_type: &str,
    from_status: Option<&str>,
    to_status: &str,
    actor_type: DispatchActorType,
    actor_id: Option<&str>,
    message: Option<&str>,
    payload: serde_json::Value,
    idempotency_key: &str,
    now: &str,
) -> Result<(), CommerceServiceError> {
    let event_id = sdkwork_utils_rust::uuid();
    let event_no = format!("DE{}", &event_id.replace('-', "")[..12.min(event_id.len())]);
    sqlx::query(
        r#"
        INSERT INTO commerce_dispatch_event (
            id, tenant_id, task_id, event_no, event_type, from_status, to_status,
            actor_type, actor_id, message, payload_json, idempotency_key, created_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, CAST($13 AS TIMESTAMPTZ))
        ON CONFLICT (tenant_id, idempotency_key) DO NOTHING
        "#,
    )
    .bind(&event_id)
    .bind(tenant_id)
    .bind(task_id)
    .bind(&event_no)
    .bind(event_type)
    .bind(from_status)
    .bind(to_status)
    .bind(actor_type.as_str())
    .bind(actor_id)
    .bind(message)
    .bind(serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned()))
    .bind(idempotency_key)
    .bind(now)
    .execute(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("insert dispatch event", e))?;
    Ok(())
}

async fn update_order_projection_tx(
    transaction: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    order_id: &str,
    dispatch_status: &str,
    order_status: Option<&str>,
    fulfillment_status: Option<&str>,
    now: &str,
) -> Result<(), CommerceServiceError> {
    sqlx::query(
        r#"
        UPDATE commerce_order SET
            dispatch_status = $3,
            status = COALESCE($4, status),
            fulfillment_status = COALESCE($5, fulfillment_status),
            updated_at = CAST($6 AS TIMESTAMPTZ)
        WHERE tenant_id = $1 AND id = $2
        "#,
    )
    .bind(tenant_id)
    .bind(order_id)
    .bind(dispatch_status)
    .bind(order_status)
    .bind(fulfillment_status)
    .bind(now)
    .execute(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("update order dispatch projection", e))?;
    Ok(())
}

fn policy_snapshot_json(
    policy: &PolicyFacts,
    merchant_org: Option<&str>,
    flags: &[(&str, bool)],
    publish_lead_seconds: i64,
) -> serde_json::Value {
    let mut map = serde_json::json!({
        "defaultMode": policy.default_mode,
        "radiusMeters": policy.radius_meters,
        "maxRounds": policy.max_rounds,
        "offerTtlSeconds": policy.offer_ttl_seconds,
        "assignTtlSeconds": policy.assign_ttl_seconds,
        "commissionRateBp": policy.commission_rate_bp,
        "minCreditScore": policy.min_credit_score,
        "maxConcurrentTasks": policy.max_concurrent_tasks,
        "allowGrab": policy.allow_grab,
        "requiredCredentialTypes": policy.required_credential_types,
        "restrictToMerchantOrg": policy.restrict_to_merchant_org,
        "stageOverdueWarnHours": policy.stage_overdue_warn_hours,
        "merchantOrganizationId": merchant_org,
        "publishLeadSeconds": publish_lead_seconds,
        "cancellationFeeMinor": 0,
    });
    for (key, value) in flags {
        map[*key] = serde_json::json!(value);
    }
    map
}

#[allow(clippy::too_many_arguments)]
async fn create_task_within_transaction(
    transaction: &mut Transaction<'_, Postgres>,
    context: &DispatchCreateContext,
    order: &PaidOrderFacts,
    snapshot: &OrderSnapshot,
    now: &str,
) -> Result<DispatchCreateOutcome, CommerceServiceError> {
    let profile = context.profile;
    let service_type = snapshot
        .service_type
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| match profile {
            DispatchProfile::Instant => "errand".to_owned(),
            DispatchProfile::Professional => "professional_service".to_owned(),
        });
    // Double-fulfillment guard: an order already linked to an awarded claim
    // must not also receive a fulfillment task (except the future
    // demand_claim handoff, which the handler does not route here).
    let claim_conflict: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*) FROM commerce_demand_claim
        WHERE tenant_id = $1 AND order_id = $2
          AND status IN ('accepted', 'in_delivery', 'delivered', 'completed')
        "#,
    )
    .bind(&context.tenant_id)
    .bind(&context.order_id)
    .fetch_one(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("check awarded claim conflict", e))?;

    let policy = load_policy_facts(
        transaction,
        &context.tenant_id,
        context.organization_id.as_deref(),
        &service_type,
        profile,
    )
    .await?;

    let snapshot_valid = match profile {
        DispatchProfile::Instant => {
            snapshot
                .pickup_address
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
                || (snapshot.pickup_lat.is_some() && snapshot.pickup_lng.is_some())
        }
        DispatchProfile::Professional => snapshot
            .service_region_code
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty()),
    };

    let template = match profile {
        DispatchProfile::Professional if snapshot_valid && claim_conflict == 0 => {
            load_active_template(
                transaction,
                &context.tenant_id,
                context.organization_id.as_deref(),
                &service_type,
            )
            .await?
        }
        _ => None,
    };
    let template_missing = profile == DispatchProfile::Professional
        && snapshot_valid
        && claim_conflict == 0
        && template.is_none();

    let publish_lead_seconds: i64 = match profile {
        DispatchProfile::Instant => 1800,
        DispatchProfile::Professional => 0,
    };
    let scheduled_due = match &snapshot.scheduled_at {
        Some(value) => {
            let publish_at = timestamps_after_seconds(value, -publish_lead_seconds);
            publish_at > now.to_owned()
        }
        None => false,
    };
    let blocked = claim_conflict > 0 || !snapshot_valid || template_missing || scheduled_due;
    let initial_status = if blocked { "pending" } else { "offering" };

    let mut mode = if !policy.default_mode.is_empty() {
        policy.default_mode.clone()
    } else {
        match profile {
            DispatchProfile::Instant => "grab".to_owned(),
            DispatchProfile::Professional => "assign".to_owned(),
        }
    };
    if profile == DispatchProfile::Professional && mode == "grab" && !policy.allow_grab {
        mode = "assign".to_owned();
    }
    if snapshot.preferred_worker_id.is_some() {
        mode = "assign".to_owned();
    }

    let (platform_fee, worker_earning) =
        split_dispatch_amount(order.amount_minor, policy.commission_rate_bp);
    let task_id = sdkwork_utils_rust::uuid();
    let dispatch_no = build_dispatch_no(now, &task_id);
    let pickup_geohash = match (snapshot.pickup_lat, snapshot.pickup_lng) {
        (Some(lat), Some(lng)) => Some(geohash_encode(lat, lng, 7)),
        _ => None,
    };
    let offer_expires_at = if initial_status == "offering" {
        let ttl = if mode == "assign" {
            policy.assign_ttl_seconds
        } else {
            policy.offer_ttl_seconds
        };
        Some(timestamps_after_seconds(now, i64::from(ttl)))
    } else {
        None
    };
    let mut snapshot_json = policy_snapshot_json(
        &policy,
        order.merchant_organization_id.as_deref(),
        &[
            ("templateMissing", template_missing),
            ("snapshotInvalid", !snapshot_valid),
            ("claimConflict", claim_conflict > 0),
        ],
        publish_lead_seconds,
    );
    snapshot_json["templateVersion"] =
        serde_json::json!(template.as_ref().map(|value| value.version));

    sqlx::query(
        r#"
        INSERT INTO commerce_dispatch_task (
            id, tenant_id, organization_id, dispatch_no, order_id, order_no, source,
            profile, service_type, mode, status, requester_user_id, requester_org_id,
            stage_template_version, service_region_code,
            pickup_address, pickup_contact_name, pickup_contact_phone, pickup_lat, pickup_lng,
            pickup_geohash, dropoff_address, dropoff_lat, dropoff_lng, dropoff_geohash,
            scheduled_at, goods_note, amount_minor, currency, platform_fee_minor,
            worker_earning_minor, commission_rate_bp, policy_snapshot_json,
            round_no, max_rounds, offer_ttl_seconds, offer_expires_at,
            version, request_no, idempotency_key, created_at, updated_at)
        VALUES (
            $1, $2, $3, $4, $5, $6, 'order', $7, $8, $9, $10, $11, $12, $13, $14,
            $15, $16, $17, CAST($18 AS NUMERIC), CAST($19 AS NUMERIC), $20,
            $21, CAST($22 AS NUMERIC), CAST($23 AS NUMERIC), $24,
            CAST($25 AS TIMESTAMPTZ), $26, CAST($27 AS NUMERIC), $28,
            CAST($29 AS NUMERIC), CAST($30 AS NUMERIC), $31, $32,
            1, $33, $34, CAST($35 AS TIMESTAMPTZ), 1, $36, $37,
            CAST($38 AS TIMESTAMPTZ), CAST($38 AS TIMESTAMPTZ))
        "#,
    )
    .bind(&task_id)
    .bind(&context.tenant_id)
    .bind(context.organization_id.as_deref().unwrap_or("0"))
    .bind(&dispatch_no)
    .bind(&context.order_id)
    .bind(order.order_no.as_deref())
    .bind(profile.as_str())
    .bind(&service_type)
    .bind(&mode)
    .bind(initial_status)
    .bind(&context.owner_user_id)
    .bind(context.organization_id.as_deref())
    .bind(template.as_ref().map(|value| value.version))
    .bind(snapshot.service_region_code.as_deref())
    .bind(snapshot.pickup_address.as_deref())
    .bind(snapshot.pickup_contact_name.as_deref())
    .bind(snapshot.pickup_contact_phone.as_deref())
    .bind(snapshot.pickup_lat.map(|v| v.to_string()).as_deref())
    .bind(snapshot.pickup_lng.map(|v| v.to_string()).as_deref())
    .bind(pickup_geohash.as_deref())
    .bind(snapshot.dropoff_address.as_deref())
    .bind(snapshot.dropoff_lat.map(|v| v.to_string()).as_deref())
    .bind(snapshot.dropoff_lng.map(|v| v.to_string()).as_deref())
    .bind(match (snapshot.dropoff_lat, snapshot.dropoff_lng) {
        (Some(lat), Some(lng)) => Some(geohash_encode(lat, lng, 7)),
        _ => None,
    })
    .bind(snapshot.scheduled_at.as_deref())
    .bind(snapshot.goods_note.as_deref())
    .bind(order.amount_minor.to_string())
    .bind(&order.currency_code)
    .bind(platform_fee.to_string())
    .bind(worker_earning.to_string())
    .bind(policy.commission_rate_bp)
    .bind(serde_json::to_string(&snapshot_json).unwrap_or_else(|_| "{}".to_owned()))
    .bind(policy.max_rounds)
    .bind(policy.offer_ttl_seconds)
    .bind(offer_expires_at.as_deref())
    .bind(&context.request_no)
    .bind(&context.idempotency_key)
    .bind(now)
    .execute(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("insert dispatch task", e))?;

    insert_event_tx(
        transaction,
        &context.tenant_id,
        &task_id,
        "dispatch.created",
        None,
        initial_status,
        DispatchActorType::System,
        None,
        None,
        serde_json::json!({ "orderId": context.order_id, "profile": profile.as_str() }),
        &format!("{task_id}:created"),
        now,
    )
    .await?;

    if initial_status == "offering" {
        insert_event_tx(
            transaction,
            &context.tenant_id,
            &task_id,
            "dispatch.published",
            Some("pending"),
            "offering",
            DispatchActorType::System,
            None,
            None,
            serde_json::json!({ "mode": mode }),
            &format!("{task_id}:published:1"),
            now,
        )
        .await?;
    }
    if template_missing {
        insert_event_tx(
            transaction,
            &context.tenant_id,
            &task_id,
            "dispatch.template_missing",
            None,
            "pending",
            DispatchActorType::System,
            None,
            Some("no active stage template for this service type"),
            serde_json::json!({ "serviceType": service_type }),
            &format!("{task_id}:template_missing"),
            now,
        )
        .await?;
    }
    if !snapshot_valid {
        insert_event_tx(
            transaction,
            &context.tenant_id,
            &task_id,
            "dispatch.snapshot_invalid",
            None,
            "pending",
            DispatchActorType::System,
            None,
            Some("order service snapshot is missing required dispatch fields"),
            serde_json::json!({ "profile": profile.as_str() }),
            &format!("{task_id}:snapshot_invalid"),
            now,
        )
        .await?;
    }
    if claim_conflict > 0 {
        insert_event_tx(
            transaction,
            &context.tenant_id,
            &task_id,
            "dispatch.claim_conflict",
            None,
            "pending",
            DispatchActorType::System,
            None,
            Some("order is linked to an awarded demand claim; dispatch blocked"),
            serde_json::json!({ "orderId": context.order_id }),
            &format!("{task_id}:claim_conflict"),
            now,
        )
        .await?;
    }

    // Professional track: instantiate stage rows (cumulative due dates) and
    // seed the material checklist from the template snapshot.
    if let Some(template_data) = &template {
        let holidays = business_day_holidays();
        let mut cursor = now.to_owned();
        let mut material_seed: Vec<(String, String)> = Vec::new();
        for item in &template_data.items {
            let stage_id = sdkwork_utils_rust::uuid();
            let due_at = if item.duration_is_business_days {
                add_business_days_after(
                    &cursor,
                    i64::from(item.default_duration_days.max(1)),
                    &holidays,
                )
            } else {
                timestamps_after_seconds(
                    &cursor,
                    i64::from(item.default_duration_days.max(1)) * 86_400,
                )
            };
            cursor = due_at.clone();
            sqlx::query(
                r#"
                INSERT INTO commerce_dispatch_task_stage (
                    id, tenant_id, task_id, template_version, stage_code, name, seq,
                    status, due_at, earning_weight_bp, required_material_codes,
                    duration_is_business_days, created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, 'pending', CAST($8 AS TIMESTAMPTZ), $9, $10,
                        $12, CAST($11 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ))
                "#,
            )
            .bind(&stage_id)
            .bind(&context.tenant_id)
            .bind(&task_id)
            .bind(template_data.version)
            .bind(&item.stage_code)
            .bind(&item.name)
            .bind(item.seq)
            .bind(&due_at)
            .bind(item.earning_weight_bp)
            .bind(
                serde_json::to_string(&item.required_material_codes)
                    .unwrap_or_else(|_| "[]".to_owned()),
            )
            .bind(now)
            .bind(item.duration_is_business_days)
            .execute(&mut **transaction)
            .await
            .map_err(|e| map_sqlx_store_error("insert dispatch task stage", e))?;
            for code in &item.required_material_codes {
                if !material_seed.iter().any(|(existing, _)| existing == code) {
                    material_seed.push((code.clone(), stage_id.clone()));
                }
            }
        }
        for (code, stage_id) in &material_seed {
            sqlx::query(
                r#"
                INSERT INTO commerce_dispatch_material (
                    id, tenant_id, task_id, stage_id, material_code, name, required,
                    source, status, created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $5, true, 'requester', 'pending',
                        CAST($6 AS TIMESTAMPTZ), CAST($6 AS TIMESTAMPTZ))
                ON CONFLICT (tenant_id, task_id, material_code) DO NOTHING
                "#,
            )
            .bind(sdkwork_utils_rust::uuid())
            .bind(&context.tenant_id)
            .bind(&task_id)
            .bind(stage_id)
            .bind(code)
            .bind(now)
            .execute(&mut **transaction)
            .await
            .map_err(|e| map_sqlx_store_error("insert dispatch material seed", e))?;
        }
    }

    // Assign-mode first offer: preferred worker, else professional candidate.
    if initial_status == "offering" && mode == "assign" {
        let restrict_org = if policy.restrict_to_merchant_org {
            order.merchant_organization_id.clone()
        } else {
            None
        };
        let preferred = match &snapshot.preferred_worker_id {
            Some(user_id) if user_id != &context.owner_user_id => {
                load_worker_by_user(transaction, &context.tenant_id, user_id).await?
            }
            _ => None,
        };
        let candidate = match preferred {
            Some(worker) => Some(worker),
            None => pick_candidate_worker(
                transaction,
                &context.tenant_id,
                &service_type,
                &context.owner_user_id,
                restrict_org.as_deref(),
                policy.min_credit_score,
                &policy.required_credential_types,
                policy.max_concurrent_tasks,
            )
            .await?
            .map(|(id, _user_id, organization_id)| WorkerFacts {
                id,
                organization_id,
            }),
        };
        match candidate {
            Some(worker) => {
                let offer_id = sdkwork_utils_rust::uuid();
                let expires_at =
                    timestamps_after_seconds(now, i64::from(policy.assign_ttl_seconds));
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_offer (
                        id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                        channel, status, expires_at, created_at, updated_at)
                    VALUES ($1, $2, $3, $4, 1, $5, $6, 'push', 'offered', CAST($7 AS TIMESTAMPTZ),
                            CAST($8 AS TIMESTAMPTZ), CAST($8 AS TIMESTAMPTZ))
                    "#,
                )
                .bind(&offer_id)
                .bind(&context.tenant_id)
                .bind(&task_id)
                .bind(format!(
                    "OF{}",
                    &offer_id.replace('-', "")[..10.min(offer_id.len())]
                ))
                .bind(&worker.id)
                .bind(&worker.organization_id)
                .bind(&expires_at)
                .bind(now)
                .execute(&mut **transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert dispatch offer", e))?;
                insert_event_tx(
                    transaction,
                    &context.tenant_id,
                    &task_id,
                    "dispatch.offer.pushed",
                    Some("pending"),
                    "offering",
                    DispatchActorType::System,
                    None,
                    None,
                    serde_json::json!({ "workerId": worker.id, "offerId": offer_id }),
                    &format!("{task_id}:offer:1:{}", worker.id),
                    now,
                )
                .await?;
                // Tighten the round expiry to the assign TTL.
                sqlx::query(
                    "UPDATE commerce_dispatch_task SET offer_expires_at = CAST($3 AS TIMESTAMPTZ), updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
                )
                .bind(&context.tenant_id)
                .bind(&task_id)
                .bind(&expires_at)
                .execute(&mut **transaction)
                .await
                .map_err(|e| map_sqlx_store_error("tighten dispatch offer expiry", e))?;
            }
            None if profile == DispatchProfile::Instant => {
                // No preferred worker available: downgrade to the grab hall.
                sqlx::query(
                    "UPDATE commerce_dispatch_task SET mode = 'grab', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
                )
                .bind(&context.tenant_id)
                .bind(&task_id)
                .bind(now)
                .execute(&mut **transaction)
                .await
                .map_err(|e| map_sqlx_store_error("downgrade dispatch mode to grab", e))?;
                insert_event_tx(
                    transaction,
                    &context.tenant_id,
                    &task_id,
                    "dispatch.mode_changed",
                    Some("offering"),
                    "offering",
                    DispatchActorType::System,
                    None,
                    Some("preferred worker unavailable; opened to grab hall"),
                    serde_json::json!({ "mode": "grab" }),
                    &format!("{task_id}:mode:grab:1"),
                    now,
                )
                .await?;
            }
            None => {
                // Professional assign with no candidate yet: the scheduler
                // re-picks on each tick until the round expires.
            }
        }
    }

    // Auto mode: weighted candidate pick with persisted score breakdown.
    // Instant tasks without any eligible candidate downgrade to the grab
    // hall; professional tasks wait for scheduler repicks.
    if initial_status == "offering" && mode == "auto" {
        let restrict_org = if policy.restrict_to_merchant_org {
            order.merchant_organization_id.clone()
        } else {
            None
        };
        let center = match (snapshot.pickup_lat, snapshot.pickup_lng) {
            (Some(lat), Some(lng)) => Some((lat, lng)),
            _ => None,
        };
        let radius = if center.is_some() && policy.radius_meters > 0 {
            Some(f64::from(policy.radius_meters))
        } else {
            None
        };
        let region = if profile == DispatchProfile::Professional {
            snapshot.service_region_code.as_deref()
        } else {
            None
        };
        let picked = pick_scored_candidate(
            transaction,
            &context.tenant_id,
            &service_type,
            profile,
            &context.owner_user_id,
            restrict_org.as_deref(),
            policy.min_credit_score,
            &policy.required_credential_types,
            policy.max_concurrent_tasks,
            center,
            radius,
            region,
            &[],
            now,
        )
        .await?;
        match picked {
            Some(candidate) => {
                let offer_id = sdkwork_utils_rust::uuid();
                let expires_at =
                    timestamps_after_seconds(now, i64::from(policy.assign_ttl_seconds));
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_offer (
                        id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                        channel, status, score, score_breakdown_json, expires_at,
                        created_at, updated_at)
                    VALUES ($1, $2, $3, $4, 1, $5, $6, 'push', 'offered', $7, $8,
                            CAST($9 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ))
                    "#,
                )
                .bind(&offer_id)
                .bind(&context.tenant_id)
                .bind(&task_id)
                .bind(format!("OF{}", &offer_id.replace('-', "")[..10.min(offer_id.len())]))
                .bind(&candidate.worker.id)
                .bind(&candidate.worker.organization_id)
                .bind(candidate.score)
                .bind(serde_json::to_string(&candidate.breakdown).unwrap_or_else(|_| "{}".to_owned()))
                .bind(&expires_at)
                .bind(now)
                .execute(&mut **transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert auto dispatch offer", e))?;
                insert_event_tx(
                    transaction,
                    &context.tenant_id,
                    &task_id,
                    "dispatch.offer.pushed",
                    Some("pending"),
                    "offering",
                    DispatchActorType::System,
                    None,
                    None,
                    serde_json::json!({
                        "workerId": candidate.worker.id,
                        "offerId": offer_id,
                        "score": candidate.score,
                        "breakdown": candidate.breakdown,
                    }),
                    &format!("{task_id}:offer:1:{}", candidate.worker.id),
                    now,
                )
                .await?;
                sqlx::query(
                    "UPDATE commerce_dispatch_task SET offer_expires_at = CAST($3 AS TIMESTAMPTZ), updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
                )
                .bind(&context.tenant_id)
                .bind(&task_id)
                .bind(&expires_at)
                .execute(&mut **transaction)
                .await
                .map_err(|e| map_sqlx_store_error("tighten auto offer expiry", e))?;
            }
            None if profile == DispatchProfile::Instant => {
                sqlx::query(
                    "UPDATE commerce_dispatch_task SET mode = 'grab', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
                )
                .bind(&context.tenant_id)
                .bind(&task_id)
                .bind(now)
                .execute(&mut **transaction)
                .await
                .map_err(|e| map_sqlx_store_error("downgrade auto dispatch to grab", e))?;
                insert_event_tx(
                    transaction,
                    &context.tenant_id,
                    &task_id,
                    "dispatch.mode_changed",
                    Some("offering"),
                    "offering",
                    DispatchActorType::System,
                    None,
                    Some("no eligible auto candidate; opened to grab hall"),
                    serde_json::json!({ "mode": "grab" }),
                    &format!("{task_id}:mode:grab:auto"),
                    now,
                )
                .await?;
            }
            None => {
                // Professional auto with no candidate yet: scheduler repicks.
            }
        }
    }

    update_order_projection_tx(
        transaction,
        &context.tenant_id,
        &context.order_id,
        initial_status,
        None,
        Some("processing"),
        now,
    )
    .await?;

    tracing::info!(
        target = "order.dispatch",
        tenant_id = %context.tenant_id,
        task_id = %task_id,
        order_id = %context.order_id,
        profile = %profile.as_str(),
        "dispatch task created"
    );
    Ok(DispatchCreateOutcome {
        task_id,
        created: true,
        replayed: false,
    })
}

struct WorkerFacts {
    id: String,
    organization_id: String,
}

async fn load_worker_by_user(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    user_id: &str,
) -> Result<Option<WorkerFacts>, CommerceServiceError> {
    let row = sqlx::query(
        "SELECT id, user_id, organization_id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2 AND status = 'active'",
    )
    .bind(tenant_id)
    .bind(user_id)
    .fetch_optional(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("load dispatch worker by user", e))?;
    Ok(row.map(|row| WorkerFacts {
        id: string_cell(&row, "id"),
        organization_id: string_cell(&row, "organization_id"),
    }))
}

impl PostgresDispatchRepository {
    async fn find_worker_id(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let row = sqlx::query(
            "SELECT id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(tenant_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find dispatch worker id", e))?;
        Ok(row.and_then(|row| row.try_get::<String, _>("id").ok()))
    }
}

impl PostgresDispatchRepository {
    /// Q13-A demand-claim handoff: mirror the awarded claim as a record
    /// task. Delivery already happened on the claim lifecycle, so no stage
    /// or material rows are created; a completed claim also mints the
    /// worker earning (settled through the normal scheduler path).
    pub async fn create_record_task_for_paid_order(
        &self,
        context: &DispatchCreateContext,
    ) -> Result<DispatchCreateOutcome, CommerceServiceError> {
        if let Some(existing) = self
            .find_task_id_by_order(&context.tenant_id, &context.order_id)
            .await?
        {
            return Ok(DispatchCreateOutcome {
                task_id: existing,
                created: false,
                replayed: true,
            });
        }
        let order = load_paid_order_facts(&self.pool, context).await?;
        let snapshot = parse_order_snapshot(&order);
        let now = now_ts();

        let claim = sqlx::query(
            r#"
            SELECT id, bidder_user_id, demand_type, status,
                   TO_CHAR(accepted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS accepted_at,
                   TO_CHAR(delivered_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS delivered_at,
                   TO_CHAR(completed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS completed_at
            FROM commerce_demand_claim
            WHERE tenant_id = $1 AND order_id = $2
            ORDER BY updated_at DESC, id DESC
            LIMIT 1
            "#,
        )
        .bind(&context.tenant_id)
        .bind(&context.order_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load demand claim for record task", e))?;

        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin record task transaction", e))?;
        let result = create_record_task_within_transaction(
            &mut transaction,
            context,
            &order,
            &snapshot,
            claim.as_ref(),
            &now,
        )
        .await;
        match result {
            Ok(outcome) => {
                transaction
                    .commit()
                    .await
                    .map_err(|e| map_sqlx_store_error("commit record task", e))?;
                Ok(outcome)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                if let Some(existing) = self
                    .find_task_id_by_order(&context.tenant_id, &context.order_id)
                    .await?
                {
                    return Ok(DispatchCreateOutcome {
                        task_id: existing,
                        created: false,
                        replayed: true,
                    });
                }
                Err(error)
            }
        }
    }

    /// Outstanding push offers addressed to one worker (offer inbox).
    pub async fn list_my_offers(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<Vec<sdkwork_order_service::DispatchOfferView>, CommerceServiceError> {
        let now = now_ts();
        let rows = sqlx::query(
            r#"
            SELECT o.id AS offer_id, o.task_id, o.round_no,
                   TO_CHAR(o.expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS expires_at,
                   TO_CHAR(o.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   t.dispatch_no, t.order_id, t.profile, t.service_type,
                   CAST(t.amount_minor AS TEXT) AS amount_minor,
                   CAST(t.worker_earning_minor AS TEXT) AS worker_earning_minor,
                   t.currency, t.pickup_address, t.service_region_code
            FROM commerce_dispatch_offer o
            JOIN commerce_dispatch_task t
              ON t.tenant_id = o.tenant_id AND t.id = o.task_id
            JOIN commerce_dispatch_worker w
              ON w.tenant_id = o.tenant_id AND w.id = o.worker_id
            WHERE o.tenant_id = $1 AND w.user_id = $2 AND o.status = 'offered'
              AND t.status = 'offering'
              AND (o.expires_at IS NULL OR o.expires_at > CAST($3 AS TIMESTAMPTZ))
            ORDER BY o.created_at DESC, o.id DESC
            LIMIT 50
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(&now)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list my dispatch offers", e))?;
        Ok(rows
            .iter()
            .map(|row| {
                let pickup_area = optional_cell(row, "pickup_address")
                    .and_then(|address| rough_area_label(&address))
                    .or_else(|| optional_cell(row, "service_region_code"));
                sdkwork_order_service::DispatchOfferView {
                    id: string_cell(row, "offer_id"),
                    task_id: string_cell(row, "task_id"),
                    dispatch_no: string_cell(row, "dispatch_no"),
                    order_id: string_cell(row, "order_id"),
                    profile: string_cell(row, "profile"),
                    service_type: string_cell(row, "service_type"),
                    amount: dispatch_minor_to_major(&string_cell(row, "amount_minor")),
                    worker_earning: dispatch_minor_to_major(&string_cell(
                        row,
                        "worker_earning_minor",
                    )),
                    currency: string_cell(row, "currency"),
                    pickup_area,
                    service_region_code: optional_cell(row, "service_region_code"),
                    round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
                    expires_at: optional_cell(row, "expires_at"),
                    created_at: string_cell(row, "created_at"),
                }
            })
            .collect())
    }
}

#[allow(clippy::too_many_arguments)]
async fn create_record_task_within_transaction(
    transaction: &mut Transaction<'_, Postgres>,
    context: &DispatchCreateContext,
    order: &PaidOrderFacts,
    snapshot: &OrderSnapshot,
    claim: Option<&sqlx::postgres::PgRow>,
    now: &str,
) -> Result<DispatchCreateOutcome, CommerceServiceError> {
    let (claim_id, bidder_user_id, claim_status, accepted_at, delivered_at, completed_at) =
        match claim {
            Some(row) => (
                Some(string_cell(row, "id")),
                Some(string_cell(row, "bidder_user_id")),
                Some(string_cell(row, "status")),
                optional_cell(row, "accepted_at"),
                optional_cell(row, "delivered_at"),
                optional_cell(row, "completed_at"),
            ),
            None => (None, None, None, None, None, None),
        };
    let (task_status, blocked_reason): (&str, Option<&str>) = match claim_status.as_deref() {
        Some("accepted") => ("assigned", None),
        Some("in_delivery") => ("in_service", None),
        Some("delivered") => ("delivered", None),
        Some("completed") => ("completed", None),
        Some("rejected" | "withdrawn" | "cancelled") => ("cancelled", None),
        Some(_) => ("pending", Some("claim_conflict")),
        None => ("pending", Some("claim_missing")),
    };
    let service_type = snapshot
        .service_type
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "professional_service".to_owned());
    let policy = load_policy_facts(
        transaction,
        &context.tenant_id,
        context.organization_id.as_deref(),
        &service_type,
        DispatchProfile::Professional,
    )
    .await?;
    let (platform_fee, worker_earning) =
        split_dispatch_amount(order.amount_minor, policy.commission_rate_bp);

    // Record tasks mirror the claim assignee when a worker row exists.
    let worker = match &bidder_user_id {
        Some(user_id) => {
            let row = sqlx::query(
                "SELECT id, organization_id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2",
            )
            .bind(&context.tenant_id)
            .bind(user_id)
            .fetch_optional(&mut **transaction)
            .await
            .map_err(|e| map_sqlx_store_error("load claim bidder worker", e))?;
            row.map(|row| WorkerFacts {
                id: string_cell(&row, "id"),
                organization_id: string_cell(&row, "organization_id"),
            })
        }
        None => None,
    };
    let assigned_worker_id = worker.as_ref().map(|worker| worker.id.clone());
    let assigned_worker_org_id = worker.as_ref().map(|worker| worker.organization_id.clone());

    let task_id = sdkwork_utils_rust::uuid();
    let dispatch_no = build_dispatch_no(now, &task_id);
    let snapshot_json = policy_snapshot_json(
        &policy,
        order.merchant_organization_id.as_deref(),
        &[
            ("recordTask", true),
            ("claimMissing", blocked_reason == Some("claim_missing")),
            ("claimConflict", blocked_reason == Some("claim_conflict")),
        ],
        0,
    );
    sqlx::query(
        r#"
        INSERT INTO commerce_dispatch_task (
            id, tenant_id, organization_id, dispatch_no, order_id, order_no, source,
            profile, service_type, mode, status, requester_user_id, requester_org_id,
            claim_id, service_region_code, goods_note, amount_minor, currency,
            platform_fee_minor, worker_earning_minor, commission_rate_bp,
            policy_snapshot_json, assigned_worker_id, assigned_worker_org_id,
            accepted_at, delivered_at, completed_at,
            cancelled_at, cancel_reason,
            version, request_no, idempotency_key, created_at, updated_at)
        VALUES (
            $1, $2, $3, $4, $5, $6, 'demand_claim', 'professional', $7, 'assign', $8,
            $9, $10, $11, $12, $13, CAST($14 AS NUMERIC), $15,
            CAST($16 AS NUMERIC), CAST($17 AS NUMERIC), $18, $19, $20, $21,
            CAST($22 AS TIMESTAMPTZ), CAST($23 AS TIMESTAMPTZ),
            CAST($24 AS TIMESTAMPTZ),
            CASE WHEN $8 = 'cancelled' THEN CAST($25 AS TIMESTAMPTZ) END,
            CASE WHEN $8 = 'cancelled' THEN $26 END,
            1, $27, $28, CAST($25 AS TIMESTAMPTZ), CAST($25 AS TIMESTAMPTZ))
        "#,
    )
    .bind(&task_id)
    .bind(&context.tenant_id)
    .bind(context.organization_id.as_deref().unwrap_or("0"))
    .bind(&dispatch_no)
    .bind(&context.order_id)
    .bind(order.order_no.as_deref())
    .bind(&service_type)
    .bind(task_status)
    .bind(&context.owner_user_id)
    .bind(context.organization_id.as_deref())
    .bind(claim_id.as_deref())
    .bind(snapshot.service_region_code.as_deref())
    .bind(snapshot.goods_note.as_deref())
    .bind(order.amount_minor.to_string())
    .bind(&order.currency_code)
    .bind(platform_fee.to_string())
    .bind(worker_earning.to_string())
    .bind(policy.commission_rate_bp)
    .bind(serde_json::to_string(&snapshot_json).unwrap_or_else(|_| "{}".to_owned()))
    .bind(assigned_worker_id.as_deref())
    .bind(assigned_worker_org_id.as_deref())
    .bind(accepted_at.as_deref())
    .bind(delivered_at.as_deref())
    .bind(completed_at.as_deref())
    .bind(now)
    .bind(match blocked_reason {
        Some("claim_missing") => Some("demand claim handoff link missing"),
        Some("claim_conflict") => Some("demand claim is not awarded yet"),
        _ => None,
    })
    .bind(&context.request_no)
    .bind(&context.idempotency_key)
    .execute(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("insert record dispatch task", e))?;

    insert_event_tx(
        transaction,
        &context.tenant_id,
        &task_id,
        "dispatch.created",
        None,
        task_status,
        DispatchActorType::System,
        None,
        blocked_reason.map(|_| "demand claim handoff recorded as pending"),
        serde_json::json!({
            "source": "demand_claim",
            "claimId": claim_id,
            "claimStatus": claim_status,
        }),
        &format!("{task_id}:created"),
        now,
    )
    .await?;

    if task_status == "completed" {
        if let Some(worker_facts) = &worker {
            let base = completed_at.as_deref().unwrap_or(now);
            let available_at = timestamps_after_seconds(base, 7 * 86_400);
            sqlx::query(
                r#"
                INSERT INTO commerce_dispatch_earning (
                    id, tenant_id, task_id, order_id, worker_id, worker_org_id,
                    gross_amount_minor, platform_fee_minor, net_amount_minor, currency,
                    status, available_at, dispute_deadline_at, created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, CAST($7 AS NUMERIC), CAST($8 AS NUMERIC),
                        CAST($9 AS NUMERIC), $10, 'pending', CAST($11 AS TIMESTAMPTZ),
                        CAST($12 AS TIMESTAMPTZ), CAST($13 AS TIMESTAMPTZ), CAST($13 AS TIMESTAMPTZ))
                ON CONFLICT (tenant_id, task_id, COALESCE(stage_id, '')) DO NOTHING
                "#,
            )
            .bind(sdkwork_utils_rust::uuid())
            .bind(&context.tenant_id)
            .bind(&task_id)
            .bind(&context.order_id)
            .bind(&worker_facts.id)
            .bind(&worker_facts.organization_id)
            .bind(order.amount_minor.to_string())
            .bind(platform_fee.to_string())
            .bind(worker_earning.to_string())
            .bind(&order.currency_code)
            .bind(&available_at)
            .bind(&available_at)
            .bind(now)
            .execute(&mut **transaction)
            .await
            .map_err(|e| map_sqlx_store_error("insert record task earning", e))?;
        }
    }

    let (order_status, fulfillment_status) = if task_status == "completed" {
        (Some("completed"), Some("fulfilled"))
    } else if task_status == "cancelled" {
        (None, None)
    } else {
        (None, Some("processing"))
    };
    update_order_projection_tx(
        transaction,
        &context.tenant_id,
        &context.order_id,
        task_status,
        order_status,
        fulfillment_status,
        now,
    )
    .await?;
    Ok(DispatchCreateOutcome {
        task_id,
        created: true,
        replayed: false,
    })
}

impl DispatchTaskStore for PostgresDispatchRepository {
    fn create_task_for_paid_order<'a>(
        &'a self,
        context: DispatchCreateContext,
    ) -> sdkwork_order_service::DispatchCreateFuture<'a> {
        Box::pin(async move {
            PostgresDispatchRepository::create_task_for_paid_order(self, &context).await
        })
    }

    fn create_record_task_for_paid_order<'a>(
        &'a self,
        context: DispatchCreateContext,
    ) -> sdkwork_order_service::DispatchCreateFuture<'a> {
        Box::pin(async move {
            PostgresDispatchRepository::create_record_task_for_paid_order(self, &context).await
        })
    }
}

/// Worker row locked inside an arbitration transaction.
struct WorkerRowFull {
    id: String,
    user_id: String,
    organization_id: String,
    status: String,
    service_types: Vec<String>,
    credit_score: i32,
    capacity: i32,
}

#[derive(Clone, Default)]
struct SnapshotPolicy {
    required_credential_types: Vec<String>,
    restrict_to_merchant_org: bool,
    merchant_organization_id: Option<String>,
    min_credit_score: i32,
    max_concurrent_tasks: i32,
    allow_grab: bool,
    cancellation_fee_minor: i128,
    assign_ttl_seconds: i32,
    radius_meters: i32,
}

fn snapshot_policy(facts: &TaskFacts) -> SnapshotPolicy {
    let value: serde_json::Value = serde_json::from_str(&facts.policy_snapshot_json)
        .unwrap_or(serde_json::Value::Object(Default::default()));
    let texts = |key: &str| -> Vec<String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    SnapshotPolicy {
        required_credential_types: texts("requiredCredentialTypes"),
        restrict_to_merchant_org: value
            .get("restrictToMerchantOrg")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        merchant_organization_id: value
            .get("merchantOrganizationId")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned),
        min_credit_score: value
            .get("minCreditScore")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0) as i32,
        max_concurrent_tasks: value
            .get("maxConcurrentTasks")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(1) as i32,
        allow_grab: value
            .get("allowGrab")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
        cancellation_fee_minor: value
            .get("cancellationFeeMinor")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0) as i128,
        assign_ttl_seconds: value
            .get("assignTtlSeconds")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(120) as i32,
        radius_meters: value
            .get("radiusMeters")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(3000) as i32,
    }
}

async fn load_worker_for_update(
    transaction: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    user_id: &str,
) -> Result<Option<WorkerRowFull>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT id, user_id, organization_id, status, service_types, credit_score, capacity
        FROM commerce_dispatch_worker
        WHERE tenant_id = $1 AND user_id = $2
        FOR UPDATE
        "#,
    )
    .bind(tenant_id)
    .bind(user_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("lock dispatch worker", e))?;
    Ok(row.map(|row| WorkerRowFull {
        id: string_cell(&row, "id"),
        user_id: string_cell(&row, "user_id"),
        organization_id: string_cell(&row, "organization_id"),
        status: string_cell(&row, "status"),
        service_types: row
            .try_get::<Vec<String>, _>("service_types")
            .unwrap_or_default(),
        credit_score: row.try_get::<i32, _>("credit_score").unwrap_or(100),
        capacity: row.try_get::<i32, _>("capacity").unwrap_or(1),
    }))
}

async fn check_worker_eligible(
    transaction: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    facts: &TaskFacts,
    worker: &WorkerRowFull,
) -> Result<(), CommerceServiceError> {
    if worker.status != "active" {
        return Err(CommerceServiceError::unauthorized(
            "worker registration is not active",
        ));
    }
    if worker.user_id == facts.requester_user_id {
        return Err(CommerceServiceError::validation(
            "a requester cannot take their own dispatch task",
        ));
    }
    if !worker
        .service_types
        .iter()
        .any(|item| item == &facts.service_type)
    {
        return Err(CommerceServiceError::unauthorized(
            "worker is not registered for this service type",
        ));
    }
    let snapshot = snapshot_policy(facts);
    if worker.credit_score < snapshot.min_credit_score {
        return Err(CommerceServiceError::conflict(
            "worker credit score is below the dispatch policy minimum",
        ));
    }
    if snapshot.restrict_to_merchant_org {
        if let Some(merchant_org) = snapshot.merchant_organization_id.as_deref() {
            if worker.organization_id != merchant_org {
                return Err(CommerceServiceError::unauthorized(
                    "task is restricted to the merchant organization",
                ));
            }
        }
    }
    if !worker_credentials_satisfied(
        transaction,
        tenant_id,
        &worker.id,
        &snapshot.required_credential_types,
    )
    .await?
    {
        return Err(CommerceServiceError::unauthorized(
            "worker lacks a valid credential for this service",
        ));
    }
    let capacity = worker.capacity.min(if snapshot.max_concurrent_tasks > 0 {
        snapshot.max_concurrent_tasks
    } else {
        worker.capacity
    });
    let active = count_active_worker_tasks(transaction, tenant_id, &worker.id).await?;
    if active >= i64::from(capacity.max(1)) {
        return Err(CommerceServiceError::conflict(
            "worker has reached the concurrent task capacity",
        ));
    }
    Ok(())
}

async fn activate_first_stage_tx(
    transaction: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    task_id: &str,
    worker_id: &str,
    now: &str,
) -> Result<(), CommerceServiceError> {
    let first = sqlx::query(
        r#"
        SELECT id, required_material_codes FROM commerce_dispatch_task_stage
        WHERE tenant_id = $1 AND task_id = $2 AND status = 'pending'
        ORDER BY seq ASC, id ASC LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(task_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("find first dispatch stage", e))?;
    let Some(first) = first else {
        return Ok(());
    };
    let stage_id = string_cell(&first, "id");
    let codes: Vec<String> =
        serde_json::from_str(&string_cell(&first, "required_material_codes")).unwrap_or_default();
    let satisfied = stage_materials_satisfied(transaction, tenant_id, task_id, &codes).await?;
    let next_status = if satisfied { "active" } else { "blocked" };
    sqlx::query(
        r#"
        UPDATE commerce_dispatch_task_stage
        SET status = $4, worker_id = $3, started_at = CAST($5 AS TIMESTAMPTZ),
            updated_at = CAST($5 AS TIMESTAMPTZ)
        WHERE tenant_id = $1 AND task_id = $2 AND id = $6 AND status = 'pending'
        "#,
    )
    .bind(tenant_id)
    .bind(task_id)
    .bind(worker_id)
    .bind(next_status)
    .bind(now)
    .bind(&stage_id)
    .execute(&mut **transaction)
    .await
    .map_err(|e| map_sqlx_store_error("activate first dispatch stage", e))?;
    Ok(())
}

impl PostgresDispatchRepository {
    /// Grab an open task, retrying the whole attempt on transient
    /// contention (deadlock / serialization failure). Concurrent grabbers
    /// lock the worker row, the offer insert, and the task row in an order
    /// that can deadlock under load; PostgreSQL aborts one transaction
    /// with 40P01 instead of serializing it. The attempt is safe to replay:
    /// it starts with the assigned-to-self idempotency check and the
    /// single-winner guarded UPDATE.
    pub async fn grab_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        request_no: &str,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        const MAX_ATTEMPTS: usize = 3;
        let mut attempt = 0;
        loop {
            match self
                .grab_task_once(tenant_id, task_id, user_id, request_no)
                .await
            {
                Err(error) if attempt + 1 < MAX_ATTEMPTS && is_retryable_grab_contention(&error) => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(25 * attempt as u64))
                        .await;
                }
                result => return result,
            }
        }
    }

    /// Grab an open task from the hall. Single-winner arbitration is the
    /// guarded task-row UPDATE; the accepted hall offer is inserted inside
    /// the same transaction so a lost race rolls back cleanly.
    async fn grab_task_once(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        _request_no: &str,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        // Idempotent replay: already assigned to this worker.
        if let Some(assigned) = &facts.assigned_worker_id {
            if self.worker_user_id(tenant_id, assigned).await?.as_deref() == Some(user_id)
                && DispatchTaskStatus::parse(&facts.status).is_some_and(|s| {
                    s.is_active()
                        || s == DispatchTaskStatus::Delivered
                        || s == DispatchTaskStatus::Completed
                })
            {
                return self
                    .find_task_for_viewer(tenant_id, task_id, user_id)
                    .await?
                    .ok_or_else(|| CommerceServiceError::storage("assigned task disappeared"));
            }
        }
        if facts.profile == "professional" && !snapshot_policy(&facts).allow_grab {
            return Err(CommerceServiceError::conflict(
                "grab is not enabled for this professional task",
            ));
        }
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin grab transaction", e))?;
        let worker = load_worker_for_update(&mut transaction, tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::unauthorized("worker registration not found"))?;
        check_worker_eligible(&mut transaction, tenant_id, &facts, &worker).await?;

        let offer_id = sdkwork_utils_rust::uuid();
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_offer (
                id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                channel, status, responded_at, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, 'hall', 'accepted', CAST($8 AS TIMESTAMPTZ),
                    CAST($8 AS TIMESTAMPTZ), CAST($8 AS TIMESTAMPTZ))
            "#,
        )
        .bind(&offer_id)
        .bind(tenant_id)
        .bind(task_id)
        .bind(format!(
            "OF{}",
            &offer_id.replace('-', "")[..10.min(offer_id.len())]
        ))
        .bind(facts.round_no)
        .bind(&worker.id)
        .bind(&worker.organization_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert hall accepted offer", e))?;

        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'assigned', assigned_worker_id = $3, assigned_worker_org_id = $4,
                assigned_offer_id = $5, accepted_at = CAST($6 AS TIMESTAMPTZ),
                offer_expires_at = NULL, version = version + 1, updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'offering'
              AND assigned_worker_id IS NULL
              AND (offer_expires_at IS NULL OR offer_expires_at > CAST($6 AS TIMESTAMPTZ))
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&worker.id)
        .bind(&worker.organization_id)
        .bind(&offer_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("arbitrate dispatch grab", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "the dispatch task has already been accepted or is no longer open",
            ));
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.assigned",
            Some("offering"),
            "assigned",
            DispatchActorType::Worker,
            Some(user_id),
            None,
            serde_json::json!({ "workerId": worker.id, "offerId": offer_id, "channel": "hall" }),
            &format!("{task_id}:assigned:{}", worker.id),
            &now,
        )
        .await?;
        if facts.profile == "professional" {
            activate_first_stage_tx(&mut transaction, tenant_id, task_id, &worker.id, &now).await?;
        }
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "assigned",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit grab", e))?;
        self.find_task_for_viewer(tenant_id, task_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after grab"))
    }

    /// Accept a push offer addressed to this worker (assign/auto modes).
    pub async fn accept_offer(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        _request_no: &str,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin accept transaction", e))?;
        // Lock order: task row first, then worker, then offer (matches the
        // scheduler and grab paths, avoiding lock-order inversions).
        let locked = sqlx::query("SELECT status, assigned_worker_id FROM commerce_dispatch_task WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
            .bind(tenant_id)
            .bind(task_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("lock task for accept", e))?;
        let Some(locked) = locked else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        };
        let facts = self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared for accept"))?;
        if let Some(assigned) = &facts.assigned_worker_id {
            if self
                .worker_user_id_in_tx(&mut transaction, tenant_id, assigned)
                .await?
                .as_deref()
                == Some(user_id)
            {
                let _ = transaction.commit().await;
                return self
                    .find_task_for_viewer(tenant_id, task_id, user_id)
                    .await?
                    .ok_or_else(|| CommerceServiceError::storage("assigned task disappeared"));
            }
        }
        let _ = locked;
        let worker = load_worker_for_update(&mut transaction, tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::unauthorized("worker registration not found"))?;
        check_worker_eligible(&mut transaction, tenant_id, &facts, &worker).await?;
        let offer = sqlx::query(
            r#"
            SELECT id, round_no,
                   TO_CHAR(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS expires_at
            FROM commerce_dispatch_offer
            WHERE tenant_id = $1 AND task_id = $2 AND worker_id = $3 AND status = 'offered'
            FOR UPDATE
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&worker.id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock dispatch offer", e))?;
        let Some(offer) = offer else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "no active offer for this worker",
            ));
        };
        let offer_id = string_cell(&offer, "id");
        let offer_expires: Option<String> = offer
            .try_get::<Option<String>, _>("expires_at")
            .ok()
            .flatten();
        if let Some(expires_at) = offer_expires.as_deref() {
            if expires_at <= now.as_str() {
                let _ = transaction.rollback().await;
                return Err(CommerceServiceError::conflict("the offer has expired"));
            }
        }
        sqlx::query(
            "UPDATE commerce_dispatch_offer SET status = 'accepted', responded_at = CAST($4 AS TIMESTAMPTZ), updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status = 'offered'",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&offer_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("accept dispatch offer", e))?;

        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'assigned', assigned_worker_id = $3, assigned_worker_org_id = $4,
                assigned_offer_id = $5, accepted_at = CAST($6 AS TIMESTAMPTZ),
                offer_expires_at = NULL, version = version + 1, updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'offering' AND assigned_worker_id IS NULL
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&worker.id)
        .bind(&worker.organization_id)
        .bind(&offer_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("arbitrate dispatch accept", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "the dispatch task has already been accepted or is no longer open",
            ));
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.assigned",
            Some("offering"),
            "assigned",
            DispatchActorType::Worker,
            Some(user_id),
            None,
            serde_json::json!({ "workerId": worker.id, "offerId": offer_id, "channel": "push" }),
            &format!("{task_id}:assigned:{}", worker.id),
            &now,
        )
        .await?;
        if facts.profile == "professional" {
            activate_first_stage_tx(&mut transaction, tenant_id, task_id, &worker.id, &now).await?;
        }
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "assigned",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit accept", e))?;
        self.find_task_for_viewer(tenant_id, task_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after accept"))
    }

    /// Decline a push offer. Instant tasks fall back to the grab hall;
    /// professional tasks wait for the scheduler's next candidate round.
    pub async fn decline_offer(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        reason: Option<&str>,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin decline transaction", e))?;
        let facts = self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        let worker = load_worker_for_update(&mut transaction, tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::unauthorized("worker registration not found"))?;
        let declined = sqlx::query(
            r#"
            UPDATE commerce_dispatch_offer
            SET status = 'declined', responded_at = CAST($4 AS TIMESTAMPTZ), updated_at = CAST($4 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND task_id = $2 AND worker_id = $3 AND status = 'offered'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&worker.id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("decline dispatch offer", e))?
        .rows_affected();
        if declined == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict("no active offer to decline"));
        }
        sqlx::query(
            "UPDATE commerce_dispatch_worker SET decline_count = decline_count + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("count dispatch decline", e))?;
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.offer.declined",
            Some(&facts.status),
            &facts.status,
            DispatchActorType::Worker,
            Some(user_id),
            reason,
            serde_json::json!({ "workerId": worker.id }),
            &format!("{task_id}:declined:{}:{}", worker.id, facts.round_no),
            &now,
        )
        .await?;
        if facts.mode == "assign" && facts.status == "offering" && facts.profile == "instant" {
            let expires = timestamps_after_seconds(&now, i64::from(facts.offer_ttl_seconds));
            sqlx::query(
                "UPDATE commerce_dispatch_task SET mode = 'grab', offer_expires_at = CAST($3 AS TIMESTAMPTZ), version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'offering'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&expires)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("downgrade declined task to grab", e))?;
            insert_event_tx(
                &mut transaction,
                tenant_id,
                task_id,
                "dispatch.mode_changed",
                Some("offering"),
                "offering",
                DispatchActorType::Worker,
                Some(user_id),
                None,
                serde_json::json!({ "mode": "grab" }),
                &format!("{task_id}:mode:grab:decline"),
                &now,
            )
            .await?;
        }
        if facts.mode == "auto" && facts.status == "offering" {
            // Auto mode repicks the next scored candidate in the same round.
            let profile = if facts.profile == "professional" {
                DispatchProfile::Professional
            } else {
                DispatchProfile::Instant
            };
            let policy = load_policy_facts(
                &mut transaction,
                tenant_id,
                facts.requester_org_id.as_deref(),
                &facts.service_type,
                profile,
            )
            .await?;
            let snapshot = snapshot_policy(&facts);
            let restrict_org = if snapshot.restrict_to_merchant_org {
                snapshot.merchant_organization_id.clone()
            } else {
                None
            };
            let excluded: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT worker_id FROM commerce_dispatch_offer WHERE tenant_id = $1 AND task_id = $2",
            )
            .bind(tenant_id)
            .bind(task_id)
            .fetch_all(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("list offered workers on decline", e))?;
            let geo_row = sqlx::query(
                "SELECT CAST(pickup_lat AS TEXT) AS pickup_lat, CAST(pickup_lng AS TEXT) AS pickup_lng, service_region_code FROM commerce_dispatch_task WHERE tenant_id = $1 AND id = $2",
            )
            .bind(tenant_id)
            .bind(task_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("load task geo on decline repick", e))?;
            let center = geo_row.as_ref().and_then(|row| {
                let lat: f64 = optional_cell(row, "pickup_lat")?.trim().parse().ok()?;
                let lng: f64 = optional_cell(row, "pickup_lng")?.trim().parse().ok()?;
                Some((lat, lng))
            });
            let region = if profile == DispatchProfile::Professional {
                geo_row
                    .as_ref()
                    .and_then(|row| optional_cell(row, "service_region_code"))
            } else {
                None
            };
            let radius = if center.is_some() && snapshot.radius_meters > 0 {
                Some(f64::from(snapshot.radius_meters))
            } else {
                None
            };
            if let Some(candidate) = pick_scored_candidate(
                &mut transaction,
                tenant_id,
                &facts.service_type,
                profile,
                &facts.requester_user_id,
                restrict_org.as_deref(),
                snapshot.min_credit_score,
                &snapshot.required_credential_types,
                snapshot.max_concurrent_tasks,
                center,
                radius,
                region.as_deref(),
                &excluded,
                &now,
            )
            .await?
            {
                let offer_id = sdkwork_utils_rust::uuid();
                let expires_at =
                    timestamps_after_seconds(&now, i64::from(policy.assign_ttl_seconds));
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_offer (
                        id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                        channel, status, score, score_breakdown_json, expires_at,
                        created_at, updated_at)
                    VALUES ($1, $2, $3, $4, $5, $6, $7, 'push', 'offered', $8, $9,
                            CAST($10 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ))
                    ON CONFLICT (tenant_id, task_id, worker_id, round_no) DO NOTHING
                    "#,
                )
                .bind(&offer_id)
                .bind(tenant_id)
                .bind(task_id)
                .bind(format!("OF{}", &offer_id.replace('-', "")[..10.min(offer_id.len())]))
                .bind(facts.round_no)
                .bind(&candidate.worker.id)
                .bind(&candidate.worker.organization_id)
                .bind(candidate.score)
                .bind(serde_json::to_string(&candidate.breakdown).unwrap_or_else(|_| "{}".to_owned()))
                .bind(&expires_at)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert auto repick offer", e))?;
                insert_event_tx(
                    &mut transaction,
                    tenant_id,
                    task_id,
                    "dispatch.offer.pushed",
                    Some("offering"),
                    "offering",
                    DispatchActorType::System,
                    None,
                    None,
                    serde_json::json!({
                        "workerId": candidate.worker.id,
                        "offerId": offer_id,
                        "score": candidate.score,
                        "breakdown": candidate.breakdown,
                    }),
                    &format!("{task_id}:offer:{}:{}", facts.round_no, candidate.worker.id),
                    &now,
                )
                .await?;
                sqlx::query(
                    "UPDATE commerce_dispatch_task SET offer_expires_at = CAST($3 AS TIMESTAMPTZ), version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'offering'",
                )
                .bind(tenant_id)
                .bind(task_id)
                .bind(&expires_at)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("extend auto repick expiry", e))?;
            }
        }
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit decline", e))?;
        // The declining worker is no longer a participant, so load without
        // the participant filter and label the actor's own role explicitly.
        let mut view = self
            .find_task_any(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after decline"))?;
        view.role = "worker".to_owned();
        Ok(view)
    }

    async fn worker_user_id(
        &self,
        tenant_id: &str,
        worker_id: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let row = sqlx::query(
            "SELECT user_id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(worker_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("resolve worker user", e))?;
        Ok(row.and_then(|row| row.try_get::<String, _>("user_id").ok()))
    }

    async fn worker_user_id_in_tx(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        tenant_id: &str,
        worker_id: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let row = sqlx::query(
            "SELECT user_id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(worker_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(|e| map_sqlx_store_error("resolve worker user (tx)", e))?;
        Ok(row.and_then(|row| row.try_get::<String, _>("user_id").ok()))
    }

    async fn load_task_facts_in_tx(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<Option<TaskFacts>, CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT id, order_id, profile, service_type, mode, status,
                   requester_user_id, requester_org_id,
                   assigned_worker_id, assigned_offer_id,
                   CAST(amount_minor AS TEXT) AS amount_minor, currency,
                   CAST(worker_earning_minor AS TEXT) AS worker_earning_minor,
                   commission_rate_bp, policy_snapshot_json,
                   round_no, max_rounds, offer_ttl_seconds,
                   CAST(pickup_lat AS TEXT) AS pickup_lat,
                   CAST(pickup_lng AS TEXT) AS pickup_lng,
                   TO_CHAR(offer_expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS offer_expires_at,
                   TO_CHAR(scheduled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS scheduled_at,
                   version
            FROM commerce_dispatch_task
            WHERE tenant_id = $1 AND id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(|e| map_sqlx_store_error("load dispatch task facts (tx)", e))?;
        Ok(row.map(|row| TaskFacts {
            id: string_cell(&row, "id"),
            order_id: string_cell(&row, "order_id"),
            profile: string_cell(&row, "profile"),
            service_type: string_cell(&row, "service_type"),
            mode: string_cell(&row, "mode"),
            status: string_cell(&row, "status"),
            requester_user_id: string_cell(&row, "requester_user_id"),
            requester_org_id: optional_cell(&row, "requester_org_id"),
            assigned_worker_id: optional_cell(&row, "assigned_worker_id"),
            amount_minor: string_cell(&row, "amount_minor"),
            currency: string_cell(&row, "currency"),
            commission_rate_bp: row
                .try_get::<i32, _>("commission_rate_bp")
                .unwrap_or_default(),
            policy_snapshot_json: string_cell(&row, "policy_snapshot_json"),
            round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
            max_rounds: row.try_get::<i32, _>("max_rounds").unwrap_or(5),
            offer_ttl_seconds: row.try_get::<i32, _>("offer_ttl_seconds").unwrap_or(300),
            offer_expires_at: optional_cell(&row, "offer_expires_at"),
            version: row.try_get::<i64, _>("version").unwrap_or(1),
        }))
    }
}

impl PostgresDispatchRepository {
    /// Stage/material writes are only meaningful while the task is actively
    /// engaged; terminal or not-yet-accepted tasks reject them.
    fn ensure_task_writable(facts: &TaskFacts) -> Result<(), CommerceServiceError> {
        if matches!(facts.status.as_str(), "assigned" | "in_service") {
            Ok(())
        } else {
            Err(CommerceServiceError::conflict(
                "task is not in a writable state",
            ))
        }
    }

    async fn require_assigned_worker(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
    ) -> Result<(TaskFacts, String), CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        let Some(worker_id) = facts.assigned_worker_id.clone() else {
            return Err(CommerceServiceError::conflict(
                "task has no assigned worker",
            ));
        };
        if self.worker_user_id(tenant_id, &worker_id).await?.as_deref() != Some(user_id) {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        // Suspended workers keep read access but lose write actions.
        if let Some(worker) = self.load_worker_any(tenant_id, user_id).await? {
            if worker.status != "active" {
                return Err(CommerceServiceError::conflict(
                    "worker registration is not active",
                ));
            }
        }
        Ok((facts, worker_id))
    }

    /// Shared guarded transition for worker milestones
    /// (arrive / start / deliver / release).
    async fn apply_worker_transition(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        action: DispatchTaskAction,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let (facts, worker_id) = self
            .require_assigned_worker(tenant_id, task_id, user_id)
            .await?;
        let current = DispatchTaskStatus::parse(&facts.status)
            .ok_or_else(|| CommerceServiceError::storage("unknown dispatch task status"))?;
        let next = action.validate(current)?;
        if facts.profile == "professional"
            && matches!(
                action,
                DispatchTaskAction::Arrive | DispatchTaskAction::Deliver
            )
        {
            return Err(CommerceServiceError::conflict(
                "professional tasks advance by stage submission, not arrival/delivery check-in",
            ));
        }
        if action == DispatchTaskAction::Deliver
            && command.attachment_urls.is_empty()
            && command
                .delivery_note
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            && command
                .note
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        {
            return Err(CommerceServiceError::validation(
                "delivery requires a delivery note or attachmentUrls",
            ));
        }
        if let (Some(lat), Some(lng)) = (command.lat, command.lng) {
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lng) {
                return Err(CommerceServiceError::validation("coordinates out of range"));
            }
        }
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin worker transition", e))?;
        let (milestone_sql, clear_assignment): (&str, bool) = match action {
            DispatchTaskAction::Arrive => ("arrived_at = CAST($6 AS TIMESTAMPTZ),", false),
            DispatchTaskAction::Start => ("started_at = CAST($6 AS TIMESTAMPTZ),", false),
            DispatchTaskAction::Deliver => ("delivered_at = CAST($6 AS TIMESTAMPTZ),", false),
            DispatchTaskAction::Release => ("", true),
            _ => ("", false),
        };
        let attachments = if command.attachment_urls.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&command.attachment_urls).unwrap_or_else(|_| "[]".to_owned()),
            )
        };
        // The milestone fragment is one of four compile-time literals above.
        #[allow(clippy::unknown_clippy_lints)]
        let update_sql = format!(
            r#"
            UPDATE commerce_dispatch_task SET
                status = $3,
                {milestone_sql}
                delivery_note = COALESCE($4, delivery_note),
                delivery_attachment_urls = COALESCE($5, delivery_attachment_urls),
                cancel_reason = CASE WHEN $7 THEN $8 ELSE cancel_reason END,
                assigned_worker_id = CASE WHEN $7 THEN NULL ELSE assigned_worker_id END,
                assigned_worker_org_id = CASE WHEN $7 THEN NULL ELSE assigned_worker_org_id END,
                assigned_offer_id = CASE WHEN $7 THEN NULL ELSE assigned_offer_id END,
                version = version + 1, updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = $9 AND assigned_worker_id = $10
            "#
        );
        let updated = sqlx::query(sqlx::AssertSqlSafe(update_sql.as_str()))
            .bind(tenant_id)
            .bind(task_id)
            .bind(next.as_str())
            .bind(command.delivery_note.as_deref().or(command.note.as_deref()))
            .bind(attachments.as_deref())
            .bind(&now)
            .bind(clear_assignment)
            .bind(command.reason.as_deref())
            .bind(current.as_str())
            .bind(&worker_id)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("apply worker transition", e))?
            .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task status changed; refresh and retry",
            ));
        }
        if action == DispatchTaskAction::Release {
            sqlx::query(
                "UPDATE commerce_dispatch_offer SET status = 'revoked', updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND worker_id = $3 AND status = 'accepted'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&worker_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("revoke released offer", e))?;
            sqlx::query(
                "UPDATE commerce_dispatch_worker SET cancel_count = cancel_count + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
            )
            .bind(tenant_id)
            .bind(&worker_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("count worker release", e))?;
        }
        let (event_type, message) = match action {
            DispatchTaskAction::Arrive => ("dispatch.arrived", command.note.as_deref()),
            DispatchTaskAction::Start => ("dispatch.started", command.note.as_deref()),
            DispatchTaskAction::Deliver => ("dispatch.delivered", command.delivery_note.as_deref()),
            DispatchTaskAction::Release => ("dispatch.released", command.reason.as_deref()),
            _ => ("dispatch.updated", None),
        };
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            event_type,
            Some(current.as_str()),
            next.as_str(),
            DispatchActorType::Worker,
            Some(user_id),
            message,
            serde_json::json!({
                "lat": command.lat, "lng": command.lng,
                "attachmentCount": command.attachment_urls.len(),
            }),
            &format!(
                "{task_id}:{}:{}",
                action_event_key(action),
                current.as_str()
            ),
            &now,
        )
        .await?;
        if action == DispatchTaskAction::Start && facts.profile == "professional" {
            activate_first_stage_tx(&mut transaction, tenant_id, task_id, &worker_id, &now).await?;
        }
        let (order_status, fulfillment_status) = match action {
            DispatchTaskAction::Deliver => (Some("fulfilled"), Some("delivered")),
            DispatchTaskAction::Rework => (None, Some("processing")),
            _ => (None, None),
        };
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            next.as_str(),
            order_status,
            fulfillment_status,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit worker transition", e))?;
        // Release clears the assignment, so the actor is no longer a
        // participant; load unfiltered and label the actor's role.
        if action == DispatchTaskAction::Release {
            let mut view = self
                .find_task_any(tenant_id, task_id)
                .await?
                .ok_or_else(|| {
                    CommerceServiceError::storage("task disappeared after transition")
                })?;
            view.role = "worker".to_owned();
            return Ok(view);
        }
        self.find_task_for_viewer(tenant_id, task_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after transition"))
    }

    pub async fn arrive_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        self.apply_worker_transition(
            tenant_id,
            task_id,
            user_id,
            DispatchTaskAction::Arrive,
            command,
        )
        .await
    }

    pub async fn start_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        self.apply_worker_transition(
            tenant_id,
            task_id,
            user_id,
            DispatchTaskAction::Start,
            command,
        )
        .await
    }

    pub async fn deliver_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        self.apply_worker_transition(
            tenant_id,
            task_id,
            user_id,
            DispatchTaskAction::Deliver,
            command,
        )
        .await
    }

    pub async fn release_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        self.apply_worker_transition(
            tenant_id,
            task_id,
            user_id,
            DispatchTaskAction::Release,
            command,
        )
        .await
    }

    /// Requester acceptance. Instant: creates the earning. Professional:
    /// requires every stage terminal; tranches were created per stage.
    pub async fn complete_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        if facts.requester_user_id != user_id {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        let current = DispatchTaskStatus::parse(&facts.status)
            .ok_or_else(|| CommerceServiceError::storage("unknown dispatch task status"))?;
        DispatchTaskAction::Complete.validate(current)?;
        if let Some(rating) = command.rating {
            if !(1..=5).contains(&rating) {
                return Err(CommerceServiceError::validation(
                    "rating must be between 1 and 5",
                ));
            }
        }
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin complete transaction", e))?;
        if facts.profile == "professional" {
            let open_stages: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2 AND status NOT IN ('confirmed', 'skipped')",
            )
            .bind(tenant_id)
            .bind(task_id)
            .fetch_one(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("count open dispatch stages", e))?;
            if open_stages > 0 {
                let _ = transaction.rollback().await;
                return Err(CommerceServiceError::conflict(
                    "all professional stages must be confirmed before final acceptance",
                ));
            }
        }
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'completed', completed_at = CAST($3 AS TIMESTAMPTZ),
                version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'delivered'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("complete dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task status changed; refresh and retry",
            ));
        }
        // Earning: instant track settles from the task amounts; professional
        // tranches already exist per confirmed stage. Only backfill a single
        // full earning when none exists (e.g. zero-weight templates).
        let earning_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_earning WHERE tenant_id = $1 AND task_id = $2",
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_one(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("count dispatch earnings", e))?;
        if earning_count == 0 {
            if let Some(worker_id) = &facts.assigned_worker_id {
                let gross: i128 = facts.amount_minor.trim().parse().unwrap_or(0);
                let (fee, net) = split_dispatch_amount(gross, facts.commission_rate_bp);
                let available_at = timestamps_after_seconds(&now, 7 * 86_400);
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_earning (
                        id, tenant_id, task_id, order_id, worker_id, gross_amount_minor,
                        platform_fee_minor, net_amount_minor, currency, status,
                        available_at, dispute_deadline_at, created_at, updated_at)
                    VALUES ($1, $2, $3, $4, $5, CAST($6 AS NUMERIC), CAST($7 AS NUMERIC),
                            CAST($8 AS NUMERIC), $9, 'pending', CAST($10 AS TIMESTAMPTZ),
                            CAST($10 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ))
                    "#,
                )
                .bind(sdkwork_utils_rust::uuid())
                .bind(tenant_id)
                .bind(task_id)
                .bind(&facts.order_id)
                .bind(worker_id)
                .bind(gross.to_string())
                .bind(fee.to_string())
                .bind(net.to_string())
                .bind(&facts.currency)
                .bind(&available_at)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert dispatch earning", e))?;
            }
        }
        if let Some(worker_id) = &facts.assigned_worker_id {
            let rating_sql = if let Some(rating) = command.rating {
                format!(
                    "rating = ROUND(((rating * completed_count) + {rating}) / (completed_count + 1), 2),"
                )
            } else {
                String::new()
            };
            let stats_sql = format!(
                "UPDATE commerce_dispatch_worker SET {rating_sql} completed_count = completed_count + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2"
            );
            sqlx::query(sqlx::AssertSqlSafe(stats_sql.as_str()))
                .bind(tenant_id)
                .bind(worker_id)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("update worker completion stats", e))?;
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.completed",
            Some("delivered"),
            "completed",
            DispatchActorType::Requester,
            Some(user_id),
            command.note.as_deref(),
            serde_json::json!({ "rating": command.rating }),
            &format!("{task_id}:completed"),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "completed",
            Some("completed"),
            Some("fulfilled"),
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit complete", e))?;
        self.find_task_for_viewer(tenant_id, task_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after complete"))
    }

    /// Requester rework of an instant delivery (professional rework happens
    /// per stage via stages.reject).
    pub async fn rework_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        if facts.requester_user_id != user_id {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        if facts.profile == "professional" {
            return Err(CommerceServiceError::conflict(
                "professional rework is requested per stage",
            ));
        }
        let current = DispatchTaskStatus::parse(&facts.status)
            .ok_or_else(|| CommerceServiceError::storage("unknown dispatch task status"))?;
        let next = DispatchTaskAction::Rework.validate(current)?;
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin rework transaction", e))?;
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = $3, version = version + 1, updated_at = CAST($4 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'delivered'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(next.as_str())
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("rework dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task status changed; refresh and retry",
            ));
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.rework_requested",
            Some("delivered"),
            "in_service",
            DispatchActorType::Requester,
            Some(user_id),
            command.reason.as_deref().or(command.note.as_deref()),
            serde_json::json!({}),
            &format!("{task_id}:rework:{}", facts.version),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "in_service",
            None,
            Some("processing"),
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit rework", e))?;
        self.find_task_for_viewer(tenant_id, task_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after rework"))
    }

    /// Create the refund request backing a task cancellation through the
    /// existing account-value refund path (single money-safety redact).
    async fn create_cancel_refund(
        &self,
        tenant_id: &str,
        facts: &TaskFacts,
        refundable_minor: i128,
        reason_detail: Option<&str>,
    ) -> Result<(), CommerceServiceError> {
        if refundable_minor <= 0 {
            return Ok(());
        }
        let amount_major = dispatch_minor_to_major(&refundable_minor.to_string());
        let amount = CommerceMoney::new(&amount_major)
            .map_err(|_| CommerceServiceError::validation("refund amount is invalid"))?;
        let mut command = CreateOrderRefundRequestCommand::new(
            tenant_id,
            facts.requester_org_id.as_deref(),
            &facts.requester_user_id,
            &sdkwork_utils_rust::uuid(),
            &facts.order_id,
            AccountValueAssetCode::Cash,
            amount,
            &facts.currency,
            &dispatch_cancel_refund_idempotency_key(&facts.id),
        )?;
        command.reason_code = Some("dispatch_cancelled".to_owned());
        command.reason_detail = reason_detail.map(ToOwned::to_owned);
        PostgresCommerceRechargeStore::new(self.pool.clone())
            .create_order_refund_request(command)
            .await?;
        Ok(())
    }

    /// Requester cancellation (pre-acceptance only, full refund).
    pub async fn cancel_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
        command: &DispatchTaskActionCommand,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        if facts.requester_user_id != user_id {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        let current = DispatchTaskStatus::parse(&facts.status)
            .ok_or_else(|| CommerceServiceError::storage("unknown dispatch task status"))?;
        DispatchTaskAction::Cancel.validate(current)?;
        let gross: i128 = facts.amount_minor.trim().parse().unwrap_or(0);
        self.create_cancel_refund(
            tenant_id,
            &facts,
            gross,
            command.reason.as_deref().or(command.note.as_deref()),
        )
        .await?;
        self.finalize_task_cancellation(
            tenant_id,
            &facts,
            DispatchActorType::Requester,
            user_id,
            command.reason.as_deref(),
        )
        .await
    }

    /// Operator cancellation (also after acceptance, before in-service
    /// completion; refund follows the stage-weight rule).
    pub async fn cancel_task_as_operator(
        &self,
        tenant_id: &str,
        task_id: &str,
        operator_id: &str,
        reason: Option<&str>,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        let current = DispatchTaskStatus::parse(&facts.status)
            .ok_or_else(|| CommerceServiceError::storage("unknown dispatch task status"))?;
        // Operators may cancel any pre-delivery state (including in_service
        // for professional partial refunds); delivered tasks go through
        // acceptance/after-sales instead.
        if matches!(
            current,
            DispatchTaskStatus::Delivered
                | DispatchTaskStatus::Completed
                | DispatchTaskStatus::Settled
                | DispatchTaskStatus::Cancelled
        ) {
            return Err(CommerceServiceError::conflict(
                "task in this status cannot be cancelled by an operator",
            ));
        }
        let gross: i128 = facts.amount_minor.trim().parse().unwrap_or(0);
        let snapshot = snapshot_policy(&facts);
        let refundable = if facts.profile == "professional" {
            let unconfirmed_bp: i64 = sqlx::query_scalar(
                "SELECT COALESCE(SUM(earning_weight_bp), 0) FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2 AND status NOT IN ('confirmed', 'skipped')",
            )
            .bind(tenant_id)
            .bind(task_id)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("sum unconfirmed stage weights", e))?;
            professional_refundable_minor(gross, unconfirmed_bp as i32)
                - snapshot.cancellation_fee_minor
        } else if current.is_active() {
            gross - snapshot.cancellation_fee_minor
        } else {
            gross
        };
        self.create_cancel_refund(tenant_id, &facts, refundable.max(0), reason)
            .await?;
        self.finalize_task_cancellation(
            tenant_id,
            &facts,
            DispatchActorType::Operator,
            operator_id,
            reason,
        )
        .await
    }

    async fn finalize_task_cancellation(
        &self,
        tenant_id: &str,
        facts: &TaskFacts,
        actor_type: DispatchActorType,
        actor_id: &str,
        reason: Option<&str>,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin cancel transaction", e))?;
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'cancelled', cancelled_at = CAST($3 AS TIMESTAMPTZ),
                cancel_reason = $4, cancel_actor = $5,
                version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = $6
            "#,
        )
        .bind(tenant_id)
        .bind(&facts.id)
        .bind(&now)
        .bind(reason)
        .bind(actor_type.as_str())
        .bind(&facts.status)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("cancel dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            // Refund request already exists under the deterministic
            // idempotency key; a retry of the whole action converges here.
            return Err(CommerceServiceError::conflict(
                "task status changed; refresh and retry",
            ));
        }
        // Reverse pending tranches of unconfirmed stages (professional).
        sqlx::query(
            r#"
            UPDATE commerce_dispatch_earning e SET status = 'reversed', updated_at = CAST($3 AS TIMESTAMPTZ)
            WHERE e.tenant_id = $1 AND e.task_id = $2 AND e.status IN ('pending', 'available')
              AND e.stage_id IN (
                  SELECT s.id FROM commerce_dispatch_task_stage s
                  WHERE s.tenant_id = $1 AND s.task_id = $2 AND s.status NOT IN ('confirmed', 'skipped'))
            "#,
        )
        .bind(tenant_id)
        .bind(&facts.id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("reverse unconfirmed tranches", e))?;
        insert_event_tx(
            &mut transaction,
            tenant_id,
            &facts.id,
            "dispatch.cancelled",
            Some(&facts.status),
            "cancelled",
            actor_type,
            Some(actor_id),
            reason,
            serde_json::json!({ "orderId": facts.order_id }),
            &format!("{}:cancelled:{}", facts.id, facts.status),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "cancelled",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit cancel", e))?;
        self.find_task_any(tenant_id, &facts.id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after cancel"))
    }

    /// Backend manual (re)assignment: push-offer to a chosen worker. Also the
    /// recovery path for expired-template or candidate-less professional tasks.
    pub async fn assign_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        worker_user_id: &str,
        operator_id: &str,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin assign transaction", e))?;
        let facts = self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        let current = DispatchTaskStatus::parse(&facts.status)
            .ok_or_else(|| CommerceServiceError::storage("unknown dispatch task status"))?;
        if matches!(
            current,
            DispatchTaskStatus::Completed
                | DispatchTaskStatus::Settled
                | DispatchTaskStatus::Cancelled
                | DispatchTaskStatus::InService
                | DispatchTaskStatus::Delivered
        ) {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task in this status cannot be (re)assigned",
            ));
        }
        let worker = load_worker_for_update(&mut transaction, tenant_id, worker_user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("worker not found"))?;
        let task_organization = facts
            .requester_org_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("0");
        if worker.organization_id != task_organization {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("worker not found"));
        }
        if worker.user_id == facts.requester_user_id {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::validation(
                "a requester cannot be assigned their own dispatch task",
            ));
        }
        // Release any current assignee first (reassign).
        let previous_worker = facts.assigned_worker_id.clone();
        if previous_worker.is_some() {
            sqlx::query(
                "UPDATE commerce_dispatch_offer SET status = 'revoked', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND status = 'accepted'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("revoke previous accepted offer", e))?;
        }
        sqlx::query(
            "UPDATE commerce_dispatch_offer SET status = 'revoked', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND status = 'offered'",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("revoke outstanding offers", e))?;

        let policy = load_policy_facts(
            &mut transaction,
            tenant_id,
            facts.requester_org_id.as_deref(),
            &facts.service_type,
            if facts.profile == "professional" {
                DispatchProfile::Professional
            } else {
                DispatchProfile::Instant
            },
        )
        .await?;
        let offer_id = sdkwork_utils_rust::uuid();
        let expires_at = timestamps_after_seconds(&now, i64::from(policy.assign_ttl_seconds));
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_offer (
                id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                channel, status, expires_at, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, 'push', 'offered', CAST($8 AS TIMESTAMPTZ),
                    CAST($9 AS TIMESTAMPTZ), CAST($9 AS TIMESTAMPTZ))
            "#,
        )
        .bind(&offer_id)
        .bind(tenant_id)
        .bind(task_id)
        .bind(format!(
            "OF{}",
            &offer_id.replace('-', "")[..10.min(offer_id.len())]
        ))
        .bind(facts.round_no)
        .bind(&worker.id)
        .bind(&worker.organization_id)
        .bind(&expires_at)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert operator offer", e))?;
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'offering', mode = 'assign', assigned_worker_id = NULL,
                assigned_worker_org_id = NULL, assigned_offer_id = NULL,
                offer_expires_at = CAST($3 AS TIMESTAMPTZ),
                version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = $4
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&now)
        .bind(&facts.status)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("assign dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task status changed; refresh and retry",
            ));
        }
        if facts.profile == "professional" {
            sqlx::query(
                "UPDATE commerce_dispatch_task_stage SET worker_id = NULL, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND status NOT IN ('confirmed', 'skipped')",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("reset stage worker on reassign", e))?;
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.offer.pushed",
            Some(&facts.status),
            "offering",
            DispatchActorType::Operator,
            Some(operator_id),
            None,
            serde_json::json!({ "workerId": worker.id, "previousWorkerId": previous_worker }),
            &format!("{task_id}:operator-assign:{}:{}", worker.id, facts.version),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "offering",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit assign", e))?;
        self.find_task_any(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after assign"))
    }

    /// Backend recovery: create a task for a paid order missing one.
    pub async fn create_task_for_order_backend(
        &self,
        tenant_id: &str,
        order_id: &str,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        if let Some(existing) = self.find_task_id_by_order(tenant_id, order_id).await? {
            return self
                .find_task_any(tenant_id, &existing)
                .await?
                .ok_or_else(|| CommerceServiceError::storage("task disappeared"));
        }
        let row = sqlx::query(
            "SELECT owner_user_id, organization_id, subject FROM commerce_order WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load order for backend dispatch create", e))?
        .ok_or_else(|| CommerceServiceError::not_found("order not found"))?;
        let subject = string_cell(&row, "subject");
        let profile = match subject.to_ascii_lowercase().as_str() {
            "local_service" => DispatchProfile::Instant,
            "professional_service" => DispatchProfile::Professional,
            _ => {
                return Err(CommerceServiceError::validation(
                    "orders of this subject do not create dispatch tasks",
                ))
            }
        };
        let outcome = self
            .create_task_for_paid_order(&DispatchCreateContext {
                tenant_id: tenant_id.to_owned(),
                organization_id: optional_cell(&row, "organization_id"),
                order_id: order_id.to_owned(),
                owner_user_id: string_cell(&row, "owner_user_id"),
                paid_at: now_ts(),
                request_no: format!("backend-dispatch-create:{order_id}"),
                idempotency_key: dispatch_create_idempotency_key(order_id),
                profile,
            })
            .await?;
        self.find_task_any(tenant_id, &outcome.task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after backend create"))
    }

    /// Demand-claim handoff (Q13): create the `demand_claim` order from an
    /// awarded claim and link both sides. Idempotent by claim: a linked
    /// claim returns the existing order (`reused=true`). The created order
    /// flows through the normal payment path; payment success then records
    /// the mirrored dispatch task via the composed registry handler.
    pub async fn create_order_from_awarded_claim(
        &self,
        tenant_id: &str,
        claim_id: &str,
        request_no: &str,
    ) -> Result<sdkwork_order_service::DispatchClaimHandoffView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin claim handoff", e))?;
        let claim = sqlx::query(
            r#"
            SELECT id, organization_id, demand_id, demand_title, demand_type,
                   publisher_user_id, bidder_company_id,
                   CAST(quote_amount_minor AS TEXT) AS quote_amount_minor, quote_currency,
                   status, order_id, order_no
            FROM commerce_demand_claim
            WHERE tenant_id = $1 AND id = $2
            FOR UPDATE
            "#,
        )
        .bind(tenant_id)
        .bind(claim_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock demand claim for handoff", e))?;
        let Some(claim) = claim else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("demand claim not found"));
        };
        if let Some(existing_order_id) = optional_cell(&claim, "order_id") {
            let order_no = optional_cell(&claim, "order_no").unwrap_or_default();
            let status_row = sqlx::query_scalar::<_, String>(
                "SELECT status FROM commerce_order WHERE tenant_id = $1 AND id = $2",
            )
            .bind(tenant_id)
            .bind(&existing_order_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("load handed-off order", e))?;
            let _ = transaction.commit().await;
            return Ok(sdkwork_order_service::DispatchClaimHandoffView {
                order_id: existing_order_id,
                order_no,
                claim_id: claim_id.to_owned(),
                status: status_row.unwrap_or_else(|| "pending_payment".to_owned()),
                reused: true,
            });
        }
        let claim_status = string_cell(&claim, "status");
        if !matches!(
            claim_status.as_str(),
            "accepted" | "in_delivery" | "delivered" | "completed"
        ) {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "only an awarded demand claim can be handed off to an order",
            ));
        }
        let organization_id =
            optional_cell(&claim, "organization_id").unwrap_or_else(|| "0".to_owned());
        let publisher_user_id = string_cell(&claim, "publisher_user_id");
        let demand_type = string_cell(&claim, "demand_type");
        let demand_title = string_cell(&claim, "demand_title");
        let quote_minor = string_cell(&claim, "quote_amount_minor");
        let currency = {
            let value = string_cell(&claim, "quote_currency");
            if value.trim().is_empty() {
                "CNY".to_owned()
            } else {
                value
            }
        };
        let order_id = sdkwork_utils_rust::uuid();
        let order_no = format!(
            "NO{}",
            order_id
                .replace('-', "")
                .chars()
                .filter(|ch| ch.is_ascii_digit())
                .take(18)
                .collect::<String>()
        );
        let idempotency_key = format!("claim-handoff:{claim_id}");
        sqlx::query(
            r#"
            INSERT INTO commerce_order (
                id, tenant_id, organization_id, owner_user_id, order_no, status, subject,
                currency_code, merchant_organization_id, payment_status, fulfillment_status,
                request_no, idempotency_key, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, 'pending_payment', 'demand_claim', $6, $7,
                    NULL, 'unfulfilled', $8, $9, CAST($10 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ))
            "#,
        )
        .bind(&order_id)
        .bind(tenant_id)
        .bind(&organization_id)
        .bind(&publisher_user_id)
        .bind(&order_no)
        .bind(&currency)
        .bind(optional_cell(&claim, "bidder_company_id").as_deref())
        .bind(request_no)
        .bind(&idempotency_key)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert claim handoff order", e))?;
        let item_id = sdkwork_utils_rust::uuid();
        let snapshot = serde_json::json!({
            "fulfillment_type": "demand_claim",
            "serviceType": demand_type,
            "claimId": claim_id,
            "demandId": string_cell(&claim, "demand_id"),
        });
        sqlx::query(
            r#"
            INSERT INTO commerce_order_item (
                id, tenant_id, order_id, sku_snapshot_json, title, quantity,
                total_amount, created_at, organization_id)
            VALUES ($1, $2, $3, $4, $5, 1, CAST($6 AS NUMERIC), CAST($7 AS TIMESTAMPTZ), $8)
            "#,
        )
        .bind(&item_id)
        .bind(tenant_id)
        .bind(&order_id)
        .bind(serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_owned()))
        .bind(&demand_title)
        .bind(&quote_minor)
        .bind(&now)
        .bind(&organization_id)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert claim handoff order item", e))?;
        sqlx::query(
            r#"
            INSERT INTO commerce_order_amount_breakdown (
                id, tenant_id, organization_id, order_id, order_item_id, allocation_type,
                original_amount, discount_amount, payable_amount, currency_code, created_at)
            VALUES ($1, $2, $3, $4, $5, 'order_total', CAST($6 AS NUMERIC), CAST(0 AS NUMERIC),
                    CAST($6 AS NUMERIC), $7, CAST($8 AS TIMESTAMPTZ))
            "#,
        )
        .bind(sdkwork_utils_rust::uuid())
        .bind(tenant_id)
        .bind(&organization_id)
        .bind(&order_id)
        .bind(&item_id)
        .bind(&quote_minor)
        .bind(&currency)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert claim handoff breakdown", e))?;
        sqlx::query(
            "UPDATE commerce_demand_claim SET order_id = $3, order_no = $4, updated_at = CAST($5 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(claim_id)
        .bind(&order_id)
        .bind(&order_no)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("link claim to handed-off order", e))?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit claim handoff", e))?;
        Ok(sdkwork_order_service::DispatchClaimHandoffView {
            order_id,
            order_no,
            claim_id: claim_id.to_owned(),
            status: "pending_payment".to_owned(),
            reused: false,
        })
    }

    /// Reopen an expired task for another dispatch round.
    pub async fn reopen_task(
        &self,
        tenant_id: &str,
        task_id: &str,
        operator_id: &str,
    ) -> Result<DispatchTaskView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin reopen transaction", e))?;
        let facts = self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        if facts.status != "expired" {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "only expired tasks can be reopened",
            ));
        }
        let policy = load_policy_facts(
            &mut transaction,
            tenant_id,
            facts.requester_org_id.as_deref(),
            &facts.service_type,
            if facts.profile == "professional" {
                DispatchProfile::Professional
            } else {
                DispatchProfile::Instant
            },
        )
        .await?;
        let expires_at = timestamps_after_seconds(&now, i64::from(policy.offer_ttl_seconds));
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'offering', round_no = 1, offer_expires_at = CAST($3 AS TIMESTAMPTZ),
                version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'expired'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&expires_at)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("reopen dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task status changed; refresh and retry",
            ));
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.reopened",
            Some("expired"),
            "offering",
            DispatchActorType::Operator,
            Some(operator_id),
            None,
            serde_json::json!({}),
            &format!("{task_id}:reopened:{}", facts.version),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "offering",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit reopen", e))?;
        self.find_task_any(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("task disappeared after reopen"))
    }

    /// Grab-hall listing for an active worker: instant tasks within the
    /// policy radius ring, professional tasks only when the task mode is grab.
    pub async fn list_hall(
        &self,
        tenant_id: &str,
        user_id: &str,
        service_type_filter: Option<&str>,
        profile_filter: Option<&str>,
        lat: Option<f64>,
        lng: Option<f64>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchHallItemView>, i64), CommerceServiceError> {
        let worker = self.load_worker_any(tenant_id, user_id).await?;
        let Some(worker) = worker else {
            return Ok((Vec::new(), 0));
        };
        if worker.status != "active" {
            return Ok((Vec::new(), 0));
        }
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let has_geo = lat.is_some() && lng.is_some();
        let (delta_lat, delta_lng) = match (lat, lng) {
            (Some(lat), Some(_lng)) => {
                let radius_m = 10_000.0_f64;
                let dlat = radius_m / 111_320.0;
                let dlng = radius_m / (111_320.0 * lat.to_radians().cos().max(0.2));
                (dlat, dlng)
            }
            _ => (0.0, 0.0),
        };
        let distance_expr = if has_geo {
            "6371000 * acos(LEAST(1.0, GREATEST(-1.0, cos(radians($7)) * cos(radians(t.pickup_lat)) * cos(radians(t.pickup_lng) - radians($8)) + sin(radians($7)) * sin(radians(t.pickup_lat)))))"
        } else {
            "NULL::double precision"
        };
        let geo_filter = if has_geo {
            "AND t.pickup_lat IS NOT NULL AND t.pickup_lng IS NOT NULL \
             AND t.pickup_lat BETWEEN $7 - $9 AND $7 + $9 \
             AND t.pickup_lng BETWEEN $8 - $10 AND $8 + $10"
        } else {
            ""
        };
        let list_sql = format!(
            r#"
            SELECT t.id, t.dispatch_no, t.profile, t.service_type, t.mode,
                   t.pickup_address, t.service_region_code,
                   CAST(t.amount_minor AS TEXT) AS amount_minor,
                   CAST(t.worker_earning_minor AS TEXT) AS worker_earning_minor,
                   t.currency, t.round_no,
                   TO_CHAR(t.offer_expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS offer_expires_at,
                   TO_CHAR(t.scheduled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS scheduled_at,
                   TO_CHAR(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   t.pickup_lat, t.pickup_lng,
                   {distance_expr} AS distance_m
            FROM commerce_dispatch_task t
            WHERE t.tenant_id = $1 AND t.status = 'offering' AND t.mode = 'grab'
              AND t.requester_user_id <> $2
              AND t.service_type = ANY($3::text[])
              AND ($4::text IS NULL OR t.service_type = $4)
              AND ($5::text IS NULL OR t.profile = $5)
              {geo_filter}
            ORDER BY {order_expr} t.created_at DESC, t.id DESC
            LIMIT $6 OFFSET {offset_param}
            "#,
            order_expr = if has_geo {
                "distance_m ASC NULLS LAST,"
            } else {
                ""
            },
            offset_param = if has_geo { "$11" } else { "$7" },
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(user_id)
            .bind(&worker.service_types)
            .bind(service_type_filter)
            .bind(profile_filter)
            .bind(page_size);
        if has_geo {
            query = query
                .bind(lat.unwrap_or_default())
                .bind(lng.unwrap_or_default())
                .bind(delta_lat)
                .bind(delta_lng)
                .bind(offset);
        } else {
            query = query.bind(offset);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch hall", e))?;
        let count_sql = format!(
            r#"
            SELECT COUNT(*) AS total_items
            FROM commerce_dispatch_task t
            WHERE t.tenant_id = $1 AND t.status = 'offering' AND t.mode = 'grab'
              AND t.requester_user_id <> $2
              AND t.service_type = ANY($3::text[])
              AND ($4::text IS NULL OR t.service_type = $4)
              AND ($5::text IS NULL OR t.profile = $5)
            {geo_filter_count}
            "#,
            geo_filter_count = if has_geo {
                "AND t.pickup_lat IS NOT NULL AND t.pickup_lat BETWEEN $6 - $8 AND $6 + $8 AND t.pickup_lng BETWEEN $7 - $9 AND $7 + $9"
            } else {
                ""
            },
        );
        let mut count_query = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(user_id)
            .bind(&worker.service_types)
            .bind(service_type_filter)
            .bind(profile_filter);
        if has_geo {
            count_query = count_query
                .bind(lat.unwrap_or_default())
                .bind(lng.unwrap_or_default())
                .bind(delta_lat)
                .bind(delta_lng);
        }
        let total = count_query
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count dispatch hall", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        let mut items = Vec::with_capacity(rows.len());
        for row in &rows {
            let distance_m = row.try_get::<Option<f64>, _>("distance_m").ok().flatten();
            let pickup_address = optional_cell(row, "pickup_address");
            let area = pickup_address
                .as_deref()
                .and_then(rough_area_label)
                .or_else(|| optional_cell(row, "service_region_code"));
            items.push(DispatchHallItemView {
                id: string_cell(row, "id"),
                dispatch_no: string_cell(row, "dispatch_no"),
                profile: string_cell(row, "profile"),
                service_type: string_cell(row, "service_type"),
                mode: string_cell(row, "mode"),
                pickup_area: area,
                distance_meters: distance_m.map(|value| value.round() as i64),
                amount: dispatch_minor_to_major(&string_cell(row, "amount_minor")),
                worker_earning: dispatch_minor_to_major(&string_cell(row, "worker_earning_minor")),
                currency: string_cell(row, "currency"),
                round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
                offer_expires_at: optional_cell(row, "offer_expires_at"),
                scheduled_at: optional_cell(row, "scheduled_at"),
                created_at: string_cell(row, "created_at"),
            });
        }
        Ok((items, total))
    }

    pub async fn hall_statistics(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<DispatchHallStatisticsView, CommerceServiceError> {
        let worker = self.load_worker_any(tenant_id, user_id).await?;
        let Some(worker) = worker else {
            return Ok(DispatchHallStatisticsView::default());
        };
        if worker.status != "active" {
            return Ok(DispatchHallStatisticsView::default());
        }
        let now = now_ts();
        let row = sqlx::query(
            r#"
            SELECT COUNT(*) AS available,
                   COUNT(*) FILTER (WHERE offer_expires_at IS NOT NULL AND offer_expires_at <= CAST($3 AS TIMESTAMPTZ) + INTERVAL '60 seconds') AS urgent
            FROM commerce_dispatch_task
            WHERE tenant_id = $1 AND status = 'offering' AND mode = 'grab'
              AND requester_user_id <> $2
              AND service_type = ANY($4::text[])
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(&now)
        .bind(&worker.service_types)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("dispatch hall statistics", e))?;
        Ok(DispatchHallStatisticsView {
            available: row.try_get::<i64, _>("available").unwrap_or_default(),
            urgent: row.try_get::<i64, _>("urgent").unwrap_or_default(),
        })
    }

    async fn load_worker_any(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<Option<WorkerRowFull>, CommerceServiceError> {
        let row = sqlx::query(
            "SELECT id, user_id, organization_id, status, service_types, credit_score, capacity FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(tenant_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load dispatch worker", e))?;
        Ok(row.map(|row| WorkerRowFull {
            id: string_cell(&row, "id"),
            user_id: string_cell(&row, "user_id"),
            organization_id: string_cell(&row, "organization_id"),
            status: string_cell(&row, "status"),
            service_types: row
                .try_get::<Vec<String>, _>("service_types")
                .unwrap_or_default(),
            credit_score: row.try_get::<i32, _>("credit_score").unwrap_or(100),
            capacity: row.try_get::<i32, _>("capacity").unwrap_or(1),
        }))
    }
}

fn action_event_key(action: DispatchTaskAction) -> &'static str {
    match action {
        DispatchTaskAction::Arrive => "arrived",
        DispatchTaskAction::Start => "started",
        DispatchTaskAction::Deliver => "delivered",
        DispatchTaskAction::Release => "released",
        _ => "updated",
    }
}

impl PostgresDispatchRepository {
    /// Worker self-registration (idempotent by tenant+user).
    pub async fn apply_worker(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
        command: &DispatchWorkerApplyCommand,
    ) -> Result<DispatchWorkerView, CommerceServiceError> {
        let organization_scope = normalized_dispatch_organization(organization_id);
        let now = now_ts();
        let worker_id = sdkwork_utils_rust::uuid();
        let worker_no = format!(
            "W{}",
            &worker_id.replace('-', "")[..10.min(worker_id.len())]
        );
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_worker (
                id, tenant_id, user_id, organization_id, worker_no, status,
                service_types, service_area_codes, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, 'pending', $6, $7, CAST($8 AS TIMESTAMPTZ), CAST($8 AS TIMESTAMPTZ))
            ON CONFLICT (tenant_id, user_id) DO NOTHING
            "#,
        )
        .bind(&worker_id)
        .bind(tenant_id)
        .bind(user_id)
        .bind(organization_scope)
        .bind(&worker_no)
        .bind(&command.service_types)
        .bind(&command.service_area_codes)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("apply dispatch worker", e))?;
        if let Some(worker) = self
            .find_worker_view_scoped(tenant_id, organization_id, user_id)
            .await?
        {
            return Ok(worker);
        }
        if self.find_worker_view(tenant_id, user_id).await?.is_some() {
            return Err(CommerceServiceError::conflict(
                "worker registration belongs to another organization",
            ));
        }
        Err(CommerceServiceError::storage(
            "worker disappeared after apply",
        ))
    }

    pub async fn find_worker_view(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<Option<DispatchWorkerView>, CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT id, user_id, organization_id, worker_no, status, service_types,
                   service_area_codes, CAST(rating AS TEXT) AS rating, completed_count,
                   cancel_count, decline_count, credit_score, capacity, online_status,
                   CAST(last_lat AS TEXT) AS last_lat, CAST(last_lng AS TEXT) AS last_lng,
                   TO_CHAR(last_heartbeat_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS last_heartbeat_at,
                   TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS verified_at,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_worker
            WHERE tenant_id = $1 AND user_id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find dispatch worker", e))?;
        Ok(row.map(|row| map_worker_view(&row)))
    }

    pub async fn update_worker_me(
        &self,
        tenant_id: &str,
        user_id: &str,
        command: &DispatchWorkerUpdateCommand,
    ) -> Result<DispatchWorkerView, CommerceServiceError> {
        if let Some(capacity) = command.capacity {
            if capacity < 1 {
                return Err(CommerceServiceError::validation("capacity must be >= 1"));
            }
        }
        let now = now_ts();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_worker SET
                service_types = COALESCE($3, service_types),
                service_area_codes = COALESCE($4, service_area_codes),
                capacity = COALESCE($5, capacity),
                updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND user_id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(command.service_types.as_deref())
        .bind(command.service_area_codes.as_deref())
        .bind(command.capacity)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("update dispatch worker", e))?
        .rows_affected();
        if updated == 0 {
            return Err(CommerceServiceError::not_found(
                "worker registration not found",
            ));
        }
        self.find_worker_view(tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("worker disappeared after update"))
    }

    pub async fn set_worker_online(
        &self,
        tenant_id: &str,
        user_id: &str,
        online: bool,
    ) -> Result<DispatchWorkerView, CommerceServiceError> {
        let worker = self
            .load_worker_any(tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("worker registration not found"))?;
        if online && worker.status != "active" {
            return Err(CommerceServiceError::conflict(
                "only active workers can go online",
            ));
        }
        let now = now_ts();
        sqlx::query(
            "UPDATE commerce_dispatch_worker SET online_status = $3, last_heartbeat_at = CAST($4 AS TIMESTAMPTZ), updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .bind(if online { "online" } else { "offline" })
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("set worker online status", e))?;
        self.find_worker_view(tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("worker disappeared after online toggle"))
    }

    pub async fn update_worker_location(
        &self,
        tenant_id: &str,
        user_id: &str,
        command: &DispatchWorkerLocationCommand,
    ) -> Result<DispatchWorkerView, CommerceServiceError> {
        if !(-90.0..=90.0).contains(&command.lat) || !(-180.0..=180.0).contains(&command.lng) {
            return Err(CommerceServiceError::validation("coordinates out of range"));
        }
        let now = now_ts();
        let geohash = geohash_encode(command.lat, command.lng, 7);
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_worker SET
                last_lat = CAST($3 AS NUMERIC), last_lng = CAST($4 AS NUMERIC),
                last_geohash = $5, last_heartbeat_at = CAST($6 AS TIMESTAMPTZ),
                updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND user_id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(command.lat.to_string())
        .bind(command.lng.to_string())
        .bind(&geohash)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("update worker location", e))?
        .rows_affected();
        if updated == 0 {
            return Err(CommerceServiceError::not_found(
                "worker registration not found",
            ));
        }
        self.find_worker_view(tenant_id, user_id)
            .await?
            .ok_or_else(|| {
                CommerceServiceError::storage("worker disappeared after location update")
            })
    }

    /// Backend worker list (operator surface).
    pub async fn list_workers_backend(
        &self,
        tenant_id: &str,
        status_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchWorkerView>, i64), CommerceServiceError> {
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(
            r#"
            SELECT id, user_id, organization_id, worker_no, status, service_types,
                   service_area_codes, CAST(rating AS TEXT) AS rating, completed_count,
                   cancel_count, decline_count, credit_score, capacity, online_status,
                   CAST(last_lat AS TEXT) AS last_lat, CAST(last_lng AS TEXT) AS last_lng,
                   TO_CHAR(last_heartbeat_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS last_heartbeat_at,
                   TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS verified_at,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_worker
            WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2)
            ORDER BY created_at DESC, id DESC
            LIMIT $3 OFFSET $4
            "#,
        )
        .bind(tenant_id)
        .bind(status_filter)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list dispatch workers (backend)", e))?;
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_worker WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2)",
        )
        .bind(tenant_id)
        .bind(status_filter)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count dispatch workers", e))?;
        Ok((rows.iter().map(map_worker_view).collect(), total))
    }

    pub async fn review_worker(
        &self,
        tenant_id: &str,
        worker_id: &str,
        approve: bool,
    ) -> Result<Option<DispatchWorkerView>, CommerceServiceError> {
        let now = now_ts();
        let updated = if approve {
            sqlx::query(
                "UPDATE commerce_dispatch_worker SET status = 'active', verified_at = CAST($3 AS TIMESTAMPTZ), updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'pending'",
            )
            .bind(tenant_id)
            .bind(worker_id)
            .bind(&now)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("approve dispatch worker", e))?
            .rows_affected()
        } else {
            sqlx::query(
                "UPDATE commerce_dispatch_worker SET status = 'suspended', online_status = 'offline', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status <> 'suspended'",
            )
            .bind(tenant_id)
            .bind(worker_id)
            .bind(&now)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("suspend dispatch worker", e))?
            .rows_affected()
        };
        if updated == 0 {
            return Err(CommerceServiceError::conflict(
                "worker is not in a reviewable state",
            ));
        }
        let row = sqlx::query(
            r#"
            SELECT id, user_id, organization_id, worker_no, status, service_types,
                   service_area_codes, CAST(rating AS TEXT) AS rating, completed_count,
                   cancel_count, decline_count, credit_score, capacity, online_status,
                   CAST(last_lat AS TEXT) AS last_lat, CAST(last_lng AS TEXT) AS last_lng,
                   TO_CHAR(last_heartbeat_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS last_heartbeat_at,
                   TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS verified_at,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_worker WHERE tenant_id = $1 AND id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(worker_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("reload reviewed worker", e))?;
        Ok(row.map(|row| map_worker_view(&row)))
    }

    /// Submit a credential (worker side; idempotent by natural key).
    pub async fn create_credential(
        &self,
        tenant_id: &str,
        user_id: &str,
        command: &DispatchCredentialCreateCommand,
    ) -> Result<DispatchCredentialView, CommerceServiceError> {
        if command.credential_type.trim().is_empty() || command.cert_no.trim().is_empty() {
            return Err(CommerceServiceError::validation(
                "credentialType and certNo are required",
            ));
        }
        let worker = self
            .load_worker_any(tenant_id, user_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("worker registration not found"))?;
        let now = now_ts();
        let credential_id = sdkwork_utils_rust::uuid();
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_worker_credential (
                id, tenant_id, worker_id, credential_type, cert_no, issuing_authority,
                issued_at, expires_at, status, attachment_urls, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, CAST($7 AS TIMESTAMPTZ), CAST($8 AS TIMESTAMPTZ),
                    'pending', $9, CAST($10 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ))
            ON CONFLICT (tenant_id, worker_id, credential_type, cert_no) DO NOTHING
            "#,
        )
        .bind(&credential_id)
        .bind(tenant_id)
        .bind(&worker.id)
        .bind(command.credential_type.trim())
        .bind(command.cert_no.trim())
        .bind(command.issuing_authority.as_deref())
        .bind(command.issued_at.as_deref())
        .bind(command.expires_at.as_deref())
        .bind(serde_json::to_string(&command.attachment_urls).unwrap_or_else(|_| "[]".to_owned()))
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("insert dispatch credential", e))?;
        let resolved_id = if let Some(existing) = self
            .find_credential_id(
                tenant_id,
                &worker.id,
                command.credential_type.trim(),
                command.cert_no.trim(),
            )
            .await?
        {
            existing
        } else {
            credential_id
        };
        self.find_credential_view(tenant_id, &resolved_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("credential disappeared after insert"))
    }

    async fn find_credential_id(
        &self,
        tenant_id: &str,
        worker_id: &str,
        credential_type: &str,
        cert_no: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let row = sqlx::query(
            "SELECT id FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND worker_id = $2 AND credential_type = $3 AND cert_no = $4",
        )
        .bind(tenant_id)
        .bind(worker_id)
        .bind(credential_type)
        .bind(cert_no)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find dispatch credential", e))?;
        Ok(row.and_then(|row| row.try_get::<String, _>("id").ok()))
    }

    pub async fn find_credential_view(
        &self,
        tenant_id: &str,
        credential_id: &str,
    ) -> Result<Option<DispatchCredentialView>, CommerceServiceError> {
        let row = sqlx::query(CREDENTIAL_SELECT_BY_ID)
            .bind(tenant_id)
            .bind(credential_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("find dispatch credential view", e))?;
        Ok(row.map(|row| map_credential_view(&row)))
    }

    pub async fn list_my_credentials(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<Vec<DispatchCredentialView>, CommerceServiceError> {
        let Some(worker) = self.load_worker_any(tenant_id, user_id).await? else {
            return Ok(Vec::new());
        };
        let rows = sqlx::query(CREDENTIAL_SELECT_BY_WORKER)
            .bind(tenant_id)
            .bind(&worker.id)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list my dispatch credentials", e))?;
        Ok(rows.iter().map(map_credential_view).collect())
    }

    /// Backend review queue (pending credentials, newest first).
    pub async fn list_credentials_review(
        &self,
        tenant_id: &str,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchCredentialView>, i64), CommerceServiceError> {
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(CREDENTIAL_SELECT_REVIEW)
            .bind(tenant_id)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list credential review queue", e))?;
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND status = 'pending'",
        )
        .bind(tenant_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count credential review queue", e))?;
        Ok((rows.iter().map(map_credential_view).collect(), total))
    }

    pub async fn review_credential(
        &self,
        tenant_id: &str,
        credential_id: &str,
        approve: bool,
        operator_id: &str,
        reason: Option<&str>,
    ) -> Result<DispatchCredentialView, CommerceServiceError> {
        if !approve && reason.map(str::trim).unwrap_or("").is_empty() {
            return Err(CommerceServiceError::validation("reject requires a reason"));
        }
        let now = now_ts();
        let updated = if approve {
            sqlx::query(
                "UPDATE commerce_dispatch_worker_credential SET status = 'verified', verified_by = $3, verified_at = CAST($4 AS TIMESTAMPTZ), reject_reason = NULL, updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'pending'",
            )
            .bind(tenant_id)
            .bind(credential_id)
            .bind(operator_id)
            .bind(&now)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("verify dispatch credential", e))?
            .rows_affected()
        } else {
            sqlx::query(
                "UPDATE commerce_dispatch_worker_credential SET status = 'rejected', verified_by = $3, verified_at = CAST($4 AS TIMESTAMPTZ), reject_reason = $5, updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'pending'",
            )
            .bind(tenant_id)
            .bind(credential_id)
            .bind(operator_id)
            .bind(&now)
            .bind(reason)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("reject dispatch credential", e))?
            .rows_affected()
        };
        if updated == 0 {
            return Err(CommerceServiceError::conflict(
                "credential is not pending review",
            ));
        }
        self.find_credential_view(tenant_id, credential_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("credential disappeared after review"))
    }

    /// Backend policy list.
    pub async fn list_policies(
        &self,
        tenant_id: &str,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
    ) -> Result<Vec<DispatchPolicyView>, CommerceServiceError> {
        let rows = sqlx::query(POLICY_SELECT)
            .bind(tenant_id)
            .bind(profile_filter)
            .bind(service_type_filter)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch policies", e))?;
        Ok(rows.iter().map(map_policy_view).collect())
    }

    pub async fn find_policy_by_id(
        &self,
        tenant_id: &str,
        policy_id: &str,
    ) -> Result<Option<DispatchPolicyView>, CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT id, organization_id, service_type, profile, default_mode, radius_meters,
                   max_rounds, offer_ttl_seconds, assign_ttl_seconds, commission_rate_bp,
                   min_credit_score, max_concurrent_tasks, allow_grab, required_credential_types,
                   restrict_to_merchant_org, stage_overdue_warn_hours, status, version,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_policy
            WHERE tenant_id = $1 AND id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(policy_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find dispatch policy by id", e))?;
        Ok(row.map(|row| map_policy_view(&row)))
    }

    /// Backend policy upsert by (tenant, org, service_type, profile).
    pub async fn upsert_policy(
        &self,
        tenant_id: &str,
        command: &DispatchPolicyUpsertCommand,
    ) -> Result<DispatchPolicyView, CommerceServiceError> {
        let profile = DispatchProfile::parse(&command.profile).ok_or_else(|| {
            CommerceServiceError::validation("profile must be instant or professional")
        })?;
        if command.service_type.trim().is_empty() {
            return Err(CommerceServiceError::validation("serviceType is required"));
        }
        let org = command.organization_id.as_deref().unwrap_or("0");
        let now = now_ts();
        let existing = sqlx::query("SELECT id FROM commerce_dispatch_policy WHERE tenant_id = $1 AND organization_id = $2 AND service_type = $3 AND profile = $4")
            .bind(tenant_id)
            .bind(org)
            .bind(command.service_type.trim())
            .bind(profile.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("find dispatch policy", e))?;
        let required_json = serde_json::to_string(
            &command
                .required_credential_types
                .clone()
                .unwrap_or_default(),
        )
        .unwrap_or_else(|_| "[]".to_owned());
        if let Some(row) = existing {
            let policy_id = string_cell(&row, "id");
            sqlx::query(
                r#"
                UPDATE commerce_dispatch_policy SET
                    default_mode = COALESCE($3, default_mode),
                    radius_meters = COALESCE($4, radius_meters),
                    max_rounds = COALESCE($5, max_rounds),
                    offer_ttl_seconds = COALESCE($6, offer_ttl_seconds),
                    assign_ttl_seconds = COALESCE($7, assign_ttl_seconds),
                    commission_rate_bp = COALESCE($8, commission_rate_bp),
                    min_credit_score = COALESCE($9, min_credit_score),
                    max_concurrent_tasks = COALESCE($10, max_concurrent_tasks),
                    allow_grab = COALESCE($11, allow_grab),
                    required_credential_types = CASE WHEN $15 THEN $12 ELSE required_credential_types END,
                    restrict_to_merchant_org = COALESCE($13, restrict_to_merchant_org),
                    stage_overdue_warn_hours = COALESCE($14, stage_overdue_warn_hours),
                    version = version + 1, updated_at = CAST($16 AS TIMESTAMPTZ)
                WHERE tenant_id = $1 AND id = $2
                "#,
            )
            .bind(tenant_id)
            .bind(&policy_id)
            .bind(command.default_mode.as_deref())
            .bind(command.radius_meters)
            .bind(command.max_rounds)
            .bind(command.offer_ttl_seconds)
            .bind(command.assign_ttl_seconds)
            .bind(command.commission_rate_bp)
            .bind(command.min_credit_score)
            .bind(command.max_concurrent_tasks)
            .bind(command.allow_grab)
            .bind(&required_json)
            .bind(command.restrict_to_merchant_org)
            .bind(command.stage_overdue_warn_hours)
            .bind(command.required_credential_types.is_some())
            .bind(&now)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("update dispatch policy", e))?;
        } else {
            let defaults = PolicyFacts::defaults(profile);
            sqlx::query(
                r#"
                INSERT INTO commerce_dispatch_policy (
                    id, tenant_id, organization_id, service_type, profile, default_mode,
                    radius_meters, max_rounds, offer_ttl_seconds, assign_ttl_seconds,
                    commission_rate_bp, min_credit_score, max_concurrent_tasks, allow_grab,
                    required_credential_types, restrict_to_merchant_org,
                    stage_overdue_warn_hours, created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                        CAST($18 AS TIMESTAMPTZ), CAST($18 AS TIMESTAMPTZ))
                "#,
            )
            .bind(sdkwork_utils_rust::uuid())
            .bind(tenant_id)
            .bind(org)
            .bind(command.service_type.trim())
            .bind(profile.as_str())
            .bind(
                command
                    .default_mode
                    .as_deref()
                    .unwrap_or(&defaults.default_mode),
            )
            .bind(command.radius_meters.unwrap_or(defaults.radius_meters))
            .bind(command.max_rounds.unwrap_or(defaults.max_rounds))
            .bind(
                command
                    .offer_ttl_seconds
                    .unwrap_or(defaults.offer_ttl_seconds),
            )
            .bind(
                command
                    .assign_ttl_seconds
                    .unwrap_or(defaults.assign_ttl_seconds),
            )
            .bind(
                command
                    .commission_rate_bp
                    .unwrap_or(defaults.commission_rate_bp),
            )
            .bind(
                command
                    .min_credit_score
                    .unwrap_or(defaults.min_credit_score),
            )
            .bind(
                command
                    .max_concurrent_tasks
                    .unwrap_or(defaults.max_concurrent_tasks),
            )
            .bind(command.allow_grab.unwrap_or(defaults.allow_grab))
            .bind(&required_json)
            .bind(
                command
                    .restrict_to_merchant_org
                    .unwrap_or(defaults.restrict_to_merchant_org),
            )
            .bind(
                command
                    .stage_overdue_warn_hours
                    .unwrap_or(defaults.stage_overdue_warn_hours),
            )
            .bind(&now)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("insert dispatch policy", e))?;
        }
        let row = sqlx::query(
            r#"
            SELECT id, organization_id, service_type, profile, default_mode, radius_meters,
                   max_rounds, offer_ttl_seconds, assign_ttl_seconds, commission_rate_bp,
                   min_credit_score, max_concurrent_tasks, allow_grab, required_credential_types,
                   restrict_to_merchant_org, stage_overdue_warn_hours, status, version,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_policy
            WHERE tenant_id = $1 AND organization_id = $2 AND service_type = $3 AND profile = $4
            "#,
        )
        .bind(tenant_id)
        .bind(org)
        .bind(command.service_type.trim())
        .bind(profile.as_str())
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("reload dispatch policy", e))?;
        Ok(map_policy_view(&row))
    }

    /// Backend task list (operator surface, unscoped by participant).
    pub async fn list_tasks_backend(
        &self,
        tenant_id: &str,
        status_filter: Option<&str>,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
        order_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchTaskView>, i64), CommerceServiceError> {
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let where_clause = r#"
            t.tenant_id = $1
            AND ($2::text IS NULL OR t.status = ANY(string_to_array($2, ',')))
            AND ($3::text IS NULL OR t.profile = $3)
            AND ($4::text IS NULL OR t.service_type = $4)
            AND ($5::text IS NULL OR t.order_id = $5)
        "#;
        let list_sql = format!(
            "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $6 OFFSET $7"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch tasks (backend)", e))?;
        let count_sql = format!(
            "SELECT COUNT(*) AS total_items FROM commerce_dispatch_task t WHERE {where_clause}"
        );
        let total = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count dispatch tasks (backend)", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        Ok((
            rows.iter().map(|row| map_task_view(row, "")).collect(),
            total,
        ))
    }
}

impl PostgresDispatchRepository {
    /// Create a draft stage template (version = next in scope).
    pub async fn create_stage_template(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        created_by: &str,
        command: &DispatchStageTemplateCreateCommand,
    ) -> Result<DispatchStageTemplateView, CommerceServiceError> {
        validate_stage_template_command(command)?;
        let org = organization_id.unwrap_or("0");
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin template create", e))?;
        let version: i32 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM commerce_dispatch_stage_template WHERE tenant_id = $1 AND organization_id = $2 AND service_type = $3",
        )
        .bind(tenant_id)
        .bind(org)
        .bind(command.service_type.trim())
        .fetch_one(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("next template version", e))?;
        let template_id = sdkwork_utils_rust::uuid();
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_stage_template (
                id, tenant_id, organization_id, service_type, version, status, created_by, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, 'draft', $6, CAST($7 AS TIMESTAMPTZ), CAST($7 AS TIMESTAMPTZ))
            "#,
        )
        .bind(&template_id)
        .bind(tenant_id)
        .bind(org)
        .bind(command.service_type.trim())
        .bind(version)
        .bind(created_by)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert stage template", e))?;
        insert_template_items(
            &mut transaction,
            tenant_id,
            &template_id,
            &command.items,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit template create", e))?;
        self.find_template_view(tenant_id, &template_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("template disappeared after create"))
    }

    /// Replace items of a draft template (active/retired are immutable).
    pub async fn update_stage_template(
        &self,
        tenant_id: &str,
        template_id: &str,
        command: &DispatchStageTemplateCreateCommand,
    ) -> Result<DispatchStageTemplateView, CommerceServiceError> {
        validate_stage_template_command(command)?;
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin template update", e))?;
        let row = sqlx::query(
            "SELECT status FROM commerce_dispatch_stage_template WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(template_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock stage template", e))?;
        let Some(row) = row else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("stage template not found"));
        };
        if string_cell(&row, "status") != "draft" {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "only draft templates can be edited",
            ));
        }
        sqlx::query("DELETE FROM commerce_dispatch_stage_template_item WHERE tenant_id = $1 AND template_id = $2")
            .bind(tenant_id)
            .bind(template_id)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("clear template items", e))?;
        insert_template_items(
            &mut transaction,
            tenant_id,
            template_id,
            &command.items,
            &now,
        )
        .await?;
        sqlx::query(
            "UPDATE commerce_dispatch_stage_template SET updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(template_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("touch stage template", e))?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit template update", e))?;
        self.find_template_view(tenant_id, template_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("template disappeared after update"))
    }

    /// Activate a draft template, retiring the previous active version.
    pub async fn activate_stage_template(
        &self,
        tenant_id: &str,
        template_id: &str,
    ) -> Result<DispatchStageTemplateView, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin template activate", e))?;
        let row = sqlx::query(
            "SELECT organization_id, service_type, status FROM commerce_dispatch_stage_template WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(template_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock template for activate", e))?;
        let Some(row) = row else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("stage template not found"));
        };
        if string_cell(&row, "status") != "draft" {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "only draft templates can be activated",
            ));
        }
        let org = string_cell(&row, "organization_id");
        let service_type = string_cell(&row, "service_type");
        sqlx::query(
            "UPDATE commerce_dispatch_stage_template SET status = 'retired', updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND organization_id = $2 AND service_type = $3 AND status = 'active'",
        )
        .bind(tenant_id)
        .bind(&org)
        .bind(&service_type)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("retire active template", e))?;
        sqlx::query(
            "UPDATE commerce_dispatch_stage_template SET status = 'active', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(template_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("activate stage template", e))?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit template activate", e))?;
        self.find_template_view(tenant_id, template_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("template disappeared after activate"))
    }

    pub async fn list_stage_templates(
        &self,
        tenant_id: &str,
        service_type_filter: Option<&str>,
    ) -> Result<Vec<DispatchStageTemplateView>, CommerceServiceError> {
        let rows = sqlx::query(
            r#"
            SELECT id FROM commerce_dispatch_stage_template
            WHERE tenant_id = $1 AND ($2::text IS NULL OR service_type = $2)
            ORDER BY service_type ASC, version DESC, id ASC
            LIMIT 200
            "#,
        )
        .bind(tenant_id)
        .bind(service_type_filter)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list stage templates", e))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let id = string_cell(row, "id");
            if let Some(view) = self.find_template_view(tenant_id, &id).await? {
                out.push(view);
            }
        }
        Ok(out)
    }

    async fn find_template_view(
        &self,
        tenant_id: &str,
        template_id: &str,
    ) -> Result<Option<DispatchStageTemplateView>, CommerceServiceError> {
        let row = sqlx::query(
            r#"
            SELECT id, service_type, version, status,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_stage_template
            WHERE tenant_id = $1 AND id = $2
            "#,
        )
        .bind(tenant_id)
        .bind(template_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find stage template", e))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let item_rows = sqlx::query(
            r#"
            SELECT id, stage_code, name, seq, description, default_duration_days, duration_is_business_days,
                   deliverable_required, client_confirm_required, auto_confirm_days,
                   earning_weight_bp, required_material_codes
            FROM commerce_dispatch_stage_template_item
            WHERE tenant_id = $1 AND template_id = $2
            ORDER BY seq ASC, id ASC
            "#,
        )
        .bind(tenant_id)
        .bind(template_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list template items", e))?;
        Ok(Some(DispatchStageTemplateView {
            id: string_cell(&row, "id"),
            service_type: string_cell(&row, "service_type"),
            version: row.try_get::<i32, _>("version").unwrap_or(1),
            status: string_cell(&row, "status"),
            items: item_rows
                .iter()
                .map(|item| DispatchStageTemplateItemView {
                    id: string_cell(item, "id"),
                    stage_code: string_cell(item, "stage_code"),
                    name: string_cell(item, "name"),
                    seq: item.try_get::<i32, _>("seq").unwrap_or(0),
                    description: optional_cell(item, "description"),
                    default_duration_days: item
                        .try_get::<i32, _>("default_duration_days")
                        .unwrap_or(1),
                    duration_is_business_days: item
                        .try_get::<bool, _>("duration_is_business_days")
                        .unwrap_or(false),
                    deliverable_required: item
                        .try_get::<bool, _>("deliverable_required")
                        .unwrap_or(true),
                    client_confirm_required: item
                        .try_get::<bool, _>("client_confirm_required")
                        .unwrap_or(true),
                    auto_confirm_days: item
                        .try_get::<Option<i32>, _>("auto_confirm_days")
                        .ok()
                        .flatten(),
                    earning_weight_bp: item.try_get::<i32, _>("earning_weight_bp").unwrap_or(0),
                    required_material_codes: string_cell(item, "required_material_codes"),
                })
                .collect(),
            created_at: string_cell(&row, "created_at"),
            updated_at: string_cell(&row, "updated_at"),
        }))
    }

    async fn require_participant(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
    ) -> Result<TaskFacts, CommerceServiceError> {
        let facts = self
            .load_task_facts(tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        let is_requester = facts.requester_user_id == user_id;
        let is_worker = match &facts.assigned_worker_id {
            Some(worker_id) => {
                self.worker_user_id(tenant_id, worker_id).await?.as_deref() == Some(user_id)
            }
            None => false,
        };
        if !is_requester && !is_worker {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        Ok(facts)
    }

    pub async fn list_stages(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
    ) -> Result<Vec<DispatchStageView>, CommerceServiceError> {
        self.require_participant(tenant_id, task_id, user_id)
            .await?;
        let rows = sqlx::query(
            r#"
            SELECT id, task_id, stage_code, name, seq, status,
                   TO_CHAR(due_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS due_at,
                   TO_CHAR(started_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS started_at,
                   TO_CHAR(submitted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS submitted_at,
                   TO_CHAR(confirmed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS confirmed_at,
                   deliverable_note, deliverable_attachment_urls, rework_count,
                   last_reject_reason, earning_weight_bp, required_material_codes,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_task_stage
            WHERE tenant_id = $1 AND task_id = $2
            ORDER BY seq ASC, id ASC
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list dispatch stages", e))?;
        Ok(rows.iter().map(map_stage_view).collect())
    }

    /// Provider submits a stage deliverable. Required materials for the stage
    /// must all be satisfied (accepted/waived) unless waived by an operator.
    pub async fn submit_stage(
        &self,
        tenant_id: &str,
        task_id: &str,
        stage_id: &str,
        user_id: &str,
        command: &DispatchStageSubmitCommand,
    ) -> Result<Vec<DispatchStageView>, CommerceServiceError> {
        let facts = self
            .require_participant(tenant_id, task_id, user_id)
            .await?;
        Self::ensure_task_writable(&facts)?;
        if facts.assigned_worker_id.is_none()
            || self
                .worker_user_id(
                    tenant_id,
                    facts.assigned_worker_id.as_deref().unwrap_or_default(),
                )
                .await?
                .as_deref()
                != Some(user_id)
        {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        if let Some(worker) = self.load_worker_any(tenant_id, user_id).await? {
            if worker.status != "active" {
                return Err(CommerceServiceError::conflict(
                    "worker registration is not active",
                ));
            }
        }
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin stage submit", e))?;
        let stage = sqlx::query(
            "SELECT id, status, stage_code, required_material_codes FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(stage_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock dispatch stage", e))?;
        let Some(stage) = stage else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("dispatch stage not found"));
        };
        let status = string_cell(&stage, "status");
        let required_codes: Vec<String> =
            serde_json::from_str(&string_cell(&stage, "required_material_codes"))
                .unwrap_or_default();
        let satisfied =
            stage_materials_satisfied(&mut transaction, tenant_id, task_id, &required_codes)
                .await?;
        if !(status == "active" || (status == "blocked" && satisfied)) {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "stage is not submittable in its current state",
            ));
        }
        if !satisfied {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::validation(
                "required materials for this stage are incomplete",
            ));
        }
        let template_item = load_template_item_flags(
            &mut transaction,
            tenant_id,
            &facts,
            &string_cell(&stage, "stage_code"),
        )
        .await?;
        let deliverable_required = template_item.map(|item| item.0).unwrap_or(true);
        let has_note = command
            .deliverable_note
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty());
        if deliverable_required && command.attachment_urls.is_empty() && !has_note {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::validation(
                "stage delivery requires a deliverable note or attachmentUrls",
            ));
        }
        let attachments =
            serde_json::to_string(&command.attachment_urls).unwrap_or_else(|_| "[]".to_owned());
        sqlx::query(
            r#"
            UPDATE commerce_dispatch_task_stage SET
                status = 'submitted', submitted_at = CAST($4 AS TIMESTAMPTZ),
                deliverable_note = $5, deliverable_attachment_urls = $6,
                version = version + 1, updated_at = CAST($4 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status IN ('active', 'blocked')
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(stage_id)
        .bind(&now)
        .bind(command.deliverable_note.as_deref())
        .bind(&attachments)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("submit dispatch stage", e))?;
        insert_event_tx(
            &mut transaction, tenant_id, task_id, "dispatch.stage.submitted", Some(&status), "submitted",
            DispatchActorType::Worker, Some(user_id), command.deliverable_note.as_deref(),
            serde_json::json!({ "stageId": stage_id, "attachmentCount": command.attachment_urls.len() }),
            &format!("{stage_id}:submitted:{}", now), &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit stage submit", e))?;
        self.list_stages(tenant_id, task_id, user_id).await
    }

    pub async fn confirm_stage(
        &self,
        tenant_id: &str,
        task_id: &str,
        stage_id: &str,
        user_id: &str,
    ) -> Result<Vec<DispatchStageView>, CommerceServiceError> {
        let facts = self
            .require_participant(tenant_id, task_id, user_id)
            .await?;
        if facts.requester_user_id != user_id {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        Self::ensure_task_writable(&facts)?;
        self.confirm_stage_inner(
            tenant_id,
            task_id,
            stage_id,
            DispatchActorType::Requester,
            user_id,
        )
        .await?;
        self.list_stages(tenant_id, task_id, user_id).await
    }

    async fn confirm_stage_inner(
        &self,
        tenant_id: &str,
        task_id: &str,
        stage_id: &str,
        actor_type: DispatchActorType,
        actor_id: &str,
    ) -> Result<(), CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin stage confirm", e))?;
        let facts = self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
            .ok_or_else(|| CommerceServiceError::not_found("dispatch task not found"))?;
        if !matches!(facts.status.as_str(), "assigned" | "in_service") {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "task is not in a writable state",
            ));
        }
        let stage = sqlx::query(
            "SELECT id, status, stage_code, seq, earning_weight_bp FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(stage_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock stage for confirm", e))?;
        let Some(stage) = stage else {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::not_found("dispatch stage not found"));
        };
        if string_cell(&stage, "status") != "submitted" {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "stage is not awaiting confirmation",
            ));
        }
        sqlx::query(
            "UPDATE commerce_dispatch_task_stage SET status = 'confirmed', confirmed_at = CAST($4 AS TIMESTAMPTZ), version = version + 1, updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status = 'submitted'",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(stage_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("confirm dispatch stage", e))?;

        // Tranche earning for this stage (professional track).
        let weight_bp = stage.try_get::<i32, _>("earning_weight_bp").unwrap_or(0);
        if weight_bp > 0 {
            if let Some(worker_id) = facts.assigned_worker_id.clone() {
                let gross: i128 = facts.amount_minor.trim().parse().unwrap_or(0);
                let total_net: i128 = facts
                    .amount_minor
                    .trim()
                    .parse::<i128>()
                    .map(|value| split_dispatch_amount(value, facts.commission_rate_bp).1)
                    .unwrap_or(0);
                let allocated_before: i128 = sqlx::query_scalar::<_, String>(
                    "SELECT CAST(COALESCE(SUM(net_amount_minor), 0) AS TEXT) FROM commerce_dispatch_earning WHERE tenant_id = $1 AND task_id = $2",
                )
                .bind(tenant_id)
                .bind(task_id)
                .fetch_one(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("sum allocated tranches", e))
                .map(|value: String| value)
                .and_then(|text| text.parse::<i128>().map_err(|_| CommerceServiceError::storage("bad tranche sum")))
                .unwrap_or(0);
                let max_seq: i32 = sqlx::query_scalar(
                    "SELECT COALESCE(MAX(seq), 0) FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2",
                )
                .bind(tenant_id)
                .bind(task_id)
                .fetch_one(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("max stage seq", e))?;
                let is_last = stage.try_get::<i32, _>("seq").unwrap_or(0) >= max_seq;
                let net_tranche =
                    stage_tranche_amount(total_net, weight_bp, is_last, allocated_before);
                let gross_tranche = stage_tranche_amount(gross, weight_bp, is_last, {
                    let allocated_gross: i128 = sqlx::query_scalar::<_, String>(
                        "SELECT CAST(COALESCE(SUM(gross_amount_minor), 0) AS TEXT) FROM commerce_dispatch_earning WHERE tenant_id = $1 AND task_id = $2",
                    )
                    .bind(tenant_id)
                    .bind(task_id)
                    .fetch_one(&mut *transaction)
                    .await
                    .map_err(|e| map_sqlx_store_error("sum allocated gross tranches", e))
                    .map(|value: String| value)
                    .and_then(|text| text.parse::<i128>().map_err(|_| CommerceServiceError::storage("bad gross sum")))
                    .unwrap_or(0);
                    allocated_gross
                });
                let available_at = timestamps_after_seconds(&now, 3 * 86_400);
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_earning (
                        id, tenant_id, task_id, stage_id, order_id, worker_id, gross_amount_minor,
                        platform_fee_minor, net_amount_minor, currency, status,
                        available_at, dispute_deadline_at, created_at, updated_at)
                    VALUES ($1, $2, $3, $4, $5, $6, CAST($7 AS NUMERIC), CAST($8 AS NUMERIC),
                            CAST($9 AS NUMERIC), $10, 'pending', CAST($11 AS TIMESTAMPTZ),
                            CAST($11 AS TIMESTAMPTZ), CAST($12 AS TIMESTAMPTZ), CAST($12 AS TIMESTAMPTZ))
                    ON CONFLICT (tenant_id, task_id, COALESCE(stage_id, '')) DO NOTHING
                    "#,
                )
                .bind(sdkwork_utils_rust::uuid())
                .bind(tenant_id)
                .bind(task_id)
                .bind(stage_id)
                .bind(&facts.order_id)
                .bind(&worker_id)
                .bind(gross_tranche.to_string())
                .bind((gross_tranche - net_tranche).to_string())
                .bind(net_tranche.to_string())
                .bind(&facts.currency)
                .bind(&available_at)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert stage tranche earning", e))?;
            }
        }

        // Activate the next pending stage (blocked when its materials are incomplete).
        let next_stage = sqlx::query(
            r#"
            SELECT id, required_material_codes FROM commerce_dispatch_task_stage
            WHERE tenant_id = $1 AND task_id = $2 AND status = 'pending'
            ORDER BY seq ASC, id ASC LIMIT 1
            FOR UPDATE
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("lock next stage", e))?;
        if let Some(next_stage) = next_stage {
            let next_id = string_cell(&next_stage, "id");
            let codes: Vec<String> =
                serde_json::from_str(&string_cell(&next_stage, "required_material_codes"))
                    .unwrap_or_default();
            let satisfied =
                stage_materials_satisfied(&mut transaction, tenant_id, task_id, &codes).await?;
            let next_status = if satisfied { "active" } else { "blocked" };
            sqlx::query(
                "UPDATE commerce_dispatch_task_stage SET status = $4, started_at = COALESCE(started_at, CAST($5 AS TIMESTAMPTZ)), updated_at = CAST($5 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status = 'pending'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&next_id)
            .bind(next_status)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("activate next stage", e))?;
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.stage.confirmed",
            Some("submitted"),
            "confirmed",
            actor_type,
            Some(actor_id),
            None,
            serde_json::json!({ "stageId": stage_id }),
            &format!("{stage_id}:confirmed"),
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit stage confirm", e))?;

        // When every stage is terminal the task advances to delivered (awaiting
        // final acceptance), outside the confirm transaction's stage lock.
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2 AND status NOT IN ('confirmed', 'skipped')",
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count open stages after confirm", e))?;
        if open == 0 {
            let now2 = now_ts();
            let mut tx2 = self
                .pool
                .begin()
                .await
                .map_err(|e| map_sqlx_store_error("begin task deliver after stages", e))?;
            let updated = sqlx::query(
                "UPDATE commerce_dispatch_task SET status = 'delivered', delivered_at = CAST($3 AS TIMESTAMPTZ), version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'in_service'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&now2)
            .execute(&mut *tx2)
            .await
            .map_err(|e| map_sqlx_store_error("deliver task after stages", e))?
            .rows_affected();
            if updated > 0 {
                insert_event_tx(
                    &mut tx2,
                    tenant_id,
                    task_id,
                    "dispatch.delivered",
                    Some("in_service"),
                    "delivered",
                    DispatchActorType::System,
                    None,
                    None,
                    serde_json::json!({ "reason": "all_stages_confirmed" }),
                    &format!("{task_id}:delivered:stages"),
                    &now2,
                )
                .await?;
                update_order_projection_tx(
                    &mut tx2,
                    tenant_id,
                    &facts.order_id,
                    "delivered",
                    Some("fulfilled"),
                    Some("fulfilled"),
                    &now2,
                )
                .await?;
                tx2.commit()
                    .await
                    .map_err(|e| map_sqlx_store_error("commit task deliver after stages", e))?;
            } else {
                let _ = tx2.rollback().await;
            }
        }
        Ok(())
    }

    pub async fn reject_stage(
        &self,
        tenant_id: &str,
        task_id: &str,
        stage_id: &str,
        user_id: &str,
        command: &DispatchStageRejectCommand,
    ) -> Result<Vec<DispatchStageView>, CommerceServiceError> {
        let facts = self
            .require_participant(tenant_id, task_id, user_id)
            .await?;
        if facts.requester_user_id != user_id {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        Self::ensure_task_writable(&facts)?;
        if command.reason.trim().is_empty() {
            return Err(CommerceServiceError::validation(
                "reason is required to reject a stage",
            ));
        }
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin stage reject", e))?;
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task_stage SET
                status = 'active', last_reject_reason = $4, rework_count = rework_count + 1,
                submitted_at = NULL, version = version + 1, updated_at = CAST($5 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status = 'submitted'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(stage_id)
        .bind(command.reason.trim())
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("reject dispatch stage", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Err(CommerceServiceError::conflict(
                "stage is not awaiting confirmation",
            ));
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.stage.rejected",
            Some("submitted"),
            "active",
            DispatchActorType::Requester,
            Some(user_id),
            Some(command.reason.trim()),
            serde_json::json!({ "stageId": stage_id }),
            &format!("{stage_id}:rejected:{}", now),
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit stage reject", e))?;
        self.list_stages(tenant_id, task_id, user_id).await
    }

    pub async fn list_materials(
        &self,
        tenant_id: &str,
        task_id: &str,
        user_id: &str,
    ) -> Result<Vec<DispatchMaterialView>, CommerceServiceError> {
        self.require_participant(tenant_id, task_id, user_id)
            .await?;
        let rows = sqlx::query(MATERIAL_SELECT_BY_TASK)
            .bind(tenant_id)
            .bind(task_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch materials", e))?;
        Ok(rows.iter().map(map_material_view).collect())
    }

    pub async fn submit_material(
        &self,
        tenant_id: &str,
        task_id: &str,
        material_id: &str,
        user_id: &str,
        attachment_urls: &[String],
    ) -> Result<Vec<DispatchMaterialView>, CommerceServiceError> {
        if attachment_urls.is_empty() {
            return Err(CommerceServiceError::validation(
                "attachmentUrls must not be empty",
            ));
        }
        let facts = self
            .require_participant(tenant_id, task_id, user_id)
            .await?;
        Self::ensure_task_writable(&facts)?;
        let row = sqlx::query(
            "SELECT source, status FROM commerce_dispatch_material WHERE tenant_id = $1 AND task_id = $2 AND id = $3",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(material_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load dispatch material", e))?
        .ok_or_else(|| CommerceServiceError::not_found("dispatch material not found"))?;
        let source = string_cell(&row, "source");
        let status = string_cell(&row, "status");
        let allowed = match source.as_str() {
            "requester" => facts.requester_user_id == user_id,
            _ => match &facts.assigned_worker_id {
                Some(worker_id) => {
                    self.worker_user_id(tenant_id, worker_id).await?.as_deref() == Some(user_id)
                }
                None => false,
            },
        };
        if !allowed {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        if source == "worker" {
            if let Some(worker) = self.load_worker_any(tenant_id, user_id).await? {
                if worker.status != "active" {
                    return Err(CommerceServiceError::conflict(
                        "worker registration is not active",
                    ));
                }
            }
        }
        if !matches!(status.as_str(), "pending" | "rejected") {
            return Err(CommerceServiceError::conflict(
                "material is not awaiting submission",
            ));
        }
        let now = now_ts();
        let attachments =
            serde_json::to_string(attachment_urls).unwrap_or_else(|_| "[]".to_owned());
        sqlx::query(
            r#"
            UPDATE commerce_dispatch_material SET
                status = 'submitted', attachment_urls = $4, submitted_by = $5,
                submitted_at = CAST($6 AS TIMESTAMPTZ), submit_count = submit_count + 1,
                reviewed_by = NULL, reviewed_at = NULL, review_note = NULL,
                updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status IN ('pending', 'rejected')
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(material_id)
        .bind(&attachments)
        .bind(user_id)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("submit dispatch material", e))?;
        self.record_material_event(
            tenant_id,
            task_id,
            material_id,
            "dispatch.material.submitted",
            DispatchActorType::Requester,
            user_id,
            None,
        )
        .await?;
        self.list_materials(tenant_id, task_id, user_id).await
    }

    async fn record_material_event(
        &self,
        tenant_id: &str,
        task_id: &str,
        material_id: &str,
        event_type: &str,
        actor_type: DispatchActorType,
        actor_id: &str,
        message: Option<&str>,
    ) -> Result<(), CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin material event", e))?;
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            event_type,
            None,
            "in_service",
            actor_type,
            Some(actor_id),
            message,
            serde_json::json!({ "materialId": material_id }),
            &format!("{material_id}:{event_type}:{now}"),
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit material event", e))?;
        Ok(())
    }

    pub async fn review_material(
        &self,
        tenant_id: &str,
        task_id: &str,
        material_id: &str,
        user_id: &str,
        command: &DispatchMaterialReviewCommand,
    ) -> Result<Vec<DispatchMaterialView>, CommerceServiceError> {
        let facts = self
            .require_participant(tenant_id, task_id, user_id)
            .await?;
        let row = sqlx::query(
            "SELECT source, status, stage_id FROM commerce_dispatch_material WHERE tenant_id = $1 AND task_id = $2 AND id = $3",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(material_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load dispatch material for review", e))?
        .ok_or_else(|| CommerceServiceError::not_found("dispatch material not found"))?;
        let source = string_cell(&row, "source");
        let status = string_cell(&row, "status");
        let stage_id = optional_cell(&row, "stage_id");
        let is_requester = facts.requester_user_id == user_id;
        let is_worker = match &facts.assigned_worker_id {
            Some(worker_id) => {
                self.worker_user_id(tenant_id, worker_id).await?.as_deref() == Some(user_id)
            }
            None => false,
        };
        // Reviewer is the side opposite to the material source.
        let reviewer_ok = match source.as_str() {
            "requester" => is_worker,
            _ => is_requester,
        };
        if !reviewer_ok {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        Self::ensure_task_writable(&facts)?;
        if is_worker {
            if let Some(worker) = self.load_worker_any(tenant_id, user_id).await? {
                if worker.status != "active" {
                    return Err(CommerceServiceError::conflict(
                        "worker registration is not active",
                    ));
                }
            }
        }
        let action = command.action.trim().to_ascii_lowercase();
        let now = now_ts();
        let (next_status, event_type, actor_type) = if command.waive || action == "waive" {
            if !(source == "requester" && is_worker) {
                return Err(CommerceServiceError::validation(
                    "only the assigned worker can waive a requester material",
                ));
            }
            if !matches!(status.as_str(), "pending" | "submitted" | "rejected") {
                return Err(CommerceServiceError::conflict(
                    "material cannot be waived now",
                ));
            }
            (
                "waived",
                "dispatch.material.waived",
                DispatchActorType::Worker,
            )
        } else if action == "accept" {
            if status != "submitted" {
                return Err(CommerceServiceError::conflict(
                    "material is not awaiting review",
                ));
            }
            (
                "accepted",
                "dispatch.material.accepted",
                if is_worker {
                    DispatchActorType::Worker
                } else {
                    DispatchActorType::Requester
                },
            )
        } else if action == "reject" {
            if status != "submitted" {
                return Err(CommerceServiceError::conflict(
                    "material is not awaiting review",
                ));
            }
            if command
                .review_note
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(CommerceServiceError::validation(
                    "reviewNote is required to reject a material",
                ));
            }
            (
                "rejected",
                "dispatch.material.rejected",
                if is_worker {
                    DispatchActorType::Worker
                } else {
                    DispatchActorType::Requester
                },
            )
        } else {
            return Err(CommerceServiceError::validation(
                "action must be accept, reject or waive",
            ));
        };
        sqlx::query(
            r#"
            UPDATE commerce_dispatch_material SET
                status = $4, reviewed_by = $5, reviewed_at = CAST($6 AS TIMESTAMPTZ),
                review_note = $7, updated_at = CAST($6 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND task_id = $2 AND id = $3
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(material_id)
        .bind(next_status)
        .bind(user_id)
        .bind(&now)
        .bind(command.review_note.as_deref())
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("review dispatch material", e))?;
        // Unblock the owning stage when its required set just became complete.
        if let Some(stage_id) = stage_id.as_deref() {
            let _ = self.try_unblock_stage(tenant_id, task_id, stage_id).await;
        }
        self.record_material_event(
            tenant_id,
            task_id,
            material_id,
            event_type,
            actor_type,
            user_id,
            command.review_note.as_deref(),
        )
        .await?;
        self.list_materials(tenant_id, task_id, user_id).await
    }

    async fn try_unblock_stage(
        &self,
        tenant_id: &str,
        task_id: &str,
        stage_id: &str,
    ) -> Result<(), CommerceServiceError> {
        let row = sqlx::query(
            "SELECT status, required_material_codes FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2 AND id = $3",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(stage_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load stage for unblock", e))?;
        let Some(row) = row else {
            return Ok(());
        };
        if string_cell(&row, "status") != "blocked" {
            return Ok(());
        }
        let codes: Vec<String> =
            serde_json::from_str(&string_cell(&row, "required_material_codes")).unwrap_or_default();
        let unsatisfied: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM commerce_dispatch_material
            WHERE tenant_id = $1 AND task_id = $2 AND required = true
              AND material_code = ANY($3::text[]) AND status NOT IN ('accepted', 'waived')
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&codes)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count unsatisfied materials", e))?;
        if unsatisfied == 0 {
            let now = now_ts();
            sqlx::query(
                "UPDATE commerce_dispatch_task_stage SET status = 'active', started_at = COALESCE(started_at, CAST($4 AS TIMESTAMPTZ)), updated_at = CAST($4 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND id = $3 AND status = 'blocked'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(stage_id)
            .bind(&now)
            .execute(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("unblock dispatch stage", e))?;
        }
        Ok(())
    }

    pub async fn list_my_earnings(
        &self,
        tenant_id: &str,
        user_id: &str,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchEarningView>, i64), CommerceServiceError> {
        let Some(worker) = self.load_worker_any(tenant_id, user_id).await? else {
            return Ok((Vec::new(), 0));
        };
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(EARNING_SELECT_BY_WORKER)
            .bind(tenant_id)
            .bind(&worker.id)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch earnings", e))?;
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_earning WHERE tenant_id = $1 AND worker_id = $2",
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count dispatch earnings", e))?;
        Ok((rows.iter().map(map_earning_view).collect(), total))
    }

    pub async fn earning_summary(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> Result<sdkwork_order_service::DispatchEarningSummaryView, CommerceServiceError> {
        let mut summary = sdkwork_order_service::DispatchEarningSummaryView {
            pending_amount: "0.00".to_owned(),
            available_amount: "0.00".to_owned(),
            frozen_amount: "0.00".to_owned(),
            settled_amount: "0.00".to_owned(),
            reversed_amount: "0.00".to_owned(),
            pending_count: 0,
            available_count: 0,
            settled_count: 0,
        };
        let Some(worker) = self.load_worker_any(tenant_id, user_id).await? else {
            return Ok(summary);
        };
        let rows = sqlx::query(
            r#"
            SELECT status, CAST(COALESCE(SUM(net_amount_minor), 0) AS TEXT) AS total_minor, COUNT(*) AS cnt
            FROM commerce_dispatch_earning
            WHERE tenant_id = $1 AND worker_id = $2
            GROUP BY status
            "#,
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("dispatch earning summary", e))?;
        for row in &rows {
            let total = dispatch_minor_to_major(&string_cell(row, "total_minor"));
            let count = row.try_get::<i64, _>("cnt").unwrap_or_default();
            match string_cell(row, "status").as_str() {
                "pending" => {
                    summary.pending_amount = total;
                    summary.pending_count = count;
                }
                "available" => {
                    summary.available_amount = total;
                    summary.available_count = count;
                }
                "frozen" => summary.frozen_amount = total,
                "settled" => {
                    summary.settled_amount = total;
                    summary.settled_count = count;
                }
                "reversed" => summary.reversed_amount = total,
                _ => {}
            }
        }
        Ok(summary)
    }

    pub async fn list_earnings_backend(
        &self,
        tenant_id: &str,
        status_filter: Option<&str>,
        worker_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchEarningView>, i64), CommerceServiceError> {
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(EARNING_SELECT_BACKEND)
            .bind(tenant_id)
            .bind(status_filter)
            .bind(worker_id_filter)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list dispatch earnings (backend)", e))?;
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_earning WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2) AND ($3::text IS NULL OR worker_id = $3)",
        )
        .bind(tenant_id)
        .bind(status_filter)
        .bind(worker_id_filter)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count dispatch earnings", e))?;
        Ok((rows.iter().map(map_earning_view).collect(), total))
    }

    /// Backend dispute freeze: pending/available -> frozen.
    pub async fn freeze_earning(
        &self,
        tenant_id: &str,
        earning_id: &str,
    ) -> Result<DispatchEarningView, CommerceServiceError> {
        let now = now_ts();
        let updated = sqlx::query(
            "UPDATE commerce_dispatch_earning SET status = 'frozen', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status IN ('pending', 'available')",
        )
        .bind(tenant_id)
        .bind(earning_id)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("freeze dispatch earning", e))?
        .rows_affected();
        if updated == 0 {
            return Err(CommerceServiceError::conflict("earning is not freezable"));
        }
        self.find_earning_view(tenant_id, earning_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("earning disappeared after freeze"))
    }

    /// Backend settle: release the hold (available immediately; the scheduler
    /// performs the ledger credit on its next pass).
    pub async fn release_earning_for_settlement(
        &self,
        tenant_id: &str,
        earning_id: &str,
    ) -> Result<DispatchEarningView, CommerceServiceError> {
        let now = now_ts();
        let updated = sqlx::query(
            "UPDATE commerce_dispatch_earning SET available_at = CAST($3 AS TIMESTAMPTZ), updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'pending'",
        )
        .bind(tenant_id)
        .bind(earning_id)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("release dispatch earning", e))?
        .rows_affected();
        if updated == 0 {
            return Err(CommerceServiceError::conflict(
                "earning is not awaiting release",
            ));
        }
        self.find_earning_view(tenant_id, earning_id)
            .await?
            .ok_or_else(|| CommerceServiceError::storage("earning disappeared after release"))
    }

    pub async fn find_earning_view(
        &self,
        tenant_id: &str,
        earning_id: &str,
    ) -> Result<Option<DispatchEarningView>, CommerceServiceError> {
        let row = sqlx::query(EARNING_SELECT_BY_ID)
            .bind(tenant_id)
            .bind(earning_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("find dispatch earning", e))?;
        Ok(row.map(|row| map_earning_view(&row)))
    }
}

async fn insert_template_items(
    transaction: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    template_id: &str,
    items: &[sdkwork_order_service::DispatchStageTemplateItemCommand],
    now: &str,
) -> Result<(), CommerceServiceError> {
    for item in items {
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_stage_template_item (
                id, tenant_id, template_id, stage_code, name, seq, description,
                default_duration_days, duration_is_business_days, deliverable_required, client_confirm_required,
                auto_confirm_days, earning_weight_bp, required_material_codes,
                created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14,
                    CAST($15 AS TIMESTAMPTZ), CAST($15 AS TIMESTAMPTZ))
            "#,
        )
        .bind(sdkwork_utils_rust::uuid())
        .bind(tenant_id)
        .bind(template_id)
        .bind(item.stage_code.trim())
        .bind(item.name.trim())
        .bind(item.seq)
        .bind(item.description.as_deref())
        .bind(item.default_duration_days)
        .bind(item.duration_is_business_days)
        .bind(item.deliverable_required)
        .bind(item.client_confirm_required)
        .bind(item.auto_confirm_days)
        .bind(item.earning_weight_bp)
        .bind(serde_json::to_string(&item.required_material_codes).unwrap_or_else(|_| "[]".to_owned()))
        .bind(now)
        .execute(&mut **transaction)
        .await
        .map_err(|e| map_sqlx_store_error("insert stage template item", e))?;
    }
    Ok(())
}

async fn stage_materials_satisfied(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    task_id: &str,
    required_codes: &[String],
) -> Result<bool, CommerceServiceError> {
    if required_codes.is_empty() {
        return Ok(true);
    }
    let unsatisfied: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*) FROM commerce_dispatch_material
        WHERE tenant_id = $1 AND task_id = $2 AND required = true
          AND material_code = ANY($3::text[]) AND status NOT IN ('accepted', 'waived')
        "#,
    )
    .bind(tenant_id)
    .bind(task_id)
    .bind(required_codes)
    .fetch_one(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("check stage materials", e))?;
    Ok(unsatisfied == 0)
}

/// Template flags (deliverable_required, client_confirm_required,
/// auto_confirm_days) resolved through the task's template version snapshot.
async fn load_template_item_flags(
    connection: &mut sqlx::PgConnection,
    tenant_id: &str,
    facts: &TaskFacts,
    stage_code: &str,
) -> Result<Option<(bool, bool, Option<i32>)>, CommerceServiceError> {
    let version: Option<i32> =
        serde_json::from_str::<serde_json::Value>(&facts.policy_snapshot_json)
            .ok()
            .and_then(|value| {
                value
                    .get("templateVersion")
                    .and_then(serde_json::Value::as_i64)
            })
            .map(|value| value as i32);
    let Some(version) = version else {
        return Ok(None);
    };
    let org = facts.requester_org_id.as_deref().unwrap_or("0");
    let row = sqlx::query(
        r#"
        SELECT i.deliverable_required, i.client_confirm_required, i.auto_confirm_days
        FROM commerce_dispatch_stage_template_item i
        JOIN commerce_dispatch_stage_template t ON t.id = i.template_id AND t.tenant_id = i.tenant_id
        WHERE i.tenant_id = $1 AND t.service_type = $2 AND t.version = $3
          AND (t.organization_id = $4 OR t.organization_id = '0')
          AND i.stage_code = $5
        ORDER BY CASE WHEN t.organization_id = '0' THEN 1 ELSE 0 END
        LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(&facts.service_type)
    .bind(version)
    .bind(org)
    .bind(stage_code)
    .fetch_optional(&mut *connection)
    .await
    .map_err(|e| map_sqlx_store_error("load stage template flags", e))?;
    Ok(row.map(|row| {
        (
            row.try_get::<bool, _>("deliverable_required")
                .unwrap_or(true),
            row.try_get::<bool, _>("client_confirm_required")
                .unwrap_or(true),
            row.try_get::<Option<i32>, _>("auto_confirm_days")
                .ok()
                .flatten(),
        )
    }))
}

/// One settleable earning row handed to the host scheduler (ledger credit).
#[derive(Clone, Debug)]
pub struct EarningSettlementRow {
    pub earning_id: String,
    pub tenant_id: String,
    pub worker_user_id: String,
    pub worker_organization_id: String,
    pub net_amount_minor: String,
    pub currency: String,
    pub order_id: String,
}

/// Scheduler tick counters for observability.
#[derive(Clone, Debug, Default)]
pub struct DispatchTickSummary {
    pub expired_rounds: i64,
    pub published: i64,
    pub reassigning_published: i64,
    pub tasks_expired: i64,
    pub stage_due_soon: i64,
    pub stage_overdue: i64,
    pub stages_auto_confirmed: i64,
    pub credentials_expired: i64,
    pub tasks_auto_completed: i64,
    pub earnings_activated: i64,
    pub tasks_created_from_missing: i64,
}

/// The dispatch scheduler is an operator-configured system pass, not a login
/// request. `tenant_filter` restricts the pass to one tenant when configured;
/// otherwise the statement is built without a tenant predicate at all, so an
/// absent scope can never be inferred from a NULL parameter.
fn scheduler_tenant_clause(
    column: &str,
    placeholder: &str,
    tenant_filter: Option<&str>,
) -> String {
    if tenant_filter.is_some() {
        format!("AND {column} = {placeholder}")
    } else {
        String::new()
    }
}

impl PostgresDispatchRepository {
    /// One scheduler pass over every dispatch timers' wheel. Each item is
    /// isolated: a poisoned row is logged by the caller loop and never blocks
    /// the batch (same discipline as the order expiration scheduler).
    pub async fn run_tick(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<DispatchTickSummary, CommerceServiceError> {
        let mut summary = DispatchTickSummary::default();
        summary.tasks_created_from_missing =
            self.tick_create_missing_tasks(tenant_filter, batch).await?;
        summary.published = self.tick_publish_pending(tenant_filter, batch).await?;
        summary.expired_rounds = self.tick_offer_expiry(tenant_filter, batch).await?;
        summary.reassigning_published = self.tick_reassigning(tenant_filter, batch).await?;
        let stage_counts = self.tick_stage_deadlines(tenant_filter, batch).await?;
        summary.stage_due_soon = stage_counts.0;
        summary.stage_overdue = stage_counts.1;
        summary.stages_auto_confirmed = self.tick_auto_confirm_stages(tenant_filter, batch).await?;
        summary.tasks_auto_completed = self.tick_auto_complete(tenant_filter, batch).await?;
        summary.credentials_expired = self.tick_expire_credentials(batch).await?;
        summary.earnings_activated = self.tick_activate_earnings(batch).await?;
        Ok(summary)
    }

    async fn tick_create_missing_tasks(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let tenant_clause = scheduler_tenant_clause("o.tenant_id", "$2", tenant_filter);
        let sql = format!(
            r#"
            SELECT o.id, o.tenant_id, o.organization_id, o.owner_user_id, o.subject
            FROM commerce_order o
            WHERE o.subject IN ('local_service', 'professional_service')
              {tenant_clause}
              AND (LOWER(COALESCE(o.payment_status, '')) IN ('success', 'succeeded', 'paid') OR o.status = 'paid')
              AND o.dispatch_status IS NULL
              AND NOT EXISTS (SELECT 1 FROM commerce_dispatch_task t WHERE t.tenant_id = o.tenant_id AND t.order_id = o.id)
            ORDER BY o.updated_at ASC, o.id ASC
            LIMIT $1
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list paid orders missing dispatch tasks", e))?;
        let mut created = 0_i64;
        for row in &rows {
            let subject = string_cell(row, "subject");
            let profile = if subject == "local_service" {
                DispatchProfile::Instant
            } else {
                DispatchProfile::Professional
            };
            let context = DispatchCreateContext {
                tenant_id: string_cell(row, "tenant_id"),
                organization_id: optional_cell(row, "organization_id"),
                order_id: string_cell(row, "id"),
                owner_user_id: string_cell(row, "owner_user_id"),
                paid_at: now.clone(),
                request_no: format!("dispatch-compensation:{}", string_cell(row, "id")),
                idempotency_key: dispatch_create_idempotency_key(&string_cell(row, "id")),
                profile,
            };
            match self.create_task_for_paid_order(&context).await {
                Ok(_) => created += 1,
                Err(error) => {
                    tracing::error!(
                        target = "order.dispatch",
                        order_id = %context.order_id,
                        error = ?error,
                        "dispatch compensation failed for paid order; will retry next tick"
                    );
                }
            }
        }
        Ok(created)
    }

    async fn tick_offer_expiry(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let tenant_clause = scheduler_tenant_clause("tenant_id", "$3", tenant_filter);
        let sql = format!(
            r#"
            SELECT id, tenant_id FROM commerce_dispatch_task
            WHERE status = 'offering' AND offer_expires_at IS NOT NULL
              AND offer_expires_at <= CAST($1 AS TIMESTAMPTZ)
              {tenant_clause}
            ORDER BY offer_expires_at ASC, id ASC
            LIMIT $2
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(&now)
            .bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list due dispatch offers", e))?;
        let mut processed = 0_i64;
        for row in &rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "id");
            match self.expire_offer_round(&tenant_id, &task_id).await {
                Ok(_) => processed += 1,
                Err(error) => {
                    tracing::error!(
                        target = "order.dispatch",
                        task_id = %task_id,
                        error = ?error,
                        "dispatch offer expiry failed; skipping to keep the batch moving"
                    );
                }
            }
        }
        Ok(processed)
    }

    /// Advance one expired offering task: next round or terminal expiry.
    /// Instant expiry also opens the (operator-approved) refund request;
    /// professional expiry never auto-refunds.
    pub async fn expire_offer_round(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin offer expiry", e))?;
        let facts = match self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
        {
            Some(facts) => facts,
            None => {
                let _ = transaction.rollback().await;
                return Ok(false);
            }
        };
        if facts.status != "offering" {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        let expired_at = facts.offer_expires_at.as_deref().unwrap_or_default();
        if expired_at.is_empty() || expired_at > now.as_str() {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        sqlx::query(
            "UPDATE commerce_dispatch_offer SET status = 'expired', updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND task_id = $2 AND status = 'offered'",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("expire dispatch offers", e))?;

        let profile = if facts.profile == "professional" {
            DispatchProfile::Professional
        } else {
            DispatchProfile::Instant
        };
        let mut expired_terminal = false;
        if facts.round_no < facts.max_rounds {
            let policy = load_policy_facts(
                &mut transaction,
                tenant_id,
                facts.requester_org_id.as_deref(),
                &facts.service_type,
                profile,
            )
            .await?;
            let mut next_mode = facts.mode.clone();
            if profile == DispatchProfile::Instant && next_mode == "assign" {
                next_mode = "grab".to_owned();
            }
            let mut offer_expires_at =
                timestamps_after_seconds(&now, i64::from(policy.offer_ttl_seconds));
            let mut pushed_worker: Option<String> = None;
            if profile == DispatchProfile::Professional && next_mode == "assign" {
                let snapshot = snapshot_policy(&facts);
                let restrict_org = if snapshot.restrict_to_merchant_org {
                    snapshot.merchant_organization_id.clone()
                } else {
                    None
                };
                if let Some((worker_id, _, worker_org)) = pick_candidate_worker(
                    &mut transaction,
                    tenant_id,
                    &facts.service_type,
                    &facts.requester_user_id,
                    restrict_org.as_deref(),
                    snapshot.min_credit_score,
                    &snapshot.required_credential_types,
                    snapshot.max_concurrent_tasks,
                )
                .await?
                {
                    let offer_id = sdkwork_utils_rust::uuid();
                    offer_expires_at =
                        timestamps_after_seconds(&now, i64::from(policy.assign_ttl_seconds));
                    sqlx::query(
                        r#"
                        INSERT INTO commerce_dispatch_offer (
                            id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                            channel, status, expires_at, created_at, updated_at)
                        VALUES ($1, $2, $3, $4, $5, $6, $7, 'push', 'offered', CAST($8 AS TIMESTAMPTZ),
                                CAST($9 AS TIMESTAMPTZ), CAST($9 AS TIMESTAMPTZ))
                        ON CONFLICT (tenant_id, task_id, worker_id, round_no) DO NOTHING
                        "#,
                    )
                    .bind(&offer_id)
                    .bind(tenant_id)
                    .bind(task_id)
                    .bind(format!("OF{}", &offer_id.replace('-', "")[..10.min(offer_id.len())]))
                    .bind(facts.round_no + 1)
                    .bind(&worker_id)
                    .bind(&worker_org)
                    .bind(&offer_expires_at)
                    .bind(&now)
                    .execute(&mut *transaction)
                    .await
                    .map_err(|e| map_sqlx_store_error("insert redispatch offer", e))?;
                    pushed_worker = Some(worker_id);
                }
            }
            if next_mode == "auto" {
                let snapshot = snapshot_policy(&facts);
                let restrict_org = if snapshot.restrict_to_merchant_org {
                    snapshot.merchant_organization_id.clone()
                } else {
                    None
                };
                let excluded: Vec<String> = sqlx::query_scalar(
                    "SELECT DISTINCT worker_id FROM commerce_dispatch_offer WHERE tenant_id = $1 AND task_id = $2",
                )
                .bind(tenant_id)
                .bind(task_id)
                .fetch_all(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("list previously offered workers", e))?;
                let geo_row = sqlx::query(
                    "SELECT CAST(pickup_lat AS TEXT) AS pickup_lat, CAST(pickup_lng AS TEXT) AS pickup_lng, service_region_code FROM commerce_dispatch_task WHERE tenant_id = $1 AND id = $2",
                )
                .bind(tenant_id)
                .bind(task_id)
                .fetch_optional(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("load task geo for auto repick", e))?;
                let center = geo_row.as_ref().and_then(|row| {
                    let lat: f64 = optional_cell(row, "pickup_lat")?.trim().parse().ok()?;
                    let lng: f64 = optional_cell(row, "pickup_lng")?.trim().parse().ok()?;
                    Some((lat, lng))
                });
                let region = if profile == DispatchProfile::Professional {
                    geo_row
                        .as_ref()
                        .and_then(|row| optional_cell(row, "service_region_code"))
                } else {
                    None
                };
                let radius = if center.is_some() && policy.radius_meters > 0 {
                    Some(f64::from(policy.radius_meters))
                } else {
                    None
                };
                if let Some(candidate) = pick_scored_candidate(
                    &mut transaction,
                    tenant_id,
                    &facts.service_type,
                    profile,
                    &facts.requester_user_id,
                    restrict_org.as_deref(),
                    snapshot.min_credit_score,
                    &snapshot.required_credential_types,
                    snapshot.max_concurrent_tasks,
                    center,
                    radius,
                    region.as_deref(),
                    &excluded,
                    &now,
                )
                .await?
                {
                    let offer_id = sdkwork_utils_rust::uuid();
                    offer_expires_at =
                        timestamps_after_seconds(&now, i64::from(policy.assign_ttl_seconds));
                    sqlx::query(
                        r#"
                        INSERT INTO commerce_dispatch_offer (
                            id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                            channel, status, score, score_breakdown_json, expires_at,
                            created_at, updated_at)
                        VALUES ($1, $2, $3, $4, $5, $6, $7, 'push', 'offered', $8, $9,
                                CAST($10 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ))
                        ON CONFLICT (tenant_id, task_id, worker_id, round_no) DO NOTHING
                        "#,
                    )
                    .bind(&offer_id)
                    .bind(tenant_id)
                    .bind(task_id)
                    .bind(format!("OF{}", &offer_id.replace('-', "")[..10.min(offer_id.len())]))
                    .bind(facts.round_no + 1)
                    .bind(&candidate.worker.id)
                    .bind(&candidate.worker.organization_id)
                    .bind(candidate.score)
                    .bind(serde_json::to_string(&candidate.breakdown).unwrap_or_else(|_| "{}".to_owned()))
                    .bind(&offer_expires_at)
                    .bind(&now)
                    .execute(&mut *transaction)
                    .await
                    .map_err(|e| map_sqlx_store_error("insert auto redispatch offer", e))?;
                    pushed_worker = Some(candidate.worker.id.clone());
                }
            }
            sqlx::query(
                r#"
                UPDATE commerce_dispatch_task SET
                    round_no = $3, mode = $4, offer_expires_at = CAST($5 AS TIMESTAMPTZ),
                    version = version + 1, updated_at = CAST($5 AS TIMESTAMPTZ)
                WHERE tenant_id = $1 AND id = $2 AND status = 'offering'
                "#,
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(facts.round_no + 1)
            .bind(&next_mode)
            .bind(&offer_expires_at)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("advance dispatch round", e))?;
            insert_event_tx(
                &mut transaction, tenant_id, task_id, "dispatch.redispatch", Some("offering"), "offering",
                DispatchActorType::System, None, None,
                serde_json::json!({ "round": facts.round_no + 1, "mode": next_mode, "workerId": pushed_worker }),
                &format!("{task_id}:redispatch:{}", facts.round_no + 1), &now,
            )
            .await?;
        } else {
            expired_terminal = true;
            sqlx::query(
                "UPDATE commerce_dispatch_task SET status = 'expired', offer_expires_at = NULL, version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'offering'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("expire dispatch task", e))?;
            insert_event_tx(
                &mut transaction,
                tenant_id,
                task_id,
                "dispatch.expired",
                Some("offering"),
                "expired",
                DispatchActorType::System,
                None,
                None,
                serde_json::json!({ "round": facts.round_no }),
                &format!("{task_id}:expired"),
                &now,
            )
            .await?;
            update_order_projection_tx(
                &mut transaction,
                tenant_id,
                &facts.order_id,
                "expired",
                None,
                None,
                &now,
            )
            .await?;
        }
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit offer expiry", e))?;

        if expired_terminal && profile == DispatchProfile::Instant {
            // Open (not execute) the refund request; the existing refund
            // center approval path decides the money movement.
            let gross: i128 = facts.amount_minor.trim().parse().unwrap_or(0);
            if gross > 0 {
                let amount_major = dispatch_minor_to_major(&gross.to_string());
                if let Ok(amount) = CommerceMoney::new(&amount_major) {
                    if let Ok(mut command) = CreateOrderRefundRequestCommand::new(
                        tenant_id,
                        facts.requester_org_id.as_deref(),
                        &facts.requester_user_id,
                        &sdkwork_utils_rust::uuid(),
                        &facts.order_id,
                        AccountValueAssetCode::Cash,
                        amount,
                        &facts.currency,
                        &format!("dispatch-expired:{task_id}"),
                    ) {
                        command.reason_code = Some("dispatch_unassigned".to_owned());
                        command.reason_detail =
                            Some("no worker accepted the dispatch task".to_owned());
                        if let Err(error) = PostgresCommerceRechargeStore::new(self.pool.clone())
                            .create_order_refund_request(command)
                            .await
                        {
                            tracing::error!(
                                target = "order.dispatch",
                                task_id = %task_id,
                                error = ?error,
                                "expired instant task refund request creation failed; operator retry required"
                            );
                        }
                    }
                }
            }
        }
        Ok(true)
    }

    async fn tick_reassigning(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<i64, CommerceServiceError> {
        let tenant_clause = scheduler_tenant_clause("tenant_id", "$2", tenant_filter);
        let sql = format!(
            r#"
            SELECT id, tenant_id FROM commerce_dispatch_task
            WHERE status = 'reassigning' {tenant_clause}
            ORDER BY updated_at ASC, id ASC LIMIT $1
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list reassigning dispatch tasks", e))?;
        let mut published = 0_i64;
        for row in &rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "id");
            match self.publish_reassigning_task(&tenant_id, &task_id).await {
                Ok(true) => published += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(
                        target = "order.dispatch",
                        task_id = %task_id,
                        error = ?error,
                        "dispatch reassign publish failed; skipping"
                    );
                }
            }
        }
        Ok(published)
    }

    async fn publish_reassigning_task(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin reassign publish", e))?;
        let facts = match self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
        {
            Some(facts) => facts,
            None => {
                let _ = transaction.rollback().await;
                return Ok(false);
            }
        };
        if facts.status != "reassigning" {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        let profile = if facts.profile == "professional" {
            DispatchProfile::Professional
        } else {
            DispatchProfile::Instant
        };
        if facts.round_no >= facts.max_rounds {
            sqlx::query(
                "UPDATE commerce_dispatch_task SET status = 'expired', version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'reassigning'",
            )
            .bind(tenant_id)
            .bind(task_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("expire reassigned task", e))?;
            insert_event_tx(
                &mut transaction,
                tenant_id,
                task_id,
                "dispatch.expired",
                Some("reassigning"),
                "expired",
                DispatchActorType::System,
                None,
                None,
                serde_json::json!({ "reason": "release_rounds_exhausted" }),
                &format!("{task_id}:expired:release"),
                &now,
            )
            .await?;
            update_order_projection_tx(
                &mut transaction,
                tenant_id,
                &facts.order_id,
                "expired",
                None,
                None,
                &now,
            )
            .await?;
            transaction
                .commit()
                .await
                .map_err(|e| map_sqlx_store_error("commit reassign expire", e))?;
            return Ok(true);
        }
        let policy = load_policy_facts(
            &mut transaction,
            tenant_id,
            facts.requester_org_id.as_deref(),
            &facts.service_type,
            profile,
        )
        .await?;
        let next_mode = if profile == DispatchProfile::Instant {
            "grab".to_owned()
        } else {
            "assign".to_owned()
        };
        let offer_expires_at = timestamps_after_seconds(&now, i64::from(policy.offer_ttl_seconds));
        sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'offering', mode = $3, round_no = $4, offer_expires_at = CAST($5 AS TIMESTAMPTZ),
                version = version + 1, updated_at = CAST($5 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'reassigning'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&next_mode)
        .bind(facts.round_no + 1)
        .bind(&offer_expires_at)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("publish reassigned task", e))?;
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.published",
            Some("reassigning"),
            "offering",
            DispatchActorType::System,
            None,
            None,
            serde_json::json!({ "round": facts.round_no + 1, "mode": next_mode }),
            &format!("{task_id}:published:{}", facts.round_no + 1),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "offering",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit reassign publish", e))?;
        Ok(true)
    }

    async fn tick_publish_pending(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let tenant_clause = scheduler_tenant_clause("tenant_id", "$3", tenant_filter);
        let sql = format!(
            r#"
            SELECT id, tenant_id FROM commerce_dispatch_task
            WHERE status = 'pending'
              {tenant_clause}
              AND COALESCE((policy_snapshot_json::jsonb ->> 'templateMissing')::boolean, false) = false
              AND COALESCE((policy_snapshot_json::jsonb ->> 'snapshotInvalid')::boolean, false) = false
              AND COALESCE((policy_snapshot_json::jsonb ->> 'claimConflict')::boolean, false) = false
              AND (scheduled_at IS NULL OR scheduled_at <= CAST($1 AS TIMESTAMPTZ)
                   + (COALESCE((policy_snapshot_json::jsonb ->> 'publishLeadSeconds')::int, 0) * INTERVAL '1 second'))
            ORDER BY COALESCE(scheduled_at, created_at) ASC, id ASC
            LIMIT $2
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(&now)
            .bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list pending dispatch tasks", e))?;
        let mut published = 0_i64;
        for row in &rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "id");
            match self.publish_pending_task(&tenant_id, &task_id).await {
                Ok(true) => published += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(
                        target = "order.dispatch",
                        task_id = %task_id,
                        error = ?error,
                        "dispatch pending publish failed; skipping"
                    );
                }
            }
        }
        Ok(published)
    }

    async fn publish_pending_task(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin pending publish", e))?;
        let facts = match self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
        {
            Some(facts) => facts,
            None => {
                let _ = transaction.rollback().await;
                return Ok(false);
            }
        };
        if facts.status != "pending" {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        if facts.profile == "professional" {
            let stage_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM commerce_dispatch_task_stage WHERE tenant_id = $1 AND task_id = $2",
            )
            .bind(tenant_id)
            .bind(task_id)
            .fetch_one(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("count task stages on publish", e))?;
            if stage_count == 0 {
                let _ = transaction.rollback().await;
                return Ok(false);
            }
        }
        let profile = if facts.profile == "professional" {
            DispatchProfile::Professional
        } else {
            DispatchProfile::Instant
        };
        let policy = load_policy_facts(
            &mut transaction,
            tenant_id,
            facts.requester_org_id.as_deref(),
            &facts.service_type,
            profile,
        )
        .await?;
        let ttl = if facts.mode == "assign" || facts.mode == "auto" {
            policy.assign_ttl_seconds
        } else {
            policy.offer_ttl_seconds
        };
        let offer_expires_at = timestamps_after_seconds(&now, i64::from(ttl));
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_task SET
                status = 'offering', offer_expires_at = CAST($3 AS TIMESTAMPTZ),
                version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ)
            WHERE tenant_id = $1 AND id = $2 AND status = 'pending'
            "#,
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&offer_expires_at)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("publish pending dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        if profile == DispatchProfile::Professional && facts.mode == "assign" {
            let snapshot = snapshot_policy(&facts);
            let restrict_org = if snapshot.restrict_to_merchant_org {
                snapshot.merchant_organization_id.clone()
            } else {
                None
            };
            if let Some((worker_id, _, worker_org)) = pick_candidate_worker(
                &mut transaction,
                tenant_id,
                &facts.service_type,
                &facts.requester_user_id,
                restrict_org.as_deref(),
                snapshot.min_credit_score,
                &snapshot.required_credential_types,
                snapshot.max_concurrent_tasks,
            )
            .await?
            {
                let offer_id = sdkwork_utils_rust::uuid();
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_offer (
                        id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                        channel, status, expires_at, created_at, updated_at)
                    VALUES ($1, $2, $3, $4, $5, $6, $7, 'push', 'offered', CAST($8 AS TIMESTAMPTZ),
                            CAST($9 AS TIMESTAMPTZ), CAST($9 AS TIMESTAMPTZ))
                    ON CONFLICT (tenant_id, task_id, worker_id, round_no) DO NOTHING
                    "#,
                )
                .bind(&offer_id)
                .bind(tenant_id)
                .bind(task_id)
                .bind(format!(
                    "OF{}",
                    &offer_id.replace('-', "")[..10.min(offer_id.len())]
                ))
                .bind(facts.round_no)
                .bind(&worker_id)
                .bind(&worker_org)
                .bind(&offer_expires_at)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert scheduled publish offer", e))?;
            }
        }
        if facts.mode == "auto" {
            let snapshot = snapshot_policy(&facts);
            let restrict_org = if snapshot.restrict_to_merchant_org {
                snapshot.merchant_organization_id.clone()
            } else {
                None
            };
            let geo_row = sqlx::query(
                "SELECT CAST(pickup_lat AS TEXT) AS pickup_lat, CAST(pickup_lng AS TEXT) AS pickup_lng, service_region_code FROM commerce_dispatch_task WHERE tenant_id = $1 AND id = $2",
            )
            .bind(tenant_id)
            .bind(task_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("load task geo for auto publish", e))?;
            let center = geo_row.as_ref().and_then(|row| {
                let lat: f64 = optional_cell(row, "pickup_lat")?.trim().parse().ok()?;
                let lng: f64 = optional_cell(row, "pickup_lng")?.trim().parse().ok()?;
                Some((lat, lng))
            });
            let region = if profile == DispatchProfile::Professional {
                geo_row
                    .as_ref()
                    .and_then(|row| optional_cell(row, "service_region_code"))
            } else {
                None
            };
            let radius = if center.is_some() && policy.radius_meters > 0 {
                Some(f64::from(policy.radius_meters))
            } else {
                None
            };
            if let Some(candidate) = pick_scored_candidate(
                &mut transaction,
                tenant_id,
                &facts.service_type,
                profile,
                &facts.requester_user_id,
                restrict_org.as_deref(),
                snapshot.min_credit_score,
                &snapshot.required_credential_types,
                snapshot.max_concurrent_tasks,
                center,
                radius,
                region.as_deref(),
                &[],
                &now,
            )
            .await?
            {
                let offer_id = sdkwork_utils_rust::uuid();
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_offer (
                        id, tenant_id, task_id, offer_no, round_no, worker_id, worker_org_id,
                        channel, status, score, score_breakdown_json, expires_at,
                        created_at, updated_at)
                    VALUES ($1, $2, $3, $4, $5, $6, $7, 'push', 'offered', $8, $9,
                            CAST($10 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ))
                    ON CONFLICT (tenant_id, task_id, worker_id, round_no) DO NOTHING
                    "#,
                )
                .bind(&offer_id)
                .bind(tenant_id)
                .bind(task_id)
                .bind(format!("OF{}", &offer_id.replace('-', "")[..10.min(offer_id.len())]))
                .bind(facts.round_no)
                .bind(&candidate.worker.id)
                .bind(&candidate.worker.organization_id)
                .bind(candidate.score)
                .bind(serde_json::to_string(&candidate.breakdown).unwrap_or_else(|_| "{}".to_owned()))
                .bind(&offer_expires_at)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert auto publish offer", e))?;
            }
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.published",
            Some("pending"),
            "offering",
            DispatchActorType::System,
            None,
            None,
            serde_json::json!({ "round": facts.round_no }),
            &format!("{task_id}:published:{}", facts.round_no),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "offering",
            None,
            None,
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit pending publish", e))?;
        Ok(true)
    }

    async fn tick_stage_deadlines(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<(i64, i64), CommerceServiceError> {
        let now = now_ts();
        // Due soon: inside the policy warning window but not yet overdue.
        let tenant_clause = scheduler_tenant_clause("s.tenant_id", "$3", tenant_filter);
        let sql = format!(
            r#"
            SELECT s.id AS stage_id, s.task_id, s.tenant_id
            FROM commerce_dispatch_task_stage s
            JOIN commerce_dispatch_task t ON t.id = s.task_id AND t.tenant_id = s.tenant_id
            WHERE s.status IN ('active', 'blocked', 'submitted')
              AND s.due_at IS NOT NULL
              AND s.due_at > CAST($1 AS TIMESTAMPTZ)
              AND s.due_at <= CAST($1 AS TIMESTAMPTZ)
                  + (COALESCE((t.policy_snapshot_json::jsonb ->> 'stageOverdueWarnHours')::int, 48) * INTERVAL '1 hour')
              {tenant_clause}
            ORDER BY s.due_at ASC, s.id ASC
            LIMIT $2
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(&now)
            .bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let due_soon_rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list due-soon stages", e))?;
        let mut due_soon = 0_i64;
        for row in &due_soon_rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "task_id");
            let stage_id = string_cell(row, "stage_id");
            if self
                .insert_stage_deadline_event(
                    &tenant_id,
                    &task_id,
                    &stage_id,
                    "dispatch.stage.due_soon",
                    &format!("stage-due:{stage_id}"),
                )
                .await?
            {
                due_soon += 1;
            }
        }
        let tenant_clause = scheduler_tenant_clause("s.tenant_id", "$3", tenant_filter);
        let sql = format!(
            r#"
            SELECT s.id AS stage_id, s.task_id, s.tenant_id
            FROM commerce_dispatch_task_stage s
            WHERE s.status IN ('active', 'blocked', 'submitted')
              AND s.due_at IS NOT NULL AND s.due_at <= CAST($1 AS TIMESTAMPTZ)
              {tenant_clause}
            ORDER BY s.due_at ASC, s.id ASC
            LIMIT $2
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(&now)
            .bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let overdue_rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list overdue stages", e))?;
        let mut overdue = 0_i64;
        for row in &overdue_rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "task_id");
            let stage_id = string_cell(row, "stage_id");
            if self
                .insert_stage_deadline_event(
                    &tenant_id,
                    &task_id,
                    &stage_id,
                    "dispatch.stage.overdue",
                    &format!("stage-overdue:{stage_id}"),
                )
                .await?
            {
                overdue += 1;
            }
        }
        Ok((due_soon, overdue))
    }

    async fn insert_stage_deadline_event(
        &self,
        tenant_id: &str,
        task_id: &str,
        stage_id: &str,
        event_type: &str,
        idempotency_key: &str,
    ) -> Result<bool, CommerceServiceError> {
        let now = now_ts();
        let event_id = sdkwork_utils_rust::uuid();
        let inserted = sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_event (
                id, tenant_id, task_id, event_no, event_type, from_status, to_status,
                actor_type, actor_id, message, payload_json, idempotency_key, created_at)
            VALUES ($1, $2, $3, $4, $5, NULL, 'in_service', 'system', NULL, NULL, $6, $7, CAST($8 AS TIMESTAMPTZ))
            ON CONFLICT (tenant_id, idempotency_key) DO NOTHING
            "#,
        )
        .bind(&event_id)
        .bind(tenant_id)
        .bind(task_id)
        .bind(format!("DE{}", &event_id.replace('-', "")[..12.min(event_id.len())]))
        .bind(event_type)
        .bind(serde_json::json!({ "stageId": stage_id }).to_string())
        .bind(idempotency_key)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("insert stage deadline event", e))?
        .rows_affected();
        Ok(inserted > 0)
    }

    async fn tick_auto_confirm_stages(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let tenant_clause = scheduler_tenant_clause("s.tenant_id", "$3", tenant_filter);
        let sql = format!(
            r#"
            SELECT s.id AS stage_id, s.task_id, s.tenant_id
            FROM commerce_dispatch_task_stage s
            JOIN commerce_dispatch_task t ON t.id = s.task_id AND t.tenant_id = s.tenant_id
            JOIN commerce_dispatch_stage_template tpl
              ON tpl.tenant_id = s.tenant_id AND tpl.service_type = t.service_type
             AND tpl.version = COALESCE((t.policy_snapshot_json::jsonb ->> 'templateVersion')::int, -1)
            JOIN commerce_dispatch_stage_template_item i
              ON i.template_id = tpl.id AND i.stage_code = s.stage_code
            WHERE s.status = 'submitted' AND i.auto_confirm_days IS NOT NULL
              AND s.submitted_at IS NOT NULL
              AND s.submitted_at + (i.auto_confirm_days * INTERVAL '1 day') <= CAST($1 AS TIMESTAMPTZ)
              {tenant_clause}
            ORDER BY s.submitted_at ASC, s.id ASC
            LIMIT $2
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(&now)
            .bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list auto-confirmable stages", e))?;
        let mut confirmed = 0_i64;
        for row in &rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "task_id");
            let stage_id = string_cell(row, "stage_id");
            match self
                .confirm_stage_inner(
                    &tenant_id,
                    &task_id,
                    &stage_id,
                    DispatchActorType::System,
                    "system",
                )
                .await
            {
                Ok(()) => confirmed += 1,
                Err(error) => {
                    tracing::error!(
                        target = "order.dispatch",
                        stage_id = %stage_id,
                        error = ?error,
                        "stage auto-confirm failed; skipping"
                    );
                }
            }
        }
        Ok(confirmed)
    }

    async fn tick_auto_complete(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let tenant_clause = scheduler_tenant_clause("tenant_id", "$3", tenant_filter);
        let sql = format!(
            r#"
            SELECT id, tenant_id FROM commerce_dispatch_task
            WHERE profile = 'instant' AND status = 'delivered'
              AND delivered_at IS NOT NULL
              AND delivered_at <= CAST($1 AS TIMESTAMPTZ) - INTERVAL '24 hours'
              {tenant_clause}
            ORDER BY delivered_at ASC, id ASC
            LIMIT $2
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(&now)
            .bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list auto-completable tasks", e))?;
        let mut completed = 0_i64;
        for row in &rows {
            let tenant_id = string_cell(row, "tenant_id");
            let task_id = string_cell(row, "id");
            match self.auto_complete_task(&tenant_id, &task_id).await {
                Ok(true) => completed += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(
                        target = "order.dispatch",
                        task_id = %task_id,
                        error = ?error,
                        "dispatch auto-complete failed; skipping"
                    );
                }
            }
        }
        Ok(completed)
    }

    async fn auto_complete_task(
        &self,
        tenant_id: &str,
        task_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let now = now_ts();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|e| map_sqlx_store_error("begin auto-complete", e))?;
        let facts = match self
            .load_task_facts_in_tx(&mut transaction, tenant_id, task_id)
            .await?
        {
            Some(facts) => facts,
            None => {
                let _ = transaction.rollback().await;
                return Ok(false);
            }
        };
        let updated = sqlx::query(
            "UPDATE commerce_dispatch_task SET status = 'completed', completed_at = CAST($3 AS TIMESTAMPTZ), version = version + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'delivered'",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("auto-complete dispatch task", e))?
        .rows_affected();
        if updated == 0 {
            let _ = transaction.rollback().await;
            return Ok(false);
        }
        let earning_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM commerce_dispatch_earning WHERE tenant_id = $1 AND task_id = $2",
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_one(&mut *transaction)
        .await
        .map_err(|e| map_sqlx_store_error("count earnings on auto-complete", e))?;
        if earning_count == 0 {
            if let Some(worker_id) = &facts.assigned_worker_id {
                let gross: i128 = facts.amount_minor.trim().parse().unwrap_or(0);
                let (fee, net) = split_dispatch_amount(gross, facts.commission_rate_bp);
                let available_at = timestamps_after_seconds(&now, 7 * 86_400);
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_earning (
                        id, tenant_id, task_id, order_id, worker_id, gross_amount_minor,
                        platform_fee_minor, net_amount_minor, currency, status,
                        available_at, dispute_deadline_at, created_at, updated_at)
                    VALUES ($1, $2, $3, $4, $5, CAST($6 AS NUMERIC), CAST($7 AS NUMERIC),
                            CAST($8 AS NUMERIC), $9, 'pending', CAST($10 AS TIMESTAMPTZ),
                            CAST($10 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ), CAST($11 AS TIMESTAMPTZ))
                    "#,
                )
                .bind(sdkwork_utils_rust::uuid())
                .bind(tenant_id)
                .bind(task_id)
                .bind(&facts.order_id)
                .bind(worker_id)
                .bind(gross.to_string())
                .bind(fee.to_string())
                .bind(net.to_string())
                .bind(&facts.currency)
                .bind(&available_at)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .map_err(|e| map_sqlx_store_error("insert auto-complete earning", e))?;
            }
        }
        if let Some(worker_id) = &facts.assigned_worker_id {
            sqlx::query(
                "UPDATE commerce_dispatch_worker SET completed_count = completed_count + 1, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2",
            )
            .bind(tenant_id)
            .bind(worker_id)
            .bind(&now)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_sqlx_store_error("count auto-completed task", e))?;
        }
        insert_event_tx(
            &mut transaction,
            tenant_id,
            task_id,
            "dispatch.completed",
            Some("delivered"),
            "completed",
            DispatchActorType::System,
            None,
            None,
            serde_json::json!({ "auto": true }),
            &format!("{task_id}:completed"),
            &now,
        )
        .await?;
        update_order_projection_tx(
            &mut transaction,
            tenant_id,
            &facts.order_id,
            "completed",
            Some("completed"),
            Some("fulfilled"),
            &now,
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|e| map_sqlx_store_error("commit auto-complete", e))?;
        Ok(true)
    }

    async fn tick_expire_credentials(&self, batch: i64) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_worker_credential
            SET status = 'expired', updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE id IN (
                SELECT id FROM commerce_dispatch_worker_credential
                WHERE status IN ('verified', 'pending')
                  AND expires_at IS NOT NULL AND expires_at <= CAST($1 AS TIMESTAMPTZ)
                ORDER BY expires_at ASC, id ASC
                LIMIT $2)
            "#,
        )
        .bind(&now)
        .bind(batch.clamp(1, 500))
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("expire dispatch credentials", e))?
        .rows_affected();
        Ok(updated as i64)
    }

    async fn tick_activate_earnings(&self, batch: i64) -> Result<i64, CommerceServiceError> {
        let now = now_ts();
        let updated = sqlx::query(
            r#"
            UPDATE commerce_dispatch_earning
            SET status = 'available', updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE id IN (
                SELECT id FROM commerce_dispatch_earning
                WHERE status = 'pending' AND available_at IS NOT NULL
                  AND available_at <= CAST($1 AS TIMESTAMPTZ)
                ORDER BY available_at ASC, id ASC
                LIMIT $2)
            "#,
        )
        .bind(&now)
        .bind(batch.clamp(1, 500))
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("activate due dispatch earnings", e))?
        .rows_affected();
        Ok(updated as i64)
    }

    /// Earnings ready for ledger credit (host scheduler settles each through
    /// `AccountValueLedgerPort` then marks it settled).
    pub async fn list_settleable_earnings(
        &self,
        tenant_filter: Option<&str>,
        batch: i64,
    ) -> Result<Vec<EarningSettlementRow>, CommerceServiceError> {
        let tenant_clause = scheduler_tenant_clause("e.tenant_id", "$2", tenant_filter);
        let sql = format!(
            r#"
            SELECT e.id AS earning_id, e.tenant_id, w.user_id AS worker_user_id,
                   w.organization_id AS worker_organization_id,
                   CAST(e.net_amount_minor AS TEXT) AS net_amount_minor,
                   e.currency, e.order_id
            FROM commerce_dispatch_earning e
            JOIN commerce_dispatch_worker w ON w.id = e.worker_id AND w.tenant_id = e.tenant_id
            WHERE e.status = 'available'
              {tenant_clause}
            ORDER BY e.available_at ASC NULLS FIRST, e.id ASC
            LIMIT $1
            "#
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).bind(batch.clamp(1, 500));
        if let Some(tenant_filter) = tenant_filter {
            query = query.bind(tenant_filter);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list settleable dispatch earnings", e))?;
        Ok(rows
            .iter()
            .map(|row| EarningSettlementRow {
                earning_id: string_cell(row, "earning_id"),
                tenant_id: string_cell(row, "tenant_id"),
                worker_user_id: string_cell(row, "worker_user_id"),
                worker_organization_id: string_cell(row, "worker_organization_id"),
                net_amount_minor: string_cell(row, "net_amount_minor"),
                currency: string_cell(row, "currency"),
                order_id: string_cell(row, "order_id"),
            })
            .collect())
    }

    pub async fn mark_earning_settled(
        &self,
        tenant_id: &str,
        earning_id: &str,
        account_entry_id: Option<&str>,
    ) -> Result<bool, CommerceServiceError> {
        let now = now_ts();
        let updated = sqlx::query(
            "UPDATE commerce_dispatch_earning SET status = 'settled', settled_at = CAST($3 AS TIMESTAMPTZ), account_entry_id = $4, updated_at = CAST($3 AS TIMESTAMPTZ) WHERE tenant_id = $1 AND id = $2 AND status = 'available'",
        )
        .bind(tenant_id)
        .bind(earning_id)
        .bind(&now)
        .bind(account_entry_id)
        .execute(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("mark dispatch earning settled", e))?
        .rows_affected();
        Ok(updated > 0)
    }
}

fn normalized_dispatch_organization(organization_id: Option<&str>) -> &str {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("0")
}

impl PostgresDispatchRepository {
    /// True when the task belongs to the resolved login organization scope.
    pub async fn task_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        task_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_dispatch_task WHERE tenant_id = $1 AND id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(task_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch task organization scope", e))
    }

    pub async fn worker_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        worker_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_dispatch_worker WHERE tenant_id = $1 AND id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(worker_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch worker organization scope", e))
    }

    pub async fn worker_user_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch worker user organization scope", e))
    }

    pub async fn credential_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        credential_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            r#"
            SELECT EXISTS(
                SELECT 1
                FROM commerce_dispatch_worker_credential c
                JOIN commerce_dispatch_worker w
                  ON w.tenant_id = c.tenant_id AND w.id = c.worker_id
                WHERE c.tenant_id = $1 AND c.id = $2
                  AND w.organization_id = CAST($3 AS TEXT)
            )
            "#,
        )
        .bind(tenant_id)
        .bind(credential_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch credential organization scope", e))
    }

    pub async fn earning_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        earning_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            r#"
            SELECT EXISTS(
                SELECT 1
                FROM commerce_dispatch_earning e
                JOIN commerce_dispatch_worker w
                  ON w.tenant_id = e.tenant_id AND w.id = e.worker_id
                JOIN commerce_dispatch_task t
                  ON t.tenant_id = e.tenant_id AND t.id = e.task_id
                WHERE e.tenant_id = $1 AND e.id = $2
                  AND w.organization_id = CAST($3 AS TEXT)
                  AND t.organization_id = CAST($3 AS TEXT)
            )
            "#,
        )
        .bind(tenant_id)
        .bind(earning_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch earning organization scope", e))
    }

    pub async fn policy_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        policy_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_dispatch_policy WHERE tenant_id = $1 AND id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(policy_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch policy organization scope", e))
    }

    pub async fn stage_template_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        template_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_dispatch_stage_template WHERE tenant_id = $1 AND id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(template_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check dispatch template organization scope", e))
    }

    pub async fn order_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        order_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_order WHERE tenant_id = $1 AND id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(order_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check order organization scope", e))
    }

    pub async fn demand_claim_in_organization(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        claim_id: &str,
    ) -> Result<bool, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM commerce_demand_claim WHERE tenant_id = $1 AND id = $2 AND organization_id = CAST($3 AS TEXT))",
        )
        .bind(tenant_id)
        .bind(claim_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("check demand claim organization scope", e))
    }

    pub async fn find_task_for_viewer_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        task_id: &str,
        viewer_user_id: &str,
    ) -> Result<Option<DispatchTaskView>, CommerceServiceError> {
        if !self
            .task_in_organization(tenant_id, organization_id, task_id)
            .await?
        {
            return Ok(None);
        }
        self.find_task_for_viewer(tenant_id, task_id, viewer_user_id)
            .await
    }

    pub async fn find_task_any_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        task_id: &str,
    ) -> Result<Option<DispatchTaskView>, CommerceServiceError> {
        if !self
            .task_in_organization(tenant_id, organization_id, task_id)
            .await?
        {
            return Ok(None);
        }
        self.find_task_any(tenant_id, task_id).await
    }

    pub async fn list_events_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        task_id: &str,
        limit: i64,
    ) -> Result<Vec<DispatchEventView>, CommerceServiceError> {
        if !self
            .task_in_organization(tenant_id, organization_id, task_id)
            .await?
        {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        self.list_events(tenant_id, task_id, limit).await
    }

    pub async fn list_stages_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        task_id: &str,
        user_id: &str,
    ) -> Result<Vec<DispatchStageView>, CommerceServiceError> {
        if !self
            .task_in_organization(tenant_id, organization_id, task_id)
            .await?
        {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        self.list_stages(tenant_id, task_id, user_id).await
    }

    pub async fn list_materials_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        task_id: &str,
        user_id: &str,
    ) -> Result<Vec<DispatchMaterialView>, CommerceServiceError> {
        if !self
            .task_in_organization(tenant_id, organization_id, task_id)
            .await?
        {
            return Err(CommerceServiceError::not_found("dispatch task not found"));
        }
        self.list_materials(tenant_id, task_id, user_id).await
    }

    async fn find_worker_id_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<Option<String>, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let row = sqlx::query(
            "SELECT id FROM commerce_dispatch_worker WHERE tenant_id = $1 AND user_id = $2 AND organization_id = CAST($3 AS TEXT)",
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(org)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find scoped dispatch worker id", e))?;
        Ok(row.and_then(|row| row.try_get::<String, _>("id").ok()))
    }

    async fn load_worker_any_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<Option<WorkerRowFull>, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let row = sqlx::query(
            r#"
            SELECT id, user_id, organization_id, status, service_types, credit_score, capacity
            FROM commerce_dispatch_worker
            WHERE tenant_id = $1 AND user_id = $2 AND organization_id = CAST($3 AS TEXT)
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(org)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("load scoped dispatch worker", e))?;
        Ok(row.map(|row| WorkerRowFull {
            id: string_cell(&row, "id"),
            user_id: string_cell(&row, "user_id"),
            organization_id: string_cell(&row, "organization_id"),
            status: string_cell(&row, "status"),
            service_types: row
                .try_get::<Vec<String>, _>("service_types")
                .unwrap_or_default(),
            credit_score: row.try_get::<i32, _>("credit_score").unwrap_or(100),
            capacity: row.try_get::<i32, _>("capacity").unwrap_or(1),
        }))
    }

    pub async fn find_worker_view_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<Option<DispatchWorkerView>, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let row = sqlx::query(
            r#"
            SELECT id, user_id, organization_id, worker_no, status, service_types,
                   service_area_codes, CAST(rating AS TEXT) AS rating, completed_count,
                   cancel_count, decline_count, credit_score, capacity, online_status,
                   CAST(last_lat AS TEXT) AS last_lat, CAST(last_lng AS TEXT) AS last_lng,
                   TO_CHAR(last_heartbeat_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS last_heartbeat_at,
                   TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS verified_at,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_worker
            WHERE tenant_id = $1 AND user_id = $2 AND organization_id = CAST($3 AS TEXT)
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(org)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("find scoped dispatch worker view", e))?;
        Ok(row.map(|row| map_worker_view(&row)))
    }

    pub async fn list_tasks_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        viewer_user_id: &str,
        role: DispatchViewerRole,
        status_filter: Option<&str>,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
        order_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchTaskView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        if role == DispatchViewerRole::Worker {
            let Some(worker_id) = self
                .find_worker_id_scoped(tenant_id, organization_id, viewer_user_id)
                .await?
            else {
                return Ok((Vec::new(), 0));
            };
            let where_clause = r#"
                t.tenant_id = $1 AND t.organization_id = CAST($7 AS TEXT)
                AND t.assigned_worker_id = $2
                AND ($3::text IS NULL OR t.status = ANY(string_to_array($3, ',')))
                AND ($4::text IS NULL OR t.profile = $4)
                AND ($5::text IS NULL OR t.service_type = $5)
                AND ($6::text IS NULL OR t.order_id = $6)
            "#;
            let list_sql = format!(
                "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $8 OFFSET $9"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
                .bind(tenant_id)
                .bind(&worker_id)
                .bind(status_filter)
                .bind(profile_filter)
                .bind(service_type_filter)
                .bind(order_id_filter)
                .bind(org)
                .bind(page_size)
                .bind(offset)
                .fetch_all(&self.pool)
                .await
                .map_err(|e| map_sqlx_store_error("list scoped dispatch tasks (worker)", e))?;
            let count_sql = format!(
                "SELECT COUNT(*) AS total_items FROM commerce_dispatch_task t WHERE {where_clause}"
            );
            let total = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
                .bind(tenant_id)
                .bind(&worker_id)
                .bind(status_filter)
                .bind(profile_filter)
                .bind(service_type_filter)
                .bind(order_id_filter)
                .bind(org)
                .fetch_one(&self.pool)
                .await
                .map_err(|e| map_sqlx_store_error("count scoped dispatch tasks (worker)", e))?
                .try_get::<i64, _>("total_items")
                .unwrap_or_default();
            return Ok((
                rows.iter()
                    .map(|row| map_task_view(row, viewer_user_id))
                    .collect(),
                total,
            ));
        }
        let where_clause = r#"
            t.tenant_id = $1 AND t.organization_id = CAST($7 AS TEXT)
            AND t.requester_user_id = $2
            AND ($3::text IS NULL OR t.status = ANY(string_to_array($3, ',')))
            AND ($4::text IS NULL OR t.profile = $4)
            AND ($5::text IS NULL OR t.service_type = $5)
            AND ($6::text IS NULL OR t.order_id = $6)
        "#;
        let list_sql = format!(
            "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $8 OFFSET $9"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(viewer_user_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(org)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list scoped dispatch tasks (requester)", e))?;
        let count_sql = format!(
            "SELECT COUNT(*) AS total_items FROM commerce_dispatch_task t WHERE {where_clause}"
        );
        let total = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(viewer_user_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(org)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count scoped dispatch tasks (requester)", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        Ok((
            rows.iter()
                .map(|row| map_task_view(row, viewer_user_id))
                .collect(),
            total,
        ))
    }

    pub async fn task_statistics_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        viewer_user_id: &str,
        role: DispatchViewerRole,
    ) -> Result<DispatchTaskStatisticsView, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let (predicate, param2): (&str, String) = match role {
            DispatchViewerRole::Worker => {
                let Some(worker_id) = self
                    .find_worker_id_scoped(tenant_id, organization_id, viewer_user_id)
                    .await?
                else {
                    return Ok(DispatchTaskStatisticsView::default());
                };
                (
                    "tenant_id = $1 AND organization_id = CAST($3 AS TEXT) AND assigned_worker_id = $2",
                    worker_id,
                )
            }
            _ => (
                "tenant_id = $1 AND organization_id = CAST($3 AS TEXT) AND requester_user_id = $2",
                viewer_user_id.to_owned(),
            ),
        };
        let sql = format!(
            "SELECT status, COUNT(*) AS total_items FROM commerce_dispatch_task WHERE {predicate} GROUP BY status"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(tenant_id)
            .bind(&param2)
            .bind(org)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("scoped dispatch task statistics", e))?;
        let mut stats = DispatchTaskStatisticsView::default();
        for row in &rows {
            let status = string_cell(row, "status");
            let count = row.try_get::<i64, _>("total_items").unwrap_or_default();
            match status.as_str() {
                "pending" => stats.pending += count,
                "offering" | "reassigning" => stats.offering += count,
                "assigned" | "arrived" => stats.assigned += count,
                "in_service" => stats.in_service += count,
                "delivered" => stats.delivered += count,
                "completed" | "settled" => stats.completed += count,
                "cancelled" | "expired" => stats.closed += count,
                _ => {}
            }
            stats.total += count;
        }
        Ok(stats)
    }

    pub async fn list_my_offers_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<Vec<sdkwork_order_service::DispatchOfferView>, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let now = now_ts();
        let rows = sqlx::query(
            r#"
            SELECT o.id AS offer_id, o.task_id, o.round_no,
                   TO_CHAR(o.expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS expires_at,
                   TO_CHAR(o.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   t.dispatch_no, t.order_id, t.profile, t.service_type,
                   CAST(t.amount_minor AS TEXT) AS amount_minor,
                   CAST(t.worker_earning_minor AS TEXT) AS worker_earning_minor,
                   t.currency, t.pickup_address, t.service_region_code
            FROM commerce_dispatch_offer o
            JOIN commerce_dispatch_task t
              ON t.tenant_id = o.tenant_id AND t.id = o.task_id
            JOIN commerce_dispatch_worker w
              ON w.tenant_id = o.tenant_id AND w.id = o.worker_id
            WHERE o.tenant_id = $1 AND w.user_id = $2 AND o.status = 'offered'
              AND t.organization_id = CAST($4 AS TEXT)
              AND w.organization_id = CAST($4 AS TEXT)
              AND t.status = 'offering'
              AND (o.expires_at IS NULL OR o.expires_at > CAST($3 AS TIMESTAMPTZ))
            ORDER BY o.created_at DESC, o.id DESC
            LIMIT 50
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(&now)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped my dispatch offers", e))?;
        Ok(rows
            .iter()
            .map(|row| {
                let pickup_area = optional_cell(row, "pickup_address")
                    .and_then(|address| rough_area_label(&address))
                    .or_else(|| optional_cell(row, "service_region_code"));
                sdkwork_order_service::DispatchOfferView {
                    id: string_cell(row, "offer_id"),
                    task_id: string_cell(row, "task_id"),
                    dispatch_no: string_cell(row, "dispatch_no"),
                    order_id: string_cell(row, "order_id"),
                    profile: string_cell(row, "profile"),
                    service_type: string_cell(row, "service_type"),
                    amount: dispatch_minor_to_major(&string_cell(row, "amount_minor")),
                    worker_earning: dispatch_minor_to_major(&string_cell(
                        row,
                        "worker_earning_minor",
                    )),
                    currency: string_cell(row, "currency"),
                    pickup_area,
                    service_region_code: optional_cell(row, "service_region_code"),
                    round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
                    expires_at: optional_cell(row, "expires_at"),
                    created_at: string_cell(row, "created_at"),
                }
            })
            .collect())
    }

    pub async fn list_my_credentials_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<Vec<DispatchCredentialView>, CommerceServiceError> {
        let Some(worker) = self
            .load_worker_any_scoped(tenant_id, organization_id, user_id)
            .await?
        else {
            return Ok(Vec::new());
        };
        let rows = sqlx::query(CREDENTIAL_SELECT_BY_WORKER)
            .bind(tenant_id)
            .bind(&worker.id)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list scoped my dispatch credentials", e))?;
        Ok(rows.iter().map(map_credential_view).collect())
    }

    pub async fn list_credentials_review_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchCredentialView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(
            r#"
            SELECT c.id, c.worker_id, c.credential_type, c.cert_no, c.issuing_authority,
                   TO_CHAR(c.issued_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS issued_at,
                   TO_CHAR(c.expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS expires_at,
                   c.status, c.attachment_urls, c.verified_by,
                   TO_CHAR(c.verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS verified_at,
                   c.reject_reason,
                   TO_CHAR(c.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(c.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_worker_credential c
            JOIN commerce_dispatch_worker w
              ON w.tenant_id = c.tenant_id AND w.id = c.worker_id
            WHERE c.tenant_id = $1 AND c.status = 'pending'
              AND w.organization_id = CAST($4 AS TEXT)
            ORDER BY c.created_at DESC, c.id DESC
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(tenant_id)
        .bind(page_size)
        .bind(offset)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped credential review queue", e))?;
        let total: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)
            FROM commerce_dispatch_worker_credential c
            JOIN commerce_dispatch_worker w
              ON w.tenant_id = c.tenant_id AND w.id = c.worker_id
            WHERE c.tenant_id = $1 AND c.status = 'pending'
              AND w.organization_id = CAST($2 AS TEXT)
            "#,
        )
        .bind(tenant_id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count scoped credential review queue", e))?;
        Ok((rows.iter().map(map_credential_view).collect(), total))
    }

    pub async fn list_my_earnings_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchEarningView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let Some(worker) = self
            .load_worker_any_scoped(tenant_id, organization_id, user_id)
            .await?
        else {
            return Ok((Vec::new(), 0));
        };
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(
            r#"
            SELECT id, worker_id, task_id, stage_id, order_id, gross_amount_minor,
                   platform_fee_minor, net_amount_minor, currency, status, available_at,
                   dispute_deadline_at, settled_at, created_at, updated_at
            FROM (
                SELECT e.id, e.worker_id, e.task_id, e.stage_id, e.order_id,
                       CAST(e.gross_amount_minor AS TEXT) AS gross_amount_minor,
                       CAST(e.platform_fee_minor AS TEXT) AS platform_fee_minor,
                       CAST(e.net_amount_minor AS TEXT) AS net_amount_minor,
                       e.currency, e.status,
                       TO_CHAR(e.available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS available_at,
                       TO_CHAR(e.dispute_deadline_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS dispute_deadline_at,
                       TO_CHAR(e.settled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS settled_at,
                       TO_CHAR(e.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                       TO_CHAR(e.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
                FROM commerce_dispatch_earning e
                JOIN commerce_dispatch_task t
                  ON t.tenant_id = e.tenant_id AND t.id = e.task_id
                WHERE e.tenant_id = $1 AND e.worker_id = $2
                  AND t.organization_id = CAST($5 AS TEXT)
            ) scoped
            ORDER BY created_at DESC, id DESC
            LIMIT $3 OFFSET $4
            "#,
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .bind(page_size)
        .bind(offset)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped dispatch earnings", e))?;
        let total: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)
            FROM commerce_dispatch_earning e
            JOIN commerce_dispatch_task t
              ON t.tenant_id = e.tenant_id AND t.id = e.task_id
            WHERE e.tenant_id = $1 AND e.worker_id = $2
              AND t.organization_id = CAST($3 AS TEXT)
            "#,
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count scoped dispatch earnings", e))?;
        Ok((rows.iter().map(map_earning_view).collect(), total))
    }

    pub async fn earning_summary_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<sdkwork_order_service::DispatchEarningSummaryView, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let mut summary = sdkwork_order_service::DispatchEarningSummaryView {
            pending_amount: "0.00".to_owned(),
            available_amount: "0.00".to_owned(),
            frozen_amount: "0.00".to_owned(),
            settled_amount: "0.00".to_owned(),
            reversed_amount: "0.00".to_owned(),
            pending_count: 0,
            available_count: 0,
            settled_count: 0,
        };
        let Some(worker) = self
            .load_worker_any_scoped(tenant_id, organization_id, user_id)
            .await?
        else {
            return Ok(summary);
        };
        let rows = sqlx::query(
            r#"
            SELECT e.status, CAST(COALESCE(SUM(e.net_amount_minor), 0) AS TEXT) AS total_minor,
                   COUNT(*) AS cnt
            FROM commerce_dispatch_earning e
            JOIN commerce_dispatch_task t
              ON t.tenant_id = e.tenant_id AND t.id = e.task_id
            WHERE e.tenant_id = $1 AND e.worker_id = $2
              AND t.organization_id = CAST($3 AS TEXT)
            GROUP BY e.status
            "#,
        )
        .bind(tenant_id)
        .bind(&worker.id)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("scoped dispatch earning summary", e))?;
        for row in &rows {
            let total = dispatch_minor_to_major(&string_cell(row, "total_minor"));
            let count = row.try_get::<i64, _>("cnt").unwrap_or_default();
            match string_cell(row, "status").as_str() {
                "pending" => {
                    summary.pending_amount = total;
                    summary.pending_count = count;
                }
                "available" => {
                    summary.available_amount = total;
                    summary.available_count = count;
                }
                "frozen" => summary.frozen_amount = total,
                "settled" => {
                    summary.settled_amount = total;
                    summary.settled_count = count;
                }
                "reversed" => summary.reversed_amount = total,
                _ => {}
            }
        }
        Ok(summary)
    }

    pub async fn list_hall_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
        service_type_filter: Option<&str>,
        profile_filter: Option<&str>,
        lat: Option<f64>,
        lng: Option<f64>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchHallItemView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let worker = self
            .load_worker_any_scoped(tenant_id, organization_id, user_id)
            .await?;
        let Some(worker) = worker else {
            return Ok((Vec::new(), 0));
        };
        if worker.status != "active" {
            return Ok((Vec::new(), 0));
        }
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let has_geo = lat.is_some() && lng.is_some();
        let (delta_lat, delta_lng) = match (lat, lng) {
            (Some(lat), Some(_lng)) => {
                let radius_m = 10_000.0_f64;
                let dlat = radius_m / 111_320.0;
                let dlng = radius_m / (111_320.0 * lat.to_radians().cos().max(0.2));
                (dlat, dlng)
            }
            _ => (0.0, 0.0),
        };
        let distance_expr = if has_geo {
            "6371000 * acos(LEAST(1.0, GREATEST(-1.0, cos(radians($7)) * cos(radians(t.pickup_lat)) * cos(radians(t.pickup_lng) - radians($8)) + sin(radians($7)) * sin(radians(t.pickup_lat)))))"
        } else {
            "NULL::double precision"
        };
        let geo_filter = if has_geo {
            "AND t.pickup_lat IS NOT NULL AND t.pickup_lng IS NOT NULL \
             AND t.pickup_lat BETWEEN $7 - $9 AND $7 + $9 \
             AND t.pickup_lng BETWEEN $8 - $10 AND $8 + $10"
        } else {
            ""
        };
        let (limit_param, offset_param) = if has_geo { ("$11", "$12") } else { ("$7", "$8") };
        let list_sql = format!(
            r#"
            SELECT t.id, t.dispatch_no, t.profile, t.service_type, t.mode,
                   t.pickup_address, t.service_region_code,
                   CAST(t.amount_minor AS TEXT) AS amount_minor,
                   CAST(t.worker_earning_minor AS TEXT) AS worker_earning_minor,
                   t.currency, t.round_no,
                   TO_CHAR(t.offer_expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS offer_expires_at,
                   TO_CHAR(t.scheduled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS scheduled_at,
                   TO_CHAR(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   t.pickup_lat, t.pickup_lng,
                   {distance_expr} AS distance_m
            FROM commerce_dispatch_task t
            WHERE t.tenant_id = $1 AND t.organization_id = CAST($6 AS TEXT)
              AND t.status = 'offering' AND t.mode = 'grab'
              AND t.requester_user_id <> $2
              AND t.service_type = ANY($3::text[])
              AND ($4::text IS NULL OR t.service_type = $4)
              AND ($5::text IS NULL OR t.profile = $5)
              {geo_filter}
            ORDER BY {order_expr} t.created_at DESC, t.id DESC
            LIMIT {limit_param} OFFSET {offset_param}
            "#,
            order_expr = if has_geo { "distance_m ASC NULLS LAST," } else { "" },
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(user_id)
            .bind(&worker.service_types)
            .bind(service_type_filter)
            .bind(profile_filter)
            .bind(org);
        if has_geo {
            query = query
                .bind(lat.unwrap_or_default())
                .bind(lng.unwrap_or_default())
                .bind(delta_lat)
                .bind(delta_lng)
                .bind(page_size)
                .bind(offset);
        } else {
            query = query.bind(page_size).bind(offset);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list scoped dispatch hall", e))?;
        let count_geo_filter = if has_geo {
            "AND t.pickup_lat IS NOT NULL AND t.pickup_lat BETWEEN $7 - $9 AND $7 + $9 AND t.pickup_lng BETWEEN $8 - $10 AND $8 + $10"
        } else {
            ""
        };
        let count_sql = format!(
            r#"
            SELECT COUNT(*) AS total_items
            FROM commerce_dispatch_task t
            WHERE t.tenant_id = $1 AND t.organization_id = CAST($6 AS TEXT)
              AND t.status = 'offering' AND t.mode = 'grab'
              AND t.requester_user_id <> $2
              AND t.service_type = ANY($3::text[])
              AND ($4::text IS NULL OR t.service_type = $4)
              AND ($5::text IS NULL OR t.profile = $5)
              {count_geo_filter}
            "#
        );
        let mut count_query = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(user_id)
            .bind(&worker.service_types)
            .bind(service_type_filter)
            .bind(profile_filter)
            .bind(org);
        if has_geo {
            count_query = count_query
                .bind(lat.unwrap_or_default())
                .bind(lng.unwrap_or_default())
                .bind(delta_lat)
                .bind(delta_lng);
        }
        let total = count_query
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count scoped dispatch hall", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        let mut items = Vec::with_capacity(rows.len());
        for row in &rows {
            let distance_m = row.try_get::<Option<f64>, _>("distance_m").ok().flatten();
            let pickup_address = optional_cell(row, "pickup_address");
            let area = pickup_address
                .as_deref()
                .and_then(rough_area_label)
                .or_else(|| optional_cell(row, "service_region_code"));
            items.push(DispatchHallItemView {
                id: string_cell(row, "id"),
                dispatch_no: string_cell(row, "dispatch_no"),
                profile: string_cell(row, "profile"),
                service_type: string_cell(row, "service_type"),
                mode: string_cell(row, "mode"),
                pickup_area: area,
                distance_meters: distance_m.map(|value| value.round() as i64),
                amount: dispatch_minor_to_major(&string_cell(row, "amount_minor")),
                worker_earning: dispatch_minor_to_major(&string_cell(row, "worker_earning_minor")),
                currency: string_cell(row, "currency"),
                round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
                offer_expires_at: optional_cell(row, "offer_expires_at"),
                scheduled_at: optional_cell(row, "scheduled_at"),
                created_at: string_cell(row, "created_at"),
            });
        }
        Ok((items, total))
    }

    pub async fn hall_statistics_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        user_id: &str,
    ) -> Result<DispatchHallStatisticsView, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let worker = self
            .load_worker_any_scoped(tenant_id, organization_id, user_id)
            .await?;
        let Some(worker) = worker else {
            return Ok(DispatchHallStatisticsView::default());
        };
        if worker.status != "active" {
            return Ok(DispatchHallStatisticsView::default());
        }
        let now = now_ts();
        let row = sqlx::query(
            r#"
            SELECT COUNT(*) AS available,
                   COUNT(*) FILTER (WHERE offer_expires_at IS NOT NULL AND offer_expires_at <= CAST($3 AS TIMESTAMPTZ) + INTERVAL '60 seconds') AS urgent
            FROM commerce_dispatch_task
            WHERE tenant_id = $1 AND organization_id = CAST($5 AS TEXT)
              AND status = 'offering' AND mode = 'grab'
              AND requester_user_id <> $2
              AND service_type = ANY($4::text[])
            "#,
        )
        .bind(tenant_id)
        .bind(user_id)
        .bind(&now)
        .bind(&worker.service_types)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("scoped dispatch hall statistics", e))?;
        Ok(DispatchHallStatisticsView {
            available: row.try_get::<i64, _>("available").unwrap_or_default(),
            urgent: row.try_get::<i64, _>("urgent").unwrap_or_default(),
        })
    }

    pub async fn list_tasks_backend_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        status_filter: Option<&str>,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
        order_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchTaskView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let where_clause = r#"
            t.tenant_id = $1 AND t.organization_id = CAST($6 AS TEXT)
            AND ($2::text IS NULL OR t.status = ANY(string_to_array($2, ',')))
            AND ($3::text IS NULL OR t.profile = $3)
            AND ($4::text IS NULL OR t.service_type = $4)
            AND ($5::text IS NULL OR t.order_id = $5)
        "#;
        let list_sql = format!(
            "{TASK_SELECT} WHERE {where_clause} ORDER BY t.created_at DESC, t.id DESC LIMIT $7 OFFSET $8"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(list_sql.as_str()))
            .bind(tenant_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(org)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("list scoped dispatch tasks (backend)", e))?;
        let count_sql = format!(
            "SELECT COUNT(*) AS total_items FROM commerce_dispatch_task t WHERE {where_clause}"
        );
        let total = sqlx::query(sqlx::AssertSqlSafe(count_sql.as_str()))
            .bind(tenant_id)
            .bind(status_filter)
            .bind(profile_filter)
            .bind(service_type_filter)
            .bind(order_id_filter)
            .bind(org)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_sqlx_store_error("count scoped dispatch tasks (backend)", e))?
            .try_get::<i64, _>("total_items")
            .unwrap_or_default();
        Ok((
            rows.iter().map(|row| map_task_view(row, "")).collect(),
            total,
        ))
    }

    pub async fn list_workers_backend_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        status_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchWorkerView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(
            r#"
            SELECT id, user_id, organization_id, worker_no, status, service_types,
                   service_area_codes, CAST(rating AS TEXT) AS rating, completed_count,
                   cancel_count, decline_count, credit_score, capacity, online_status,
                   CAST(last_lat AS TEXT) AS last_lat, CAST(last_lng AS TEXT) AS last_lng,
                   TO_CHAR(last_heartbeat_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS last_heartbeat_at,
                   TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS verified_at,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_worker
            WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2)
              AND organization_id = CAST($5 AS TEXT)
            ORDER BY created_at DESC, id DESC
            LIMIT $3 OFFSET $4
            "#,
        )
        .bind(tenant_id)
        .bind(status_filter)
        .bind(page_size)
        .bind(offset)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped dispatch workers (backend)", e))?;
        let total: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM commerce_dispatch_worker
            WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2)
              AND organization_id = CAST($3 AS TEXT)
            "#,
        )
        .bind(tenant_id)
        .bind(status_filter)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count scoped dispatch workers", e))?;
        Ok((rows.iter().map(map_worker_view).collect(), total))
    }

    pub async fn list_policies_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        profile_filter: Option<&str>,
        service_type_filter: Option<&str>,
    ) -> Result<Vec<DispatchPolicyView>, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let rows = sqlx::query(
            r#"
            SELECT id, organization_id, service_type, profile, default_mode, radius_meters,
                   max_rounds, offer_ttl_seconds, assign_ttl_seconds, commission_rate_bp,
                   min_credit_score, max_concurrent_tasks, allow_grab, required_credential_types,
                   restrict_to_merchant_org, stage_overdue_warn_hours, status, version,
                   TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_policy
            WHERE tenant_id = $1 AND organization_id = CAST($4 AS TEXT)
              AND ($2::text IS NULL OR profile = $2)
              AND ($3::text IS NULL OR service_type = $3)
            ORDER BY service_type ASC, organization_id ASC, id ASC
            LIMIT 200
            "#,
        )
        .bind(tenant_id)
        .bind(profile_filter)
        .bind(service_type_filter)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped dispatch policies", e))?;
        Ok(rows.iter().map(map_policy_view).collect())
    }

    pub async fn list_stage_templates_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        service_type_filter: Option<&str>,
    ) -> Result<Vec<DispatchStageTemplateView>, CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let rows = sqlx::query(
            r#"
            SELECT id FROM commerce_dispatch_stage_template
            WHERE tenant_id = $1 AND organization_id = CAST($3 AS TEXT)
              AND ($2::text IS NULL OR service_type = $2)
            ORDER BY service_type ASC, version DESC, id ASC
            LIMIT 200
            "#,
        )
        .bind(tenant_id)
        .bind(service_type_filter)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped stage templates", e))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let id = string_cell(row, "id");
            if let Some(view) = self.find_template_view(tenant_id, &id).await? {
                out.push(view);
            }
        }
        Ok(out)
    }

    pub async fn list_earnings_backend_scoped(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        status_filter: Option<&str>,
        worker_id_filter: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<DispatchEarningView>, i64), CommerceServiceError> {
        let org = normalized_dispatch_organization(organization_id);
        let page_size = page_size.clamp(1, 200);
        let offset = (page.max(1) - 1) * page_size;
        let rows = sqlx::query(
            r#"
            SELECT e.id, e.task_id, e.stage_id, e.order_id, e.worker_id,
                   CAST(e.gross_amount_minor AS TEXT) AS gross_amount_minor,
                   CAST(e.platform_fee_minor AS TEXT) AS platform_fee_minor,
                   CAST(e.net_amount_minor AS TEXT) AS net_amount_minor,
                   e.currency, e.status,
                   TO_CHAR(e.available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS available_at,
                   TO_CHAR(e.dispute_deadline_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS dispute_deadline_at,
                   TO_CHAR(e.settled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS settled_at,
                   TO_CHAR(e.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
                   TO_CHAR(e.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
            FROM commerce_dispatch_earning e
            JOIN commerce_dispatch_worker w
              ON w.tenant_id = e.tenant_id AND w.id = e.worker_id
            JOIN commerce_dispatch_task t
              ON t.tenant_id = e.tenant_id AND t.id = e.task_id
            WHERE e.tenant_id = $1
              AND ($2::text IS NULL OR e.status = $2)
              AND ($3::text IS NULL OR e.worker_id = $3)
              AND w.organization_id = CAST($6 AS TEXT)
              AND t.organization_id = CAST($6 AS TEXT)
            ORDER BY e.created_at DESC, e.id DESC
            LIMIT $4 OFFSET $5
            "#,
        )
        .bind(tenant_id)
        .bind(status_filter)
        .bind(worker_id_filter)
        .bind(page_size)
        .bind(offset)
        .bind(org)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("list scoped dispatch earnings (backend)", e))?;
        let total: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*)
            FROM commerce_dispatch_earning e
            JOIN commerce_dispatch_worker w
              ON w.tenant_id = e.tenant_id AND w.id = e.worker_id
            JOIN commerce_dispatch_task t
              ON t.tenant_id = e.tenant_id AND t.id = e.task_id
            WHERE e.tenant_id = $1
              AND ($2::text IS NULL OR e.status = $2)
              AND ($3::text IS NULL OR e.worker_id = $3)
              AND w.organization_id = CAST($4 AS TEXT)
              AND t.organization_id = CAST($4 AS TEXT)
            "#,
        )
        .bind(tenant_id)
        .bind(status_filter)
        .bind(worker_id_filter)
        .bind(org)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_sqlx_store_error("count scoped dispatch earnings (backend)", e))?;
        Ok((rows.iter().map(map_earning_view).collect(), total))
    }
}

const CREDENTIAL_SELECT_BY_ID: &str = concat!(
    "SELECT id, worker_id, credential_type, cert_no, issuing_authority, ",
    "TO_CHAR(issued_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS issued_at, ",
    "TO_CHAR(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS expires_at, ",
    "status, attachment_urls, verified_by, ",
    "TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS verified_at, ",
    "reject_reason, ",
    "TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, ",
    "TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at ",
    "FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND id = $2"
);

const CREDENTIAL_SELECT_BY_WORKER: &str = concat!(
    "SELECT id, worker_id, credential_type, cert_no, issuing_authority, ",
    "TO_CHAR(issued_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS issued_at, ",
    "TO_CHAR(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS expires_at, ",
    "status, attachment_urls, verified_by, ",
    "TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS verified_at, ",
    "reject_reason, ",
    "TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, ",
    "TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at ",
    "FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND worker_id = $2 ORDER BY created_at DESC, id DESC"
);

const CREDENTIAL_SELECT_REVIEW: &str = concat!(
    "SELECT id, worker_id, credential_type, cert_no, issuing_authority, ",
    "TO_CHAR(issued_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS issued_at, ",
    "TO_CHAR(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS expires_at, ",
    "status, attachment_urls, verified_by, ",
    "TO_CHAR(verified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS verified_at, ",
    "reject_reason, ",
    "TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, ",
    "TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at ",
    "FROM commerce_dispatch_worker_credential WHERE tenant_id = $1 AND status = 'pending' ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3"
);

const POLICY_SELECT: &str = r#"
SELECT id, organization_id, service_type, profile, default_mode, radius_meters,
       max_rounds, offer_ttl_seconds, assign_ttl_seconds, commission_rate_bp,
       min_credit_score, max_concurrent_tasks, allow_grab, required_credential_types,
       restrict_to_merchant_org, stage_overdue_warn_hours, status, version,
       TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
       TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
FROM commerce_dispatch_policy
WHERE tenant_id = $1
  AND ($2::text IS NULL OR profile = $2)
  AND ($3::text IS NULL OR service_type = $3)
ORDER BY service_type ASC, organization_id ASC, id ASC
LIMIT 200
"#;

const MATERIAL_SELECT_BY_TASK: &str = r#"
SELECT id, task_id, stage_id, material_code, name, required, source, status,
       attachment_urls, submitted_by,
       TO_CHAR(submitted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS submitted_at,
       submit_count, reviewed_by,
       TO_CHAR(reviewed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS reviewed_at,
       review_note,
       TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at,
       TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at
FROM commerce_dispatch_material
WHERE tenant_id = $1 AND task_id = $2
ORDER BY created_at DESC, id DESC
"#;

const EARNING_SELECT_BY_ID: &str = concat!(
    "SELECT id, task_id, stage_id, order_id, worker_id, ",
    "CAST(gross_amount_minor AS TEXT) AS gross_amount_minor, ",
    "CAST(platform_fee_minor AS TEXT) AS platform_fee_minor, ",
    "CAST(net_amount_minor AS TEXT) AS net_amount_minor, currency, status, ",
    "TO_CHAR(available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS available_at, ",
    "TO_CHAR(dispute_deadline_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS dispute_deadline_at, ",
    "TO_CHAR(settled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS settled_at, ",
    "TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, ",
    "TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at ",
    "FROM commerce_dispatch_earning WHERE tenant_id = $1 AND id = $2"
);

const EARNING_SELECT_BY_WORKER: &str = concat!(
    "SELECT id, task_id, stage_id, order_id, worker_id, ",
    "CAST(gross_amount_minor AS TEXT) AS gross_amount_minor, ",
    "CAST(platform_fee_minor AS TEXT) AS platform_fee_minor, ",
    "CAST(net_amount_minor AS TEXT) AS net_amount_minor, currency, status, ",
    "TO_CHAR(available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS available_at, ",
    "TO_CHAR(dispute_deadline_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS dispute_deadline_at, ",
    "TO_CHAR(settled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS settled_at, ",
    "TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, ",
    "TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at ",
    "FROM commerce_dispatch_earning WHERE tenant_id = $1 AND worker_id = $2 ORDER BY created_at DESC, id DESC LIMIT $3 OFFSET $4"
);

const EARNING_SELECT_BACKEND: &str = concat!(
    "SELECT id, task_id, stage_id, order_id, worker_id, ",
    "CAST(gross_amount_minor AS TEXT) AS gross_amount_minor, ",
    "CAST(platform_fee_minor AS TEXT) AS platform_fee_minor, ",
    "CAST(net_amount_minor AS TEXT) AS net_amount_minor, currency, status, ",
    "TO_CHAR(available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS available_at, ",
    "TO_CHAR(dispute_deadline_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS dispute_deadline_at, ",
    "TO_CHAR(settled_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS settled_at, ",
    "TO_CHAR(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, ",
    "TO_CHAR(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at ",
    "FROM commerce_dispatch_earning WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2) AND ($3::text IS NULL OR worker_id = $3) ORDER BY created_at DESC, id DESC LIMIT $4 OFFSET $5"
);

fn map_task_view(row: &sqlx::postgres::PgRow, viewer_user_id: &str) -> DispatchTaskView {
    let requester = string_cell(row, "requester_user_id");
    let assigned_user = optional_cell(row, "assigned_user_id");
    let role = if !viewer_user_id.is_empty() && requester == viewer_user_id {
        "requester"
    } else if !viewer_user_id.is_empty() && assigned_user.as_deref() == Some(viewer_user_id) {
        "worker"
    } else if viewer_user_id.is_empty() {
        "operator"
    } else {
        "none"
    };
    DispatchTaskView {
        id: string_cell(row, "id"),
        dispatch_no: string_cell(row, "dispatch_no"),
        order_id: string_cell(row, "order_id"),
        order_no: optional_cell(row, "order_no"),
        source: string_cell(row, "source"),
        profile: string_cell(row, "profile"),
        service_type: string_cell(row, "service_type"),
        mode: string_cell(row, "mode"),
        status: string_cell(row, "status"),
        priority: row.try_get::<i32, _>("priority").unwrap_or_default(),
        requester_user_id: requester,
        requester_org_id: optional_cell(row, "requester_org_id"),
        claim_id: optional_cell(row, "claim_id"),
        service_region_code: optional_cell(row, "service_region_code"),
        pickup_address: optional_cell(row, "pickup_address"),
        pickup_contact_name: optional_cell(row, "pickup_contact_name"),
        pickup_contact_phone: optional_cell(row, "pickup_contact_phone"),
        pickup_lat: optional_cell(row, "pickup_lat"),
        pickup_lng: optional_cell(row, "pickup_lng"),
        dropoff_address: optional_cell(row, "dropoff_address"),
        dropoff_lat: optional_cell(row, "dropoff_lat"),
        dropoff_lng: optional_cell(row, "dropoff_lng"),
        distance_meters: row
            .try_get::<Option<i32>, _>("distance_meters")
            .ok()
            .flatten(),
        estimated_duration_minutes: row
            .try_get::<Option<i32>, _>("estimated_duration_minutes")
            .ok()
            .flatten(),
        scheduled_at: optional_cell(row, "scheduled_at"),
        service_deadline_at: optional_cell(row, "service_deadline_at"),
        goods_note: optional_cell(row, "goods_note"),
        amount: dispatch_minor_to_major(&string_cell(row, "amount_minor")),
        currency: string_cell(row, "currency"),
        platform_fee: dispatch_minor_to_major(&string_cell(row, "platform_fee_minor")),
        worker_earning: dispatch_minor_to_major(&string_cell(row, "worker_earning_minor")),
        commission_rate_bp: row
            .try_get::<i32, _>("commission_rate_bp")
            .unwrap_or_default(),
        round_no: row.try_get::<i32, _>("round_no").unwrap_or(1),
        max_rounds: row.try_get::<i32, _>("max_rounds").unwrap_or(5),
        offer_expires_at: optional_cell(row, "offer_expires_at"),
        assigned_worker_id: optional_cell(row, "assigned_worker_id"),
        assigned_worker_org_id: optional_cell(row, "assigned_worker_org_id"),
        assigned_offer_id: optional_cell(row, "assigned_offer_id"),
        worker_nickname: None,
        worker_rating: optional_cell(row, "worker_rating"),
        worker_completed_count: row
            .try_get::<Option<i64>, _>("worker_completed_count")
            .ok()
            .flatten(),
        accepted_at: optional_cell(row, "accepted_at"),
        arrived_at: optional_cell(row, "arrived_at"),
        started_at: optional_cell(row, "started_at"),
        delivered_at: optional_cell(row, "delivered_at"),
        completed_at: optional_cell(row, "completed_at"),
        cancelled_at: optional_cell(row, "cancelled_at"),
        cancel_reason: optional_cell(row, "cancel_reason"),
        delivery_note: optional_cell(row, "delivery_note"),
        delivery_attachment_urls: string_cell(row, "delivery_attachment_urls"),
        role: role.to_owned(),
        version: row.try_get::<i64, _>("version").unwrap_or(1),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn map_event_view(row: &sqlx::postgres::PgRow) -> DispatchEventView {
    DispatchEventView {
        id: string_cell(row, "id"),
        task_id: string_cell(row, "task_id"),
        event_no: string_cell(row, "event_no"),
        event_type: string_cell(row, "event_type"),
        from_status: optional_cell(row, "from_status"),
        to_status: string_cell(row, "to_status"),
        actor_type: string_cell(row, "actor_type"),
        actor_id: optional_cell(row, "actor_id"),
        message: optional_cell(row, "message"),
        payload_json: string_cell(row, "payload_json"),
        created_at: string_cell(row, "created_at"),
    }
}

fn map_worker_view(row: &sqlx::postgres::PgRow) -> DispatchWorkerView {
    DispatchWorkerView {
        id: string_cell(row, "id"),
        user_id: string_cell(row, "user_id"),
        organization_id: string_cell(row, "organization_id"),
        worker_no: string_cell(row, "worker_no"),
        status: string_cell(row, "status"),
        service_types: row
            .try_get::<Vec<String>, _>("service_types")
            .unwrap_or_default(),
        service_area_codes: row
            .try_get::<Vec<String>, _>("service_area_codes")
            .unwrap_or_default(),
        rating: string_cell(row, "rating"),
        completed_count: row.try_get::<i64, _>("completed_count").unwrap_or_default(),
        cancel_count: row.try_get::<i64, _>("cancel_count").unwrap_or_default(),
        decline_count: row.try_get::<i64, _>("decline_count").unwrap_or_default(),
        credit_score: row.try_get::<i32, _>("credit_score").unwrap_or_default(),
        capacity: row.try_get::<i32, _>("capacity").unwrap_or(1),
        online_status: string_cell(row, "online_status"),
        last_lat: optional_cell(row, "last_lat"),
        last_lng: optional_cell(row, "last_lng"),
        last_heartbeat_at: optional_cell(row, "last_heartbeat_at"),
        verified_at: optional_cell(row, "verified_at"),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn map_credential_view(row: &sqlx::postgres::PgRow) -> DispatchCredentialView {
    DispatchCredentialView {
        id: string_cell(row, "id"),
        worker_id: string_cell(row, "worker_id"),
        credential_type: string_cell(row, "credential_type"),
        cert_no: string_cell(row, "cert_no"),
        issuing_authority: optional_cell(row, "issuing_authority"),
        issued_at: optional_cell(row, "issued_at"),
        expires_at: optional_cell(row, "expires_at"),
        status: string_cell(row, "status"),
        attachment_urls: string_cell(row, "attachment_urls"),
        verified_by: optional_cell(row, "verified_by"),
        verified_at: optional_cell(row, "verified_at"),
        reject_reason: optional_cell(row, "reject_reason"),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn map_policy_view(row: &sqlx::postgres::PgRow) -> DispatchPolicyView {
    DispatchPolicyView {
        id: string_cell(row, "id"),
        organization_id: string_cell(row, "organization_id"),
        service_type: string_cell(row, "service_type"),
        profile: string_cell(row, "profile"),
        default_mode: string_cell(row, "default_mode"),
        radius_meters: row.try_get::<i32, _>("radius_meters").unwrap_or_default(),
        max_rounds: row.try_get::<i32, _>("max_rounds").unwrap_or_default(),
        offer_ttl_seconds: row
            .try_get::<i32, _>("offer_ttl_seconds")
            .unwrap_or_default(),
        assign_ttl_seconds: row
            .try_get::<i32, _>("assign_ttl_seconds")
            .unwrap_or_default(),
        commission_rate_bp: row
            .try_get::<i32, _>("commission_rate_bp")
            .unwrap_or_default(),
        min_credit_score: row
            .try_get::<i32, _>("min_credit_score")
            .unwrap_or_default(),
        max_concurrent_tasks: row
            .try_get::<i32, _>("max_concurrent_tasks")
            .unwrap_or_default(),
        allow_grab: row.try_get::<bool, _>("allow_grab").unwrap_or(true),
        required_credential_types: string_cell(row, "required_credential_types"),
        restrict_to_merchant_org: row
            .try_get::<bool, _>("restrict_to_merchant_org")
            .unwrap_or(false),
        stage_overdue_warn_hours: row
            .try_get::<i32, _>("stage_overdue_warn_hours")
            .unwrap_or(48),
        status: string_cell(row, "status"),
        version: row.try_get::<i64, _>("version").unwrap_or(1),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn map_stage_view(row: &sqlx::postgres::PgRow) -> DispatchStageView {
    DispatchStageView {
        id: string_cell(row, "id"),
        task_id: string_cell(row, "task_id"),
        stage_code: string_cell(row, "stage_code"),
        name: string_cell(row, "name"),
        seq: row.try_get::<i32, _>("seq").unwrap_or(0),
        status: string_cell(row, "status"),
        due_at: optional_cell(row, "due_at"),
        started_at: optional_cell(row, "started_at"),
        submitted_at: optional_cell(row, "submitted_at"),
        confirmed_at: optional_cell(row, "confirmed_at"),
        deliverable_note: optional_cell(row, "deliverable_note"),
        deliverable_attachment_urls: string_cell(row, "deliverable_attachment_urls"),
        rework_count: row.try_get::<i32, _>("rework_count").unwrap_or_default(),
        last_reject_reason: optional_cell(row, "last_reject_reason"),
        earning_weight_bp: row
            .try_get::<i32, _>("earning_weight_bp")
            .unwrap_or_default(),
        required_material_codes: string_cell(row, "required_material_codes"),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn map_material_view(row: &sqlx::postgres::PgRow) -> DispatchMaterialView {
    DispatchMaterialView {
        id: string_cell(row, "id"),
        task_id: string_cell(row, "task_id"),
        stage_id: optional_cell(row, "stage_id"),
        material_code: string_cell(row, "material_code"),
        name: string_cell(row, "name"),
        required: row.try_get::<bool, _>("required").unwrap_or(true),
        source: string_cell(row, "source"),
        status: string_cell(row, "status"),
        attachment_urls: string_cell(row, "attachment_urls"),
        submitted_by: optional_cell(row, "submitted_by"),
        submitted_at: optional_cell(row, "submitted_at"),
        submit_count: row.try_get::<i32, _>("submit_count").unwrap_or_default(),
        reviewed_by: optional_cell(row, "reviewed_by"),
        reviewed_at: optional_cell(row, "reviewed_at"),
        review_note: optional_cell(row, "review_note"),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn map_earning_view(row: &sqlx::postgres::PgRow) -> DispatchEarningView {
    DispatchEarningView {
        id: string_cell(row, "id"),
        task_id: string_cell(row, "task_id"),
        stage_id: optional_cell(row, "stage_id"),
        order_id: string_cell(row, "order_id"),
        worker_id: string_cell(row, "worker_id"),
        gross_amount: dispatch_minor_to_major(&string_cell(row, "gross_amount_minor")),
        platform_fee: dispatch_minor_to_major(&string_cell(row, "platform_fee_minor")),
        net_amount: dispatch_minor_to_major(&string_cell(row, "net_amount_minor")),
        currency: string_cell(row, "currency"),
        status: string_cell(row, "status"),
        available_at: optional_cell(row, "available_at"),
        dispute_deadline_at: optional_cell(row, "dispute_deadline_at"),
        settled_at: optional_cell(row, "settled_at"),
        created_at: string_cell(row, "created_at"),
        updated_at: string_cell(row, "updated_at"),
    }
}

fn string_cell(row: &sqlx::postgres::PgRow, column: &str) -> String {
    row.try_get::<String, _>(column).unwrap_or_default()
}

fn optional_cell(row: &sqlx::postgres::PgRow, column: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(column).ok().flatten()
}
