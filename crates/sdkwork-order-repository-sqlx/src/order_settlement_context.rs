use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::{
    MembershipPurchaseSettlementSnapshot, MembershipSeatExpansionQuote, MembershipTeamTermCapture,
    MAX_MEMBERSHIP_ORDER_QUANTITY,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrderPaymentSettlementContext {
    pub membership_purchase: Option<MembershipPurchaseSettlementSnapshot>,
    pub owner_user_id: String,
    pub subject: String,
    /// Membership 订单实付金额（最小货币单位）；其他 subject 可为空。
    pub paid_amount: Option<i64>,
    /// Membership 订单实付币种；其他 subject 可为空。
    pub currency_code: Option<String>,
}

pub(crate) fn membership_purchase_snapshot(
    subject: &str,
    order_no: &str,
    membership_action: Option<&str>,
    sku_snapshot_json: Option<&str>,
    order_total_count: Option<i64>,
    payable_amount: Option<&str>,
    currency_code: Option<&str>,
) -> Result<Option<MembershipPurchaseSettlementSnapshot>, CommerceServiceError> {
    if !subject.eq_ignore_ascii_case("membership") {
        return Ok(None);
    }

    let (paid_amount, currency_code) =
        membership_paid_amount(order_total_count, payable_amount, currency_code)?;
    let order_no = required_snapshot_text(order_no, "membership order number")?;
    let snapshot = sku_snapshot_json
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            CommerceServiceError::invalid_state("membership order item snapshot is unavailable")
        })?;
    let value: serde_json::Value = serde_json::from_str(snapshot).map_err(|_| {
        CommerceServiceError::invalid_state("membership order item snapshot is invalid")
    })?;
    let action = membership_action
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| value.get("action").and_then(serde_json::Value::as_str))
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(
        action.as_str(),
        "purchase" | "renew" | "upgrade" | "recharge" | "add_seats"
    ) {
        return Err(CommerceServiceError::invalid_state(
            "membership order item snapshot action is invalid",
        ));
    }
    if action == "recharge" {
        // 订阅期额度充值：创建订单时已按服务端套餐权益校验，结算数量必填
        let grant_quantity = value
            .get("grantQuantity")
            .and_then(json_positive_i64)
            .ok_or_else(|| {
                CommerceServiceError::invalid_state(
                    "membership order item snapshot grant quantity is invalid",
                )
            })?;
        return Ok(Some(MembershipPurchaseSettlementSnapshot {
            action,
            order_no: order_no.to_owned(),
            package_id: 0,
            grant_quantity: Some(grant_quantity),
            // 充值是额度包而不是按席位售卖的团队套餐。
            quantity: 1,
            paid_amount,
            currency_code: currency_code.clone(),
            team_term: None,
            seat_expansion_quote: None,
        }));
    }
    let package_id = value
        .get("packageId")
        .and_then(json_positive_i64)
        .ok_or_else(|| {
            CommerceServiceError::invalid_state(
                "membership order item snapshot package id is invalid",
            )
        })?;
    // 团队/组织套餐按席位售卖；旧快照没有 quantity 时按单席位处理。
    // `add_seats` 订单的 quantity 是**要追加**的席位数，随快照原样透传给
    // 会员侧履约端口（`membership_subscription.seats_purchased += quantity`）。
    let quantity = membership_snapshot_quantity(&value)?;
    let team_term = value
        .get("teamTerm")
        .map(membership_team_term_snapshot)
        .transpose()?;
    let seat_expansion_quote = value
        .get("seatExpansion")
        .map(membership_seat_expansion_snapshot)
        .transpose()?;

    Ok(Some(MembershipPurchaseSettlementSnapshot {
        action,
        order_no: order_no.to_owned(),
        package_id,
        grant_quantity: None,
        quantity,
        paid_amount,
        currency_code,
        team_term,
        seat_expansion_quote,
    }))
}

fn settlement_json_i64(value: &serde_json::Value, field: &str) -> Result<i64, CommerceServiceError> {
    if let Some(number) = value.get(field).and_then(serde_json::Value::as_i64) {
        return Ok(number);
    }
    if let Some(text) = value.get(field).and_then(serde_json::Value::as_str) {
        return text.trim().parse::<i64>().map_err(|_| {
            CommerceServiceError::invalid_state(format!(
                "membership order item snapshot {field} is invalid"
            ))
        });
    }
    Err(CommerceServiceError::invalid_state(format!(
        "membership order item snapshot {field} is unavailable"
    )))
}

fn settlement_json_text(
    value: &serde_json::Value,
    field: &str,
) -> Result<String, CommerceServiceError> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            CommerceServiceError::invalid_state(format!(
                "membership order item snapshot {field} is unavailable"
            ))
        })
}

