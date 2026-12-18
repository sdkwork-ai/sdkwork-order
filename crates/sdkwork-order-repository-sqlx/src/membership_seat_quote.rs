//! Exact remaining-term pricing for an organization seat expansion.
//!
//! All time arithmetic is UTC integer microseconds. The charge is rounded once
//! on the total, upward, and a positive remaining interval costs at least one
//! minor unit. No 30-day month or floating-point approximation is used.

use chrono::{DateTime, SecondsFormat, Utc};
use sdkwork_contract_service::CommerceServiceError;
use sdkwork_membership_repository_sqlx::CurrentMembershipTeamTerm;
use sdkwork_order_service::{
    CreateMembershipOrderCommand, MembershipSeatExpansionQuote, MembershipTeamTermCapture,
};

pub(crate) const SEAT_PRORATION_FORMULA_VERSION: &str = "seat-proration-v1";

fn timestamp(value: &str, field: &str) -> Result<DateTime<Utc>, CommerceServiceError> {
    sdkwork_utils_rust::parse_datetime(value.trim(), None)
        .map(|value| value.with_timezone(&Utc))
        .ok_or_else(|| {
            CommerceServiceError::conflict(format!(
                "seat_expansion_quote_time_invalid: {field} is not a valid timestamp"
            ))
        })
}

/// `ceil(unitMinor * addedSeats * remaining / total)`, with a minimum of one
/// minor unit for any positive remaining interval.
pub(crate) fn prorated_seat_charge_minor(
    unit_minor: i64,
    added_seats: i64,
    remaining_micros: i64,
    total_micros: i64,
) -> Result<i64, CommerceServiceError> {
    if unit_minor < 0 || added_seats < 1 || remaining_micros < 0 || total_micros <= 0 {
        return Err(CommerceServiceError::validation(
            "seat expansion proration inputs are invalid",
        ));
    }
    if remaining_micros == 0 {
        return Ok(0);
    }
    if remaining_micros > total_micros {
        return Err(CommerceServiceError::validation(
            "seat expansion remaining time exceeds the term duration",
        ));
    }
    let numerator = i128::from(unit_minor) * i128::from(added_seats) * i128::from(remaining_micros);
    let denominator = i128::from(total_micros);
    let rounded = (numerator + denominator - 1) / denominator;
    let amount = rounded.max(1);
    i64::try_from(amount).map_err(|_| {
        CommerceServiceError::validation("seat expansion quoted amount exceeds the supported range")
    })
}

pub(crate) fn build_team_term_capture(
    command: &CreateMembershipOrderCommand,
    seat_unit_price_minor: i64,
    currency_code: &str,
    seat_floor: i64,
    seat_ceiling: i64,
    seat_credit_monthly_amount: Option<i64>,
    seat_credit_policy_version: Option<String>,
) -> MembershipTeamTermCapture {
    MembershipTeamTermCapture {
        order_item_id: command.order_item_id.clone(),
        requested_at: command.requested_at.clone(),
        seat_unit_price_minor,
        currency_code: currency_code.trim().to_ascii_uppercase(),
        seat_floor,
        seat_ceiling,
        seat_credit_monthly_amount,
        seat_credit_policy_version,
        pricing_source: "order_catalog_capture".to_owned(),
    }
}

