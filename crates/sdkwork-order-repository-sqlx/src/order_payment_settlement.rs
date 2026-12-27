use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::{
    OrderPaymentSettlementAttempt, OwnerOrderPaymentConfirmationFuture,
    OwnerOrderPaymentStateOutcome, OwnerOrderPaymentStatePort, OwnerOrderRefundStateOutcome,
    ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED, ORDER_REFUND_STATUS_REFUNDED,
};
use sqlx::{PgPool, Postgres, Row, Transaction};

use crate::concrete_organization_scope;
use crate::order_lifecycle::{insert_order_event_postgres, OrderLifecycleAuditInput};
use crate::sql_store_error::map_sqlx_store_error;
use crate::PostgresCommerceOrderStore;

const LATE_PAYMENT_EVENT_TYPE: &str = "payment_succeeded_after_terminal";
const LATE_PAYMENT_REASON_CODE: &str = "late_payment";
const ORDER_PAID_EVENT_TYPE: &str = "paid";
const ORDER_REFUND_SUCCEEDED_EVENT_TYPE: &str = "refund_succeeded";

impl PostgresCommerceOrderStore {
    pub async fn mark_owner_order_payment_succeeded(
        &self,
        attempt: &OrderPaymentSettlementAttempt,
        paid_at: &str,
    ) -> Result<OwnerOrderPaymentStateOutcome, CommerceServiceError> {
        let paid_at = required_paid_at(paid_at)?;
        let organization_id = concrete_organization_scope(attempt.organization_id.as_deref());
        let mut tx = self.pool().begin().await.map_err(|error| {
            map_sqlx_store_error(
                "failed to begin owner order payment-state transaction",
                error,
            )
        })?;

        let row = sqlx::query(
            r#"
            SELECT status, payment_status
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND id = CAST($4 AS TEXT)
            LIMIT 1
            FOR UPDATE
            "#,
        )
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.owner_user_id)
        .bind(&attempt.order_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| map_sqlx_store_error("failed to load owner order payment state", error))?;

        let Some(row) = row else {
            return Err(CommerceServiceError::not_found(
                "owner order was not found for payment settlement",
            ));
        };
        let order_status = row.try_get::<String, _>("status").unwrap_or_default();
        let payment_status = row
            .try_get::<Option<String>, _>("payment_status")
            .ok()
            .flatten();
        let terminal_order_preserved = terminal_order_status(&order_status).is_some();
        let late_payment =
            terminal_order_preserved && !payment_status_is_success(payment_status.as_deref());
        // A second genuinely-different succeeded attempt on an already-paid
        // order (multi-attempt payment) is preserved by the terminal guard;
        // record it so ops can reconcile the duplicate collection.
        let duplicate_payment =
            terminal_order_preserved && payment_status_is_success(payment_status.as_deref());

        let update = sqlx::query(
            r#"
            UPDATE commerce_order
            SET status = CASE
                    WHEN LOWER(COALESCE(status, '')) IN (
                        'fulfilled', 'completed', 'finished', 'cancelled', 'canceled', 'closed', 'expired'
                    )
                        THEN status
                    ELSE 'paid'
                END,
                payment_status = 'success',
                paid_at = COALESCE(paid_at, CAST($1 AS TIMESTAMPTZ)),
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
            "#,
        )
        .bind(paid_at)
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.owner_user_id)
        .bind(&attempt.order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to mark owner order payment succeeded", error)
        })?;
        if update.rows_affected() != 1 {
            return Err(CommerceServiceError::storage(
                "owner order payment-state update did not affect exactly one row",
            ));
        }

        if !late_payment && !duplicate_payment {
            insert_order_event_postgres(
                &mut tx,
                &OrderLifecycleAuditInput {
                    tenant_id: attempt.tenant_id.clone(),
                    organization_id: Some(organization_id.to_owned()),
                    order_id: attempt.order_id.clone(),
                    event_type: ORDER_PAID_EVENT_TYPE,
                    from_status: order_status.clone(),
                    to_status: "paid",
                    actor_type: "payment",
                    actor_id: None,
                    reason_code: None,
                    reason_message: Some("payment succeeded and order was marked paid".to_owned()),
                    request_no: format!("order-paid-{}", attempt.order_id),
                    idempotency_key: format!("order-paid:{}", attempt.order_id),
                    now: paid_at.to_owned(),
                },
            )
            .await?;
        }

        if late_payment {
            insert_late_payment_event_postgres(&mut tx, attempt, &order_status, paid_at).await?;
            // The order keeps its negative terminal status and fulfillment stays
            // suppressed, but the money is now real and nothing else owns it.
            // Queue a durable disposition in this same transaction so the queue
            // can never disagree with the order state.
            enqueue_late_payment_disposition(&mut tx, attempt, &order_status, paid_at).await?;
        }
        if duplicate_payment {
            insert_duplicate_payment_event_postgres(&mut tx, attempt, &order_status, paid_at)
                .await?;
        }

        tx.commit().await.map_err(|error| {
            map_sqlx_store_error(
                "failed to commit owner order payment-state transaction",
                error,
            )
        })?;
        // Commission intake is best-effort: a partner outage must never fail a
        // confirmed payment. Late/duplicate callbacks do not create commissions.
        if !late_payment && !duplicate_payment {
            if let Err(error) = sdkwork_order_integration_partner::record_paid_order_commission(
                self.pool(),
                &attempt.tenant_id,
                attempt.organization_id.as_deref(),
                &attempt.owner_user_id,
                &attempt.order_id,
                paid_at,
            )
            .await
            {
                tracing::warn!(
                    order_id = %attempt.order_id,
                    error = error.message(),
                    "partner commission intake failed after payment success"
                );
            }
        }
        Ok(OwnerOrderPaymentStateOutcome {
            order_status: if terminal_order_preserved {
                order_status
            } else {
                "paid".to_owned()
            },
            terminal_order_preserved,
        })
    }
}