fn membership_team_term_snapshot(
    value: &serde_json::Value,
) -> Result<MembershipTeamTermCapture, CommerceServiceError> {
    let monthly = value
        .get("seatCreditMonthlyAmount")
        .filter(|value| !value.is_null())
        .map(|_| settlement_json_i64(value, "seatCreditMonthlyAmount"))
        .transpose()?;
    let policy_version = value
        .get("seatCreditPolicyVersion")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(MembershipTeamTermCapture {
        order_item_id: settlement_json_text(value, "orderItemId")?,
        requested_at: settlement_json_text(value, "requestedAt")?,
        seat_unit_price_minor: settlement_json_i64(value, "seatUnitPriceMinor")?,
        currency_code: settlement_json_text(value, "currencyCode")?,
        seat_floor: settlement_json_i64(value, "seatFloor")?,
        seat_ceiling: settlement_json_i64(value, "seatCeiling")?,
        seat_credit_monthly_amount: monthly,
        seat_credit_policy_version: policy_version,
        pricing_source: settlement_json_text(value, "pricingSource")?,
    })
}

fn membership_seat_expansion_snapshot(
    value: &serde_json::Value,
) -> Result<MembershipSeatExpansionQuote, CommerceServiceError> {
    Ok(MembershipSeatExpansionQuote {
        quote_id: settlement_json_text(value, "quoteId")?,
        subscription_id: settlement_json_text(value, "subscriptionId")?,
        period_id: settlement_json_text(value, "periodId")?,
        subscription_version: settlement_json_i64(value, "subscriptionVersion")?,
        term_version: settlement_json_i64(value, "termVersion")?,
        period_starts_at: settlement_json_text(value, "periodStartsAt")?,
        period_ends_at: settlement_json_text(value, "periodEndsAt")?,
        requested_at: settlement_json_text(value, "requestedAt")?,
        valid_until: settlement_json_text(value, "validUntil")?,
        seat_unit_price_minor: settlement_json_i64(value, "seatUnitPriceMinor")?,
        currency_code: settlement_json_text(value, "currencyCode")?,
        added_seats: settlement_json_i64(value, "addedSeats")?,
        total_time_micros: settlement_json_i64(value, "totalTimeMicros")?,
        remaining_time_micros: settlement_json_i64(value, "remainingTimeMicros")?,
        formula_version: settlement_json_text(value, "formulaVersion")?,
        quoted_amount_minor: settlement_json_i64(value, "quotedAmountMinor")?,
    })
}

/// Membership settlement accepts exactly one authoritative `order_total`
/// breakdown. Duplicate rows are rejected rather than selected arbitrarily.
fn membership_paid_amount(
    order_total_count: Option<i64>,
    payable_amount: Option<&str>,
    currency_code: Option<&str>,
) -> Result<(i64, String), CommerceServiceError> {
    if order_total_count != Some(1) {
        return Err(CommerceServiceError::invalid_state(
            "membership order must have exactly one order_total amount breakdown",
        ));
    }
    let paid_amount = payable_amount
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            CommerceServiceError::invalid_state("membership order paid amount is unavailable")
        })?
        .parse::<i64>()
        .map_err(|_| {
            CommerceServiceError::invalid_state(
                "membership order paid amount must be an integer minor-unit amount",
            )
        })?;
    if paid_amount <= 0 {
        return Err(CommerceServiceError::invalid_state(
            "membership order paid amount must be greater than zero",
        ));
    }
    let currency_code = required_snapshot_text(
        currency_code.ok_or_else(|| {
            CommerceServiceError::invalid_state("membership order paid currency is unavailable")
        })?,
        "membership order paid currency",
    )?
    .to_ascii_uppercase();
    if currency_code.len() != 3
        || !currency_code
            .bytes()
            .all(|value| value.is_ascii_alphabetic())
    {
        return Err(CommerceServiceError::invalid_state(
            "membership order paid currency must be an ISO 4217 code",
        ));
    }
    Ok((paid_amount, currency_code))
}

/// A nonblank breakdown currency is authoritative; the order currency is only
/// the fallback when that breakdown value is absent.
pub(crate) fn settlement_currency_code(
    breakdown_currency_code: Option<&str>,
    order_currency_code: Option<&str>,
) -> Option<String> {
    breakdown_currency_code
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            order_currency_code
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .map(str::to_owned)
}

