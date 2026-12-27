//! Order-owned orchestration for a dedicated team seat-shrink refund.
//!
//! The membership owner commits the irreversible shrink first. Only after its
//! receipt exists does this module create a frozen partial-refund quote and a
//! dedicated obligation. The final PSP call is intentionally left unwired:
//! existing full-purchase refund execution must never be used for this purpose.

use sdkwork_contract_service::CommerceServiceError;
use sdkwork_membership_repository_sqlx::{
    AppMembershipStore, PostgresCommerceMembershipStore, TeamSubscriptionShrinkCommand,
    TeamSubscriptionShrinkOutcome,
};
use sdkwork_order_service::{
    AccountValueOrderSubject, AccountValueRequestReviewAction, CreateMembershipSeatShrinkOutcome,
    CreateMembershipSeatShrinkRequestCommand, MEMBERSHIP_SEAT_SHRINK_REFUND_POLICY_VERSION,
    MembershipSeatRefundQuote, MembershipSeatRefundQuoteLine, MembershipSeatShrinkFuture,
    MembershipSeatShrinkFuturePeriod, MembershipSeatShrinkPort, MembershipSeatShrinkReceipt,
    MembershipSeatShrinkRefundBasis, MembershipSeatShrinkRefundBeginCommand,
    MembershipSeatShrinkRefundOutcomeCommand, MembershipSeatShrinkRefundSettlementCommand,
    MembershipSeatShrinkRequest, NoopAccountValueLedgerPort, NoopCouponRedemptionReversalPort,
    NoopCouponSubscriptionRevokePort, NoopMembershipPurchaseRefundPort,
    NoopPaymentPayoutExecutorPort, PaymentRefundExecutorPort, ReviewAccountValueRequestCommand,
    UnavailablePhysicalInventoryReservationPort, execute_account_value_request_review,
    membership_seat_shrink_refund_psp_idempotency_key,
};
use sqlx::{PgPool, Postgres, Row, Transaction};

use crate::concrete_organization_scope;

/// Production adapter over the membership owner. Its app service authorization
/// requires the caller to hold full-organization `TEAM_SEAT_MANAGE`.
pub struct RepositoryMembershipSeatShrinkPort {
    store: PostgresCommerceMembershipStore,
}

impl RepositoryMembershipSeatShrinkPort {
    pub fn new(pool: PgPool) -> Self {
        Self {
            store: PostgresCommerceMembershipStore::new(pool),
        }
    }
}

fn receipt_from_membership(outcome: TeamSubscriptionShrinkOutcome) -> MembershipSeatShrinkReceipt {
    MembershipSeatShrinkReceipt {
        shrink_id: outcome.shrink_id,
        subscription_id: outcome.subscription_id,
        previous_seats: outcome.previous_seats,
        occupied_seats: outcome.occupied_seats,
        floor_seats: outcome.floor_seats,
        target_seats: outcome.target_seats,
        version: outcome.version,
        accepted_at: outcome.accepted_at,
        replayed: outcome.replayed,
        no_op: outcome.no_op,
        credit_cap_posting_id: outcome.credit_cap_posting_id,
        handling_ref: outcome.handling_ref,
        future_periods: outcome
            .future_periods
            .into_iter()
            .map(|period| MembershipSeatShrinkFuturePeriod {
                period_id: period.period_id,
                source_order_id: period.source_order_id,
                target_seats: period.target_seats,
            })
            .collect(),
    }
}

impl MembershipSeatShrinkPort for RepositoryMembershipSeatShrinkPort {
    fn shrink_team_subscription<'a>(
        &'a self,
        command: MembershipSeatShrinkRequest,
    ) -> MembershipSeatShrinkFuture<'a, MembershipSeatShrinkReceipt> {
        Box::pin(async move {
            let outcome = self
                .store
                .shrink_team_subscription(TeamSubscriptionShrinkCommand {
                    scope: sdkwork_membership_repository_sqlx::AppMembershipTeamScope {
                        tenant_id: command.tenant_id,
                        organization_id: command.organization_id,
                        user_id: command.owner_user_id,
                    },
                    subscription_id: command.subscription_id,
                    expected_version: command.expected_version,
                    target_seats: command.target_seats,
                    idempotency_key: command.idempotency_key,
                    accepted_at: command.accepted_at,
                    handling_ref: command.handling_ref,
                    future_periods: command
                        .future_periods
                        .into_iter()
                        .map(|period| {
                            sdkwork_membership_repository_sqlx::TeamSubscriptionShrinkFuturePeriod {
                                period_id: period.period_id,
                                source_order_id: period.source_order_id,
                                target_seats: period.target_seats,
                            }
                        })
                        .collect(),
                })
                .await?;
            Ok(receipt_from_membership(outcome))
        })
    }
}

fn store_error(operation: &'static str, error: sqlx::Error) -> CommerceServiceError {
    CommerceServiceError::storage(format!("{operation}: {error}"))
}

fn text(row: &sqlx::postgres::PgRow, column: &str) -> String {
    row.try_get::<String, _>(column).unwrap_or_default()
}

fn optional_text(row: &sqlx::postgres::PgRow, column: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(column).ok().flatten()
}

fn integer(row: &sqlx::postgres::PgRow, column: &str) -> i64 {
    row.try_get::<i64, _>(column).unwrap_or(0)
}

fn optional_integer(row: &sqlx::postgres::PgRow, column: &str) -> Option<i64> {
    row.try_get::<Option<i64>, _>(column).ok().flatten()
}

fn member_timestamp(
    value: &str,
    field: &str,
) -> Result<chrono::DateTime<chrono::Utc>, CommerceServiceError> {
    chrono::DateTime::parse_from_rfc3339(value.trim())
        .map(|value| value.with_timezone(&chrono::Utc))
        .or_else(|_| {
            sdkwork_utils_rust::parse_datetime(value.trim(), None)
                .map(|value| value.with_timezone(&chrono::Utc))
                .ok_or(())
        })
        .map_err(|_| {
            CommerceServiceError::validation(format!("membership seat shrink {field} is invalid"))
        })
}

fn fingerprint(command: &CreateMembershipSeatShrinkRequestCommand) -> String {
    sdkwork_utils_rust::sha256_hash(
        format!(
            "{}|{}|{}|{}|{}|{}",
            command.tenant_id,
            command.organization_id.as_deref().unwrap_or(""),
            command.owner_user_id,
            command.subscription_id,
            command.expected_version,
            command.target_seats
        )
        .as_bytes(),
    )
}

fn request_id(_command: &CreateMembershipSeatShrinkRequestCommand, fingerprint: &str) -> String {
    format!("membership-seat-shrink-{fingerprint}")
}

fn quote_amount(
    refundable_before_minor: i64,
    removed_seats: i64,
    previous_seats: i64,
    remaining_micros: i64,
    period_micros: i64,
) -> Result<i64, CommerceServiceError> {
    if refundable_before_minor < 0
        || removed_seats <= 0
        || previous_seats <= 0
        || remaining_micros <= 0
        || period_micros <= 0
        || remaining_micros > period_micros
    {
        return Err(CommerceServiceError::validation(
            "membership seat shrink refund quote inputs are invalid",
        ));
    }
    let numerator = i128::from(refundable_before_minor)
        * i128::from(removed_seats)
        * i128::from(remaining_micros);
    let denominator = i128::from(previous_seats) * i128::from(period_micros);
    i64::try_from(numerator / denominator)
        .map_err(|_| CommerceServiceError::validation("membership seat shrink refund overflows"))
}

#[derive(Clone, Debug)]
struct QuotePaymentSnapshot {
    payment_attempt_id: String,
    payment_method: String,
    provider_code: String,
    captured_amount_minor: i64,
    captured_currency_code: String,
}

struct PreparedQuote {
    quote: Option<MembershipSeatRefundQuote>,
    no_op: bool,
}

#[derive(Clone, Debug)]
struct PaidPeriodTerm {
    period_id: String,
    period_starts_at: chrono::DateTime<chrono::Utc>,
    period_ends_at: chrono::DateTime<chrono::Utc>,
    is_current: bool,
    term_version: i64,
    term_currency: String,
    term_source_order_id: String,
}

#[derive(Clone, Debug)]
struct PaidEvidenceSeed {
    period_index: usize,
    period_kind: &'static str,
    source_order_id: String,
    source_order_item_id: Option<String>,
    source_action: String,
    paid_amount_minor: i64,
    currency_code: String,
    coverage_starts_at: chrono::DateTime<chrono::Utc>,
    coverage_ends_at: chrono::DateTime<chrono::Utc>,
    coverage_micros: i64,
}

async fn load_quote_payment_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipSeatShrinkRequestCommand,
    organization_id: &str,
    source_order_id: &str,
    paid_amount_minor: i64,
    currency_code: &str,
) -> Result<QuotePaymentSnapshot, CommerceServiceError> {
    let order = sqlx::query(
        r#"
        SELECT
            o.status, o.payment_status, o.paid_at,
            COALESCE(ab.payable_amount, 0)::TEXT AS payable_amount,
            COALESCE(ab.currency_code, o.currency_code) AS currency_code
        FROM commerce_order o
        LEFT JOIN LATERAL (
            SELECT b.payable_amount, b.currency_code
            FROM commerce_order_amount_breakdown b
            WHERE b.tenant_id = o.tenant_id
              AND b.organization_id = o.organization_id
              AND b.order_id = o.id
              AND b.allocation_type = 'order_total'
            ORDER BY b.created_at DESC, b.id DESC LIMIT 1
        ) ab ON TRUE
        WHERE o.tenant_id = CAST($1 AS TEXT)
          AND o.organization_id = CAST($2 AS TEXT)
          AND o.owner_user_id = CAST($3 AS TEXT)
          AND o.id = $4
          AND o.subject = 'membership'
        LIMIT 1
        "#,
    )
    .bind(&command.tenant_id)
    .bind(organization_id)
    .bind(&command.owner_user_id)
    .bind(source_order_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| store_error("failed to load membership seat shrink paid order", error))?;
    let Some(order) = order else {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: a paid membership order was not found",
        ));
    };
    let payment_status = text(&order, "payment_status").to_ascii_lowercase();
    let order_status = text(&order, "status").to_ascii_lowercase();
    let paid = order
        .try_get::<Option<String>, _>("paid_at")
        .ok()
        .flatten()
        .is_some()
        || matches!(payment_status.as_str(), "success" | "succeeded" | "paid")
        || matches!(order_status.as_str(), "paid" | "fulfilled" | "completed");
    if !paid
        || text(&order, "payable_amount").trim().parse::<i64>().ok() != Some(paid_amount_minor)
        || !text(&order, "currency_code").eq_ignore_ascii_case(currency_code)
    {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: paid order snapshot does not match the fulfillment paid amount and currency",
        ));
    }
    let payment_attempts = sqlx::query(
        r#"
        SELECT id, payment_method, provider_code,
               CAST(amount AS BIGINT) AS amount, currency_code
        FROM commerce_payment_attempt
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($2 AS TEXT)
          AND owner_user_id = CAST($3 AS TEXT)
          AND order_id = $4
          AND deleted_at IS NULL
          AND LOWER(COALESCE(status, '')) IN ('succeeded', 'success', 'paid')
        ORDER BY created_at DESC, id DESC
        "#,
    )
    .bind(&command.tenant_id)
    .bind(organization_id)
    .bind(&command.owner_user_id)
    .bind(source_order_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to load membership seat shrink captured payment",
            error,
        )
    })?;
    if payment_attempts.is_empty() {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: a succeeded captured payment attempt is required before seat shrink",
        ));
    }
    if payment_attempts.len() != 1 {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_ambiguous: exactly one succeeded captured payment attempt per paid order is required",
        ));
    }
    let payment_attempt = &payment_attempts[0];
    let captured_amount_minor = integer(payment_attempt, "amount");
    let captured_currency_code = text(payment_attempt, "currency_code").to_ascii_uppercase();
    if captured_amount_minor != paid_amount_minor
        || captured_currency_code != currency_code.to_ascii_uppercase()
    {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_mismatch: captured payment does not match the paid fulfillment amount and currency",
        ));
    }
    Ok(QuotePaymentSnapshot {
        payment_attempt_id: text(payment_attempt, "id"),
        payment_method: text(payment_attempt, "payment_method"),
        provider_code: text(payment_attempt, "provider_code"),
        captured_amount_minor,
        captured_currency_code,
    })
}