pub(crate) fn build_seat_expansion_quote(
    command: &CreateMembershipOrderCommand,
    term: &CurrentMembershipTeamTerm,
) -> Result<MembershipSeatExpansionQuote, CommerceServiceError> {
    let frozen = term.term.as_ref().ok_or_else(|| {
        CommerceServiceError::conflict(
            "team_term_price_unavailable: the current team term has no immutable price snapshot",
        )
    })?;
    let starts_at = timestamp(&term.period_starts_at, "period start")?;
    let ends_at = timestamp(&term.period_ends_at, "period end")?;
    let requested_at = timestamp(&command.requested_at, "order requested time")?;
    let order_valid_until = timestamp(&command.expire_at, "order expiry")?;
    if requested_at < starts_at || requested_at >= ends_at {
        return Err(CommerceServiceError::conflict(
            "seat_expansion_quote_stale: the order requested time is outside the current paid term",
        ));
    }
    let total_time_micros = (ends_at - starts_at)
        .num_microseconds()
        .ok_or_else(|| CommerceServiceError::conflict("seat expansion term duration overflows"))?;
    let remaining_time_micros = (ends_at - requested_at)
        .num_microseconds()
        .ok_or_else(|| CommerceServiceError::conflict("seat expansion remaining time overflows"))?;
    if total_time_micros <= 0 || remaining_time_micros <= 0 {
        return Err(CommerceServiceError::conflict(
            "seat_expansion_quote_stale: no paid term remains",
        ));
    }
    let valid_until = if order_valid_until < ends_at {
        order_valid_until
    } else {
        ends_at
    };
    if valid_until <= requested_at {
        return Err(CommerceServiceError::conflict(
            "seat_expansion_quote_stale: the order expires before it can be paid",
        ));
    }
    let quoted_amount_minor = prorated_seat_charge_minor(
        frozen.seat_unit_price_minor,
        command.quantity,
        remaining_time_micros,
        total_time_micros,
    )?;
    Ok(MembershipSeatExpansionQuote {
        quote_id: format!("membership-seat-quote:{}", command.order_id),
        subscription_id: term.subscription_id.clone(),
        period_id: term.period_id.clone(),
        subscription_version: term.subscription_version,
        term_version: frozen.version,
        period_starts_at: term.period_starts_at.clone(),
        period_ends_at: term.period_ends_at.clone(),
        requested_at: command.requested_at.clone(),
        valid_until: valid_until.to_rfc3339_opts(SecondsFormat::Micros, true),
        seat_unit_price_minor: frozen.seat_unit_price_minor,
        currency_code: frozen.currency_code.to_ascii_uppercase(),
        added_seats: command.quantity,
        total_time_micros,
        remaining_time_micros,
        formula_version: SEAT_PRORATION_FORMULA_VERSION.to_owned(),
        quoted_amount_minor,
    })
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use sdkwork_membership_repository_sqlx::{
        CurrentMembershipTeamTerm, MembershipTeamTerm,
    };
    use sdkwork_order_service::CreateMembershipOrderCommand;

    use super::{build_seat_expansion_quote, prorated_seat_charge_minor};

    fn span_micros(start: chrono::DateTime<chrono::Utc>, end: chrono::DateTime<chrono::Utc>) -> i64 {
        (end - start)
            .num_microseconds()
            .expect("test span fits in microseconds")
    }

    #[test]
    fn leap_february_uses_the_actual_month_length() {
        let start = chrono::Utc.with_ymd_and_hms(2028, 2, 1, 0, 0, 0).unwrap();
        let end = chrono::Utc.with_ymd_and_hms(2028, 3, 1, 0, 0, 0).unwrap();
        let remaining = chrono::Utc.with_ymd_and_hms(2028, 2, 15, 0, 0, 0).unwrap();
        assert_eq!(
            prorated_seat_charge_minor(
                20_000,
                3,
                span_micros(remaining, end),
                span_micros(start, end)
            )
            .unwrap(),
            31_035
        );
    }

    #[test]
    fn microseconds_are_not_truncated_to_days() {
        let total = 30 * 86_400 * 1_000_000i64;
        let remaining = 14 * 86_400 * 1_000_000i64 + 1_000_001;
        assert_eq!(
            prorated_seat_charge_minor(99, 7, remaining, total).unwrap(),
            324
        );
    }

    #[test]
    fn charge_is_rounded_once_upward_not_per_seat() {
        let total = 30 * 86_400 * 1_000_000i64;
        let remaining = 1_000_000i64;
        // 99 * 7 * 1s / 30d is far below one minor unit and still costs one.
        assert_eq!(
            prorated_seat_charge_minor(99, 7, remaining, total).unwrap(),
            1
        );
    }

    #[test]
    fn zero_remaining_time_has_zero_charge() {
        assert_eq!(
            prorated_seat_charge_minor(20_000, 10, 0, 30 * 86_400 * 1_000_000).unwrap(),
            0
        );
    }

    #[test]
    fn builder_uses_frozen_term_facts_and_keeps_request_time() {
        let command = CreateMembershipOrderCommand::new(
            "100001",
            Some("org-1"),
            "42",
            "team-package-1",
            "add_seats",
            "wechat_pay",
            "wechat_native",
            "order-1",
            "item-1",
            "MB1",
            "MEMBERSHIP1",
            "2028-02-15T12:34:56.123456Z",
            "2028-02-15T13:04:56.123456Z",
            "idem-1",
            None,
            None,
            None,
            None,
            3,
        )
        .expect("valid expansion command");
        let term = CurrentMembershipTeamTerm {
            subscription_id: "membership-1".to_owned(),
            period_id: "membership-1-period".to_owned(),
            subscription_version: 7,
            seats_purchased: 10,
            seats_allocated: 4,
            period_starts_at: "2028-02-01T00:00:00.000000Z".to_owned(),
            period_ends_at: "2028-03-01T00:00:00.000000Z".to_owned(),
            term: Some(MembershipTeamTerm {
                subscription_id: "membership-1".to_owned(),
                period_id: "membership-1-period".to_owned(),
                version: 1,
                period_starts_at: "2028-02-01T00:00:00.000000Z".to_owned(),
                period_ends_at: "2028-03-01T00:00:00.000000Z".to_owned(),
                seat_unit_price_minor: 20_000,
                currency_code: "CNY".to_owned(),
                seat_floor: 3,
                seat_ceiling: 200,
                seat_credit_monthly_amount: None,
                seat_credit_policy_version: None,
                source_order_id: "original-order".to_owned(),
                source_order_line_id: "original-line".to_owned(),
                source_requested_at: "2028-02-01T00:00:00.000000Z".to_owned(),
                pricing_source: "test".to_owned(),
                captured_at: "2028-02-01T00:00:00.000000Z".to_owned(),
            }),
        };
        let quote = build_seat_expansion_quote(&command, &term).expect("quoted expansion");
        assert_eq!(quote.subscription_version, 7);
        assert_eq!(quote.term_version, 1);
        assert_eq!(quote.seat_unit_price_minor, 20_000);
        assert_eq!(quote.added_seats, 3);
        assert_eq!(quote.requested_at, command.requested_at);
        assert_eq!(quote.total_time_micros, span_micros(
            chrono::Utc.with_ymd_and_hms(2028, 2, 1, 0, 0, 0).unwrap(),
            chrono::Utc.with_ymd_and_hms(2028, 3, 1, 0, 0, 0).unwrap(),
        ));
        assert_eq!(
            quote.quoted_amount_minor,
            prorated_seat_charge_minor(
                20_000,
                3,
                quote.remaining_time_micros,
                quote.total_time_micros
            )
            .unwrap()
        );
    }
}
