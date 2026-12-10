//! In-process payment compensation worker (embedded in the standalone
//! gateway).
//!
//! Compensation is the at-least-once safety net for provider notifications:
//! every tick the worker claims payment attempts stuck in pending/processing
//! and refunds stuck in submitted/processing, queries the PSP for the real
//! state, and re-enters the **same notify processing framework** with a
//! synthetic event (`sdkwork-order-integration-payment`:
//! `run_payment_compensation_pass`). Idempotent event ids, terminal status
//! preservation, and fulfillment keys make the query path equivalent to the
//! webhook path — a lost webhook is recovered without double success.
//!
//! Configuration (CONFIG_SPEC: env authority):
//! - `SDKWORK_ORDER_PAYMENT_COMPENSATION_WORKER_ENABLED` (default enabled —
//!   it is the automatic convergence for lost webhooks and cross-domain
//!   settlement gaps; set `0` to opt out)
//! - `SDKWORK_ORDER_PAYMENT_COMPENSATION_TENANT_ID` (default unset = all
//!   tenants)
//! - `SDKWORK_ORDER_PAYMENT_COMPENSATION_ORGANIZATION_ID` (default unset)
//! - `SDKWORK_ORDER_PAYMENT_COMPENSATION_BATCH_SIZE` (default 50, clamped
//!   1..1000)
//! - `SDKWORK_ORDER_PAYMENT_COMPENSATION_INTERVAL_MILLIS` (default 30_000,
//!   clamped 5_000..3_600_000)
//! - `SDKWORK_ORDER_PAYMENT_COMPENSATION_MIN_AGE_SECONDS` (default 60:
//!   fresh attempts keep their webhook window)

use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::Duration;

use sdkwork_database_sqlx::DatabasePool;
use sdkwork_order_integration_payment::{
    run_payment_compensation_pass_with_registries, PaymentCompensationPassConfig,
};
use sdkwork_order_repository_sqlx::{PostgresCommerceOrderStore, PostgresCommerceRechargeStore};
use sdkwork_order_service::OwnerOrderSettlementPorts;
use sdkwork_payment_providers::ProviderCredentialBundle;
use sdkwork_payment_repository_sqlx::PostgresCommerceOwnerOrderPaymentStore;
use tokio::time::{interval, MissedTickBehavior};

use crate::OrderServiceHost;

const DEFAULT_INTERVAL_MILLIS: u64 = 30_000;
const MIN_INTERVAL_MILLIS: u64 = 5_000;
const MAX_INTERVAL_MILLIS: u64 = 3_600_000;
const DEFAULT_BATCH_SIZE: i64 = 50;
const MAX_BATCH_SIZE: i64 = 1_000;
const DEFAULT_MIN_AGE_SECONDS: i64 = 60;
/// Upper clamp for the freshness window: attempts older than this are still
/// claimed (the payment store bounds claims by their own `expires_at`), the
/// window only keeps brand-new attempts out of the sweep.
const MAX_MIN_AGE_SECONDS: i64 = 30 * 24 * 60 * 60;

static WORKER_STARTED: AtomicBool = AtomicBool::new(false);