/// Every nonfailed refund/allocation already consumed for one paid order:
/// generic purchase refund requests (never the dedicated mirror rows), live
/// seat-shrink obligations, and committed shrink quote lines whose obligation
/// has not been materialized yet. Each financial artifact is counted once.
async fn load_prior_order_refunds(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: &str,
    source_order_id: &str,
    exclude_obligation_id: &str,
) -> Result<i64, CommerceServiceError> {
    let total: i64 = sqlx::query_scalar(
        r#"
        SELECT (
            COALESCE((
                SELECT SUM(CAST(amount AS NUMERIC))
                FROM commerce_order_refund_request
                WHERE tenant_id = CAST($1 AS TEXT)
                  AND organization_id = CAST($4 AS TEXT)
                  AND original_order_id = $2
                  AND purpose <> 'membership_seat_shrink'
                  AND status NOT IN ('rejected', 'provider_refund_failed')
            ), 0)
            + COALESCE((
                SELECT SUM(amount_minor)
                FROM commerce_membership_seat_refund_obligation
                WHERE tenant_id = CAST($1 AS TEXT)
                  AND organization_id = CAST($4 AS TEXT)
                  AND source_order_id = $2
                  AND status <> 'failed'
                  AND ($3 = '' OR id <> $3)
            ), 0)
            + COALESCE((
                SELECT SUM(l.quoted_refund_minor)
                FROM commerce_membership_seat_refund_quote_line l
                JOIN commerce_membership_seat_shrink_request r
                  ON r.tenant_id = l.tenant_id
                 AND r.organization_id = l.organization_id
                 AND r.id = l.request_id
                WHERE l.tenant_id = CAST($1 AS TEXT)
                  AND l.organization_id = CAST($4 AS TEXT)
                  AND l.source_order_id = $2
                  AND r.status IN (
                      'membership_committing', 'refund_obligation_pending',
                      'refunded', 'no_refund'
                  )
                  AND NOT EXISTS (
                      SELECT 1
                      FROM commerce_membership_seat_refund_obligation o
                      WHERE o.tenant_id = l.tenant_id
                        AND o.organization_id = l.organization_id
                        AND o.request_id = l.request_id
                  )
            ), 0)
        )::BIGINT
        "#,
    )
    .bind(tenant_id)
    .bind(source_order_id)
    .bind(exclude_obligation_id)
    .bind(organization_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to sum prior nonfailed order refunds", error))?;
    Ok(total)
}

fn paid_evidence_line(
    seed: &PaidEvidenceSeed,
    period: &PaidPeriodTerm,
    previous_seats: i64,
    removed_seats: i64,
    requested_at: chrono::DateTime<chrono::Utc>,
    payment: QuotePaymentSnapshot,
    prior_refunds_minor: i64,
    future_basis_seats: i64,
) -> Result<MembershipSeatRefundQuoteLine, CommerceServiceError> {
    if seed.paid_amount_minor <= 0 || seed.currency_code.trim().is_empty() {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: paid evidence has no positive captured amount",
        ));
    }
    if prior_refunds_minor > seed.paid_amount_minor {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_exhausted: nonfailed refunds already exceed the captured paid amount",
        ));
    }
    let refundable_before_minor = seed.paid_amount_minor - prior_refunds_minor;
    let (seats_basis, removed_seats_applied) = if period.is_current {
        (previous_seats, removed_seats)
    } else {
        if future_basis_seats <= 0 {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: a future period has no positive paid seat basis",
            ));
        }
        // A future prepaid period only loses seats when the shrink target is
        // below that period's own paid seat basis. If the target still covers
        // all seats prepaid for that period, no full-period refund is due.
        let target_seats = previous_seats - removed_seats;
        (
            future_basis_seats,
            (future_basis_seats - target_seats)
                .max(0)
                .min(future_basis_seats),
        )
    };
    if seats_basis <= 0 || (period.is_current && removed_seats_applied <= 0) {
        return Err(CommerceServiceError::validation(
            "membership seat shrink removed seat allocation is invalid",
        ));
    }
    if seed.coverage_micros <= 0 {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: paid evidence has no positive coverage duration",
        ));
    }
    let remaining_micros = if period.is_current {
        let remaining = (seed.coverage_ends_at - requested_at)
            .num_microseconds()
            .ok_or_else(|| {
                CommerceServiceError::conflict("membership seat shrink remaining period overflows")
            })?;
        if remaining <= 0 || remaining > seed.coverage_micros {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: paid evidence coverage is outside or not after the frozen request time",
            ));
        }
        remaining
    } else {
        if seed.coverage_starts_at <= requested_at {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: a future prepaid period already started at the frozen request time",
            ));
        }
        seed.coverage_micros
    };
    let quoted_refund_minor = if period.is_current {
        quote_amount(
            refundable_before_minor,
            removed_seats_applied,
            seats_basis,
            remaining_micros,
            seed.coverage_micros,
        )?
    } else {
        let numerator = i128::from(seed.paid_amount_minor) * i128::from(removed_seats_applied)
            / i128::from(seats_basis);
        let attributable = i64::try_from(numerator).map_err(|_| {
            CommerceServiceError::conflict("membership seat shrink future refund overflows")
        })?;
        attributable.min(refundable_before_minor)
    };
    Ok(MembershipSeatRefundQuoteLine {
        period_id: period.period_id.clone(),
        period_kind: seed.period_kind.to_owned(),
        period_starts_at: period
            .period_starts_at
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        period_ends_at: period
            .period_ends_at
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        source_order_id: seed.source_order_id.clone(),
        source_order_item_id: seed.source_order_item_id.clone(),
        source_action: seed.source_action.clone(),
        seats_basis,
        paid_amount_minor: seed.paid_amount_minor,
        prior_refunds_minor,
        refundable_before_minor,
        removed_seats_applied,
        coverage_starts_at: seed
            .coverage_starts_at
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        coverage_ends_at: seed
            .coverage_ends_at
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        coverage_micros: seed.coverage_micros,
        remaining_micros,
        quoted_refund_minor,
        currency_code: seed.currency_code.clone(),
        payment_attempt_id: payment.payment_attempt_id,
        payment_method: payment.payment_method,
        provider_code: payment.provider_code,
        captured_amount_minor: payment.captured_amount_minor,
        captured_currency_code: payment.captured_currency_code,
        policy_version: MEMBERSHIP_SEAT_SHRINK_REFUND_POLICY_VERSION.to_owned(),
    })
}

/// Builds the frozen multi-period quote. No money moves and membership is not
/// touched here: any missing/ambiguous paid evidence rejects before the caller
/// can issue the irreversible membership shrink.
async fn prepare_quote(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateMembershipSeatShrinkRequestCommand,
    organization_id: &str,
) -> Result<PreparedQuote, CommerceServiceError> {
    let subscription = sqlx::query(
        r#"
        SELECT ms.source_order_id, ms.current_period_id,
               CAST(ms.seats_purchased AS BIGINT) AS seats_purchased,
               ms.status AS subscription_status, ms.organization_binding_status,
               TO_CHAR(ms.expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS subscription_expires_at,
               mp.status AS period_status,
               TO_CHAR(mp.starts_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_starts_at,
               TO_CHAR(mp.ends_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_ends_at
        FROM membership_subscription ms
        JOIN membership_period mp
          ON mp.tenant_id = ms.tenant_id
         AND mp.organization_id = ms.organization_id
         AND mp.id = ms.current_period_id
         AND mp.subscription_id = ms.id
        WHERE ms.tenant_id = CAST($1 AS TEXT)
          AND ms.organization_id = CAST($2 AS TEXT)
          AND ms.id = $3
          AND ms.subject_type = 'organization'
          AND ms.organization_binding_status = 'bound'
        LIMIT 1
        "#,
    )
    .bind(&command.tenant_id)
    .bind(organization_id)
    .bind(&command.subscription_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| store_error("failed to load membership seat shrink subscription", error))?;
    let Some(subscription) = subscription else {
        return Err(CommerceServiceError::conflict(
            "team_subscription_inactive: bound team subscription was not found",
        ));
    };
    let requested_at = member_timestamp(&command.requested_at, "requestedAt")?;
    let period_start = member_timestamp(&text(&subscription, "period_starts_at"), "period start")?;
    let period_end = member_timestamp(&text(&subscription, "period_ends_at"), "period end")?;
    let subscription_end = member_timestamp(
        &text(&subscription, "subscription_expires_at"),
        "subscription expiry",
    )?;
    if text(&subscription, "subscription_status") != "active"
        || text(&subscription, "period_status") != "active"
        || requested_at < period_start
        || requested_at >= period_end
        || requested_at >= subscription_end
    {
        return Err(CommerceServiceError::conflict(
            "team_subscription_inactive: seat shrink requires an active current paid term",
        ));
    }
    let previous_seats = integer(&subscription, "seats_purchased");
    if command.target_seats > previous_seats {
        return Err(CommerceServiceError::validation(
            "team_seat_shrink_target_invalid: targetSeats cannot exceed current seats",
        ));
    }
    if command.target_seats == previous_seats {
        return Ok(PreparedQuote {
            quote: None,
            no_op: true,
        });
    }
    let current_period_id = text(&subscription, "current_period_id");

    // Enumerate every paid coverage period: the current active period plus all
    // prepaid future periods. Missing, overlapping or gapped coverage is
    // ambiguous and rejects before the irrevocable membership shrinks.
    let period_rows = sqlx::query(
        r#"
        SELECT p.id, p.status AS period_status,
               p.source_order_id AS period_source_order_id,
               TO_CHAR(p.starts_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_starts_at,
               TO_CHAR(p.ends_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_ends_at,
               t.id AS term_id, t.version AS term_version,
               t.subscription_id AS term_subscription_id,
               t.source_order_id AS term_source_order_id,
               t.source_order_line_id AS term_source_order_line_id,
               t.currency_code AS term_currency_code
        FROM membership_period p
        LEFT JOIN membership_team_term t
          ON t.tenant_id = p.tenant_id
         AND t.organization_id = p.organization_id
         AND t.period_id = p.id
         AND t.subscription_id = p.subscription_id
        WHERE p.tenant_id = CAST($1 AS TEXT)
          AND p.subscription_id = $2
          AND p.organization_id = CAST($3 AS TEXT)
          AND p.status IN ('active', 'pending_activation')
          AND p.ends_at > CAST($4 AS TIMESTAMPTZ)
        ORDER BY p.starts_at ASC, p.id ASC
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&command.subscription_id)
    .bind(organization_id)
    .bind(&command.requested_at)
    .fetch_all(&mut **tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to load membership seat shrink paid coverage periods",
            error,
        )
    })?;
    if period_rows.is_empty() {
        return Err(CommerceServiceError::conflict(
            "team_subscription_inactive: no paid coverage period was found",
        ));
    }
    let nonterminal_periods: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM membership_period
        WHERE tenant_id = CAST($1 AS TEXT)
          AND subscription_id = $2
          AND organization_id = CAST($3 AS TEXT)
          AND status NOT IN ('expired', 'cancelled')
          AND ends_at > CAST($4 AS TIMESTAMPTZ)
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&command.subscription_id)
    .bind(organization_id)
    .bind(&command.requested_at)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to count membership paid coverage periods", error))?;
    if nonterminal_periods != period_rows.len() as i64 {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: coverage has an unpaid, pending or overlapping period",
        ));
    }
    let mut periods: Vec<PaidPeriodTerm> = Vec::new();
    let mut currency: Option<String> = None;
    let mut previous_boundary: Option<chrono::DateTime<chrono::Utc>> = None;
    for (index, row) in period_rows.iter().enumerate() {
        let period_id = text(row, "id");
        let starts_at = member_timestamp(&text(row, "period_starts_at"), "period start")?;
        let ends_at = member_timestamp(&text(row, "period_ends_at"), "period end")?;
        if index == 0 {
            if period_id != current_period_id
                || text(row, "period_status") != "active"
                || starts_at != period_start
                || ends_at != period_end
            {
                return Err(CommerceServiceError::conflict(
                    "membership_seat_shrink_refund_ambiguous: the first paid coverage period is not the active current term",
                ));
            }
        } else if let Some(previous_end) = previous_boundary {
            if starts_at != previous_end {
                return Err(CommerceServiceError::conflict(
                    "membership_seat_shrink_refund_ambiguous: paid coverage periods are not contiguous",
                ));
            }
        }
        if optional_text(row, "term_id").is_none() {
            return Err(CommerceServiceError::conflict(
                "team_term_price_unavailable: a paid coverage period has no immutable commercial snapshot",
            ));
        }
        if text(row, "term_subscription_id") != command.subscription_id {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: a paid term belongs to another subscription",
            ));
        }
        let term_source_order_id = text(row, "term_source_order_id");
        let term_source_order_line_id = text(row, "term_source_order_line_id");
        if term_source_order_id.trim().is_empty() || term_source_order_line_id.trim().is_empty() {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: a paid term has no frozen source order line",
            ));
        }
        if text(row, "period_source_order_id") != term_source_order_id {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: period and frozen term source orders differ",
            ));
        }
        let term_currency = text(row, "term_currency_code").to_ascii_uppercase();
        if let Some(existing) = currency.as_deref() {
            if existing != term_currency {
                return Err(CommerceServiceError::conflict(
                    "membership_seat_shrink_refund_ambiguous: paid coverage spans more than one currency",
                ));
            }
        } else {
            currency = Some(term_currency.clone());
        }
        previous_boundary = Some(ends_at);
        periods.push(PaidPeriodTerm {
            period_id,
            period_starts_at: starts_at,
            period_ends_at: ends_at,
            is_current: index == 0,
            term_version: integer(row, "term_version"),
            term_currency,
            term_source_order_id,
        });
    }
    if previous_boundary != Some(subscription_end) {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: paid coverage does not reach the subscription expiry",
        ));
    }
    let currency = currency.ok_or_else(|| {
        CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: paid coverage has no currency",
        )
    })?;
    let current_period_micros =
        (period_end - period_start)
            .num_microseconds()
            .ok_or_else(|| {
                CommerceServiceError::conflict("membership seat shrink period duration overflows")
            })?;
    if current_period_micros <= 0 {
        return Err(CommerceServiceError::conflict(
            "membership seat shrink period duration is invalid",
        ));
    }
    let removed_seats = previous_seats - command.target_seats;

    let mut seeds: Vec<PaidEvidenceSeed> = Vec::new();
    let mut future_basis_by_period: std::collections::BTreeMap<String, i64> =
        std::collections::BTreeMap::new();
    let mut current_paid_seats = 0i64;
    for (index, period) in periods.iter().enumerate() {
        let base_rows = sqlx::query(
            r#"
            SELECT id, order_id, action, CAST(seats AS BIGINT) AS seats,
                   paid_amount, currency_code, period_id
            FROM membership_purchase_fulfillment
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND subscription_id = $2
              AND period_id = $3
              AND action IN ('purchase', 'renew')
            ORDER BY paid_at ASC, order_id ASC
            "#,
        )
        .bind(&command.tenant_id)
        .bind(&command.subscription_id)
        .bind(&period.period_id)
        .bind(organization_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to load membership seat shrink period purchase evidence",
                error,
            )
        })?;
        if base_rows.len() != 1 {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: every paid coverage period requires exactly one paid purchase/renew fulfillment",
            ));
        }
        let base = &base_rows[0];
        let base_order_id = text(base, "order_id");
        let base_action = text(base, "action");
        let base_seats = integer(base, "seats");
        let base_paid = integer(base, "paid_amount");
        let base_currency = text(base, "currency_code").to_ascii_uppercase();
        if base_order_id != period.term_source_order_id
            || base_seats <= 0
            || base_paid <= 0
            || base_currency != period.term_currency
            || text(base, "period_id") != period.period_id
        {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: the paid period fulfillment does not match its frozen term, seats, currency or amount",
            ));
        }
        if period.is_current {
            current_paid_seats = current_paid_seats.checked_add(base_seats).ok_or_else(|| {
                CommerceServiceError::conflict("membership seat shrink paid seat basis overflows")
            })?;
        } else {
            future_basis_by_period.insert(period.period_id.clone(), base_seats);
        }
        seeds.push(PaidEvidenceSeed {
            period_index: index,
            period_kind: if period.is_current {
                "current"
            } else {
                "future"
            },
            source_order_id: base_order_id,
            source_order_item_id: None,
            source_action: base_action,
            paid_amount_minor: base_paid,
            currency_code: base_currency,
            coverage_starts_at: period.period_starts_at,
            coverage_ends_at: period.period_ends_at,
            coverage_micros: (period.period_ends_at - period.period_starts_at)
                .num_microseconds()
                .ok_or_else(|| {
                    CommerceServiceError::conflict(
                        "membership seat shrink coverage duration overflows",
                    )
                })?,
        });
    }

    // Paid add_seats expansions are attributed to the exact frozen quote period.
    // The product only quotes expansions for the active period; any expansion
    // evidence targeting a future period is ambiguous and rejects.
    let expansion_rows = sqlx::query(
        r#"
        SELECT f.order_id, f.action, CAST(f.seats AS BIGINT) AS seats,
               f.paid_amount, f.currency_code,
               q.id AS quote_id, q.order_item_id, q.subscription_id AS quote_subscription_id,
               q.period_id AS quote_period_id, q.term_version AS quote_term_version,
               CAST(q.added_seats AS BIGINT) AS added_seats,
               q.quoted_amount_minor, q.currency_code AS quote_currency_code,
               TO_CHAR(q.period_starts_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS quote_period_starts_at,
               TO_CHAR(q.period_ends_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS quote_period_ends_at,
               TO_CHAR(q.requested_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS quote_requested_at,
               q.total_time_micros, q.remaining_time_micros, q.formula_version,
               q.subscription_version AS quote_subscription_version
        FROM membership_purchase_fulfillment f
        LEFT JOIN commerce_membership_seat_quote q
          ON q.tenant_id = f.tenant_id
         AND q.organization_id = f.organization_id
         AND q.order_id = f.order_id
        WHERE f.tenant_id = CAST($1 AS TEXT)
          AND f.organization_id = CAST($3 AS TEXT)
          AND f.subscription_id = $2
          AND f.action = 'add_seats'
        ORDER BY f.paid_at ASC, f.order_id ASC
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&command.subscription_id)
    .bind(organization_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to load membership seat shrink seat expansion evidence",
            error,
        )
    })?;
    let current_term_version = periods[0].term_version;
    for row in &expansion_rows {
        if optional_text(row, "quote_id").is_none() {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: a paid add_seats fulfillment has no frozen seat quote",
            ));
        }
        if text(row, "quote_subscription_id") != command.subscription_id
            || text(row, "quote_period_id") != current_period_id
        {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: a paid seat expansion quote targets another subscription or a non-current period",
            ));
        }
        let added_seats = integer(row, "added_seats");
        let paid = integer(row, "paid_amount");
        let quoted = integer(row, "quoted_amount_minor");
        let quote_currency = text(row, "quote_currency_code").to_ascii_uppercase();
        let fulfillment_currency = text(row, "currency_code").to_ascii_uppercase();
        if text(row, "action") != "add_seats"
            || added_seats != integer(row, "seats")
            || quoted != paid
            || quote_currency != currency
            || fulfillment_currency != currency
            || integer(row, "quote_term_version") != current_term_version
            || quote_currency != periods[0].term_currency
        {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: add_seats fulfillment does not match its frozen quote, amount, currency or term version",
            ));
        }
        let quote_starts =
            member_timestamp(&text(row, "quote_period_starts_at"), "quote period start")?;
        let quote_ends = member_timestamp(&text(row, "quote_period_ends_at"), "quote period end")?;
        let quote_requested_at =
            member_timestamp(&text(row, "quote_requested_at"), "quote requestedAt")?;
        if quote_starts != period_start || quote_ends != period_end {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: add_seats quote period differs from the frozen current term",
            ));
        }
        let total_micros = integer(row, "total_time_micros");
        let remaining_micros = integer(row, "remaining_time_micros");
        let expected_remaining = (quote_ends - quote_requested_at)
            .num_microseconds()
            .ok_or_else(|| {
                CommerceServiceError::conflict(
                    "membership seat shrink quote remaining time overflows",
                )
            })?;
        if total_micros != current_period_micros
            || remaining_micros != expected_remaining
            || remaining_micros <= 0
            || remaining_micros > total_micros
            || quote_requested_at < quote_starts
            || quote_requested_at >= quote_ends
        {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: add_seats quote time basis is inconsistent with the frozen current term",
            ));
        }
        current_paid_seats = current_paid_seats.checked_add(added_seats).ok_or_else(|| {
            CommerceServiceError::conflict("membership seat shrink paid seat basis overflows")
        })?;
        seeds.push(PaidEvidenceSeed {
            period_index: 0,
            period_kind: "current",
            source_order_id: text(row, "order_id"),
            source_order_item_id: optional_text(row, "order_item_id"),
            source_action: "add_seats".to_owned(),
            paid_amount_minor: paid,
            currency_code: currency.clone(),
            coverage_starts_at: quote_requested_at,
            coverage_ends_at: quote_ends,
            coverage_micros: remaining_micros,
        });
    }
    if previous_seats > current_paid_seats {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_ambiguous: current licensed seats exceed the paid purchase and expansion seat basis",
        ));
    }

    let mut lines: Vec<MembershipSeatRefundQuoteLine> = Vec::new();
    let mut seen_orders = std::collections::BTreeSet::new();
    for seed in &seeds {
        if !seen_orders.insert(seed.source_order_id.clone()) {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: one paid order is mapped to more than one refund line",
            ));
        }
        let period = &periods[seed.period_index];
        let payment = load_quote_payment_snapshot(
            tx,
            command,
            organization_id,
            &seed.source_order_id,
            seed.paid_amount_minor,
            &seed.currency_code,
        )
        .await?;
        let prior_refunds_minor =
            load_prior_order_refunds(tx, &command.tenant_id, organization_id, &seed.source_order_id, "")
                .await?;
        if prior_refunds_minor > 0 && prior_refunds_minor > seed.paid_amount_minor {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_exhausted: nonfailed refunds already exceed the captured paid amount",
            ));
        }
        let future_basis = if period.is_current {
            0
        } else {
            *future_basis_by_period
                .get(&period.period_id)
                .ok_or_else(|| {
                    CommerceServiceError::conflict(
                        "membership_seat_shrink_refund_ambiguous: future period paid seat basis is missing",
                    )
                })?
        };
        let line = paid_evidence_line(
            seed,
            period,
            previous_seats,
            removed_seats,
            requested_at,
            payment,
            prior_refunds_minor,
            future_basis,
        )?;
        if line.currency_code != currency {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_ambiguous: paid evidence currency differs from the frozen coverage currency",
            ));
        }
        lines.push(line);
    }
    let total_paid = lines.iter().try_fold(0i64, |sum, line| {
        sum.checked_add(line.paid_amount_minor).ok_or_else(|| {
            CommerceServiceError::conflict("membership seat shrink paid total overflows")
        })
    })?;
    let total_prior = lines.iter().try_fold(0i64, |sum, line| {
        sum.checked_add(line.prior_refunds_minor).ok_or_else(|| {
            CommerceServiceError::conflict("membership seat shrink prior refund total overflows")
        })
    })?;
    let total_refundable = lines.iter().try_fold(0i64, |sum, line| {
        sum.checked_add(line.refundable_before_minor)
            .ok_or_else(|| {
                CommerceServiceError::conflict("membership seat shrink refundable total overflows")
            })
    })?;
    let quoted_refund_minor = lines.iter().try_fold(0i64, |sum, line| {
        sum.checked_add(line.quoted_refund_minor).ok_or_else(|| {
            CommerceServiceError::conflict("membership seat shrink refund quote total overflows")
        })
    })?;
    if quoted_refund_minor > total_refundable {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_exceeded: frozen partial refund exceeds captured paid less prior nonfailed refunds",
        ));
    }
    if lines.is_empty() {
        return Err(CommerceServiceError::storage(
            "membership seat shrink quote has no paid evidence lines",
        ));
    }
    let current_term = &periods[0];
    let remaining_current = (period_end - requested_at)
        .num_microseconds()
        .ok_or_else(|| {
            CommerceServiceError::conflict("membership seat shrink remaining period overflows")
        })?;
    Ok(PreparedQuote {
        quote: Some(MembershipSeatRefundQuote {
            currency_code: currency,
            paid_amount_minor: total_paid,
            prior_refunds_minor: total_prior,
            refundable_before_minor: total_refundable,
            previous_seats,
            target_seats: command.target_seats,
            removed_seats,
            period_starts_at: current_term
                .period_starts_at
                .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            period_ends_at: current_term
                .period_ends_at
                .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            period_micros: current_period_micros,
            remaining_micros: remaining_current,
            policy_version: MEMBERSHIP_SEAT_SHRINK_REFUND_POLICY_VERSION.to_owned(),
            quoted_refund_minor,
            lines,
        }),
        no_op: false,
    })
}

