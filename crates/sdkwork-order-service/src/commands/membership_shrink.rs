use sdkwork_contract_service::CommerceServiceError;
use std::future::Future;
use std::pin::Pin;

pub const MEMBERSHIP_SEAT_SHRINK_REFUND_POLICY_VERSION: &str = "seat-shrink-multiperiod-v2";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateMembershipSeatShrinkRequestCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub subscription_id: String,
    pub expected_version: i64,
    pub target_seats: i64,
    pub idempotency_key: String,
    pub requested_at: String,
}

impl CreateMembershipSeatShrinkRequestCommand {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        subscription_id: &str,
        expected_version: i64,
        target_seats: i64,
        idempotency_key: &str,
        requested_at: &str,
    ) -> Result<Self, CommerceServiceError> {
        for (value, name) in [
            (tenant_id, "tenant id"),
            (owner_user_id, "owner user id"),
            (subscription_id, "subscription id"),
            (idempotency_key, "idempotency key"),
            (requested_at, "requested at"),
        ] {
            if value.trim().is_empty() {
                return Err(CommerceServiceError::validation(format!(
                    "membership seat shrink {name} is required"
                )));
            }
        }
        if expected_version < 0 || target_seats < 1 {
            return Err(CommerceServiceError::validation(
                "membership seat shrink expected version or target seats is invalid",
            ));
        }
        if sdkwork_utils_rust::parse_datetime(requested_at.trim(), None).is_none() {
            return Err(CommerceServiceError::validation(
                "membership seat shrink requestedAt is not a valid timestamp",
            ));
        }
        Ok(Self {
            tenant_id: tenant_id.trim().to_owned(),
            organization_id: organization_id
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            owner_user_id: owner_user_id.trim().to_owned(),
            subscription_id: subscription_id.trim().to_owned(),
            expected_version,
            target_seats,
            idempotency_key: idempotency_key.trim().to_owned(),
            requested_at: requested_at.trim().to_owned(),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSeatRefundQuoteLine {
    pub period_id: String,
    /// `current` for the incomplete active period, `future` for a full
    /// prepaid period that has not started at the frozen requestedAt.
    pub period_kind: String,
    pub period_starts_at: String,
    pub period_ends_at: String,
    pub source_order_id: String,
    pub source_order_item_id: Option<String>,
    /// `purchase`, `renew` or `add_seats`: the paid fulfillment action that
    /// contributed this actual captured amount. It is frozen, never re-derived
    /// from the mutable catalog.
    pub source_action: String,
    /// Seats denominator used for this line's removed-seat fraction. For the
    /// current period this is the subscription's licensed seats before shrink;
    /// for a future period it is that period's own paid seat basis.
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub seats_basis: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub paid_amount_minor: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub prior_refunds_minor: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub refundable_before_minor: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub removed_seats_applied: i64,
    pub coverage_starts_at: String,
    pub coverage_ends_at: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub coverage_micros: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub remaining_micros: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub quoted_refund_minor: i64,
    pub currency_code: String,
    pub payment_attempt_id: String,
    pub payment_method: String,
    pub provider_code: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub captured_amount_minor: i64,
    pub captured_currency_code: String,
    pub policy_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSeatRefundQuote {
    pub currency_code: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub paid_amount_minor: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub prior_refunds_minor: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub refundable_before_minor: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub previous_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub target_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub removed_seats: i64,
    pub period_starts_at: String,
    pub period_ends_at: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub period_micros: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub remaining_micros: i64,
    pub policy_version: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub quoted_refund_minor: i64,
    /// Every paid order/period allocation behind the aggregate above. The sum
    /// of `lines[].quotedRefundMinor` equals `quotedRefundMinor`.
    #[serde(default)]
    pub lines: Vec<MembershipSeatRefundQuoteLine>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSeatShrinkFuturePeriod {
    pub period_id: String,
    pub source_order_id: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub target_seats: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipSeatShrinkRequest {
    pub tenant_id: String,
    pub organization_id: String,
    pub owner_user_id: String,
    pub subscription_id: String,
    pub expected_version: i64,
    pub target_seats: i64,
    pub idempotency_key: String,
    pub accepted_at: String,
    /// Order-owned frozen shrink-request reference authorizing the future
    /// period handling below.
    pub handling_ref: Option<String>,
    pub future_periods: Vec<MembershipSeatShrinkFuturePeriod>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSeatShrinkReceipt {
    pub shrink_id: Option<String>,
    pub subscription_id: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub previous_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub occupied_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub floor_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub target_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub version: i64,
    pub accepted_at: String,
    pub replayed: bool,
    pub no_op: bool,
    pub credit_cap_posting_id: Option<String>,
    #[serde(default)]
    pub handling_ref: Option<String>,
    #[serde(default)]
    pub future_periods: Vec<MembershipSeatShrinkFuturePeriod>,
}

/// Deterministic identity of the dedicated partial-refund request created for
/// one committed seat-shrink obligation. The same identity is reused on every
/// retry so the PSP idempotency key never changes.
pub fn membership_seat_shrink_refund_request_id(shrink_request_id: &str) -> String {
    format!("membership-seat-shrink-refund-{shrink_request_id}")
}

/// Line 0 keeps the historical single-order identity; later paid lines extend
/// the same deterministic root with their frozen line number so every order
/// has one dedicated refund request and PSP idempotency key.
pub fn membership_seat_shrink_refund_request_id_for_line(
    shrink_request_id: &str,
    line_no: i64,
) -> String {
    if line_no == 0 {
        membership_seat_shrink_refund_request_id(shrink_request_id)
    } else {
        format!(
            "{}-{line_no}",
            membership_seat_shrink_refund_request_id(shrink_request_id)
        )
    }
}

pub fn membership_seat_shrink_refund_request_no(shrink_request_id: &str) -> String {
    format!("membership-seat-shrink-refund-{shrink_request_id}")
}

pub fn membership_seat_shrink_refund_request_no_for_line(
    shrink_request_id: &str,
    line_no: i64,
) -> String {
    if line_no == 0 {
        membership_seat_shrink_refund_request_no(shrink_request_id)
    } else {
        format!(
            "{}-{line_no}",
            membership_seat_shrink_refund_request_no(shrink_request_id)
        )
    }
}

pub fn membership_seat_shrink_refund_request_idempotency_key(shrink_request_id: &str) -> String {
    format!("membership-seat-refund:{shrink_request_id}")
}

pub fn membership_seat_shrink_refund_request_idempotency_key_for_line(
    shrink_request_id: &str,
    line_no: i64,
) -> String {
    if line_no == 0 {
        membership_seat_shrink_refund_request_idempotency_key(shrink_request_id)
    } else {
        format!(
            "{}:{line_no}",
            membership_seat_shrink_refund_request_idempotency_key(shrink_request_id)
        )
    }
}

pub fn membership_seat_shrink_refund_obligation_id_for_line(
    shrink_request_id: &str,
    line_no: i64,
) -> String {
    if line_no == 0 {
        format!("membership-seat-refund-{shrink_request_id}")
    } else {
        format!("membership-seat-refund-{shrink_request_id}-{line_no}")
    }
}

pub fn membership_seat_shrink_refund_psp_idempotency_key(refund_request_id: &str) -> String {
    crate::refund_payment_execution_idempotency_key(refund_request_id)
}

/// Frozen evidence for executing the dedicated seat-shrink partial refund. It
/// is loaded from the refund request's linked shrink request, obligation and
/// frozen quote; nothing here is recomputed from a mutable package price.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipSeatShrinkRefundBasis {
    pub shrink_request_id: String,
    pub shrink_status: String,
    pub membership_shrink_id: Option<String>,
    pub refund_obligation_id: String,
    pub obligation_status: String,
    pub source_order_id: String,
    pub quoted_refund_minor: i64,
    pub currency_code: String,
    pub captured_amount_minor: i64,
    pub captured_currency_code: String,
    pub prior_refunds_minor: i64,
    pub payment_attempt_id: String,
    pub payment_method: String,
    pub provider_code: String,
    pub psp_idempotency_key: String,
    pub psp_request_id: Option<String>,
    pub psp_refund_reference: Option<String>,
    pub quote_line_id: String,
    pub period_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipSeatShrinkRefundBeginCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub request_id: String,
    pub request_no: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipSeatShrinkRefundOutcomeCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub request_id: String,
    pub outcome: String,
    pub provider_reference_id: Option<String>,
    pub failure_message: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MembershipSeatShrinkRefundSettlementCommand {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub request_id: String,
    pub owner_user_id: String,
    pub source_order_id: String,
    pub provider_reference_id: String,
    pub request_no: String,
    pub idempotency_key: String,
}

pub type MembershipSeatShrinkFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, CommerceServiceError>> + Send + 'a>>;

/// Membership-owned irreversible capacity shrink. The production adapter
/// enforces full-organization IAM `TEAM_SEAT_MANAGE`; an order test can supply
/// a fake to isolate refund orchestration from IAM and membership persistence.
pub trait MembershipSeatShrinkPort: Send + Sync {
    fn shrink_team_subscription<'a>(
        &'a self,
        command: MembershipSeatShrinkRequest,
    ) -> MembershipSeatShrinkFuture<'a, MembershipSeatShrinkReceipt>;
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateMembershipSeatShrinkOutcome {
    /// Internal shrink-request correlation id used to drive the dedicated
    /// refunds; callers correlate the HTTP response through the envelope's
    /// `traceId`, so this field stays off the wire in both directions.
    #[serde(skip)]
    pub request_id: String,
    pub status: String,
    pub subscription_id: String,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub previous_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub occupied_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub floor_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub target_seats: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub subscription_version_after: i64,
    pub membership_shrink_id: Option<String>,
    pub membership_receipt: Option<serde_json::Value>,
    pub refund_quote: Option<MembershipSeatRefundQuote>,
    pub refund_obligation_id: Option<String>,
    /// Dedicated obligation id for every paid order line (line 0 first).
    #[serde(default)]
    pub refund_obligation_ids: Vec<String>,
    pub refund_status: Option<String>,
    pub replayed: bool,
    pub no_op: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_seat_shrink_outcome_serializes_without_request_id() {
        let outcome = CreateMembershipSeatShrinkOutcome {
            request_id: "seat-shrink-request-1".to_owned(),
            status: "no_refund".to_owned(),
            subscription_id: "subscription-1".to_owned(),
            previous_seats: 5,
            occupied_seats: 1,
            floor_seats: 1,
            target_seats: 3,
            subscription_version_after: 2,
            membership_shrink_id: Some("shrink-1".to_owned()),
            membership_receipt: None,
            refund_quote: None,
            refund_obligation_id: None,
            refund_obligation_ids: Vec::new(),
            refund_status: None,
            replayed: false,
            no_op: false,
        };

        let wire = serde_json::to_value(&outcome).expect("serialize shrink outcome");
        assert!(
            wire.get("requestId").is_none(),
            "the response envelope traceId is the only correlation id on the wire: {wire}"
        );
        assert_eq!(wire["subscriptionId"], "subscription-1");
    }
}