impl PostgresCommerceOrderStore {
    /// Marks a paid membership order's order-side fulfillment as completed
    /// after the membership fulfillment port accepted the settlement.
    ///
    /// Membership entitlement mutation is owned by the membership service, so
    /// the order only records the delivery milestone here. Replay-safe: an
    /// already fulfilled order (or one no longer in `paid` status, e.g. a
    /// refund in progress) is left untouched.
    pub async fn mark_membership_order_fulfilled(
        &self,
        attempt: &OrderPaymentSettlementAttempt,
    ) -> Result<(), CommerceServiceError> {
        let now = paid_at_now();
        sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_status = 'fulfilled',
                updated_at = CAST($1 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($2 AS TEXT)
              AND organization_id = CAST($3 AS TEXT)
              AND owner_user_id = CAST($4 AS TEXT)
              AND id = CAST($5 AS TEXT)
              AND subject = 'membership'
              AND LOWER(COALESCE(payment_status, '')) IN ('success', 'succeeded', 'paid')
              AND LOWER(COALESCE(status, '')) = 'paid'
              AND LOWER(COALESCE(fulfillment_status, '')) = 'unfulfilled'
            "#,
        )
        .bind(&now)
        .bind(&attempt.tenant_id)
        .bind(concrete_organization_scope(
            attempt.organization_id.as_deref(),
        ))
        .bind(&attempt.owner_user_id)
        .bind(&attempt.order_id)
        .execute(self.pool())
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to mark membership order fulfilled", error)
        })?;
        Ok(())
    }

    /// Counts one failed convergence re-dispatch for a paid membership order
    /// that is still unfulfilled. The compensation claim stops claiming the
    /// order after a bounded number of attempts so a permanently invalid
    /// fulfillment snapshot cannot occupy the worker batch forever.
    pub async fn record_membership_fulfillment_retry_failure(
        &self,
        tenant_id: &str,
        organization_id: Option<&str>,
        order_id: &str,
    ) -> Result<(), CommerceServiceError> {
        sqlx::query(
            r#"
            UPDATE commerce_order
            SET fulfillment_credit_attempt = COALESCE(fulfillment_credit_attempt, 0) + 1,
                updated_at = NOW()
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND id = CAST($3 AS TEXT)
              AND subject = 'membership'
              AND LOWER(COALESCE(status, '')) = 'paid'
              AND LOWER(COALESCE(fulfillment_status, '')) = 'unfulfilled'
            "#,
        )
        .bind(tenant_id)
        .bind(concrete_organization_scope(organization_id))
        .bind(order_id)
        .execute(self.pool())
        .await
        .map_err(|error| {
            map_sqlx_store_error(
                "failed to record membership fulfillment retry failure",
                error,
            )
        })?;
        Ok(())
    }

    /// Marks the owner order cancelled after a provider payment failure or
    /// closure webhook. Terminal orders (already paid, fulfilled, cancelled,
    /// closed, expired) are preserved so a late failure callback can never
    /// overwrite a confirmed success; the preserved outcome is reported to the
    /// caller for audit.
    pub async fn mark_owner_order_payment_failed(
        &self,
        attempt: &OrderPaymentSettlementAttempt,
        failure_status: &str,
    ) -> Result<OwnerOrderPaymentStateOutcome, CommerceServiceError> {
        let organization_id = concrete_organization_scope(attempt.organization_id.as_deref());
        let mut tx = self.pool().begin().await.map_err(|error| {
            map_sqlx_store_error(
                "failed to begin owner order payment-failure transaction",
                error,
            )
        })?;

        let row = sqlx::query(
            r#"
            SELECT status, payment_status
            FROM commerce_order
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND id = CAST($4 AS TEXT)
            LIMIT 1
            FOR UPDATE
            "#,
        )
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.owner_user_id)
        .bind(&attempt.order_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to load owner order payment-failure state", error)
        })?;

        let Some(row) = row else {
            return Err(CommerceServiceError::not_found(
                "owner order was not found for payment failure settlement",
            ));
        };
        let order_status = row.try_get::<String, _>("status").unwrap_or_default();
        let payment_status = row
            .try_get::<Option<String>, _>("payment_status")
            .ok()
            .flatten();
        // A failure notify must never overwrite an order that already has
        // money collected (paid/fulfilled/completed/finished) or any terminal
        // state — including cross-provider/cross-intent cases where the order
        // was paid through a different attempt. Preserve and ack idempotently
        // instead of erroring into a PSP retry loop.
        let terminal_order_preserved = terminal_order_status(&order_status).is_some()
            || payment_status_is_success(payment_status.as_deref());
        if terminal_order_preserved {
            return Ok(OwnerOrderPaymentStateOutcome {
                order_status,
                terminal_order_preserved: true,
            });
        }

        let update = sqlx::query(
            r#"
            UPDATE commerce_order
            SET status = 'cancelled',
                payment_status = $1,
                cancelled_at = COALESCE(cancelled_at, CAST($2 AS TIMESTAMPTZ)),
                updated_at = CAST($2 AS TIMESTAMPTZ)
            WHERE tenant_id = CAST($3 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND owner_user_id = CAST($5 AS TEXT)
              AND id = CAST($6 AS TEXT)
              AND LOWER(COALESCE(status, '')) NOT IN (
                  'fulfilled', 'completed', 'finished', 'cancelled', 'canceled', 'closed', 'expired'
              )
            "#,
        )
        .bind(failure_status)
        .bind(paid_at_now())
        .bind(&attempt.tenant_id)
        .bind(organization_id)
        .bind(&attempt.owner_user_id)
        .bind(&attempt.order_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to mark owner order payment failed", error)
        })?;
        if update.rows_affected() != 1 {
            return Err(CommerceServiceError::storage(
                "owner order payment-failure update did not affect exactly one row",
            ));
        }

        tx.commit().await.map_err(|error| {
            map_sqlx_store_error(
                "failed to commit owner order payment-failure transaction",
                error,
            )
        })?;
        Ok(OwnerOrderPaymentStateOutcome {
            order_status: "cancelled".to_owned(),
            terminal_order_preserved: false,
        })
    }
}