fn insert_quote_sql() -> &'static str {
    r#"
    INSERT INTO commerce_membership_seat_refund_quote
        (request_id, tenant_id, organization_id, owner_user_id, source_order_id,
         currency_code, paid_amount_minor, prior_refunds_minor, refundable_before_minor,
         previous_seats, target_seats, removed_seats, period_starts_at, period_ends_at,
         period_micros, remaining_micros, policy_version, quoted_refund_minor, created_at,
         payment_attempt_id, payment_method, provider_code,
         captured_amount_minor, captured_currency_code)
    VALUES
        ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT), $5,
         $6, $7, $8, $9, $10, $11, $12,
         CAST($13 AS TIMESTAMPTZ), CAST($14 AS TIMESTAMPTZ),
         $15, $16, $17, $18, CAST($19 AS TIMESTAMPTZ),
         $20, $21, $22, $23, $24)
    ON CONFLICT (request_id) DO NOTHING
    "#
}

fn insert_quote_line_sql() -> &'static str {
    r#"
    INSERT INTO commerce_membership_seat_refund_quote_line
        (id, request_id, line_no, tenant_id, organization_id, owner_user_id,
         period_id, period_kind, period_starts_at, period_ends_at, source_order_id,
         source_order_item_id, source_action, seats_basis, paid_amount_minor,
         prior_refunds_minor, refundable_before_minor, removed_seats_applied,
         coverage_starts_at, coverage_ends_at, coverage_micros, remaining_micros,
         currency_code, payment_attempt_id, payment_method, provider_code,
         captured_amount_minor, captured_currency_code, quoted_refund_minor,
         policy_version, created_at)
    VALUES
        ($1, $2, $3, CAST($4 AS TEXT), CAST($5 AS TEXT), CAST($6 AS TEXT),
         $7, $8, CAST($9 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ), $11,
         $12, $13, $14, $15,
         $16, $17, $18,
         CAST($19 AS TIMESTAMPTZ), CAST($20 AS TIMESTAMPTZ), $21, $22,
         $23, $24, $25, $26,
         $27, $28, $29,
         $30, CAST($31 AS TIMESTAMPTZ))
    ON CONFLICT (tenant_id, request_id, line_no) DO NOTHING
    "#
}

async fn load_outcome(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: &str,
    owner_user_id: &str,
    idempotency_key: &str,
    expected_fingerprint: &str,
) -> Result<Option<CreateMembershipSeatShrinkOutcome>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT shrink.id, shrink.status, shrink.subscription_id, shrink.request_fingerprint,
               CAST(COALESCE(shrink.previous_seats, 0) AS BIGINT) AS previous_seats,
               CAST(COALESCE(shrink.occupied_seats, 0) AS BIGINT) AS occupied_seats,
               CAST(COALESCE(shrink.floor_seats, 0) AS BIGINT) AS floor_seats,
               CAST(shrink.target_seats AS BIGINT) AS target_seats,
               shrink.expected_version, shrink.membership_shrink_id,
               shrink.membership_receipt_json,
               shrink.subscription_version_after
        FROM commerce_membership_seat_shrink_request shrink
        WHERE shrink.tenant_id = CAST($1 AS TEXT)
          AND shrink.organization_id = CAST($2 AS TEXT)
          AND shrink.owner_user_id = CAST($3 AS TEXT)
          AND shrink.idempotency_key = $4
        LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(organization_id)
    .bind(owner_user_id)
    .bind(idempotency_key)
    .fetch_optional(pool)
    .await
    .map_err(|error| store_error("failed to load membership seat shrink request", error))?;
    let Some(row) = row else {
        return Ok(None);
    };
    if text(&row, "request_fingerprint") != expected_fingerprint {
        return Err(CommerceServiceError::conflict(
            "team_seat_shrink_idempotency_conflict: the idempotency key was used for a different request",
        ));
    }
    let status = text(&row, "status");
    if !matches!(
        status.as_str(),
        "no_op" | "no_refund" | "refund_obligation_pending" | "refunded"
    ) {
        return Ok(None);
    }
    let request_id = text(&row, "id");
    let quote = load_frozen_quote(pool, &request_id).await?;
    let obligations = sqlx::query(
        r#"
        SELECT o.id, o.status
        FROM commerce_membership_seat_refund_obligation o
        LEFT JOIN commerce_membership_seat_refund_quote_line l
          ON l.tenant_id = o.tenant_id
         AND l.organization_id = o.organization_id
         AND l.id = o.quote_line_id
        WHERE o.tenant_id = CAST($1 AS TEXT)
          AND o.organization_id = CAST($3 AS TEXT)
          AND o.request_id = $2
        ORDER BY COALESCE(l.line_no, 0), o.id
        "#,
    )
    .bind(tenant_id)
    .bind(&request_id)
    .bind(organization_id)
    .fetch_all(pool)
    .await
    .map_err(|error| {
        store_error(
            "failed to load membership seat shrink refund obligations",
            error,
        )
    })?;
    let refund_obligation_ids: Vec<String> = obligations
        .iter()
        .map(|obligation| text(obligation, "id"))
        .collect();
    let obligation_statuses: Vec<String> = obligations
        .iter()
        .map(|obligation| text(obligation, "status"))
        .collect();
    let refund_status = if obligation_statuses.is_empty() {
        None
    } else if obligation_statuses.iter().all(|value| value == "completed") {
        Some("completed".to_owned())
    } else if obligation_statuses.iter().any(|value| value == "failed") {
        Some("failed".to_owned())
    } else if obligation_statuses.iter().any(|value| value == "submitted") {
        Some("submitted".to_owned())
    } else {
        Some("pending_psp".to_owned())
    };
    Ok(Some(CreateMembershipSeatShrinkOutcome {
        request_id,
        status: status.clone(),
        subscription_id: text(&row, "subscription_id"),
        previous_seats: integer(&row, "previous_seats"),
        occupied_seats: integer(&row, "occupied_seats"),
        floor_seats: integer(&row, "floor_seats"),
        target_seats: integer(&row, "target_seats"),
        subscription_version_after: optional_integer(&row, "subscription_version_after")
            .unwrap_or_else(|| integer(&row, "expected_version") + 1),
        membership_shrink_id: optional_text(&row, "membership_shrink_id"),
        membership_receipt: row
            .try_get::<Option<serde_json::Value>, _>("membership_receipt_json")
            .ok()
            .flatten(),
        refund_quote: quote,
        refund_obligation_id: refund_obligation_ids.first().cloned(),
        refund_obligation_ids,
        refund_status,
        replayed: true,
        no_op: status == "no_op",
    }))
}