/// Spawns the payment compensation worker loop on the host's pools.
///
/// Returns `None` when the worker is disabled by env or already
/// running.
pub fn spawn_payment_compensation_worker(
    host: Arc<OrderServiceHost>,
) -> Option<tokio::task::JoinHandle<()>> {
    if !worker_enabled_from_env() {
        tracing::info!(
            target = "order.payment_compensation",
            "payment compensation worker is disabled by SDKWORK_ORDER_PAYMENT_COMPENSATION_WORKER_ENABLED"
        );
        return None;
    }
    if WORKER_STARTED.swap(true, AtomicOrdering::SeqCst) {
        tracing::warn!(
            target = "order.payment_compensation",
            "payment compensation worker is already running"
        );
        return None;
    }
    let config = PaymentCompensationPassConfig {
        tenant_id: env_var_optional("SDKWORK_ORDER_PAYMENT_COMPENSATION_TENANT_ID"),
        organization_id: env_var_optional("SDKWORK_ORDER_PAYMENT_COMPENSATION_ORGANIZATION_ID"),
        batch_size: env_i64_clamped(
            "SDKWORK_ORDER_PAYMENT_COMPENSATION_BATCH_SIZE",
            DEFAULT_BATCH_SIZE,
            1,
            MAX_BATCH_SIZE,
        ),
        min_age_seconds: env_i64_clamped(
            "SDKWORK_ORDER_PAYMENT_COMPENSATION_MIN_AGE_SECONDS",
            DEFAULT_MIN_AGE_SECONDS,
            0,
            MAX_MIN_AGE_SECONDS,
        ),
    };
    let interval_millis = env_u64_clamped(
        "SDKWORK_ORDER_PAYMENT_COMPENSATION_INTERVAL_MILLIS",
        DEFAULT_INTERVAL_MILLIS,
        MIN_INTERVAL_MILLIS,
        MAX_INTERVAL_MILLIS,
    );
    tracing::info!(
        target = "order.payment_compensation",
        interval_millis,
        batch_size = config.batch_size,
        tenant_id = config.tenant_id.as_deref(),
        organization_id = config.organization_id.as_deref(),
        min_age_seconds = config.min_age_seconds,
        "payment compensation worker started"
    );
    Some(tokio::spawn(async move {
        let mut ticker = interval(Duration::from_millis(interval_millis));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if let Err(error) = run_compensation_pass(&host, &config).await {
                tracing::error!(
                    target = "order.payment_compensation",
                    error = ?error,
                    "payment compensation pass failed"
                );
            }
        }
    }))
}

