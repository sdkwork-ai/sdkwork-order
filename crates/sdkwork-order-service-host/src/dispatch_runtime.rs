//! Dispatch runtime wiring: the composed payment-notify registry and the
//! in-process dispatch scheduler (embedded in the standalone gateway
//! assembly, alongside the expiration and payment-compensation workers).
//!
//! Configuration (CONFIG_SPEC: env authority):
//! - `SDKWORK_ORDER_DISPATCH_SCHEDULER_ENABLED` (default enabled)
//! - `SDKWORK_ORDER_DISPATCH_SCHEDULER_INTERVAL_SECONDS` (default 10,
//!   clamped 5..300)
//! - `SDKWORK_ORDER_DISPATCH_SCHEDULER_BATCH_SIZE` (default 200,
//!   clamped 1..2000)
//! - `SDKWORK_ORDER_DISPATCH_TENANT_ID` (optional scan scope)

use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::Duration;

use sdkwork_contract_service::CommerceMoney;
use sdkwork_database_sqlx::DatabasePool;
use sdkwork_order_repository_sqlx::PostgresDispatchRepository;
use sdkwork_order_service::{
    dispatch_earning_credit_idempotency_key, dispatch_minor_to_major, AccountValueAssetCode,
    AccountValueLedgerCommand, AccountValueLedgerPort, DispatchTaskStore,
    PaymentNotifyHandlerRegistry,
};
use sqlx::PgPool;
use tokio::time::{interval, MissedTickBehavior};

use crate::OrderServiceHost;

const DEFAULT_INTERVAL_SECONDS: u64 = 10;
const MIN_INTERVAL_SECONDS: u64 = 5;
const MAX_INTERVAL_SECONDS: u64 = 300;
const DEFAULT_BATCH_SIZE: i64 = 200;
const MAX_BATCH_SIZE: i64 = 2_000;
const DEFAULT_SETTLE_BATCH: i64 = 100;

static SCHEDULER_STARTED: AtomicBool = AtomicBool::new(false);

/// The one payment-notify registry production settlement entry points must
/// use: standard handlers plus both dispatch tracks bound to a PostgreSQL
/// dispatch store on this pool.
pub fn order_dispatch_notify_registry(pool: &PgPool) -> Arc<dyn PaymentNotifyHandlerRegistry> {
    let store: Arc<dyn DispatchTaskStore> = Arc::new(PostgresDispatchRepository::new(pool.clone()));
    sdkwork_order_service::composed_payment_notify_registry_with_dispatch(store)
}

/// Spawns the dispatch scheduler loop on the host's pool. Returns `None`
/// when disabled by env or already running.
pub fn spawn_dispatch_scheduler(
    host: Arc<OrderServiceHost>,
) -> Option<tokio::task::JoinHandle<()>> {
    if !scheduler_enabled_from_env() {
        tracing::info!(
            target = "order.dispatch",
            "dispatch scheduler is disabled by SDKWORK_ORDER_DISPATCH_SCHEDULER_ENABLED"
        );
        return None;
    }
    if SCHEDULER_STARTED.swap(true, AtomicOrdering::SeqCst) {
        tracing::warn!(
            target = "order.dispatch",
            "dispatch scheduler is already running"
        );
        return None;
    }
    let interval_seconds = scheduler_interval_seconds();
    let batch_size = scheduler_batch_size();
    let tenant_filter = scheduler_tenant_filter();
    tracing::info!(
        target = "order.dispatch",
        interval_seconds,
        batch_size,
        tenant_filter = tenant_filter.as_deref().unwrap_or("(all)"),
        "dispatch scheduler started"
    );
    Some(tokio::spawn(async move {
        let mut ticker = interval(Duration::from_secs(interval_seconds));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if let Err(error) = run_dispatch_pass(&host, tenant_filter.as_deref(), batch_size).await
            {
                tracing::error!(
                    target = "order.dispatch",
                    error = ?error,
                    "dispatch scheduler pass failed"
                );
            }
        }
    }))
}