async fn load_quote_lines(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: &str,
    request_id: &str,
) -> Result<Vec<MembershipSeatRefundQuoteLine>, CommerceServiceError> {
    let rows = sqlx::query(
        r#"
        SELECT line_no, period_id, period_kind,
               TO_CHAR(period_starts_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_starts_at,
               TO_CHAR(period_ends_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_ends_at,
               source_order_id, source_order_item_id, source_action,
               CAST(seats_basis AS BIGINT) AS seats_basis,
               CAST(paid_amount_minor AS BIGINT) AS paid_amount_minor,
               CAST(prior_refunds_minor AS BIGINT) AS prior_refunds_minor,
               CAST(refundable_before_minor AS BIGINT) AS refundable_before_minor,
               CAST(removed_seats_applied AS BIGINT) AS removed_seats_applied,
               TO_CHAR(coverage_starts_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS coverage_starts_at,
               TO_CHAR(coverage_ends_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS coverage_ends_at,
               CAST(coverage_micros AS BIGINT) AS coverage_micros,
               CAST(remaining_micros AS BIGINT) AS remaining_micros,
               currency_code, payment_attempt_id, payment_method, provider_code,
               CAST(captured_amount_minor AS BIGINT) AS captured_amount_minor,
               captured_currency_code,
               CAST(quoted_refund_minor AS BIGINT) AS quoted_refund_minor,
               policy_version
        FROM commerce_membership_seat_refund_quote_line
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($3 AS TEXT)
          AND request_id = $2
        ORDER BY line_no ASC
        "#,
    )
    .bind(tenant_id)
    .bind(request_id)
    .bind(organization_id)
    .fetch_all(pool)
    .await
    .map_err(|error| {
        store_error(
            "failed to load membership seat shrink refund quote lines",
            error,
        )
    })?;
    Ok(rows
        .into_iter()
        .map(|row| MembershipSeatRefundQuoteLine {
            period_id: text(&row, "period_id"),
            period_kind: text(&row, "period_kind"),
            period_starts_at: text(&row, "period_starts_at"),
            period_ends_at: text(&row, "period_ends_at"),
            source_order_id: text(&row, "source_order_id"),
            source_order_item_id: optional_text(&row, "source_order_item_id"),
            source_action: text(&row, "source_action"),
            seats_basis: integer(&row, "seats_basis"),
            paid_amount_minor: integer(&row, "paid_amount_minor"),
            prior_refunds_minor: integer(&row, "prior_refunds_minor"),
            refundable_before_minor: integer(&row, "refundable_before_minor"),
            removed_seats_applied: integer(&row, "removed_seats_applied"),
            coverage_starts_at: text(&row, "coverage_starts_at"),
            coverage_ends_at: text(&row, "coverage_ends_at"),
            coverage_micros: integer(&row, "coverage_micros"),
            remaining_micros: integer(&row, "remaining_micros"),
            quoted_refund_minor: integer(&row, "quoted_refund_minor"),
            currency_code: text(&row, "currency_code"),
            payment_attempt_id: optional_text(&row, "payment_attempt_id").unwrap_or_default(),
            payment_method: optional_text(&row, "payment_method").unwrap_or_default(),
            provider_code: optional_text(&row, "provider_code").unwrap_or_default(),
            captured_amount_minor: optional_integer(&row, "captured_amount_minor").unwrap_or(0),
            captured_currency_code: optional_text(&row, "captured_currency_code")
                .unwrap_or_default(),
            policy_version: text(&row, "policy_version"),
        })
        .collect())
}

async fn load_frozen_quote(
    pool: &PgPool,
    request_id: &str,
) -> Result<Option<MembershipSeatRefundQuote>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT currency_code, paid_amount_minor, prior_refunds_minor,
               refundable_before_minor,
               CAST(previous_seats AS BIGINT) AS previous_seats,
               CAST(target_seats AS BIGINT) AS target_seats,
               CAST(removed_seats AS BIGINT) AS removed_seats,
               TO_CHAR(period_starts_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_starts_at,
               TO_CHAR(period_ends_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS period_ends_at,
               period_micros, remaining_micros, policy_version, quoted_refund_minor,
               tenant_id, organization_id
        FROM commerce_membership_seat_refund_quote
        WHERE request_id = $1
        "#,
    )
    .bind(request_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| {
        store_error(
            "failed to load frozen membership seat shrink refund quote",
            error,
        )
    })?;
    let Some(quote) = row else {
        return Ok(None);
    };
    let tenant_id = text(&quote, "tenant_id");
    let organization_id = text(&quote, "organization_id");
    let lines = load_quote_lines(pool, &tenant_id, &organization_id, request_id).await?;
    Ok(Some(MembershipSeatRefundQuote {
        currency_code: text(&quote, "currency_code"),
        paid_amount_minor: integer(&quote, "paid_amount_minor"),
        prior_refunds_minor: integer(&quote, "prior_refunds_minor"),
        refundable_before_minor: integer(&quote, "refundable_before_minor"),
        previous_seats: integer(&quote, "previous_seats"),
        target_seats: integer(&quote, "target_seats"),
        removed_seats: integer(&quote, "removed_seats"),
        period_starts_at: text(&quote, "period_starts_at"),
        period_ends_at: text(&quote, "period_ends_at"),
        period_micros: integer(&quote, "period_micros"),
        remaining_micros: integer(&quote, "remaining_micros"),
        policy_version: text(&quote, "policy_version"),
        quoted_refund_minor: integer(&quote, "quoted_refund_minor"),
        lines,
    }))
}

async fn record_membership_shrink_receipt(
    pool: &PgPool,
    request_id: &str,
    shrink: &MembershipSeatShrinkReceipt,
    quote: &MembershipSeatRefundQuote,
) -> Result<(), CommerceServiceError> {
    if shrink.previous_seats != quote.previous_seats || shrink.target_seats != quote.target_seats {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_quote_stale: membership receipt differs from the frozen quote",
        ));
    }
    // The membership receipt must confirm exactly the future paid periods the
    // frozen quote/obligations cover. Without that confirmation the shrink
    // would have lowered future capacity with no frozen refund evidence.
    let quote_future = quote
        .lines
        .iter()
        .filter(|line| line.period_kind == "future")
        .map(|line| {
            (
                line.period_id.clone(),
                (line.source_order_id.clone(), quote.target_seats),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let receipt_future = shrink
        .future_periods
        .iter()
        .map(|period| {
            (
                period.period_id.clone(),
                (period.source_order_id.clone(), period.target_seats),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    if receipt_future != quote_future {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_future_periods_unconfirmed: the membership receipt does not confirm the planned future paid periods",
        ));
    }
    if !quote_future.is_empty() && shrink.handling_ref.as_deref() != Some(request_id) {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_future_periods_unconfirmed: the membership receipt has no matching handling reference",
        ));
    }
    let mut tx = pool.begin().await.map_err(|error| {
        store_error(
            "failed to finalize membership seat shrink refund obligation",
            error,
        )
    })?;
    sqlx::query(
        r#"
        UPDATE commerce_membership_seat_shrink_request
        SET membership_shrink_id = $2,
            membership_receipt_json = CAST($3 AS JSONB),
            previous_seats = $4, occupied_seats = $5, floor_seats = $6,
            subscription_version_after = $7,
            status = $8,
            last_error = NULL,
            updated_at = CURRENT_TIMESTAMP
        WHERE id = $1
        "#,
    )
    .bind(request_id)
    .bind(&shrink.shrink_id)
    .bind(serde_json::to_string(shrink).unwrap_or_else(|_| "{}".to_owned()))
    .bind(shrink.previous_seats)
    .bind(shrink.occupied_seats)
    .bind(shrink.floor_seats)
    .bind(shrink.version)
    .bind(if quote.quoted_refund_minor > 0 {
        "refund_obligation_pending"
    } else {
        "no_refund"
    })
    .execute(&mut *tx)
    .await
    .map_err(|error| store_error("failed to store membership seat shrink receipt", error))?;
    for (line_no, line) in quote.lines.iter().enumerate() {
        if line.quoted_refund_minor <= 0 {
            continue;
        }
        let line_no = i64::try_from(line_no).map_err(|_| {
            CommerceServiceError::storage("membership seat shrink quote line number overflows")
        })?;
        let id = sdkwork_order_service::membership_seat_shrink_refund_obligation_id_for_line(
            request_id, line_no,
        );
        let idempotency =
            sdkwork_order_service::membership_seat_shrink_refund_request_idempotency_key_for_line(
                request_id, line_no,
            );
        let refund_request_id =
            sdkwork_order_service::membership_seat_shrink_refund_request_id_for_line(
                request_id, line_no,
            );
        let psp_idempotency_key =
            membership_seat_shrink_refund_psp_idempotency_key(&refund_request_id);
        let line_id = format!("membership-seat-refund-line-{request_id}-{line_no}");
        sqlx::query(
            r#"
            INSERT INTO commerce_membership_seat_refund_obligation
                (id, tenant_id, organization_id, owner_user_id, request_id,
                 source_order_id, amount_minor, currency_code, purpose, status,
                 idempotency_key, attempts, last_error, created_at, updated_at,
                 payment_attempt_id, payment_method, provider_code,
                 captured_amount_minor, captured_currency_code, psp_idempotency_key,
                 quote_line_id, period_id)
            SELECT $1, r.tenant_id, r.organization_id, r.owner_user_id, r.id,
                   l.source_order_id, l.quoted_refund_minor, l.currency_code,
                   'membership_seat_shrink', 'pending_psp',
                   $2, 0, NULL,
                   CURRENT_TIMESTAMP, CURRENT_TIMESTAMP,
                   l.payment_attempt_id, l.payment_method, l.provider_code,
                   l.captured_amount_minor, l.captured_currency_code, $4,
                   l.id, l.period_id
            FROM commerce_membership_seat_shrink_request r
            JOIN commerce_membership_seat_refund_quote_line l
              ON l.tenant_id = r.tenant_id
             AND l.organization_id = r.organization_id
             AND l.request_id = r.id
             AND l.id = $5
            WHERE r.id = $3
            ON CONFLICT (tenant_id, organization_id, quote_line_id) WHERE quote_line_id IS NOT NULL DO NOTHING
            "#,
        )
        .bind(&id)
        .bind(&idempotency)
        .bind(request_id)
        .bind(&psp_idempotency_key)
        .bind(&line_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            store_error("failed to create membership seat refund obligation", error)
        })?;
    }
    tx.commit().await.map_err(|error| {
        store_error(
            "failed to commit membership seat shrink refund obligation",
            error,
        )
    })
}

async fn record_membership_seat_shrink_refund_setup_error(
    pool: &PgPool,
    request_id: &str,
    message: &str,
) {
    let _ = sqlx::query(
        r#"
        UPDATE commerce_membership_seat_refund_obligation
        SET status = 'failed', last_error = $2, updated_at = NOW()
        WHERE request_id = $1 AND status <> 'completed'
        "#,
    )
    .bind(request_id)
    .bind(message.chars().take(1000).collect::<String>())
    .execute(pool)
    .await;
}

/// Creates the dedicated partial-refund request from the frozen quote once the
/// membership shrink receipt and obligation exist.
///
/// It never recomputes the amount: the frozen `quoted_refund_minor` is copied,
/// and the bound is re-checked under the same per-order advisory lock the
/// generic refund creation uses (`captured paid - prior nonfailed refunds`).
async fn ensure_membership_seat_shrink_refund_request(
    pool: &PgPool,
    request_id: &str,
) -> Result<Vec<String>, CommerceServiceError> {
    let mut tx = pool.begin().await.map_err(|error| {
        store_error(
            "failed to begin membership seat shrink refund request",
            error,
        )
    })?;
    let shrink = sqlx::query(
        r#"
        SELECT tenant_id, organization_id, owner_user_id,
               status AS shrink_status, membership_shrink_id
        FROM commerce_membership_seat_shrink_request
        WHERE id = $1
        LIMIT 1
        "#,
    )
    .bind(request_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| store_error("failed to load membership seat shrink refund links", error))?;
    let Some(shrink) = shrink else {
        tx.rollback().await.ok();
        return Ok(Vec::new());
    };
    let tenant_id = text(&shrink, "tenant_id");
    let organization_id = text(&shrink, "organization_id");
    let shrink_status = text(&shrink, "shrink_status");
    let membership_shrink_id = optional_text(&shrink, "membership_shrink_id").unwrap_or_default();
    if shrink_status != "refund_obligation_pending" || membership_shrink_id.trim().is_empty() {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund request requires a committed membership shrink receipt",
        ));
    }
    let obligation_rows = sqlx::query(
        r#"
        SELECT o.id AS obligation_id, o.status AS obligation_status,
               CAST(l.line_no AS BIGINT) AS line_no,
               l.period_id, l.source_order_id, l.currency_code,
               CAST(l.quoted_refund_minor AS BIGINT) AS quoted_refund_minor,
               CAST(l.paid_amount_minor AS BIGINT) AS paid_amount_minor,
               l.payment_attempt_id, l.payment_method, l.provider_code,
               CAST(l.captured_amount_minor AS BIGINT) AS captured_amount_minor,
               l.captured_currency_code,
               (SELECT er.id
                  FROM commerce_order_refund_request er
                 WHERE er.tenant_id = o.tenant_id
                   AND er.organization_id = o.organization_id
                   AND er.membership_seat_refund_obligation_id = o.id
                 LIMIT 1) AS existing_refund_request_id
        FROM commerce_membership_seat_refund_obligation o
        JOIN commerce_membership_seat_refund_quote_line l
          ON l.tenant_id = o.tenant_id
         AND l.organization_id = o.organization_id
         AND l.id = o.quote_line_id
        WHERE o.tenant_id = CAST($1 AS TEXT)
          AND o.organization_id = CAST($3 AS TEXT)
          AND o.request_id = $2
        ORDER BY l.line_no ASC
        "#,
    )
    .bind(&tenant_id)
    .bind(request_id)
    .bind(&organization_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to load membership seat shrink refund obligations",
            error,
        )
    })?;
    let mut refund_request_ids = Vec::new();
    for row in &obligation_rows {
        if let Some(existing) = optional_text(row, "existing_refund_request_id") {
            refund_request_ids.push(existing);
            continue;
        }
        let organization_id = text(&shrink, "organization_id");
        let owner_user_id = text(&shrink, "owner_user_id");
        let obligation_id = text(row, "obligation_id");
        let obligation_status = text(row, "obligation_status");
        if !matches!(obligation_status.as_str(), "pending_psp" | "failed") {
            return Err(CommerceServiceError::invalid_state(format!(
                "membership seat shrink refund obligation status {obligation_status} cannot create a refund request"
            )));
        }
        let source_order_id = text(row, "source_order_id");
        let currency_code = text(row, "currency_code");
        let quoted_refund_minor = integer(row, "quoted_refund_minor");
        let paid_amount_minor = integer(row, "paid_amount_minor");
        let captured_amount_minor = optional_integer(row, "captured_amount_minor");
        let captured_currency_code = optional_text(row, "captured_currency_code");
        let payment_attempt_id = optional_text(row, "payment_attempt_id").unwrap_or_default();
        let payment_method = optional_text(row, "payment_method").unwrap_or_default();
        let provider_code = optional_text(row, "provider_code").unwrap_or_default();
        if quoted_refund_minor <= 0 || paid_amount_minor <= 0 || currency_code.trim().is_empty() {
            return Err(CommerceServiceError::invalid_state(
                "membership seat shrink refund quote line is invalid",
            ));
        }
        let Some(captured_amount_minor) = captured_amount_minor else {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_payment_missing: the frozen quote line has no captured payment snapshot",
            ));
        };
        if captured_amount_minor <= 0
            || captured_amount_minor != paid_amount_minor
            || captured_currency_code.as_deref() != Some(currency_code.as_str())
            || payment_attempt_id.trim().is_empty()
            || payment_method.trim().is_empty()
            || provider_code.trim().is_empty()
        {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_payment_evidence_invalid: frozen captured payment snapshot is incomplete",
            ));
        }
        // Same per-order lock key the generic refund-request creation uses so
        // the cumulative bound cannot interleave with another refund creator.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("refund-bounds:{tenant_id}:{source_order_id}"))
            .execute(&mut *tx)
            .await
            .map_err(|error| {
                store_error("failed to lock membership seat shrink refund bounds", error)
            })?;
        let live = captured_payment_attempt_is_live(
            &mut tx,
            &tenant_id,
            &organization_id,
            &owner_user_id,
            &source_order_id,
            &payment_attempt_id,
            captured_amount_minor,
            &currency_code,
        )
        .await?;
        if !live {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_payment_missing: the frozen captured payment attempt is no longer available",
            ));
        }
        let prior_refunds =
            load_prior_order_refunds(
                &mut tx,
                &tenant_id,
                &organization_id,
                &source_order_id,
                &obligation_id,
            )
            .await?;
        if prior_refunds > captured_amount_minor
            || quoted_refund_minor > captured_amount_minor - prior_refunds
        {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_refund_exceeded: frozen partial refund exceeds captured paid less prior nonfailed refunds",
            ));
        }
        let line_no = integer(row, "line_no");
        let period_id = text(row, "period_id");
        let refund_request_id =
            sdkwork_order_service::membership_seat_shrink_refund_request_id_for_line(
                request_id, line_no,
            );
        let refund_request_no =
            sdkwork_order_service::membership_seat_shrink_refund_request_no_for_line(
                request_id, line_no,
            );
        let idempotency_key =
            sdkwork_order_service::membership_seat_shrink_refund_request_idempotency_key_for_line(
                request_id, line_no,
            );
        let reason_detail =
            format!("team seat shrink {request_id} frozen partial refund for period {period_id}");
        let inserted = sqlx::query(
            r#"
            INSERT INTO commerce_order_refund_request
                (id, tenant_id, organization_id, request_no, original_order_id, owner_user_id,
                 target_asset, amount, currency_code, provider_amount, provider_currency_code,
                 status, reason_code, reason_detail, review_comment, provider_reference_id,
                 account_effect_reference_id, idempotency_key, created_at, updated_at,
                 purpose, membership_seat_shrink_request_id, membership_seat_refund_obligation_id)
            VALUES
                ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), $4, $5, CAST($6 AS TEXT), 'subscription',
                 CAST($7 AS NUMERIC), $8, CAST($7 AS NUMERIC), $8, 'requested',
                 'membership_seat_shrink', $9, NULL, NULL, NULL, $10, NOW(), NOW(),
                 'membership_seat_shrink', $11, $12)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(&refund_request_id)
        .bind(&tenant_id)
        .bind(&organization_id)
        .bind(&refund_request_no)
        .bind(&source_order_id)
        .bind(&owner_user_id)
        .bind(quoted_refund_minor)
        .bind(&currency_code)
        .bind(&reason_detail)
        .bind(&idempotency_key)
        .bind(request_id)
        .bind(&obligation_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to create membership seat shrink refund request",
                error,
            )
        })?
        .rows_affected();
        if inserted == 0 {
            let existing: Option<String> = sqlx::query_scalar(
                r#"
                SELECT id FROM commerce_order_refund_request
                WHERE tenant_id = CAST($1 AS TEXT)
                  AND organization_id = CAST($3 AS TEXT)
                  AND membership_seat_refund_obligation_id = $2
                LIMIT 1
                "#,
            )
            .bind(&tenant_id)
            .bind(&obligation_id)
            .bind(&organization_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| {
                store_error(
                    "failed to reload membership seat shrink refund request",
                    error,
                )
            })?;
            refund_request_ids.push(existing.ok_or_else(|| {
                CommerceServiceError::storage(
                    "membership seat shrink refund request insert conflicted without a matching obligation link",
                )
            })?);
        } else {
            refund_request_ids.push(refund_request_id);
        }
    }
    tx.commit().await.map_err(|error| {
        store_error(
            "failed to commit membership seat shrink refund request",
            error,
        )
    })?;
    Ok(refund_request_ids)
}