async fn run_compensation_pass(
    host: &OrderServiceHost,
    config: &PaymentCompensationPassConfig,
) -> Result<(), String> {
    #[allow(unreachable_patterns)]
    let pool = match host.database_pool() {
        DatabasePool::Postgres(pool, _) => pool,
        _ => panic!("authoritative persistence requires a PostgreSQL pool (DATABASE_SPEC: authoritative-server)"),
    };
    let credentials = ProviderCredentialBundle::from_env();
    let payments = PostgresCommerceOwnerOrderPaymentStore::new(pool.clone());
    let orders = PostgresCommerceOrderStore::new(pool.clone());
    let recharge = PostgresCommerceRechargeStore::new(pool.clone());
    let credit_port = host.account_credit_port();
    let account_value_ledger_port = host.account_value_ledger_port();
    let coupon_redemption_port = host.coupon_redemption_port();
    let membership_port = host.membership_fulfillment_port();
    let app_template_port = host.app_template_fulfillment_port();
    let physical_goods_port = host.physical_goods_fulfillment_port();
    let virtual_goods_port = host.virtual_goods_fulfillment_port();
    let promotion_discount_port = host.promotion_discount_port();
    let settlement_ports = OwnerOrderSettlementPorts {
        payment_store: &payments,
        order_state_store: &orders,
        recharge_store: &recharge,
        account_value_store: &recharge,
        credit_port: credit_port.as_ref(),
        account_value_ledger_port: account_value_ledger_port.as_ref(),
        coupon_redemption_port: coupon_redemption_port.as_ref(),
        membership_port: membership_port.as_ref(),
        app_template_port: app_template_port.as_ref(),
        physical_goods_port: physical_goods_port.as_ref(),
        virtual_goods_port: virtual_goods_port.as_ref(),
        promotion_discount_port: promotion_discount_port.as_ref(),
    };
    // Refund post-processing: request-backed refunds get their account hold
    // settled/released and their request terminalized from the webhook/
    // compensation outcome, with the same idempotency keys as the
    // synchronous execution path.
    let asset_reversal = std::sync::Arc::new(
        sdkwork_order_repository_sqlx::PostgresRefundAssetReversalStore::with_membership_refund(
            pool.clone(),
            account_value_ledger_port.clone(),
            sdkwork_order_integration_membership::membership_purchase_refund_port_from_postgres_pool(pool.clone()),
        ),
    );
    let refund_registry = sdkwork_order_service::refund_notify_handler_registry_with_asset_reversal(
        std::sync::Arc::new(
            sdkwork_order_repository_sqlx::PostgresRefundRequestSettlementStore::new(pool.clone()),
        ),
        account_value_ledger_port.clone(),
        None,
        Some(std::sync::Arc::new(PostgresCommerceRechargeStore::new(
            pool.clone(),
        ))),
        asset_reversal.clone(),
    );
    let payment_registry = crate::dispatch_runtime::order_dispatch_notify_registry(&pool);
    let summary = run_payment_compensation_pass_with_registries(
        pool,
        &credentials,
        settlement_ports,
        payment_registry.as_ref(),
        refund_registry.as_ref(),
        config,
    )
    .await
    .map_err(|error| format!("payment compensation pass failed: {error:?}"))?;
    match asset_reversal
        .retry_pending_refund_asset_reversals(100)
        .await
    {
        Ok(completed) => tracing::info!(
            target = "order.payment_compensation",
            completed,
            "pending refund asset reversals processed"
        ),
        Err(error) => tracing::error!(
            target = "order.payment_compensation",
            ?error,
            "pending refund asset reversal retry failed"
        ),
    }
    recover_account_value_credit_intents(&recharge, account_value_ledger_port.as_ref()).await?;
    run_promotion_discount_retries(&orders, promotion_discount_port.as_ref()).await?;
    sweep_late_payment_dispositions(&orders).await?;
    tracing::info!(
        target = "order.payment_compensation",
        claimed_payment_attempts = summary.claimed_payment_attempts,
        claimed_refunds = summary.claimed_refunds,
        claimed_settled_attempts = summary.claimed_settled_attempts,
        claimed_settled_refunds = summary.claimed_settled_refunds,
        payment_events_applied = summary.payment_events_applied,
        refund_events_applied = summary.refund_events_applied,
        converged_payments = summary.converged_payments,
        converged_refunds = summary.converged_refunds,
        payments_still_pending = summary.payments_still_pending,
        payments_not_found = summary.payments_not_found,
        refunds_still_processing = summary.refunds_still_processing,
        refunds_not_found = summary.refunds_not_found,
        skipped_unrepresentable = summary.skipped_unrepresentable,
        errors = summary.errors,
        "payment compensation pass finished"
    );
    Ok(())
}

async fn recover_account_value_credit_intents(
    recharge: &PostgresCommerceRechargeStore,
    ledger: &dyn sdkwork_order_service::AccountValueLedgerPort,
) -> Result<(), String> {
    let now = sdkwork_utils_rust::datetime::now();
    let stale_before = sdkwork_utils_rust::datetime::format_unix_timestamp(now.timestamp() - 60);
    let intents = recharge
        .list_stale_account_value_credit_intents(&stale_before, 100)
        .await
        .map_err(|error| format!("failed to list stale account value credits: {error:?}"))?;
    for (tenant_id, organization_id, owner_user_id, order_id) in intents {
        let command = sdkwork_order_service::FulfillAccountValueOrderCommand {
            tenant_id: tenant_id.clone(),
            organization_id: organization_id.clone(),
            owner_user_id: owner_user_id.clone(),
            order_id: order_id.clone(),
            request_no: format!("recovery:{order_id}"),
            idempotency_key: format!("recovery:{order_id}"),
        };
        if let Err(error) = sdkwork_order_service::recover_account_value_credit_intent(
            recharge,
            ledger,
            command,
            sdkwork_order_service::AccountValueCreditRecovery {
                stale_before: stale_before.clone(),
                fencing_key: sdkwork_utils_rust::uuid(),
            },
        )
        .await
        {
            tracing::error!(
                target = "order.payment_compensation",
                %order_id,
                ?error,
                "account value credit intent recovery failed"
            );
        }
    }
    Ok(())
}