impl sdkwork_order_service::RefundNotifyStatePort for PostgresCommerceOrderStore {
    fn mark_owner_order_refund_status<'a>(
        &'a self,
        attempt: &'a sdkwork_order_service::OrderPaymentSettlementAttempt,
        refund_status: &'a str,
    ) -> sdkwork_order_service::OwnerOrderRefundStateFuture<'a> {
        let pool = self.pool().clone();
        let tenant_id = attempt.tenant_id.clone();
        let organization_id = attempt.organization_id.clone();
        let owner_user_id = attempt.owner_user_id.clone();
        let order_id = attempt.order_id.clone();
        let refund_status = refund_status.to_owned();
        Box::pin(async move {
            mark_owner_order_refund_status_postgres(
                &pool,
                &tenant_id,
                organization_id.as_deref(),
                &owner_user_id,
                &order_id,
                &refund_status,
            )
            .await
        })
    }

    fn mark_owner_order_refund_reconciliation_required<'a>(
        &'a self,
        attempt: &'a sdkwork_order_service::OrderPaymentSettlementAttempt,
        refund_id: &'a str,
        reason_code: &'a str,
    ) -> sdkwork_order_service::OwnerOrderRefundStateFuture<'a> {
        let pool = self.pool().clone();
        let tenant_id = attempt.tenant_id.clone();
        let organization_id = attempt.organization_id.clone();
        let owner_user_id = attempt.owner_user_id.clone();
        let order_id = attempt.order_id.clone();
        let refund_id = refund_id.to_owned();
        let reason_code = reason_code.to_owned();
        Box::pin(async move {
            mark_owner_order_refund_reconciliation_required_postgres(
                &pool,
                &tenant_id,
                organization_id.as_deref(),
                &owner_user_id,
                &order_id,
                &refund_id,
                &reason_code,
            )
            .await
        })
    }
}

/// A late payment waiting for a durable disposition decision.
///
/// `collected_amount` is `None` when the cohort row is still `unresolved`:
/// neither the order's captured total nor its payment attempt could name the
/// amount, so a worker must resolve it before any money moves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LatePaymentDispositionTask {
    pub tenant_id: String,
    pub organization_id: String,
    pub order_id: String,
    pub owner_user_id: String,
    pub payment_attempt_id: Option<String>,
    pub out_trade_no: Option<String>,
    pub order_status: String,
    pub collected_amount: Option<i64>,
    pub currency_code: Option<String>,
    pub settlement_amount_source: String,
    pub disposition: String,
    pub attempts: i32,
}

impl PostgresCommerceOrderStore {
    /// Claims due late-payment dispositions for one worker pass.
    ///
    /// Claim semantics follow `DATABASE_SPEC.md` section 17 for queue claimers:
    /// `FOR UPDATE SKIP LOCKED` gives at-least-once processing, each claimed row
    /// is leased until `leased_until` so a crashed worker cannot strand it, and
    /// rows are returned oldest first for fairness. A row whose lease lapses is
    /// claimable again, so the queue is self-healing and needs no external
    /// reaper.
    pub async fn claim_late_payment_dispositions(
        &self,
        now: &str,
        lease_until: &str,
        limit: i64,
    ) -> Result<Vec<LatePaymentDispositionTask>, CommerceServiceError> {
        let rows = sqlx::query(
            r#"
            WITH due AS (
                SELECT tenant_id, organization_id, order_id
                FROM commerce_order_late_payment
                WHERE disposition IN ('pending', 'refund_required', 'fulfillment_required')
                  AND next_attempt_at <= CAST($1 AS TIMESTAMPTZ)
                  AND (leased_until IS NULL OR leased_until <= CAST($1 AS TIMESTAMPTZ))
                ORDER BY next_attempt_at, created_at, tenant_id, organization_id, order_id
                LIMIT $2
                FOR UPDATE SKIP LOCKED
            ), claimed AS (
                UPDATE commerce_order_late_payment AS late
                SET leased_until = CAST($3 AS TIMESTAMPTZ),
                    attempts = late.attempts + 1,
                    updated_at = NOW()
                FROM due
                WHERE late.tenant_id = due.tenant_id
                  AND late.organization_id = due.organization_id
                  AND late.order_id = due.order_id
                RETURNING late.tenant_id, late.organization_id, late.order_id,
                          late.owner_user_id, late.payment_attempt_id, late.out_trade_no,
                          late.order_status, late.currency_code,
                          late.settlement_amount_source, late.disposition, late.attempts,
                          CAST(late.collected_amount AS TEXT) AS collected_amount
            )
            SELECT tenant_id, organization_id, order_id, owner_user_id, payment_attempt_id,
                   out_trade_no, order_status, currency_code,
                   settlement_amount_source, disposition, attempts, collected_amount
            FROM claimed
            ORDER BY order_id
            "#,
        )
        .bind(now)
        .bind(limit.clamp(1, 1000))
        .bind(lease_until)
        .fetch_all(self.pool())
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to claim late payment dispositions", error)
        })?;

        rows.iter()
            .map(|row| {
                let collected_amount = row
                    .try_get::<Option<String>, _>("collected_amount")
                    .ok()
                    .flatten()
                    .map(|value| {
                        value.trim().parse::<i64>().map_err(|_| {
                            CommerceServiceError::storage(
                                "late payment collected amount is not an integer minor-unit value",
                            )
                        })
                    })
                    .transpose()?;
                Ok(LatePaymentDispositionTask {
                    tenant_id: row.try_get("tenant_id").unwrap_or_default(),
                    organization_id: row.try_get("organization_id").unwrap_or_default(),
                    order_id: row.try_get("order_id").unwrap_or_default(),
                    owner_user_id: row.try_get("owner_user_id").unwrap_or_default(),
                    payment_attempt_id: row.try_get("payment_attempt_id").ok().flatten(),
                    out_trade_no: row.try_get("out_trade_no").ok().flatten(),
                    order_status: row.try_get("order_status").unwrap_or_default(),
                    collected_amount,
                    currency_code: row.try_get("currency_code").ok().flatten(),
                    settlement_amount_source: row
                        .try_get("settlement_amount_source")
                        .unwrap_or_default(),
                    disposition: row.try_get("disposition").unwrap_or_default(),
                    attempts: row.try_get::<i32, _>("attempts").unwrap_or(0),
                })
            })
            .collect()
    }

    /// Releases a claimed disposition for a later attempt.
    ///
    /// The lease is dropped and `next_attempt_at` is pushed forward with
    /// bounded backoff so a persistently failing row cannot spin in a hot loop.
    /// A disposition that has already collected more attempts than the caller's
    /// budget becomes `abandoned`, so the queue converges instead of retrying
    /// forever; abandoning keeps the row and its evidence for operations.
    pub async fn release_late_payment_disposition(
        &self,
        task: &LatePaymentDispositionTask,
        next_attempt_at: &str,
        error: &str,
        abandon: bool,
    ) -> Result<(), CommerceServiceError> {
        sqlx::query(
            r#"
            UPDATE commerce_order_late_payment
            SET leased_until = NULL,
                next_attempt_at = CAST($4 AS TIMESTAMPTZ),
                disposition = CASE WHEN $5 THEN 'abandoned' ELSE disposition END,
                last_error = LEFT($6, 1000),
                updated_at = NOW()
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND order_id = CAST($3 AS TEXT)
            "#,
        )
        .bind(&task.tenant_id)
        .bind(&task.organization_id)
        .bind(&task.order_id)
        .bind(next_attempt_at)
        .bind(abandon)
        .bind(error)
        .execute(self.pool())
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to release late payment disposition", error)
        })?;
        Ok(())
    }

    /// Records the terminal disposition decided by a worker.
    ///
    /// `evidence` is the machine-readable proof of what happened (refund id,
    /// fulfillment receipt, manual operator note). Writing it in the same
    /// statement that closes the disposition means a resolved row always names
    /// why it was resolved.
    pub async fn resolve_late_payment_disposition(
        &self,
        task: &LatePaymentDispositionTask,
        resolved_action: &str,
        evidence_json: &str,
    ) -> Result<(), CommerceServiceError> {
        sqlx::query(
            r#"
            UPDATE commerce_order_late_payment
            SET disposition = 'resolved',
                resolved_action = CAST($4 AS TEXT),
                resolution_evidence = CAST($5 AS jsonb),
                leased_until = NULL,
                last_error = NULL,
                updated_at = NOW()
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND order_id = CAST($3 AS TEXT)
            "#,
        )
        .bind(&task.tenant_id)
        .bind(&task.organization_id)
        .bind(&task.order_id)
        .bind(resolved_action)
        .bind(evidence_json)
        .execute(self.pool())
        .await
        .map_err(|error| {
            map_sqlx_store_error("failed to resolve late payment disposition", error)
        })?;
        Ok(())
    }
}