/// Executes the dedicated partial refund for one shrink request through the
/// existing order refund-review execution service. The membership shrink
/// receipt/obligation must already exist; this only settles the frozen quote.
pub(crate) async fn execute_membership_seat_shrink_refund_for_request(
    pool: &PgPool,
    request_id: &str,
    refund_executor: &dyn PaymentRefundExecutorPort,
) -> Result<(), CommerceServiceError> {
    let rows = sqlx::query(
        r#"
        SELECT er.id AS refund_request_id, er.tenant_id, er.organization_id
        FROM commerce_membership_seat_shrink_request r
        JOIN commerce_order_refund_request er
          ON er.tenant_id = r.tenant_id
         AND er.organization_id = r.organization_id
         AND er.membership_seat_shrink_request_id = r.id
         AND er.purpose = 'membership_seat_shrink'
        LEFT JOIN commerce_membership_seat_refund_obligation o
          ON o.tenant_id = er.tenant_id
         AND o.organization_id = er.organization_id
         AND o.id = er.membership_seat_refund_obligation_id
        LEFT JOIN commerce_membership_seat_refund_quote_line l
          ON l.tenant_id = o.tenant_id
         AND l.organization_id = o.organization_id
         AND l.id = o.quote_line_id
        WHERE r.id = CAST($1 AS TEXT)
        ORDER BY COALESCE(l.line_no, 0), er.id
        "#,
    )
    .bind(request_id)
    .fetch_all(pool)
    .await
    .map_err(|error| store_error("failed to load membership seat shrink refund runs", error))?;
    for row in rows {
        let refund_request_id = text(&row, "refund_request_id");
        let tenant_id = text(&row, "tenant_id");
        let organization_id = text(&row, "organization_id");
        let run_key = format!("membership-seat-shrink-refund-run:{refund_request_id}");
        let command = ReviewAccountValueRequestCommand::new(
            &tenant_id,
            if organization_id.trim().is_empty() {
                None
            } else {
                Some(organization_id.as_str())
            },
            AccountValueOrderSubject::RefundRequest,
            &refund_request_id,
            AccountValueRequestReviewAction::Approve,
            None,
            None,
            &run_key,
            &run_key,
        )?;
        let store = crate::PostgresCommerceRechargeStore::new(pool.clone());
        execute_account_value_request_review(
            &store,
            &NoopAccountValueLedgerPort,
            refund_executor,
            &NoopPaymentPayoutExecutorPort,
            &UnavailablePhysicalInventoryReservationPort,
            &NoopMembershipPurchaseRefundPort,
            &NoopCouponRedemptionReversalPort,
            &NoopCouponSubscriptionRevokePort,
            command,
        )
        .await?;
    }
    Ok(())
}

async fn load_membership_seat_shrink_refund_view(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
    request_id: &str,
) -> Result<sdkwork_order_service::AccountValueRequestView, CommerceServiceError> {
    let store = crate::PostgresCommerceRechargeStore::new(pool.clone());
    store
        .retrieve_order_refund_request(sdkwork_order_service::AccountValueRequestDetailQuery {
            tenant_id: tenant_id.to_owned(),
            organization_id: organization_id.map(str::to_owned),
            owner_user_id: None,
            subject: Some(AccountValueOrderSubject::RefundRequest),
            request_id: request_id.to_owned(),
        })
        .await?
        .ok_or_else(|| {
            CommerceServiceError::storage("membership seat shrink refund request was not reloaded")
        })
}

fn parse_required_i64(value: Option<String>, field: &str) -> Result<i64, CommerceServiceError> {
    value
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .ok_or_else(|| {
            CommerceServiceError::conflict(format!(
                "membership seat shrink refund evidence is missing {field}"
            ))
        })
}

pub(crate) async fn load_membership_seat_shrink_refund_basis(
    pool: &PgPool,
    tenant_id: &str,
    organization_id: Option<&str>,
    request_id: &str,
) -> Result<Option<MembershipSeatShrinkRefundBasis>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT r.id AS shrink_request_id, r.status AS shrink_status, r.membership_shrink_id,
               o.id AS obligation_id, o.status AS obligation_status, o.source_order_id,
               CAST(o.amount_minor AS TEXT) AS obligation_amount,
               o.currency_code AS obligation_currency_code,
               o.payment_attempt_id, o.payment_method, o.provider_code,
               o.captured_amount_minor, o.captured_currency_code, o.psp_idempotency_key,
               o.psp_request_id, o.psp_refund_reference,
               l.id AS quote_line_id, l.period_id AS quote_period_id,
               CAST(l.quoted_refund_minor AS TEXT) AS quoted_refund,
               CAST(l.paid_amount_minor AS TEXT) AS quote_paid_amount,
               CAST(l.prior_refunds_minor AS TEXT) AS quote_prior_refunds,
               l.currency_code AS quote_currency_code,
               l.captured_amount_minor AS quote_captured_amount_minor,
               l.captured_currency_code AS quote_captured_currency_code,
               CAST(req.amount AS TEXT) AS request_amount,
               req.currency_code AS request_currency_code,
               CAST(req.provider_amount AS TEXT) AS request_provider_amount,
               req.provider_currency_code AS request_provider_currency_code
        FROM commerce_order_refund_request req
        JOIN commerce_membership_seat_shrink_request r
          ON r.tenant_id = req.tenant_id
         AND r.organization_id = req.organization_id
         AND r.id = req.membership_seat_shrink_request_id
        JOIN commerce_membership_seat_refund_obligation o
          ON o.tenant_id = req.tenant_id
         AND o.organization_id = req.organization_id
         AND o.id = req.membership_seat_refund_obligation_id
        JOIN commerce_membership_seat_refund_quote_line l
          ON l.tenant_id = o.tenant_id
         AND l.organization_id = o.organization_id
         AND l.id = o.quote_line_id
        WHERE req.tenant_id = CAST($1 AS TEXT)
          AND req.organization_id = CAST($2 AS TEXT)
          AND req.id = CAST($3 AS TEXT)
          AND req.purpose = 'membership_seat_shrink'
        LIMIT 1
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(request_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| store_error("failed to load membership seat shrink refund evidence", error))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let Some(captured_amount_minor) = optional_integer(&row, "captured_amount_minor") else {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: the refund obligation has no captured payment snapshot",
        ));
    };
    let Some(captured_currency_code) = optional_text(&row, "captured_currency_code") else {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: the refund obligation has no captured payment currency",
        ));
    };
    let payment_attempt_id = optional_text(&row, "payment_attempt_id").unwrap_or_default();
    let payment_method = optional_text(&row, "payment_method").unwrap_or_default();
    let provider_code = optional_text(&row, "provider_code").unwrap_or_default();
    let psp_idempotency_key = optional_text(&row, "psp_idempotency_key").unwrap_or_default();
    if payment_attempt_id.trim().is_empty()
        || payment_method.trim().is_empty()
        || provider_code.trim().is_empty()
        || psp_idempotency_key.trim().is_empty()
    {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: the refund obligation payment evidence is incomplete",
        ));
    }
    let quoted_refund_minor =
        parse_required_i64(optional_text(&row, "quoted_refund"), "quotedRefund")?;
    let quote_paid_amount =
        parse_required_i64(optional_text(&row, "quote_paid_amount"), "paidAmount")?;
    let quote_prior_refunds =
        parse_required_i64(optional_text(&row, "quote_prior_refunds"), "priorRefunds")?;
    let obligation_amount =
        parse_required_i64(optional_text(&row, "obligation_amount"), "obligationAmount")?;
    let request_amount =
        parse_required_i64(optional_text(&row, "request_amount"), "requestAmount")?;
    let request_provider_amount = optional_text(&row, "request_provider_amount")
        .map(|value| value.trim().parse::<i64>().ok())
        .flatten();
    let quote_currency_code = text(&row, "quote_currency_code");
    let obligation_currency_code = text(&row, "obligation_currency_code");
    let request_currency_code = text(&row, "request_currency_code");
    let request_provider_currency_code =
        optional_text(&row, "request_provider_currency_code").unwrap_or_default();
    let quote_captured_amount = optional_integer(&row, "quote_captured_amount_minor");
    let quote_captured_currency = optional_text(&row, "quote_captured_currency_code");
    let consistent = quoted_refund_minor > 0
        && quoted_refund_minor <= quote_paid_amount - quote_prior_refunds
        && obligation_amount == quoted_refund_minor
        && request_amount == quoted_refund_minor
        && request_provider_amount.unwrap_or(request_amount) == quoted_refund_minor
        && quote_captured_amount == Some(captured_amount_minor)
        && quote_captured_amount == Some(quote_paid_amount)
        && quote_captured_currency.as_deref() == Some(quote_currency_code.as_str())
        && captured_currency_code == quote_currency_code
        && obligation_currency_code == quote_currency_code
        && request_currency_code == quote_currency_code
        && request_provider_currency_code == quote_currency_code;
    if !consistent {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_evidence_mismatch: refund request, obligation and frozen quote differ",
        ));
    }
    Ok(Some(MembershipSeatShrinkRefundBasis {
        shrink_request_id: text(&row, "shrink_request_id"),
        shrink_status: text(&row, "shrink_status"),
        membership_shrink_id: optional_text(&row, "membership_shrink_id"),
        refund_obligation_id: text(&row, "obligation_id"),
        obligation_status: text(&row, "obligation_status"),
        source_order_id: text(&row, "source_order_id"),
        quoted_refund_minor,
        currency_code: quote_currency_code,
        captured_amount_minor,
        captured_currency_code,
        prior_refunds_minor: quote_prior_refunds,
        payment_attempt_id,
        payment_method,
        provider_code,
        psp_idempotency_key,
        psp_request_id: optional_text(&row, "psp_request_id"),
        psp_refund_reference: optional_text(&row, "psp_refund_reference"),
        quote_line_id: text(&row, "quote_line_id"),
        period_id: text(&row, "quote_period_id"),
    }))
}