async fn run_dispatch_pass(
    host: &OrderServiceHost,
    tenant_filter: Option<&str>,
    batch_size: i64,
) -> Result<(), String> {
    #[allow(unreachable_patterns)]
    let pool = match host.database_pool() {
        DatabasePool::Postgres(pool, _) => pool.clone(),
        _ => return Err(
            "dispatch scheduler requires a PostgreSQL pool (DATABASE_SPEC: authoritative-server)"
                .to_owned(),
        ),
    };
    let repository = PostgresDispatchRepository::new(pool);
    let summary = repository
        .run_tick(tenant_filter, batch_size)
        .await
        .map_err(|error| format!("dispatch tick failed: {error:?}"))?;
    tracing::info!(
        target = "order.dispatch",
        expired_rounds = summary.expired_rounds,
        published = summary.published,
        reassigning_published = summary.reassigning_published,
        tasks_expired = summary.tasks_expired,
        stage_due_soon = summary.stage_due_soon,
        stage_overdue = summary.stage_overdue,
        stages_auto_confirmed = summary.stages_auto_confirmed,
        credentials_expired = summary.credentials_expired,
        tasks_auto_completed = summary.tasks_auto_completed,
        earnings_activated = summary.earnings_activated,
        tasks_created_from_missing = summary.tasks_created_from_missing,
        "dispatch tick complete"
    );
    settle_due_earnings(
        &repository,
        host.account_value_ledger_port().as_ref(),
        tenant_filter,
    )
    .await
}

/// Credit earned (dispute window elapsed) worker earnings into their cash
/// accounts through the account ledger port. Idempotent by earning id; a
/// failed credit stays `available` and retries next tick.
async fn settle_due_earnings(
    repository: &PostgresDispatchRepository,
    ledger_port: &dyn AccountValueLedgerPort,
    tenant_filter: Option<&str>,
) -> Result<(), String> {
    let rows = repository
        .list_settleable_earnings(tenant_filter, DEFAULT_SETTLE_BATCH)
        .await
        .map_err(|error| format!("list settleable earnings failed: {error:?}"))?;
    for row in rows {
        let amount = CommerceMoney::new(&dispatch_minor_to_major(&row.net_amount_minor))
            .map_err(|error| format!("earning {} amount invalid: {error:?}", row.earning_id))?;
        let command = AccountValueLedgerCommand::credit(
            &row.tenant_id,
            Some(row.worker_organization_id.as_str()),
            &row.worker_user_id,
            AccountValueAssetCode::Cash,
            amount,
            &row.currency,
            "dispatch_earning",
            &row.earning_id,
            &format!("dispatch-earning-settle:{}", row.earning_id),
            &dispatch_earning_credit_idempotency_key(&row.earning_id),
        )
        .map_err(|error| format!("build earning credit command failed: {error:?}"))?;
        match ledger_port
            .apply_account_value_ledger_command(command)
            .await
        {
            Ok(outcome) => {
                let entry_id = outcome
                    .ledger_entry_id
                    .or(outcome.account_effect_reference_id);
                if let Err(error) = repository
                    .mark_earning_settled(&row.tenant_id, &row.earning_id, entry_id.as_deref())
                    .await
                {
                    tracing::error!(
                        target = "order.dispatch",
                        earning_id = %row.earning_id,
                        error = ?error,
                        "earning credited but settle marking failed; replay is idempotent"
                    );
                }
            }
            Err(error) => {
                tracing::error!(
                    target = "order.dispatch",
                    earning_id = %row.earning_id,
                    order_id = %row.order_id,
                    error = ?error,
                    "dispatch earning settlement credit failed; will retry next tick"
                );
            }
        }
    }
    Ok(())
}

fn scheduler_enabled_from_env() -> bool {
    std::env::var("SDKWORK_ORDER_DISPATCH_SCHEDULER_ENABLED")
        .map(|value| {
            let normalized = value.trim().to_ascii_lowercase();
            !(normalized == "0"
                || normalized == "false"
                || normalized == "off"
                || normalized == "no")
        })
        .unwrap_or(true)
}