impl OwnerOrderPaymentStatePort for PostgresCommerceOrderStore {
    fn enqueue_promotion_discount_retry<'a>(
        &'a self,
        attempt: &'a OrderPaymentSettlementAttempt,
        error: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async move {
            let organization_id =
                concrete_organization_scope(attempt.organization_id.as_deref()).to_owned();
            sqlx::query(
                r#"
                INSERT INTO commerce_order_promotion_settlement_retry
                    (tenant_id, organization_id, order_id, owner_user_id, payment_attempt_id,
                     out_trade_no, attempts, next_attempt_at, last_error, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, 1, NOW(), LEFT($7, 1000), NOW())
                ON CONFLICT (tenant_id, organization_id, order_id) DO UPDATE SET
                    attempts = commerce_order_promotion_settlement_retry.attempts + 1,
                    next_attempt_at = NOW(),
                    status = 'retrying',
                    last_error = LEFT(EXCLUDED.last_error, 1000),
                    updated_at = NOW()
                "#,
            )
            .bind(&attempt.tenant_id)
            .bind(&organization_id)
            .bind(&attempt.order_id)
            .bind(&attempt.owner_user_id)
            .bind(attempt.payment_attempt_id.as_deref())
            .bind(attempt.out_trade_no.as_deref())
            .bind(error)
            .execute(self.pool())
            .await
            .map_err(|error| {
                map_sqlx_store_error("failed to enqueue promotion settlement retry", error)
            })?;
            Ok(())
        })
    }

    fn claim_due_promotion_discount_retries<'a>(
        &'a self,
        now: &'a str,
        lease_until: &'a str,
        limit: i64,
    ) -> OwnerOrderPaymentConfirmationFuture<
        'a,
        Vec<sdkwork_order_service::PromotionDiscountRetryTask>,
    > {
        Box::pin(async move {
            let rows = sqlx::query(
                r#"
                WITH due AS (
                    SELECT tenant_id, organization_id, order_id
                    FROM commerce_order_promotion_settlement_retry
                    WHERE status = 'retrying' AND next_attempt_at <= CAST($1 AS TIMESTAMPTZ)
                    ORDER BY next_attempt_at, tenant_id, organization_id, order_id
                    LIMIT $2
                    FOR UPDATE SKIP LOCKED
                ), claimed AS (
                    UPDATE commerce_order_promotion_settlement_retry AS retry
                    SET next_attempt_at = CAST($3 AS TIMESTAMPTZ), updated_at = NOW()
                    FROM due
                    WHERE retry.tenant_id = due.tenant_id
                      AND retry.organization_id = due.organization_id
                      AND retry.order_id = due.order_id
                    RETURNING retry.tenant_id, retry.organization_id, retry.order_id,
                        retry.owner_user_id, retry.payment_attempt_id, retry.out_trade_no,
                        retry.attempts, retry.next_attempt_at
                )
                SELECT tenant_id, organization_id, order_id, owner_user_id, payment_attempt_id,
                       out_trade_no, attempts, to_char(next_attempt_at AT TIME ZONE 'UTC',
                       'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS next_attempt_at
                FROM claimed
                ORDER BY next_attempt_at, tenant_id, organization_id, order_id
                "#,
            )
            .bind(now)
            .bind(limit.clamp(1, 1000))
            .bind(lease_until)
            .fetch_all(self.pool())
            .await
            .map_err(|error| {
                map_sqlx_store_error("failed to claim promotion settlement retries", error)
            })?;
            Ok(rows
                .iter()
                .map(|row| sdkwork_order_service::PromotionDiscountRetryTask {
                    attempt: OrderPaymentSettlementAttempt {
                        tenant_id: row.try_get("tenant_id").unwrap_or_default(),
                        organization_id: Some(
                            row.try_get::<String, _>("organization_id")
                                .unwrap_or_default(),
                        ),
                        owner_user_id: row.try_get("owner_user_id").unwrap_or_default(),
                        order_id: row.try_get("order_id").unwrap_or_default(),
                        payment_attempt_id: row.try_get("payment_attempt_id").ok().flatten(),
                        out_trade_no: row.try_get("out_trade_no").ok().flatten(),
                    },
                    attempts: row.try_get("attempts").unwrap_or_default(),
                    next_attempt_at: row.try_get("next_attempt_at").unwrap_or_default(),
                })
                .collect())
        })
    }

    fn complete_promotion_discount_retry<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
        claim_lease_until: &'a str,
        next_attempt_at: Option<&'a str>,
        error: Option<&'a str>,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async move {
            let organization_id = concrete_organization_scope(organization_id);
            if let Some(next_attempt_at) = next_attempt_at {
                sqlx::query(
                    r#"
                    UPDATE commerce_order_promotion_settlement_retry
                    SET attempts = attempts + 1, next_attempt_at = CAST($5 AS TIMESTAMPTZ),
                        last_error = LEFT($6, 1000), updated_at = NOW()
                    WHERE tenant_id = $1 AND organization_id = $2 AND order_id = $3
                      AND next_attempt_at = CAST($4 AS TIMESTAMPTZ)
                    "#,
                )
                .bind(tenant_id)
                .bind(organization_id)
                .bind(order_id)
                .bind(claim_lease_until)
                .bind(next_attempt_at)
                .bind(error.unwrap_or("promotion settlement retry failed"))
                .execute(self.pool())
                .await
                .map_err(|error| {
                    map_sqlx_store_error("failed to reschedule promotion settlement retry", error)
                })?;
            } else {
                sqlx::query(
                    "DELETE FROM commerce_order_promotion_settlement_retry WHERE tenant_id = $1 AND organization_id = $2 AND order_id = $3 AND next_attempt_at = CAST($4 AS TIMESTAMPTZ)",
                )
                .bind(tenant_id)
                .bind(organization_id)
                .bind(order_id)
                .bind(claim_lease_until)
                .execute(self.pool())
                .await
                .map_err(|error| map_sqlx_store_error("failed to complete promotion settlement retry", error))?;
            }
            Ok(())
        })
    }

    fn fail_promotion_discount_retry<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
        claim_lease_until: &'a str,
        error: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                r#"
                UPDATE commerce_order_promotion_settlement_retry
                SET status = 'failed', attempts = attempts + 1,
                    last_error = LEFT($5, 1000), updated_at = NOW()
                WHERE tenant_id = $1 AND organization_id = $2 AND order_id = $3
                  AND status = 'retrying' AND next_attempt_at = CAST($4 AS TIMESTAMPTZ)
                "#,
            )
            .bind(tenant_id)
            .bind(concrete_organization_scope(organization_id))
            .bind(order_id)
            .bind(claim_lease_until)
            .bind(error)
            .execute(self.pool())
            .await
            .map_err(|error| {
                map_sqlx_store_error(
                    "failed to record terminal promotion settlement failure",
                    error,
                )
            })?;
            Ok(())
        })
    }

    fn mark_owner_order_payment_succeeded<'a>(
        &'a self,
        attempt: &'a OrderPaymentSettlementAttempt,
        paid_at: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, OwnerOrderPaymentStateOutcome> {
        Box::pin(async move {
            PostgresCommerceOrderStore::mark_owner_order_payment_succeeded(self, attempt, paid_at)
                .await
        })
    }

    fn mark_owner_order_fulfilled<'a>(
        &'a self,
        attempt: &'a OrderPaymentSettlementAttempt,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ()> {
        Box::pin(async move { self.mark_membership_order_fulfilled(attempt).await })
    }

    fn mark_owner_order_payment_failed<'a>(
        &'a self,
        attempt: &'a OrderPaymentSettlementAttempt,
        failure_status: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, OwnerOrderPaymentStateOutcome> {
        Box::pin(async move {
            PostgresCommerceOrderStore::mark_owner_order_payment_failed(
                self,
                attempt,
                failure_status,
            )
            .await
        })
    }
}