struct LockedSeatShrinkRefund {
    request_id: String,
    tenant_id: String,
    organization_id: String,
    owner_user_id: String,
    original_order_id: String,
    status: String,
    amount: i64,
    currency_code: String,
    provider_amount: Option<i64>,
    provider_currency_code: Option<String>,
    shrink_request_id: String,
    obligation_id: String,
}

async fn lock_seat_shrink_refund_request(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: Option<&str>,
    request_id: &str,
) -> Result<Option<LockedSeatShrinkRefund>, CommerceServiceError> {
    let row = sqlx::query(
        r#"
        SELECT id, tenant_id, organization_id, owner_user_id, original_order_id, status,
               CAST(amount AS TEXT) AS amount, currency_code,
               CAST(provider_amount AS TEXT) AS provider_amount, provider_currency_code,
               membership_seat_shrink_request_id, membership_seat_refund_obligation_id
        FROM commerce_order_refund_request
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($2 AS TEXT)
          AND id = CAST($3 AS TEXT)
          AND purpose = 'membership_seat_shrink'
        LIMIT 1
        FOR UPDATE
        "#,
    )
    .bind(tenant_id)
    .bind(concrete_organization_scope(organization_id))
    .bind(request_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to lock membership seat shrink refund request",
            error,
        )
    })?;
    let Some(row) = row else {
        return Ok(None);
    };
    let Some(shrink_request_id) = optional_text(&row, "membership_seat_shrink_request_id") else {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund request has no shrink request link",
        ));
    };
    let Some(obligation_id) = optional_text(&row, "membership_seat_refund_obligation_id") else {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund request has no obligation link",
        ));
    };
    Ok(Some(LockedSeatShrinkRefund {
        request_id: text(&row, "id"),
        tenant_id: text(&row, "tenant_id"),
        organization_id: text(&row, "organization_id"),
        owner_user_id: text(&row, "owner_user_id"),
        original_order_id: text(&row, "original_order_id"),
        status: text(&row, "status"),
        amount: parse_required_i64(optional_text(&row, "amount"), "requestAmount")?,
        currency_code: text(&row, "currency_code"),
        provider_amount: optional_text(&row, "provider_amount")
            .and_then(|value| value.trim().parse::<i64>().ok()),
        provider_currency_code: optional_text(&row, "provider_currency_code"),
        shrink_request_id,
        obligation_id,
    }))
}

struct LockedSeatShrinkEvidence {
    shrink_status: String,
    membership_shrink_id: Option<String>,
    has_membership_receipt: bool,
    obligation_status: String,
    obligation_amount: i64,
    obligation_currency_code: String,
    captured_amount_minor: Option<i64>,
    captured_currency_code: Option<String>,
    payment_attempt_id: Option<String>,
    payment_method: Option<String>,
    provider_code: Option<String>,
    psp_idempotency_key: Option<String>,
    source_order_id: String,
    quote_amount: i64,
    quote_currency_code: String,
    quote_paid_amount: i64,
    quote_captured_amount: Option<i64>,
    quote_captured_currency: Option<String>,
}

async fn lock_seat_shrink_evidence(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: &str,
    shrink_request_id: &str,
    obligation_id: &str,
) -> Result<LockedSeatShrinkEvidence, CommerceServiceError> {
    let shrink = sqlx::query(
        r#"
        SELECT status, membership_shrink_id,
               membership_receipt_json IS NOT NULL AS has_membership_receipt
        FROM commerce_membership_seat_shrink_request
        WHERE id = $1
          AND tenant_id = CAST($2 AS TEXT)
          AND organization_id = CAST($3 AS TEXT)
        LIMIT 1
        FOR UPDATE
        "#,
    )
    .bind(shrink_request_id)
    .bind(tenant_id)
    .bind(organization_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| store_error("failed to lock membership seat shrink request", error))?
    .ok_or_else(|| {
        CommerceServiceError::not_found("membership seat shrink request was not found")
    })?;
    let obligation = sqlx::query(
        r#"
        SELECT status, CAST(amount_minor AS TEXT) AS amount_minor, currency_code,
               captured_amount_minor, captured_currency_code, payment_attempt_id,
               payment_method, provider_code, psp_idempotency_key, source_order_id,
               quote_line_id
        FROM commerce_membership_seat_refund_obligation
        WHERE id = $1
          AND tenant_id = CAST($2 AS TEXT)
          AND organization_id = CAST($3 AS TEXT)
        LIMIT 1
        FOR UPDATE
        "#,
    )
    .bind(obligation_id)
    .bind(tenant_id)
    .bind(organization_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| store_error("failed to lock membership seat refund obligation", error))?
    .ok_or_else(|| {
        CommerceServiceError::not_found("membership seat refund obligation was not found")
    })?;
    let quote = sqlx::query(
        r#"
        SELECT CAST(l.quoted_refund_minor AS TEXT) AS quoted_refund_minor,
               l.currency_code, CAST(l.paid_amount_minor AS TEXT) AS paid_amount_minor,
               l.captured_amount_minor, l.captured_currency_code
        FROM commerce_membership_seat_refund_obligation o
        JOIN commerce_membership_seat_refund_quote_line l
          ON l.tenant_id = o.tenant_id
         AND l.organization_id = o.organization_id
         AND l.id = o.quote_line_id
        WHERE o.id = $1
          AND o.tenant_id = CAST($2 AS TEXT)
          AND o.organization_id = CAST($3 AS TEXT)
        LIMIT 1
        "#,
    )
    .bind(obligation_id)
    .bind(tenant_id)
    .bind(organization_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| store_error("failed to lock membership seat shrink refund quote", error))?
    .ok_or_else(|| {
        CommerceServiceError::not_found("membership seat shrink refund quote was not found")
    })?;
    Ok(LockedSeatShrinkEvidence {
        shrink_status: text(&shrink, "status"),
        membership_shrink_id: optional_text(&shrink, "membership_shrink_id"),
        has_membership_receipt: shrink
            .try_get::<bool, _>("has_membership_receipt")
            .unwrap_or(false),
        obligation_status: text(&obligation, "status"),
        obligation_amount: parse_required_i64(
            optional_text(&obligation, "amount_minor"),
            "obligationAmount",
        )?,
        obligation_currency_code: text(&obligation, "currency_code"),
        captured_amount_minor: optional_integer(&obligation, "captured_amount_minor"),
        captured_currency_code: optional_text(&obligation, "captured_currency_code"),
        payment_attempt_id: optional_text(&obligation, "payment_attempt_id"),
        payment_method: optional_text(&obligation, "payment_method"),
        provider_code: optional_text(&obligation, "provider_code"),
        psp_idempotency_key: optional_text(&obligation, "psp_idempotency_key"),
        source_order_id: text(&obligation, "source_order_id"),
        quote_amount: parse_required_i64(
            optional_text(&quote, "quoted_refund_minor"),
            "quotedRefund",
        )?,
        quote_currency_code: text(&quote, "currency_code"),
        quote_paid_amount: parse_required_i64(
            optional_text(&quote, "paid_amount_minor"),
            "paidAmount",
        )?,
        quote_captured_amount: optional_integer(&quote, "captured_amount_minor"),
        quote_captured_currency: optional_text(&quote, "captured_currency_code"),
    })
}

async fn seat_shrink_refund_bound_holds(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: &str,
    source_order_id: &str,
    exclude_request_id: &str,
    exclude_obligation_id: &str,
    captured_amount_minor: i64,
    refund_amount_minor: i64,
) -> Result<bool, CommerceServiceError> {
    let prior_requests: i64 = sqlx::query_scalar(
        r#"
        SELECT COALESCE(SUM(CAST(amount AS NUMERIC)), 0)::BIGINT
        FROM commerce_order_refund_request
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
          AND original_order_id = $2
          AND id <> $3
          AND purpose <> 'membership_seat_shrink'
          AND status NOT IN ('rejected', 'provider_refund_failed')
        "#,
    )
    .bind(tenant_id)
    .bind(source_order_id)
    .bind(exclude_request_id)
    .bind(organization_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to sum prior order refunds", error))?;
    let prior_obligations: i64 = sqlx::query_scalar(
        r#"
        SELECT COALESCE(SUM(amount_minor), 0)::BIGINT
        FROM commerce_membership_seat_refund_obligation
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
          AND source_order_id = $2
          AND id <> $3
          AND status <> 'failed'
        "#,
    )
    .bind(tenant_id)
    .bind(source_order_id)
    .bind(exclude_obligation_id)
    .bind(organization_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to sum prior seat refund obligations", error))?;
    let Some(prior) = prior_requests.checked_add(prior_obligations) else {
        return Ok(false);
    };
    Ok(prior <= captured_amount_minor && refund_amount_minor <= captured_amount_minor - prior)
}

async fn captured_payment_attempt_is_live(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: &str,
    organization_id: &str,
    owner_user_id: &str,
    order_id: &str,
    payment_attempt_id: &str,
    captured_amount_minor: i64,
    currency_code: &str,
) -> Result<bool, CommerceServiceError> {
    sqlx::query_scalar(
        r#"
        SELECT EXISTS(
            SELECT 1
            FROM commerce_payment_attempt
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($2 AS TEXT)
              AND owner_user_id = CAST($3 AS TEXT)
              AND order_id = $4
              AND id = $5
              AND deleted_at IS NULL
              AND LOWER(COALESCE(status, '')) IN ('succeeded', 'success', 'paid')
              AND CAST(amount AS BIGINT) = $6
              AND currency_code = $7
        )
        "#,
    )
    .bind(tenant_id)
    .bind(organization_id)
    .bind(owner_user_id)
    .bind(order_id)
    .bind(payment_attempt_id)
    .bind(captured_amount_minor)
    .bind(currency_code)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| store_error("failed to verify captured payment attempt", error))
}

fn validate_seat_shrink_evidence_against_request(
    locked: &LockedSeatShrinkRefund,
    evidence: &LockedSeatShrinkEvidence,
) -> Result<i64, CommerceServiceError> {
    let captured_amount_minor = evidence.captured_amount_minor.ok_or_else(|| {
        CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: the refund obligation has no captured payment snapshot",
        )
    })?;
    let captured_currency_code = evidence.captured_currency_code.as_deref().ok_or_else(|| {
        CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: the refund obligation has no captured payment currency",
        )
    })?;
    let payment_attempt_id = evidence.payment_attempt_id.as_deref().unwrap_or_default();
    let payment_method = evidence.payment_method.as_deref().unwrap_or_default();
    let provider_code = evidence.provider_code.as_deref().unwrap_or_default();
    let psp_idempotency_key = evidence.psp_idempotency_key.as_deref().unwrap_or_default();
    if payment_attempt_id.trim().is_empty()
        || payment_method.trim().is_empty()
        || provider_code.trim().is_empty()
        || psp_idempotency_key.trim().is_empty()
    {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: refund obligation payment evidence is incomplete",
        ));
    }
    if evidence.obligation_amount <= 0
        || evidence.obligation_amount != evidence.quote_amount
        || locked.amount != evidence.quote_amount
        || locked.provider_amount.unwrap_or(locked.amount) != evidence.quote_amount
        || evidence.obligation_currency_code != evidence.quote_currency_code
        || locked.currency_code != evidence.quote_currency_code
        || locked
            .provider_currency_code
            .as_deref()
            .unwrap_or(locked.currency_code.as_str())
            != evidence.quote_currency_code
        || evidence.quote_captured_amount != Some(captured_amount_minor)
        || evidence.quote_captured_amount != Some(evidence.quote_paid_amount)
        || evidence.quote_captured_currency.as_deref() != Some(captured_currency_code)
        || captured_currency_code != evidence.quote_currency_code
        || locked.original_order_id != evidence.source_order_id
    {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_evidence_mismatch: refund request, obligation and frozen quote differ",
        ));
    }
    if psp_idempotency_key != membership_seat_shrink_refund_psp_idempotency_key(&locked.request_id)
    {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund PSP idempotency key is not deterministic",
        ));
    }
    Ok(captured_amount_minor)
}