async fn run_promotion_discount_retries(
    orders: &PostgresCommerceOrderStore,
    promotion: &dyn sdkwork_order_service::PromotionDiscountPort,
) -> Result<(), String> {
    use sdkwork_order_service::{OwnerOrderPaymentStatePort, PromotionDiscountSettlementRequest};
    let now = sdkwork_utils_rust::datetime::now();
    let lease_until = sdkwork_utils_rust::datetime::format_unix_timestamp(now.timestamp() + 600);
    let tasks = orders
        .claim_due_promotion_discount_retries(
            &sdkwork_utils_rust::datetime::format_datetime(now, None),
            &lease_until,
            100,
        )
        .await
        .map_err(|error| format!("failed to claim promotion settlement retries: {error:?}"))?;
    for task in tasks {
        let result = promotion
            .settle_discounts(PromotionDiscountSettlementRequest {
                tenant_id: task.attempt.tenant_id.clone(),
                organization_id: task.attempt.organization_id.clone(),
                order_id: task.attempt.order_id.clone(),
            })
            .await;
        let (next_attempt_at, error, terminal) = match result {
            Ok(_) => (None, None, false),
            Err(error) => {
                let terminal = promotion_settlement_error_is_permanent(error.kind());
                let delay = 60_i64
                    .saturating_mul(1_i64 << task.attempts.clamp(0, 6))
                    .min(3600);
                (
                    (!terminal).then(|| {
                        sdkwork_utils_rust::datetime::format_unix_timestamp(now.timestamp() + delay)
                    }),
                    Some(error.message().to_owned()),
                    terminal,
                )
            }
        };
        if terminal {
            orders
                .fail_promotion_discount_retry(
                    &task.attempt.tenant_id,
                    task.attempt.organization_id.as_deref(),
                    &task.attempt.order_id,
                    &task.next_attempt_at,
                    error.as_deref().unwrap_or("promotion settlement failed"),
                )
                .await
                .map_err(|error| {
                    format!("failed to record terminal promotion settlement failure: {error:?}")
                })?;
        } else {
            orders
                .complete_promotion_discount_retry(
                    &task.attempt.tenant_id,
                    task.attempt.organization_id.as_deref(),
                    &task.attempt.order_id,
                    &task.next_attempt_at,
                    next_attempt_at.as_deref(),
                    error.as_deref(),
                )
                .await
                .map_err(|error| {
                    format!("failed to complete promotion settlement retry: {error:?}")
                })?;
        }
    }
    Ok(())
}