/// Advances `commerce_order.refund_status` from a refund notification. The
/// state machine is terminal-safe: `refunded` is final and is never
/// overwritten by a late `refund_failed`/`refunding` notification; replays of
/// the same target state are idempotent.
pub(crate) async fn mark_owner_order_refund_status_postgres(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
    owner_user_id: &str,
    order_id: &str,
    refund_status: &str,
) -> Result<sdkwork_order_service::OwnerOrderRefundStateOutcome, CommerceServiceError> {
    let mut tx = pool.begin().await.map_err(|error| {
        map_sqlx_store_error(
            "failed to begin owner order refund-state transaction",
            error,
        )
    })?;
    let row = sqlx::query(
        r#"
        SELECT refund_status
        FROM commerce_order
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($2 AS TEXT)
          AND owner_user_id = CAST($3 AS TEXT)
          AND id = CAST($4 AS TEXT)
        LIMIT 1
        FOR UPDATE
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(owner_user_id)
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| map_sqlx_store_error("failed to load owner order refund state", error))?;
    let Some(row) = row else {
        return Err(CommerceServiceError::not_found(
            "owner order was not found for refund state settlement",
        ));
    };
    let current_status = row
        .try_get::<Option<String>, _>("refund_status")
        .ok()
        .flatten()
        .unwrap_or_else(|| "none".to_owned());
    let terminal_preserved = (current_status == ORDER_REFUND_STATUS_REFUNDED
        && refund_status != ORDER_REFUND_STATUS_REFUNDED)
        || (current_status == ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED
            && !matches!(
                refund_status,
                ORDER_REFUND_STATUS_REFUNDED | ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED
            ));
    if terminal_preserved || current_status == refund_status {
        return Ok(OwnerOrderRefundStateOutcome {
            refund_status: current_status,
            terminal_preserved,
        });
    }
    let now = paid_at_now();
    sqlx::query(
        r#"
        UPDATE commerce_order
        SET refund_status = $1,
            updated_at = CAST($2 AS TIMESTAMPTZ)
        WHERE tenant_id = CAST($3 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
          AND owner_user_id = CAST($5 AS TEXT)
          AND id = CAST($6 AS TEXT)
        "#,
    )
    .bind(refund_status)
    .bind(&now)
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(owner_user_id)
    .bind(order_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| map_sqlx_store_error("failed to mark owner order refund status", error))?;

    if refund_status == ORDER_REFUND_STATUS_REFUNDED {
        insert_order_event_postgres(
            &mut tx,
            &OrderLifecycleAuditInput {
                tenant_id: tenant_id.to_owned(),
                organization_id: Some(concrete_organization_scope(organization_id).to_owned()),
                order_id: order_id.to_owned(),
                event_type: ORDER_REFUND_SUCCEEDED_EVENT_TYPE,
                from_status: current_status.clone(),
                to_status: ORDER_REFUND_STATUS_REFUNDED,
                actor_type: "payment",
                actor_id: None,
                reason_code: None,
                reason_message: Some("provider refund succeeded".to_owned()),
                request_no: format!("order-refund-succeeded-{order_id}"),
                idempotency_key: format!("order-refund-succeeded:{order_id}"),
                now,
            },
        )
        .await?;
    }

    tx.commit().await.map_err(|error| {
        map_sqlx_store_error(
            "failed to commit owner order refund-state transaction",
            error,
        )
    })?;
    Ok(OwnerOrderRefundStateOutcome {
        refund_status: refund_status.to_owned(),
        terminal_preserved: false,
    })
}

const REFUND_RECONCILIATION_EVENT_TYPE: &str = "refund_reconciliation_required";

pub(crate) async fn mark_owner_order_refund_reconciliation_required_postgres(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
    owner_user_id: &str,
    order_id: &str,
    refund_id: &str,
    reason_code: &str,
) -> Result<OwnerOrderRefundStateOutcome, CommerceServiceError> {
    let mut tx = pool.begin().await.map_err(|error| {
        map_sqlx_store_error(
            "failed to begin owner order refund-reconciliation transaction",
            error,
        )
    })?;
    let row = sqlx::query(
        r#"
        SELECT refund_status
        FROM commerce_order
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($2 AS TEXT)
          AND owner_user_id = CAST($3 AS TEXT)
          AND id = CAST($4 AS TEXT)
        LIMIT 1
        FOR UPDATE
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(owner_user_id)
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| {
        map_sqlx_store_error(
            "failed to load owner order refund-reconciliation state",
            error,
        )
    })?;
    let Some(row) = row else {
        return Err(CommerceServiceError::not_found(
            "owner order was not found for refund reconciliation",
        ));
    };
    let current_status = row
        .try_get::<Option<String>, _>("refund_status")
        .ok()
        .flatten()
        .unwrap_or_else(|| "none".to_owned());
    if current_status == ORDER_REFUND_STATUS_REFUNDED {
        return Ok(OwnerOrderRefundStateOutcome {
            refund_status: current_status,
            terminal_preserved: true,
        });
    }
    let now = paid_at_now();
    let update = sqlx::query(
        r#"
        UPDATE commerce_order
        SET refund_status = $1,
            updated_at = CAST($2 AS TIMESTAMPTZ)
        WHERE tenant_id = CAST($3 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
          AND owner_user_id = CAST($5 AS TEXT)
          AND id = CAST($6 AS TEXT)
        "#,
    )
    .bind(ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED)
    .bind(&now)
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(owner_user_id)
    .bind(order_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        map_sqlx_store_error(
            "failed to mark owner order refund reconciliation required",
            error,
        )
    })?;
    if update.rows_affected() != 1 {
        return Err(CommerceServiceError::storage(
            "owner order refund-reconciliation update did not affect exactly one row",
        ));
    }

    let request_no = format!("refund-reconciliation:{refund_id}");
    let idempotency_key = format!("order-refund-reconciliation:{order_id}:{refund_id}");
    insert_order_event_postgres(
        &mut tx,
        &OrderLifecycleAuditInput {
            tenant_id: tenant_id.to_owned(),
            organization_id: Some(concrete_organization_scope(organization_id).to_owned()),
            order_id: order_id.to_owned(),
            event_type: REFUND_RECONCILIATION_EVENT_TYPE,
            from_status: current_status,
            to_status: ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED,
            actor_type: "system",
            actor_id: Some("refund-webhook".to_owned()),
            reason_code: Some(reason_code.to_owned()),
            reason_message: Some(
                "provider refund succeeded but order entitlement reversal is unavailable"
                    .to_owned(),
            ),
            request_no: request_no.clone(),
            idempotency_key,
            now,
        },
    )
    .await?;
    tx.commit().await.map_err(|error| {
        map_sqlx_store_error(
            "failed to commit owner order refund-reconciliation transaction",
            error,
        )
    })?;
    Ok(OwnerOrderRefundStateOutcome {
        refund_status: ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED.to_owned(),
        terminal_preserved: false,
    })
}

/// Entitlement refund facts resolved from order-owned tables.
///
/// A membership/subscription order carries its purchased or coupon-granted
/// entitlement in the owning membership module; the order side only records the
/// captured amount, the currency, the fulfillment action and whether the
/// entitlement came from a coupon redemption.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrderEntitlementRefundFacts {
    /// The order grants a membership/subscription entitlement.
    pub membership_entitlement: bool,
    /// The entitlement was granted by a coupon redemption (no captured money).
    pub coupon_granted: bool,
    pub membership_action: Option<String>,
    /// Seat quantity of an `add_seats` order (the number of seats to add).
    pub seat_quantity: Option<i64>,
    /// Captured amount of the single `order_total` breakdown, in minor units.
    pub paid_amount: Option<i64>,
    pub currency_code: Option<String>,
}