pub(crate) async fn begin_membership_seat_shrink_refund_execution(
    pool: &PgPool,
    command: MembershipSeatShrinkRefundBeginCommand,
) -> Result<sdkwork_order_service::AccountValueRequestView, CommerceServiceError> {
    let mut tx = pool.begin().await.map_err(|error| {
        store_error(
            "failed to begin membership seat shrink refund execution",
            error,
        )
    })?;
    let Some(locked) = lock_seat_shrink_refund_request(
        &mut tx,
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.request_id,
    )
    .await?
    else {
        return Err(CommerceServiceError::not_found(
            "membership seat shrink refund request was not found",
        ));
    };
    if locked.status == "refunded" {
        tx.rollback().await.ok();
        return load_membership_seat_shrink_refund_view(
            pool,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.request_id,
        )
        .await;
    }
    if !matches!(
        locked.status.as_str(),
        "requested"
            | "approved"
            | "processing"
            | "provider_refund_processing"
            | "provider_refund_failed"
    ) {
        return Err(CommerceServiceError::invalid_state(format!(
            "membership seat shrink refund request status {} cannot be executed",
            locked.status
        )));
    }
    let evidence = lock_seat_shrink_evidence(
        &mut tx,
        &locked.tenant_id,
        &locked.organization_id,
        &locked.shrink_request_id,
        &locked.obligation_id,
    )
    .await?;
    if evidence.shrink_status != "refund_obligation_pending"
        || !evidence.has_membership_receipt
        || evidence
            .membership_shrink_id
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .is_empty()
    {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund execution requires a committed membership shrink receipt",
        ));
    }
    if evidence.obligation_status == "completed" {
        tx.rollback().await.ok();
        return load_membership_seat_shrink_refund_view(
            pool,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.request_id,
        )
        .await;
    }
    if !matches!(
        evidence.obligation_status.as_str(),
        "pending_psp" | "submitted" | "failed"
    ) {
        return Err(CommerceServiceError::invalid_state(format!(
            "membership seat shrink refund obligation status {} cannot be executed",
            evidence.obligation_status
        )));
    }
    let captured_amount_minor = validate_seat_shrink_evidence_against_request(&locked, &evidence)?;
    let payment_attempt_id = evidence.payment_attempt_id.clone().unwrap_or_default();
    let live = captured_payment_attempt_is_live(
        &mut tx,
        &locked.tenant_id,
        &locked.organization_id,
        &locked.owner_user_id,
        &evidence.source_order_id,
        &payment_attempt_id,
        captured_amount_minor,
        &evidence.quote_currency_code,
    )
    .await?;
    if !live {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_payment_missing: the frozen captured payment attempt is no longer available",
        ));
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!(
            "refund-bounds:{}:{}",
            locked.tenant_id, evidence.source_order_id
        ))
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            store_error("failed to lock membership seat shrink refund bounds", error)
        })?;
    if !seat_shrink_refund_bound_holds(
        &mut tx,
        &locked.tenant_id,
        &locked.organization_id,
        &evidence.source_order_id,
        &command.request_id,
        &locked.obligation_id,
        captured_amount_minor,
        evidence.quote_amount,
    )
    .await?
    {
        return Err(CommerceServiceError::conflict(
            "membership_seat_shrink_refund_exceeded: frozen partial refund exceeds captured paid less prior nonfailed refunds",
        ));
    }
    sqlx::query(
        r#"
        UPDATE commerce_order_refund_request
        SET status = 'provider_refund_processing', updated_at = NOW()
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
          AND id = CAST($2 AS TEXT)
          AND status = CAST($3 AS TEXT)
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&command.request_id)
    .bind(&locked.status)
    .bind(&locked.organization_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to mark seat shrink refund provider processing",
            error,
        )
    })?;
    sqlx::query(
        r#"
        UPDATE commerce_membership_seat_refund_obligation
        SET status = 'submitted', attempts = attempts + 1, last_error = NULL,
            updated_at = NOW()
        WHERE id = $1
          AND tenant_id = CAST($2 AS TEXT)
          AND organization_id = CAST($3 AS TEXT)
          AND status <> 'completed'
        "#,
    )
    .bind(&locked.obligation_id)
    .bind(&locked.tenant_id)
    .bind(&locked.organization_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to mark seat shrink refund obligation submitted",
            error,
        )
    })?;
    tx.commit().await.map_err(|error| {
        store_error(
            "failed to commit seat shrink refund provider processing",
            error,
        )
    })?;
    load_membership_seat_shrink_refund_view(
        pool,
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.request_id,
    )
    .await
}

pub(crate) async fn record_membership_seat_shrink_refund_outcome(
    pool: &PgPool,
    command: MembershipSeatShrinkRefundOutcomeCommand,
) -> Result<sdkwork_order_service::AccountValueRequestView, CommerceServiceError> {
    if !matches!(command.outcome.as_str(), "submitted" | "failed") {
        return Err(CommerceServiceError::validation(
            "membership seat shrink refund outcome must be submitted or failed",
        ));
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|error| store_error("failed to begin seat shrink refund outcome", error))?;
    let Some(locked) = lock_seat_shrink_refund_request(
        &mut tx,
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.request_id,
    )
    .await?
    else {
        return Err(CommerceServiceError::not_found(
            "membership seat shrink refund request was not found",
        ));
    };
    if locked.status == "refunded" {
        tx.rollback().await.ok();
        return load_membership_seat_shrink_refund_view(
            pool,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.request_id,
        )
        .await;
    }
    let message = command
        .failure_message
        .as_deref()
        .map(|value| value.chars().take(1000).collect::<String>());
    if command.outcome == "submitted" {
        sqlx::query(
            r#"
            UPDATE commerce_order_refund_request
            SET status = 'provider_refund_processing',
                provider_reference_id = COALESCE($2, provider_reference_id),
                updated_at = NOW()
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND id = CAST($3 AS TEXT)
              AND status <> 'refunded'
            "#,
        )
        .bind(&command.tenant_id)
        .bind(command.provider_reference_id.as_deref())
        .bind(&command.request_id)
        .bind(&locked.organization_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to record seat shrink refund processing", error))?;
        sqlx::query(
            r#"
            UPDATE commerce_membership_seat_refund_obligation
            SET status = 'submitted',
                psp_request_id = COALESCE($2, psp_request_id),
                last_error = NULL,
                updated_at = NOW()
            WHERE id = $1
              AND tenant_id = CAST($3 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND status <> 'completed'
            "#,
        )
        .bind(&locked.obligation_id)
        .bind(command.provider_reference_id.as_deref())
        .bind(&locked.tenant_id)
        .bind(&locked.organization_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to record seat shrink refund obligation submitted",
                error,
            )
        })?;
    } else {
        sqlx::query(
            r#"
            UPDATE commerce_order_refund_request
            SET status = 'provider_refund_failed',
                provider_reference_id = COALESCE($2, provider_reference_id),
                updated_at = NOW()
            WHERE tenant_id = CAST($1 AS TEXT)
              AND organization_id = CAST($4 AS TEXT)
              AND id = CAST($3 AS TEXT)
              AND status <> 'refunded'
            "#,
        )
        .bind(&command.tenant_id)
        .bind(command.provider_reference_id.as_deref())
        .bind(&command.request_id)
        .bind(&locked.organization_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to record seat shrink refund failure", error))?;
        sqlx::query(
            r#"
            UPDATE commerce_membership_seat_refund_obligation
            SET status = 'failed',
                psp_request_id = COALESCE($2, psp_request_id),
                last_error = COALESCE($3, last_error),
                updated_at = NOW()
            WHERE id = $1
              AND tenant_id = CAST($4 AS TEXT)
              AND organization_id = CAST($5 AS TEXT)
              AND status <> 'completed'
            "#,
        )
        .bind(&locked.obligation_id)
        .bind(command.provider_reference_id.as_deref())
        .bind(&message)
        .bind(&locked.tenant_id)
        .bind(&locked.organization_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            store_error(
                "failed to record seat shrink refund obligation failure",
                error,
            )
        })?;
    }
    tx.commit()
        .await
        .map_err(|error| store_error("failed to commit seat shrink refund outcome", error))?;
    load_membership_seat_shrink_refund_view(
        pool,
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.request_id,
    )
    .await
}

pub(crate) async fn settle_membership_seat_shrink_refund(
    pool: &PgPool,
    command: MembershipSeatShrinkRefundSettlementCommand,
) -> Result<sdkwork_order_service::AccountValueRequestView, CommerceServiceError> {
    if command.provider_reference_id.trim().is_empty() {
        return Err(CommerceServiceError::storage(
            "membership seat shrink refund settlement requires a provider refund reference",
        ));
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|error| store_error("failed to begin seat shrink refund settlement", error))?;
    let Some(locked) = lock_seat_shrink_refund_request(
        &mut tx,
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.request_id,
    )
    .await?
    else {
        return Err(CommerceServiceError::not_found(
            "membership seat shrink refund request was not found",
        ));
    };
    if locked.status == "refunded" {
        tx.rollback().await.ok();
        return load_membership_seat_shrink_refund_view(
            pool,
            &command.tenant_id,
            command.organization_id.as_deref(),
            &command.request_id,
        )
        .await;
    }
    if locked.status != "provider_refund_processing" {
        return Err(CommerceServiceError::invalid_state(format!(
            "membership seat shrink refund request status {} cannot be settled",
            locked.status
        )));
    }
    if locked.owner_user_id != command.owner_user_id
        || locked.original_order_id != command.source_order_id
    {
        return Err(CommerceServiceError::conflict(
            "membership seat shrink refund settlement identity differs from the request",
        ));
    }
    let evidence = lock_seat_shrink_evidence(
        &mut tx,
        &locked.tenant_id,
        &locked.organization_id,
        &locked.shrink_request_id,
        &locked.obligation_id,
    )
    .await?;
    if evidence.shrink_status != "refund_obligation_pending" || !evidence.has_membership_receipt {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund settlement requires a pending shrink receipt link",
        ));
    }
    if evidence.obligation_status == "completed" && evidence.obligation_amount != locked.amount {
        return Err(CommerceServiceError::conflict(
            "membership seat shrink refund obligation amount differs from the request",
        ));
    }
    sqlx::query(
        r#"
        UPDATE commerce_order_refund_request
        SET status = 'refunded',
            provider_reference_id = $3,
            updated_at = NOW()
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
          AND id = CAST($2 AS TEXT)
          AND status = 'provider_refund_processing'
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&command.request_id)
    .bind(&command.provider_reference_id)
    .bind(&locked.organization_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| store_error("failed to settle seat shrink refund request", error))?;
    sqlx::query(
        r#"
        UPDATE commerce_membership_seat_refund_obligation
        SET status = 'completed',
            psp_request_id = COALESCE(psp_request_id, $2),
            psp_refund_reference = $2,
            last_error = NULL,
            updated_at = NOW()
        WHERE id = $1
          AND tenant_id = CAST($3 AS TEXT)
          AND organization_id = CAST($4 AS TEXT)
        "#,
    )
    .bind(&locked.obligation_id)
    .bind(&command.provider_reference_id)
    .bind(&locked.tenant_id)
    .bind(&locked.organization_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| store_error("failed to settle seat shrink refund obligation", error))?;
    sqlx::query(
        r#"
        UPDATE commerce_membership_seat_shrink_request
        SET status = 'refunded', last_error = NULL, updated_at = NOW()
        WHERE id = $1
          AND tenant_id = CAST($2 AS TEXT)
          AND organization_id = CAST($3 AS TEXT)
          AND status = 'refund_obligation_pending'
          AND NOT EXISTS (
              SELECT 1 FROM commerce_membership_seat_refund_obligation o
              WHERE o.tenant_id = commerce_membership_seat_shrink_request.tenant_id
                AND o.organization_id = commerce_membership_seat_shrink_request.organization_id
                AND o.request_id = commerce_membership_seat_shrink_request.id
                AND o.status <> 'completed'
          )
        "#,
    )
    .bind(&locked.shrink_request_id)
    .bind(&locked.tenant_id)
    .bind(&locked.organization_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to settle membership seat shrink refund status",
            error,
        )
    })?;
    tx.commit().await.map_err(|error| {
        store_error(
            "failed to commit membership seat shrink refund settlement",
            error,
        )
    })?;
    load_membership_seat_shrink_refund_view(
        pool,
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.request_id,
    )
    .await
}

async fn advance_membership_seat_shrink_refund(
    pool: &PgPool,
    request_id: &str,
    refund_executor: Option<&dyn PaymentRefundExecutorPort>,
) -> Result<(), CommerceServiceError> {
    match ensure_membership_seat_shrink_refund_request(pool, request_id).await {
        Ok(ids) => {
            if ids.is_empty() {
                return Ok(());
            }
        }
        Err(error) => {
            record_membership_seat_shrink_refund_setup_error(pool, request_id, error.message())
                .await;
            return Err(error);
        }
    }
    let Some(refund_executor) = refund_executor else {
        return Ok(());
    };
    execute_membership_seat_shrink_refund_for_request(pool, request_id, refund_executor).await
}

/// Builds the membership-owner command from the frozen order quote. Every
/// future paid line becomes an explicit confirmed period with its paid source
/// order and target seats; `handlingRef` pins the receipt to this frozen
/// shrink request so membership can echo and persist the same authorization.
fn seat_shrink_request(
    command: &CreateMembershipSeatShrinkRequestCommand,
    organization_id: &str,
    request_id: &str,
    accepted_at: &str,
    quote: Option<&MembershipSeatRefundQuote>,
) -> MembershipSeatShrinkRequest {
    let mut future_periods = std::collections::BTreeMap::new();
    if let Some(quote) = quote {
        for line in &quote.lines {
            if line.period_kind == "future" {
                future_periods.insert(
                    line.period_id.clone(),
                    MembershipSeatShrinkFuturePeriod {
                        period_id: line.period_id.clone(),
                        source_order_id: line.source_order_id.clone(),
                        target_seats: quote.target_seats,
                    },
                );
            }
        }
    }
    MembershipSeatShrinkRequest {
        tenant_id: command.tenant_id.clone(),
        organization_id: organization_id.to_owned(),
        owner_user_id: command.owner_user_id.clone(),
        subscription_id: command.subscription_id.clone(),
        expected_version: command.expected_version,
        target_seats: command.target_seats,
        idempotency_key: format!("mbrt-shrink:{request_id}"),
        accepted_at: accepted_at.to_owned(),
        handling_ref: if future_periods.is_empty() {
            None
        } else {
            Some(request_id.to_owned())
        },
        future_periods: future_periods.into_values().collect(),
    }
}