/// Escalates late payments that no automatic path can settle.
///
/// A late payment is money collected on an order that already reached a
/// negative terminal state. The order keeps that status and fulfillment stays
/// suppressed, so the only correct outcomes are a refund or an explicit
/// fulfillment decision by an operator. Neither is safe to automate here:
/// issuing a refund is a provider money movement owned by the refund service,
/// and reversing a negative terminal order into fulfillment would overturn the
/// inventory and entitlement decisions already made.
///
/// What this sweep guarantees is that such a row can never sit unnoticed. It
/// claims each disposition under a lease (so a crashed pass cannot strand it)
/// and always writes back: progress is recorded, and once the attempt budget is
/// spent the row is parked as `abandoned` with the reason preserved. Every pass
/// logs at `error` level, because every late payment is a reconciliation
/// incident operations must acknowledge.
async fn sweep_late_payment_dispositions(
    orders: &PostgresCommerceOrderStore,
) -> Result<(), String> {
    const MAX_ATTEMPTS: i32 = 12;
    let now = sdkwork_utils_rust::datetime::now();
    let lease_until = sdkwork_utils_rust::datetime::format_unix_timestamp(now.timestamp() + 600);
    let tasks = orders
        .claim_late_payment_dispositions(
            &sdkwork_utils_rust::datetime::format_datetime(now, None),
            &lease_until,
            100,
        )
        .await
        .map_err(|error| format!("failed to claim late payment dispositions: {error:?}"))?;
    for task in tasks {
        let exhausted = task.attempts >= MAX_ATTEMPTS;
        // Bounded exponential backoff keeps a persistently failing row out of a
        // hot loop while still re-surfacing it within the hour.
        let delay = 300_i64
            .saturating_mul(1_i64 << task.attempts.clamp(0, 6))
            .min(3600);
        let reason = if task.collected_amount.is_none() {
            "late payment collected amount is unresolved; reconcile the payment attempt"
        } else {
            "late payment requires an operator refund or fulfillment decision"
        };
        orders
            .release_late_payment_disposition(
                &task,
                &sdkwork_utils_rust::datetime::format_unix_timestamp(now.timestamp() + delay),
                reason,
                exhausted,
            )
            .await
            .map_err(|error| format!("failed to release late payment disposition: {error:?}"))?;
        tracing::error!(
            target = "order.payment_compensation",
            order_id = %task.order_id,
            tenant_id = %task.tenant_id,
            order_status = %task.order_status,
            collected_amount = ?task.collected_amount,
            attempts = task.attempts,
            exhausted,
            "late payment collected on a terminal order needs reconciliation"
        );
    }
    Ok(())
}

/// Worker enablement. Enabled by default: the compensation loop is the only
/// automatic convergence for lost webhooks and for the cross-domain window
/// where a payment settles on the payment side but the order-side
/// confirmation never ran — leaving it off by default left those orders
/// diverging silently. `SDKWORK_ORDER_PAYMENT_COMPENSATION_WORKER_ENABLED=0`
/// opts a deployment out explicitly.
fn promotion_settlement_error_is_permanent(
    kind: &sdkwork_order_service::CommerceServiceErrorKind,
) -> bool {
    use sdkwork_order_service::CommerceServiceErrorKind;
    matches!(
        kind,
        CommerceServiceErrorKind::Unauthenticated
            | CommerceServiceErrorKind::Unauthorized
            | CommerceServiceErrorKind::NotFound
            | CommerceServiceErrorKind::Validation
            | CommerceServiceErrorKind::UnsupportedCapability
    )
}

fn worker_enabled_from_env() -> bool {
    match std::env::var("SDKWORK_ORDER_PAYMENT_COMPENSATION_WORKER_ENABLED") {
        Ok(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => true,
    }
}

#[cfg(test)]
mod promotion_settlement_retry_tests {
    use super::promotion_settlement_error_is_permanent;
    use sdkwork_order_service::CommerceServiceErrorKind;

    #[test]
    fn classifies_permanent_settlement_errors_by_kind() {
        for kind in [
            CommerceServiceErrorKind::Unauthenticated,
            CommerceServiceErrorKind::Unauthorized,
            CommerceServiceErrorKind::NotFound,
            CommerceServiceErrorKind::Validation,
            CommerceServiceErrorKind::UnsupportedCapability,
        ] {
            assert!(promotion_settlement_error_is_permanent(&kind), "{kind:?}");
        }
        for kind in [
            CommerceServiceErrorKind::Transport,
            CommerceServiceErrorKind::ProviderUnavailable,
            CommerceServiceErrorKind::Storage,
            CommerceServiceErrorKind::Unknown,
            CommerceServiceErrorKind::Conflict,
            CommerceServiceErrorKind::Locked,
            CommerceServiceErrorKind::InvalidState,
        ] {
            assert!(!promotion_settlement_error_is_permanent(&kind), "{kind:?}");
        }
    }
}

fn env_var_optional(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn env_i64_clamped(name: &str, default: i64, min: i64, max: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}

fn env_u64_clamped(name: &str, default: u64, min: u64, max: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}