fn scheduler_interval_seconds() -> u64 {
    std::env::var("SDKWORK_ORDER_DISPATCH_SCHEDULER_INTERVAL_SECONDS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_INTERVAL_SECONDS)
        .clamp(MIN_INTERVAL_SECONDS, MAX_INTERVAL_SECONDS)
}

fn scheduler_batch_size() -> i64 {
    std::env::var("SDKWORK_ORDER_DISPATCH_SCHEDULER_BATCH_SIZE")
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(DEFAULT_BATCH_SIZE)
        .clamp(1, MAX_BATCH_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdkwork_order_service::{
        AccountValueFuture, AccountValueLedgerOperation, AccountValueLedgerOutcome,
        AccountValueLedgerPort,
    };
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct CapturingLedgerPort {
        commands: Arc<StdMutex<Vec<AccountValueLedgerCommand>>>,
    }

    impl AccountValueLedgerPort for CapturingLedgerPort {
        fn apply_account_value_ledger_command<'a>(
            &'a self,
            command: AccountValueLedgerCommand,
        ) -> AccountValueFuture<'a, AccountValueLedgerOutcome> {
            self.commands
                .lock()
                .expect("ledger capture lock")
                .push(command);
            Box::pin(async move {
                Ok(AccountValueLedgerOutcome {
                    accepted: true,
                    replayed: false,
                    ledger_entry_id: Some("entry-test-1".to_owned()),
                    account_effect_reference_id: None,
                })
            })
        }
    }

    /// Earning settlement credits the worker's cash account exactly once
    /// with the dispatch-scoped idempotency key and marks the row settled.
    #[tokio::test]
    async fn settle_due_earnings_credits_cash_once_and_marks_settled() {
        let url = std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL")
            .expect("SDKWORK_DATABASE_TEST_POSTGRES_URL is required for PostgreSQL contract tests");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(5)
            .connect(&url)
            .await
            .expect("connect dispatch settle test pool");
        sqlx::raw_sql(include_str!(
            "../../../database/migrations/postgres/0035_dispatch_tasks.up.sql"
        ))
        .execute(&pool)
        .await
        .expect("apply dispatch migration 0035");
        let now = sdkwork_order_service::canonical_now_timestamp();
        sqlx::query("DELETE FROM commerce_dispatch_earning WHERE tenant_id = '100001' AND id = 'dispatch-settle-earning-1'")
            .execute(&pool)
            .await
            .expect("clear prior settle earning");
        let worker_existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM commerce_dispatch_worker WHERE tenant_id = '100001' AND user_id = 'dispatch-settle-worker-1'",
        )
        .fetch_optional(&pool)
        .await
        .expect("find settle worker");
        let worker_id = match worker_existing {
            Some(id) => id,
            None => {
                let id = sdkwork_utils_rust::uuid();
                sqlx::query(
                    r#"
                    INSERT INTO commerce_dispatch_worker (
                        id, tenant_id, user_id, organization_id, worker_no, status,
                        created_at, updated_at)
                    VALUES ($1, '100001', 'dispatch-settle-worker-1', '0', 'W-SETTLE-1', 'active',
                            CAST($2 AS TIMESTAMPTZ), CAST($2 AS TIMESTAMPTZ))
                    "#,
                )
                .bind(&id)
                .bind(&now)
                .execute(&pool)
                .await
                .expect("seed settle worker");
                id
            }
        };
        sqlx::query(
            r#"
            INSERT INTO commerce_dispatch_earning (
                id, tenant_id, task_id, order_id, worker_id, gross_amount_minor,
                platform_fee_minor, net_amount_minor, currency, status, available_at,
                created_at, updated_at)
            VALUES ('dispatch-settle-earning-1', '100001', 'dispatch-settle-task-1',
                    'dispatch-settle-order-1', $1, CAST(1200 AS NUMERIC), CAST(120 AS NUMERIC),
                    CAST(1080 AS NUMERIC), 'CNY', 'available', CAST($2 AS TIMESTAMPTZ),
                    CAST($2 AS TIMESTAMPTZ), CAST($2 AS TIMESTAMPTZ))
            "#,
        )
        .bind(&worker_id)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("seed settle earning");

        let repository = PostgresDispatchRepository::new(pool.clone());
        let port = CapturingLedgerPort::default();
        settle_due_earnings(&repository, &port, Some("100001"))
            .await
            .expect("settle due earnings");
        let captured = port.commands.lock().expect("ledger capture lock");
        assert_eq!(captured.len(), 1, "exactly one ledger credit expected");
        let command = &captured[0];
        assert_eq!(command.operation, AccountValueLedgerOperation::Credit);
        assert_eq!(command.asset, AccountValueAssetCode::Cash);
        assert_eq!(command.owner_user_id, "dispatch-settle-worker-1");
        assert_eq!(command.amount.as_str(), "10.80");
        assert_eq!(
            command.idempotency_key,
            "dispatch-earning:dispatch-settle-earning-1"
        );
        assert_eq!(command.business_type, "dispatch_earning");
        drop(captured);
        let settled = repository
            .find_earning_view("100001", "dispatch-settle-earning-1")
            .await
            .expect("reload earning")
            .expect("earning exists");
        assert_eq!(settled.status, "settled");
        assert_eq!(settled.net_amount, "10.80");
    }
}

fn scheduler_tenant_filter() -> Option<String> {
    std::env::var("SDKWORK_ORDER_DISPATCH_TENANT_ID")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