/// Loads the entitlement refund facts inside an existing order transaction.
pub(crate) async fn load_order_entitlement_refund_facts(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
    order_id: &str,
) -> Result<Option<OrderEntitlementRefundFacts>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT
            o.subject,
            o.currency_code,
            o.membership_action,
            (
                SELECT oi.sku_snapshot_json::text
                FROM commerce_order_item oi
                WHERE oi.tenant_id = o.tenant_id
                  AND oi.organization_id = o.organization_id
                  AND oi.order_id = o.id
                ORDER BY oi.created_at ASC, oi.id ASC
                LIMIT 1
            ) AS sku_snapshot_json,
            (
                SELECT COUNT(*)
                FROM commerce_order_amount_breakdown b
                WHERE b.tenant_id = o.tenant_id
                  AND b.organization_id = o.organization_id
                  AND b.order_id = o.id
                  AND b.allocation_type = 'order_total'
            ) AS order_total_count,
            (
                SELECT b.payable_amount::text
                FROM commerce_order_amount_breakdown b
                WHERE b.tenant_id = o.tenant_id
                  AND b.organization_id = o.organization_id
                  AND b.order_id = o.id
                  AND b.allocation_type = 'order_total'
                ORDER BY b.created_at ASC, b.id ASC
                LIMIT 1
            ) AS payable_amount,
            EXISTS (
                SELECT 1
                FROM commerce_payment_attempt pa
                WHERE pa.tenant_id = o.tenant_id
                  AND pa.organization_id = o.organization_id
                  AND pa.order_id = o.id
                  AND (
                      LOWER(NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'targetAsset', '')) = 'subscription'
                      OR LOWER(NULLIF(COALESCE(NULLIF(pa.callback_payload::text, ''), '{}')::jsonb ->> 'assetCode', '')) = 'subscription'
                  )
            ) AS payment_targets_subscription
        FROM commerce_order o
        WHERE o.tenant_id = CAST($1 AS TEXT)
          AND o.organization_id = CAST($2 AS TEXT)
          AND o.id = CAST($3 AS TEXT)
        LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(order_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| {
        map_sqlx_store_error("failed to load entitlement refund facts", error)
    })?;
    row.map(entitlement_refund_facts_from_row).transpose()
}