/// Reads the seat quantity from the order item snapshot, defaulting to a
/// single seat for snapshots written before per-seat pricing existed.
fn membership_snapshot_quantity(value: &serde_json::Value) -> Result<i64, CommerceServiceError> {
    let quantity = match value.get("quantity") {
        None | Some(serde_json::Value::Null) => 1,
        Some(raw) => raw
            .as_i64()
            .or_else(|| {
                raw.as_str()
                    .and_then(|text| text.trim().parse::<i64>().ok())
            })
            .ok_or_else(|| {
                CommerceServiceError::invalid_state(
                    "membership order item snapshot quantity is invalid",
                )
            })?,
    };
    if !(1..=MAX_MEMBERSHIP_ORDER_QUANTITY).contains(&quantity) {
        return Err(CommerceServiceError::invalid_state(
            "membership order item snapshot quantity must be between 1 and 10000",
        ));
    }
    Ok(quantity)
}

fn json_positive_i64(value: &serde_json::Value) -> Option<i64> {
    let parsed = value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse::<i64>().ok())?;
    (parsed > 0).then_some(parsed)
}

fn required_snapshot_text<'a>(value: &'a str, name: &str) -> Result<&'a str, CommerceServiceError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(CommerceServiceError::invalid_state(format!(
            "{name} is unavailable"
        )));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::{membership_purchase_snapshot, settlement_currency_code};

    fn snapshot(
        action: &str,
        sku_snapshot_json: &str,
    ) -> Result<
        Option<sdkwork_order_service::MembershipPurchaseSettlementSnapshot>,
        sdkwork_contract_service::CommerceServiceError,
    > {
        membership_purchase_snapshot(
            "membership",
            "MB-1",
            Some(action),
            Some(sku_snapshot_json),
            Some(1),
            Some("6500"),
            Some("cny"),
        )
    }

    #[test]
    fn membership_snapshot_uses_order_authority_and_string_package_id() {
        let snapshot = snapshot(" UPGRADE ", r#"{"packageId":"21","action":"purchase"}"#)
            .expect("valid snapshot")
            .expect("membership snapshot");

        assert_eq!(snapshot.action, "upgrade");
        assert_eq!(snapshot.order_no, "MB-1");
        assert_eq!(snapshot.package_id, 21);
        assert_eq!(snapshot.grant_quantity, None);
        // Snapshots written before per-seat pricing default to one seat.
        assert_eq!(snapshot.quantity, 1);
        assert_eq!(snapshot.paid_amount, 6500);
        assert_eq!(snapshot.currency_code, "CNY");
    }

    #[test]
    fn membership_snapshot_reads_the_seat_quantity() {
        let numeric = snapshot("purchase", r#"{"packageId":"21","quantity":3}"#)
            .expect("valid snapshot")
            .expect("membership snapshot");
        assert_eq!(numeric.quantity, 3);

        let string_wire = snapshot("purchase", r#"{"packageId":"21","quantity":"3"}"#)
            .expect("valid snapshot")
            .expect("membership snapshot");
        assert_eq!(string_wire.quantity, 3);
    }

    #[test]
    fn membership_snapshot_rejects_out_of_range_seat_quantity() {
        for quantity in [0, -1, 10_001] {
            let sku = format!(r#"{{"packageId":"21","quantity":{quantity}}}"#);
            assert!(
                snapshot("purchase", &sku).is_err(),
                "quantity {quantity} must be rejected"
            );
        }
        assert!(snapshot("purchase", r#"{"packageId":"21","quantity":"three"}"#).is_err());
    }

    #[test]
    fn membership_snapshot_carries_the_seat_expansion_action() {
        let snapshot = snapshot(
            " ADD_SEATS ",
            r#"{"packageId":"21","quantity":5,"action":"add_seats"}"#,
        )
        .expect("valid seat expansion snapshot")
        .expect("membership snapshot");

        assert_eq!(snapshot.action, "add_seats");
        assert_eq!(snapshot.package_id, 21);
        // The carried quantity is the number of seats to ADD, not a new total.
        assert_eq!(snapshot.quantity, 5);
        assert_eq!(snapshot.grant_quantity, None);
        assert_eq!(snapshot.paid_amount, 6500);
    }

    #[test]
    fn membership_snapshot_carries_team_term_and_expansion_quote() {
        let snapshot = snapshot(
            "add_seats",
            r#"{
                "packageId":"21","quantity":5,"action":"add_seats",
                "teamTerm":{
                    "orderItemId":"line-1","requestedAt":"2028-02-15T12:34:56.123456Z",
                    "seatUnitPriceMinor":9900,"currencyCode":"CNY","seatFloor":3,
                    "seatCeiling":50,"seatCreditMonthlyAmount":null,
                    "seatCreditPolicyVersion":null,"pricingSource":"order_catalog_capture"
                },
                "seatExpansion":{
                    "quoteId":"quote-1","subscriptionId":"subscription-1","periodId":"period-1",
                    "subscriptionVersion":7,"termVersion":1,
                    "periodStartsAt":"2028-02-01T00:00:00.000000Z",
                    "periodEndsAt":"2028-03-02T00:00:00.000000Z",
                    "requestedAt":"2028-02-15T12:34:56.123456Z",
                    "validUntil":"2028-02-20T00:00:00.000000Z",
                    "seatUnitPriceMinor":9900,"currencyCode":"CNY","addedSeats":5,
                    "totalTimeMicros":2592000000000,"remainingTimeMicros":1337103877456,
                    "formulaVersion":"seat-proration-v1","quotedAmountMinor":25535
                }
            }"#,
        )
        .expect("valid quoted expansion snapshot")
        .expect("membership snapshot");

        assert_eq!(snapshot.team_term.expect("team term").seat_unit_price_minor, 9900);
        let quote = snapshot.seat_expansion_quote.expect("seat expansion quote");
        assert_eq!(quote.added_seats, 5);
        assert_eq!(quote.remaining_time_micros, 1_337_103_877_456);
        assert_eq!(quote.requested_at, "2028-02-15T12:34:56.123456Z");
    }

    #[test]
    fn membership_snapshot_accepts_recharge_with_grant_quantity() {
        let snapshot = snapshot("recharge", r#"{"action":"recharge","grantQuantity":1000}"#)
            .expect("valid snapshot")
            .expect("recharge snapshot");

        assert_eq!(snapshot.action, "recharge");
        assert_eq!(snapshot.grant_quantity, Some(1000));
        assert_eq!(snapshot.paid_amount, 6500);
        assert_eq!(snapshot.currency_code, "CNY");
    }

    #[test]
    fn membership_snapshot_rejects_recharge_without_grant_quantity() {
        assert!(snapshot("recharge", r#"{"action":"recharge"}"#).is_err());
    }

    #[test]
    fn membership_snapshot_rejects_missing_or_invalid_business_fields() {
        assert!(membership_purchase_snapshot(
            "membership",
            "MB-1",
            None,
            None,
            Some(1),
            Some("6500"),
            Some("CNY"),
        )
        .is_err());
        assert!(snapshot("downgrade", r#"{"packageId":21}"#).is_err());
        assert!(snapshot("purchase", r#"{"packageId":0}"#).is_err());
    }

    #[test]
    fn non_membership_subject_does_not_require_paid_amount() {
        let snapshot =
            membership_purchase_snapshot("virtual_goods", "ORDER-1", None, None, None, None, None)
                .expect("non-membership context");

        assert!(snapshot.is_none());
    }

    #[test]
    fn membership_snapshot_rejects_missing_duplicate_or_invalid_paid_amount() {
        for (count, amount) in [
            (None, Some("6500")),
            (Some(0), Some("6500")),
            (Some(2), Some("6500")),
            (Some(1), None),
            (Some(1), Some("")),
            (Some(1), Some("0")),
            (Some(1), Some("-1")),
            (Some(1), Some("65.00")),
            (Some(1), Some("9223372036854775808")),
        ] {
            assert!(
                membership_purchase_snapshot(
                    "membership",
                    "MB-1",
                    Some("purchase"),
                    Some(r#"{"packageId":21}"#),
                    count,
                    amount,
                    Some("CNY"),
                )
                .is_err(),
                "count {count:?}, amount {amount:?} must be rejected"
            );
        }
    }

    #[test]
    fn membership_snapshot_rejects_missing_or_invalid_paid_currency() {
        for currency in [None, Some(""), Some("CN"), Some("C1Y"), Some(" CNY ")] {
            let expected = currency != Some(" CNY ");
            assert_eq!(
                membership_purchase_snapshot(
                    "membership",
                    "MB-1",
                    Some("purchase"),
                    Some(r#"{"packageId":21}"#),
                    Some(1),
                    Some("6500"),
                    currency,
                )
                .is_err(),
                expected,
                "currency {currency:?} has unexpected validity"
            );
        }
    }

    #[test]
    fn settlement_currency_prefers_nonblank_breakdown_then_order_currency() {
        assert_eq!(
            settlement_currency_code(Some(" USD "), Some("CNY")).as_deref(),
            Some("USD")
        );
        assert_eq!(
            settlement_currency_code(Some(" "), Some(" CNY ")).as_deref(),
            Some("CNY")
        );
        assert_eq!(settlement_currency_code(None, Some(" ")), None);
    }
}