pub(crate) async fn create_membership_seat_shrink_request(
    pool: &PgPool,
    command: CreateMembershipSeatShrinkRequestCommand,
    shrink_port: &dyn MembershipSeatShrinkPort,
    refund_executor: Option<&dyn PaymentRefundExecutorPort>,
) -> Result<CreateMembershipSeatShrinkOutcome, CommerceServiceError> {
    let organization_id = command
        .organization_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "0")
        .ok_or_else(|| {
            CommerceServiceError::conflict(
                "team_seat_shrink_organization_scope_required: a bound organization is required",
            )
        })?
        .to_owned();
    let request_fingerprint = fingerprint(&command);
    if let Some(existing) = load_outcome(
        pool,
        &command.tenant_id,
        &organization_id,
        &command.owner_user_id,
        &command.idempotency_key,
        &request_fingerprint,
    )
    .await?
    {
        // The membership shrink receipt and the frozen obligation already
        // exist. A replay is the retry entrypoint for the dedicated partial
        // refund: the first call may have stopped before PSP submission, and a
        // processing/failed attempt must resume with the same refund identity.
        if existing.status == "refund_obligation_pending" && refund_executor.is_some() {
            let _ =
                advance_membership_seat_shrink_refund(pool, &existing.request_id, refund_executor)
                    .await;
            return load_outcome(
                pool,
                &command.tenant_id,
                &organization_id,
                &command.owner_user_id,
                &command.idempotency_key,
                &request_fingerprint,
            )
            .await?
            .ok_or_else(|| {
                CommerceServiceError::storage("resumed membership seat shrink was not reloaded")
            });
        }
        return Ok(existing);
    }
    let request_id = request_id(&command, &request_fingerprint);
    let mut tx = pool
        .begin()
        .await
        .map_err(|error| store_error("failed to begin membership seat shrink request", error))?;
    let existing = sqlx::query(
        r#"
        SELECT id, request_fingerprint, status,
               TO_CHAR(requested_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
                   AS requested_at
        FROM commerce_membership_seat_shrink_request
        WHERE tenant_id = CAST($1 AS TEXT)
          AND organization_id = CAST($2 AS TEXT)
          AND owner_user_id = CAST($3 AS TEXT)
          AND idempotency_key = $4
        LIMIT 1
        "#,
    )
    .bind(&command.tenant_id)
    .bind(&organization_id)
    .bind(&command.owner_user_id)
    .bind(&command.idempotency_key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| {
        store_error(
            "failed to inspect membership seat shrink idempotency",
            error,
        )
    })?;
    if let Some(ref existing) = existing {
        if text(&existing, "request_fingerprint") != request_fingerprint {
            return Err(CommerceServiceError::conflict(
                "team_seat_shrink_idempotency_conflict: the idempotency key was used for a different request",
            ));
        }
        let status = text(&existing, "status");
        if status == "membership_committing" {
            let stored_requested_at = text(&existing, "requested_at");
            let request_id = text(&existing, "id");
            tx.rollback().await.ok();
            let Some(quote) = load_frozen_quote(pool, &request_id).await? else {
                return Err(CommerceServiceError::storage(
                    "membership seat shrink request has no frozen refund quote",
                ));
            };
            let resume = CreateMembershipSeatShrinkRequestCommand {
                requested_at: stored_requested_at,
                ..command.clone()
            };
            let shrink = shrink_port
                .shrink_team_subscription(seat_shrink_request(
                    &resume,
                    &organization_id,
                    &request_id,
                    &resume.requested_at,
                    Some(&quote),
                ))
                .await?;
            record_membership_shrink_receipt(pool, &request_id, &shrink, &quote).await?;
            let _ = advance_membership_seat_shrink_refund(pool, &request_id, refund_executor).await;
            return load_outcome(
                pool,
                &command.tenant_id,
                &organization_id,
                &command.owner_user_id,
                &command.idempotency_key,
                &request_fingerprint,
            )
            .await?
            .ok_or_else(|| {
                CommerceServiceError::storage("resumed membership seat shrink was not reloaded")
            });
        }
        if status != "membership_failed" && status != "quoted" {
            tx.rollback().await.ok();
            return load_outcome(
                pool,
                &command.tenant_id,
                &organization_id,
                &command.owner_user_id,
                &command.idempotency_key,
                &request_fingerprint,
            )
            .await?
            .ok_or_else(|| {
                CommerceServiceError::conflict(
                    "membership_seat_shrink_in_progress: the request is already being processed",
                )
            });
        }
    }
    let existing_request_id = existing.as_ref().map(|row| text(row, "id"));
    let effective_requested_at = existing
        .as_ref()
        .map(|row| text(row, "requested_at"))
        .unwrap_or_else(|| command.requested_at.clone());
    let effective_command = CreateMembershipSeatShrinkRequestCommand {
        requested_at: effective_requested_at.clone(),
        ..command.clone()
    };
    // A previously frozen quote is authoritative across retries. Recomputing
    // at a later clock could silently change the promised amount or turn a
    // failed attempt into a misleading no-op.
    let prepared = if let Some(request_id) = existing_request_id.as_deref() {
        if let Some(quote) = load_frozen_quote(pool, request_id).await? {
            PreparedQuote {
                quote: Some(quote),
                no_op: false,
            }
        } else {
            prepare_quote(&mut tx, &effective_command, &organization_id).await?
        }
    } else {
        prepare_quote(&mut tx, &effective_command, &organization_id).await?
    };
    if existing.is_none() {
        sqlx::query(
            r#"
            INSERT INTO commerce_membership_seat_shrink_request
                (id, tenant_id, organization_id, owner_user_id, subscription_id,
                 expected_version, target_seats, idempotency_key,
                 request_fingerprint, requested_at, status, created_at, updated_at)
            VALUES
                ($1, CAST($2 AS TEXT), CAST($3 AS TEXT), CAST($4 AS TEXT), $5,
                 $6, $7, $8, $9, CAST($10 AS TIMESTAMPTZ), 'quoted',
                 CAST($10 AS TIMESTAMPTZ), CAST($10 AS TIMESTAMPTZ))
            "#,
        )
        .bind(&request_id)
        .bind(&command.tenant_id)
        .bind(&organization_id)
        .bind(&command.owner_user_id)
        .bind(&command.subscription_id)
        .bind(command.expected_version)
        .bind(command.target_seats)
        .bind(&command.idempotency_key)
        .bind(&request_fingerprint)
        .bind(&command.requested_at)
        .execute(&mut *tx)
        .await
        .map_err(|error| store_error("failed to create membership seat shrink request", error))?;
    }
    if let Some(quote) = prepared.quote.as_ref() {
        let existing_quote: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM commerce_membership_seat_refund_quote WHERE request_id = $1)",
        )
        .bind(&request_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| store_error("failed to inspect membership seat shrink refund quote", error))?;
        if !existing_quote {
            let single_line = if quote.lines.len() == 1 {
                quote.lines.first()
            } else {
                None
            };
            sqlx::query(insert_quote_sql())
                .bind(&request_id)
                .bind(&command.tenant_id)
                .bind(&organization_id)
                .bind(&command.owner_user_id)
                .bind(&text(
                    &sqlx::query(
                        "SELECT source_order_id FROM membership_subscription WHERE tenant_id = CAST($1 AS TEXT) AND id = $2",
                    )
                    .bind(&command.tenant_id)
                    .bind(&command.subscription_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|error| store_error("failed to load membership seat shrink source order", error))?,
                    "source_order_id",
                ))
                .bind(&quote.currency_code)
                .bind(quote.paid_amount_minor)
                .bind(quote.prior_refunds_minor)
                .bind(quote.refundable_before_minor)
                .bind(quote.previous_seats)
                .bind(quote.target_seats)
                .bind(quote.removed_seats)
                .bind(&quote.period_starts_at)
                .bind(&quote.period_ends_at)
                .bind(quote.period_micros)
                .bind(quote.remaining_micros)
                .bind(&quote.policy_version)
                .bind(quote.quoted_refund_minor)
                .bind(&command.requested_at)
                .bind(single_line.map(|line| line.payment_attempt_id.as_str()))
                .bind(single_line.map(|line| line.payment_method.as_str()))
                .bind(single_line.map(|line| line.provider_code.as_str()))
                .bind(single_line.map(|line| line.captured_amount_minor))
                .bind(single_line.map(|line| line.captured_currency_code.as_str()))
                .execute(&mut *tx)
                .await
                .map_err(|error| store_error("failed to freeze membership seat shrink refund quote", error))?;
            for (index, line) in quote.lines.iter().enumerate() {
                let line_no = i64::try_from(index).map_err(|_| {
                    CommerceServiceError::storage(
                        "membership seat shrink quote line number overflows",
                    )
                })?;
                let line_id = format!("membership-seat-refund-line-{request_id}-{line_no}");
                sqlx::query(insert_quote_line_sql())
                    .bind(&line_id)
                    .bind(&request_id)
                    .bind(line_no)
                    .bind(&command.tenant_id)
                    .bind(&organization_id)
                    .bind(&command.owner_user_id)
                    .bind(&line.period_id)
                    .bind(&line.period_kind)
                    .bind(&line.period_starts_at)
                    .bind(&line.period_ends_at)
                    .bind(&line.source_order_id)
                    .bind(&line.source_order_item_id)
                    .bind(&line.source_action)
                    .bind(line.seats_basis)
                    .bind(line.paid_amount_minor)
                    .bind(line.prior_refunds_minor)
                    .bind(line.refundable_before_minor)
                    .bind(line.removed_seats_applied)
                    .bind(&line.coverage_starts_at)
                    .bind(&line.coverage_ends_at)
                    .bind(line.coverage_micros)
                    .bind(line.remaining_micros)
                    .bind(&line.currency_code)
                    .bind(&line.payment_attempt_id)
                    .bind(&line.payment_method)
                    .bind(&line.provider_code)
                    .bind(line.captured_amount_minor)
                    .bind(&line.captured_currency_code)
                    .bind(line.quoted_refund_minor)
                    .bind(&line.policy_version)
                    .bind(&command.requested_at)
                    .execute(&mut *tx)
                    .await
                    .map_err(|error| {
                        store_error(
                            "failed to freeze membership seat shrink refund quote line",
                            error,
                        )
                    })?;
            }
        }
    }
    tx.commit().await.map_err(|error| {
        store_error(
            "failed to commit membership seat shrink request quote",
            error,
        )
    })?;

    if prepared.no_op {
        let outcome = shrink_port
            .shrink_team_subscription(seat_shrink_request(
                &command,
                &organization_id,
                &request_id,
                &effective_requested_at,
                prepared.quote.as_ref(),
            ))
            .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                sqlx::query(
                    "UPDATE commerce_membership_seat_shrink_request SET status = 'membership_failed', last_error = $2, updated_at = NOW() WHERE id = $1",
                )
                .bind(&request_id)
                .bind(error.message().chars().take(1000).collect::<String>())
                .execute(pool)
                .await
                .ok();
                return Err(error);
            }
        };
        if !outcome.no_op {
            return Err(CommerceServiceError::conflict(
                "membership_seat_shrink_quote_stale: subscription state changed while quoting a no-op shrink",
            ));
        }
        sqlx::query(
            r#"
            UPDATE commerce_membership_seat_shrink_request
            SET status = 'no_op',
                membership_shrink_id = $2,
                previous_seats = $3, occupied_seats = $4, floor_seats = $5,
                subscription_version_after = $6,
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(&request_id)
        .bind(Option::<String>::None)
        .bind(outcome.previous_seats)
        .bind(outcome.occupied_seats)
        .bind(outcome.floor_seats)
        .bind(outcome.version)
        .execute(pool)
        .await
        .map_err(|error| {
            store_error(
                "failed to persist no-op membership seat shrink request",
                error,
            )
        })?;
        return load_outcome(
            pool,
            &command.tenant_id,
            &organization_id,
            &command.owner_user_id,
            &command.idempotency_key,
            &request_fingerprint,
        )
        .await?
        .ok_or_else(|| {
            CommerceServiceError::storage("no-op seat shrink outcome was not reloaded")
        });
    }

    sqlx::query(
        "UPDATE commerce_membership_seat_shrink_request SET status = 'membership_committing', updated_at = NOW() WHERE id = $1",
    )
    .bind(&request_id)
    .execute(pool)
    .await
    .map_err(|error| store_error("failed to mark membership seat shrink commit intent", error))?;
    let shrink = match shrink_port
        .shrink_team_subscription(seat_shrink_request(
            &command,
            &organization_id,
            &request_id,
            &effective_requested_at,
            prepared.quote.as_ref(),
        ))
        .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            sqlx::query(
                "UPDATE commerce_membership_seat_shrink_request SET status = 'membership_failed', last_error = $2, updated_at = NOW() WHERE id = $1",
            )
            .bind(&request_id)
            .bind(error.message().chars().take(1000).collect::<String>())
            .execute(pool)
            .await
            .ok();
            return Err(error);
        }
    };
    let quote = prepared.quote.ok_or_else(|| {
        CommerceServiceError::storage("membership seat shrink quote disappeared before commit")
    })?;
    record_membership_shrink_receipt(pool, &request_id, &shrink, &quote).await?;
    let _ = advance_membership_seat_shrink_refund(pool, &request_id, refund_executor).await;
    load_outcome(
        pool,
        &command.tenant_id,
        &organization_id,
        &command.owner_user_id,
        &command.idempotency_key,
        &request_fingerprint,
    )
    .await?
    .ok_or_else(|| CommerceServiceError::storage("membership seat shrink outcome was not reloaded"))
}

#[cfg(test)]
mod tests {
    use super::quote_amount;

    #[test]
    fn quote_is_bounded_and_prorated_to_remaining_time_and_removed_seats() {
        let period = 30 * 86_400 * 1_000_000i64;
        let remaining = 10 * 86_400 * 1_000_000i64;
        assert_eq!(
            quote_amount(10_000, 3, 10, remaining, period).unwrap(),
            1_000
        );
        let tiny = quote_amount(1, 1, 10, 1, period).unwrap();
        assert_eq!(tiny, 0);
        assert!(quote_amount(10_000, 0, 10, remaining, period).is_err());
        assert!(quote_amount(10_000, 3, 10, period + 1, period).is_err());
    }
}