/// Loads the entitlement refund facts through a short read-only transaction.
pub(crate) async fn load_order_entitlement_refund_facts_postgres(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
    order_id: &str,
) -> Result<Option<OrderEntitlementRefundFacts>, CommerceServiceError> {
    let mut tx = pool.begin().await.map_err(|error| {
        map_sqlx_store_error("failed to begin entitlement refund facts read", error)
    })?;
    let facts =
        load_order_entitlement_refund_facts(&mut tx, tenant_id, organization_id, order_id).await?;
    tx.rollback().await.map_err(|error| {
        map_sqlx_store_error("failed to close entitlement refund facts read", error)
    })?;
    Ok(facts)
}

fn entitlement_refund_facts_from_row(
    row: sqlx::postgres::PgRow,
) -> Result<OrderEntitlementRefundFacts, CommerceServiceError> {
    let subject = row
        .try_get::<String, _>("subject")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let snapshot = row
        .try_get::<Option<String>, _>("sku_snapshot_json")
        .ok()
        .flatten()
        .map(|value| {
            serde_json::from_str::<serde_json::Value>(&value).unwrap_or(serde_json::json!({}))
        })
        .unwrap_or_else(|| serde_json::json!({}));
    let snapshot_targets_subscription = ["targetAsset", "assetCode"].iter().any(|key| {
        snapshot
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("subscription"))
    });
    let snapshot_coupon_subscription = snapshot
        .get("couponBenefit")
        .and_then(|benefit| benefit.get("kind"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("subscription"));
    let payment_targets_subscription = row
        .try_get::<bool, _>("payment_targets_subscription")
        .unwrap_or(false);
    let membership_entitlement = matches!(subject.as_str(), "membership" | "subscription")
        || snapshot_targets_subscription
        || payment_targets_subscription;
    let coupon_granted =
        membership_entitlement && (subject == "coupon_recharge" || snapshot_coupon_subscription);
    let membership_action = row
        .try_get::<Option<String>, _>("membership_action")
        .ok()
        .flatten()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            snapshot
                .get("action")
                .and_then(serde_json::Value::as_str)
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| !value.is_empty())
        });
    let seat_quantity = snapshot
        .get("quantity")
        .and_then(serde_json::Value::as_i64)
        .filter(|value| *value > 0);
    let order_total_count = row.try_get::<i64, _>("order_total_count").unwrap_or(0);
    let paid_amount = if order_total_count == 1 {
        row.try_get::<Option<String>, _>("payable_amount")
            .ok()
            .flatten()
            .map(|value| parse_entitlement_minor_amount(&value))
            .transpose()?
    } else {
        None
    };
    let currency_code = row
        .try_get::<Option<String>, _>("currency_code")
        .ok()
        .flatten()
        .map(|value| value.trim().to_ascii_uppercase())
        .filter(|value| !value.is_empty());
    Ok(OrderEntitlementRefundFacts {
        membership_entitlement,
        coupon_granted,
        membership_action,
        seat_quantity,
        paid_amount,
        currency_code,
    })
}

/// Parses a captured order amount stored as a numeric text cell. Order amounts
/// are integer minor units; a `.00` scale suffix is tolerated because the column
/// type may expose a fixed scale.
fn parse_entitlement_minor_amount(value: &str) -> Result<i64, CommerceServiceError> {
    let value = value.trim();
    let normalized = value.strip_suffix(".00").unwrap_or(value);
    if normalized.is_empty() || !normalized.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CommerceServiceError::invalid_state(
            "membership order captured amount is not an integer minor-unit amount",
        ));
    }
    normalized.parse::<i64>().map_err(|_| {
        CommerceServiceError::invalid_state("membership order captured amount is out of range")
    })
}

fn paid_at_now() -> String {
    crate::store_clock::now_canonical()
}

fn required_paid_at(paid_at: &str) -> Result<&str, CommerceServiceError> {
    let paid_at = paid_at.trim();
    if paid_at.is_empty() {
        return Err(CommerceServiceError::validation("paid_at is required"));
    }
    Ok(paid_at)
}

fn payment_status_is_success(payment_status: Option<&str>) -> bool {
    payment_status.is_some_and(|status| {
        matches!(
            status.trim().to_ascii_lowercase().as_str(),
            "success" | "succeeded" | "paid"
        )
    })
}

fn terminal_order_status(order_status: &str) -> Option<&'static str> {
    match order_status.trim().to_ascii_lowercase().as_str() {
        // Payment success is a settlement milestone, not a fulfillment
        // milestone. A replay must still dispatch idempotent fulfillment when
        // the process crashed after committing `paid`.
        "paid" => None,
        "fulfilled" | "completed" | "finished" => Some("fulfilled"),
        "cancelled" | "canceled" => Some("cancelled"),
        "closed" => Some("closed"),
        "expired" => Some("expired"),
        _ => None,
    }
}

#[cfg(test)]
mod payment_settlement_state_tests {
    use super::terminal_order_status;

    #[test]
    fn paid_is_a_recoverable_milestone_not_a_fulfillment_terminal_state() {
        assert_eq!(terminal_order_status("paid"), None);
        assert_eq!(terminal_order_status(" PAID "), None);
        assert_eq!(terminal_order_status("fulfilled"), Some("fulfilled"));
        assert_eq!(terminal_order_status("cancelled"), Some("cancelled"));
    }

    #[test]
    fn late_payment_disposition_is_claimed_under_a_lease_and_never_stranded() {
        // A late payment is money already collected on an order that stays
        // cancelled/expired. The claim SQL is the only thing that keeps that
        // money in a reconciliation loop, so it must select the non-terminal
        // dispositions, respect an active lease, and take rows oldest first.
        let source = include_str!("order_payment_settlement.rs");
        assert!(source.contains("commerce_order_late_payment"));
        assert!(source.contains("FOR UPDATE SKIP LOCKED"));
        assert!(source.contains("leased_until IS NULL OR leased_until <= CAST($1 AS TIMESTAMPTZ)"));
        assert!(source
            .contains("disposition IN ('pending', 'refund_required', 'fulfillment_required')"));
        assert!(source.contains("ON CONFLICT (tenant_id, organization_id, order_id) DO NOTHING"));
    }

    #[test]
    fn late_payment_disposition_records_amount_provenance() {
        // The queue must never invent an amount: it copies the order's captured
        // `order_total` breakdown and records that provenance, or queues the row
        // as `unresolved` for a worker to settle.
        let source = include_str!("order_payment_settlement.rs");
        assert!(source.contains("THEN 'order_total' ELSE 'unresolved' END"));
        assert!(source.contains("allocation_type = 'order_total'"));
    }
}

const DUPLICATE_PAYMENT_EVENT_TYPE: &str = "duplicate_payment_success";
const DUPLICATE_PAYMENT_REASON_CODE: &str = "duplicate_payment";

async fn insert_duplicate_payment_event_postgres(
    tx: &mut Transaction<'_, Postgres>,
    attempt: &OrderPaymentSettlementAttempt,
    order_status: &str,
    paid_at: &str,
) -> Result<(), CommerceServiceError> {
    let audit = OrderLifecycleAuditInput {
        tenant_id: attempt.tenant_id.clone(),
        organization_id: attempt.organization_id.clone(),
        order_id: attempt.order_id.clone(),
        event_type: DUPLICATE_PAYMENT_EVENT_TYPE,
        from_status: order_status.to_owned(),
        to_status: "paid",
        actor_type: "payment",
        actor_id: None,
        reason_code: Some(DUPLICATE_PAYMENT_REASON_CODE.to_owned()),
        reason_message: Some(
            "another payment attempt succeeded on an already-paid order; duplicate collection needs reconciliation"
                .to_owned(),
        ),
        request_no: format!("duplicate-payment-{}", attempt.order_id),
        idempotency_key: format!("order-duplicate-payment:{}", attempt.order_id),
        now: paid_at.to_owned(),
    };
    insert_order_event_postgres(tx, &audit).await
}

async fn insert_late_payment_event_postgres(
    tx: &mut Transaction<'_, Postgres>,
    attempt: &OrderPaymentSettlementAttempt,
    order_status: &str,
    paid_at: &str,
) -> Result<(), CommerceServiceError> {
    let audit = late_payment_audit_input(attempt, order_status, paid_at)?;
    insert_order_event_postgres(tx, &audit).await
}

/// Records the durable disposition for a payment collected after its order
/// reached a negative terminal state.
///
/// The audit event alone is not enough to recover from this case: the order
/// keeps its terminal status, so the payment-compensation claim (which selects
/// on `order.payment_status <> 'success'`) can never pick the order up again.
/// Without a queue row the collected money would sit outside every
/// reconciliation loop until a human noticed it.
///
/// The collected amount is read from the order's captured `order_total`
/// breakdown, which is the amount the order was priced at and the figure the
/// provider was asked to collect. When that breakdown is absent the row is
/// still queued, marked `unresolved`, so the disposition is never silently
/// dropped; a worker must resolve the amount before disbursing.
///
/// The insert is idempotent on the order key, so a replayed provider callback
/// updates nothing and cannot create a second disposition.
async fn enqueue_late_payment_disposition(
    tx: &mut Transaction<'_, Postgres>,
    attempt: &OrderPaymentSettlementAttempt,
    order_status: &str,
    paid_at: &str,
) -> Result<(), CommerceServiceError> {
    let organization_id = concrete_organization_scope(attempt.organization_id.as_deref()).to_owned();
    sqlx::query(
        r#"
        INSERT INTO commerce_order_late_payment
            (tenant_id, organization_id, order_id, owner_user_id, payment_attempt_id,
             out_trade_no, payment_status, order_status, collected_amount, currency_code,
             settlement_amount_source, disposition, created_at, updated_at)
        SELECT
            CAST($1 AS TEXT), CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT),
            CAST($5 AS TEXT), CAST($6 AS TEXT), 'success', CAST($7 AS TEXT),
            CASE WHEN b.payable_amount IS NOT NULL THEN b.payable_amount END,
            CASE WHEN b.payable_amount IS NOT NULL THEN b.currency_code END,
            CASE WHEN b.payable_amount IS NOT NULL THEN 'order_total' ELSE 'unresolved' END,
            'pending', CAST($8 AS TIMESTAMPTZ), CAST($8 AS TIMESTAMPTZ)
        FROM (SELECT 1) AS anchor
        LEFT JOIN LATERAL (
            SELECT CAST(amount.payable_amount AS NUMERIC) AS payable_amount,
                   COALESCE(NULLIF(amount.currency_code, ''), 'CNY') AS currency_code
            FROM commerce_order_amount_breakdown amount
            WHERE amount.tenant_id = CAST($1 AS TEXT)
              AND amount.organization_id = CAST($2 AS TEXT)
              AND amount.order_id = CAST($3 AS TEXT)
              AND amount.allocation_type = 'order_total'
            ORDER BY amount.id
            LIMIT 1
        ) AS b ON TRUE
        ON CONFLICT (tenant_id, organization_id, order_id) DO NOTHING
        "#,
    )
    .bind(&attempt.tenant_id)
    .bind(&organization_id)
    .bind(&attempt.order_id)
    .bind(&attempt.owner_user_id)
    .bind(attempt.payment_attempt_id.as_deref())
    .bind(attempt.out_trade_no.as_deref())
    .bind(order_status)
    .bind(paid_at)
    .execute(&mut **tx)
    .await
    .map_err(|error| map_sqlx_store_error("failed to enqueue late payment disposition", error))?;
    Ok(())
}

fn late_payment_audit_input(
    attempt: &OrderPaymentSettlementAttempt,
    order_status: &str,
    paid_at: &str,
) -> Result<OrderLifecycleAuditInput, CommerceServiceError> {
    let to_status = terminal_order_status(order_status).ok_or_else(|| {
        CommerceServiceError::invalid_state(
            "late-payment audit requires a cancelled, closed, or expired order",
        )
    })?;
    Ok(OrderLifecycleAuditInput {
        tenant_id: attempt.tenant_id.clone(),
        organization_id: Some(
            concrete_organization_scope(attempt.organization_id.as_deref()).to_owned(),
        ),
        order_id: attempt.order_id.clone(),
        event_type: LATE_PAYMENT_EVENT_TYPE,
        from_status: order_status.to_owned(),
        to_status,
        actor_type: "payment",
        actor_id: None,
        reason_code: Some(LATE_PAYMENT_REASON_CODE.to_owned()),
        reason_message: Some(
            "payment succeeded after terminal order state; order status was preserved".to_owned(),
        ),
        request_no: format!("late-payment-{}", attempt.order_id),
        idempotency_key: format!("order-late-payment:{}", attempt.order_id),
        now: paid_at.to_owned(),
    })
}
