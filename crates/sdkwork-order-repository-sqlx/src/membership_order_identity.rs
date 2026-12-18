use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::CreateMembershipOrderCommand;
use sdkwork_utils_rust::sha256_hash;

pub(crate) fn membership_order_request_fingerprint(
    command: &CreateMembershipOrderCommand,
) -> String {
    // `clientRequestNo` is deliberately excluded: it is a per-attempt
    // transport identifier, not part of the business payload. Concurrent
    // attempts at the same purchase intent carry different request numbers
    // and must still deduplicate onto the one pending order; binding it
    // here would turn every such race into a spurious conflict. The
    // business fields below (action/package/method/product/quantity/
    // source/grant) are what both idempotency replay and intent reuse bind.
    let mut fingerprint = serde_json::json!({
        "action": command.action,
        "packageId": command.package_id,
        "paymentMethod": command.method,
        "paymentProduct": command.payment_product,
        // Seat-priced actions (purchase/renew/upgrade/add_seats) are billed per
        // seat, so the count is part of the request identity. Without it the
        // same Idempotency-Key replayed with a different seat count would be
        // accepted as a replay and silently return the old order.
        "quantity": command.quantity,
        "source": command.source,
    });
    if command.action == "recharge" {
        fingerprint["grantQuantity"] = serde_json::json!(command.grant_quantity);
    }
    sha256_hash(fingerprint.to_string().as_bytes())
}

/// Business purchase-intent identity for a membership order.
///
/// The price dimension is the order total (unit price × seat quantity), so two
/// requests for the same package with different seat counts never reuse each
/// other's pending order. For a single-seat order the total equals the unit
/// price, which keeps the historical identity stable.
///
/// `action` is part of both the transport fingerprint and this intent key, so an
/// `add_seats` (席位扩容) order can never collide with the `renew` order that
/// would extend the subscription period: they are distinct business intents for
/// the same package. Two `add_seats` orders that add a different seat count also
/// differ, because the intent key carries the total.
pub(crate) fn membership_purchase_intent_key(
    command: &CreateMembershipOrderCommand,
    sku_id: &str,
    price_amount: &str,
    currency_code: &str,
    duration_days: i64,
) -> String {
    let mut intent = serde_json::json!({
        "action": command.action,
        "currencyCode": currency_code,
        "durationDays": duration_days,
        "organizationId": command.organization_id,
        "ownerUserId": command.owner_user_id,
        "packageId": command.package_id,
        "priceAmount": price_amount,
        "skuId": sku_id,
        "subject": "membership",
        "tenantId": command.tenant_id,
    });
    if command.action == "recharge" {
        intent["grantQuantity"] = serde_json::json!(command.grant_quantity);
        intent["quantity"] = serde_json::json!(command.quantity);
    }
    sha256_hash(intent.to_string().as_bytes())
}

/// Adds the immutable quoted term identity for a seat expansion. Without this,
/// a pending quote from an earlier period (or an earlier seat version) could be
/// reused when its total happened to match, only to fail after the buyer paid.
/// A quote id is deliberately excluded because it embeds the per-attempt order
/// id; the subscription/period/term tuple is the stable commercial identity.
pub(crate) fn membership_purchase_intent_key_for_quote(
    command: &CreateMembershipOrderCommand,
    sku_id: &str,
    price_amount: &str,
    currency_code: &str,
    duration_days: i64,
    quote: Option<&sdkwork_order_service::MembershipSeatExpansionQuote>,
) -> String {
    let base =
        membership_purchase_intent_key(command, sku_id, price_amount, currency_code, duration_days);
    let Some(quote) = quote else {
        return base;
    };
    let identity = format!(
        "{}|{}|{}|{}|{}",
        quote.subscription_id,
        quote.period_id,
        quote.term_version,
        quote.subscription_version,
        quote.formula_version
    );
    sha256_hash(format!("{base}|{identity}").as_bytes())
}

pub(crate) fn ensure_membership_request_fingerprint_matches(
    persisted: &str,
    expected: &str,
) -> Result<(), CommerceServiceError> {
    if persisted == expected {
        return Ok(());
    }
    Err(CommerceServiceError::conflict(
        "membership order idempotency key was already used with a different request",
    ))
}

/// Intent-reuse mismatch: a different attempt (different idempotency key)
/// asked to reuse the pending order, but its payment selection differs
/// from the order that is already waiting to be paid.
pub(crate) fn ensure_membership_intent_fingerprint_matches(
    persisted: &str,
    expected: &str,
) -> Result<(), CommerceServiceError> {
    if persisted == expected {
        return Ok(());
    }
    Err(CommerceServiceError::conflict(
        "a pending membership order for the same purchase intent exists with a different payment selection",
    ))
}

#[cfg(test)]
mod tests {
    use sdkwork_order_service::CreateMembershipOrderCommand;

    use super::{
        ensure_membership_request_fingerprint_matches, membership_order_request_fingerprint,
        membership_purchase_intent_key,
    };

    fn command(method: &str, product: &str) -> CreateMembershipOrderCommand {
        CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "201",
            "purchase",
            method,
            product,
            "order-1",
            "item-1",
            "MB1",
            "MEMBERSHIP1",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-1",
            None,
            None,
            None,
            None,
            1,
        )
        .expect("membership command")
    }

    fn recharge_command() -> CreateMembershipOrderCommand {
        CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "201",
            "recharge",
            "wechat_pay",
            "wechat_native",
            "order-recharge",
            "item-recharge",
            "MB-RECHARGE",
            "MEMBERSHIP-RECHARGE",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-recharge",
            None,
            None,
            Some(500),
            None,
            1,
        )
        .expect("recharge command")
    }

    #[test]
    fn client_request_number_is_a_per_attempt_identifier_not_business_identity() {
        let mut first = command("wechat_pay", "wechat_native");
        first.client_request_no = Some("req-1".to_owned());
        let mut second = command("wechat_pay", "wechat_native");
        second.client_request_no = Some("req-2".to_owned());
        // Concurrent attempts at one purchase intent carry different
        // request numbers and must deduplicate, not conflict.
        assert_eq!(
            membership_order_request_fingerprint(&first),
            membership_order_request_fingerprint(&second)
        );
    }

    #[test]
    fn payment_selection_changes_transport_fingerprint_not_purchase_intent() {
        let wechat = command("wechat_pay", "wechat_native");
        let alipay = command("alipay", "alipay_native");

        assert_ne!(
            membership_order_request_fingerprint(&wechat),
            membership_order_request_fingerprint(&alipay)
        );
        assert_eq!(
            membership_purchase_intent_key(&wechat, "sku-1", "6800", "CNY", 30),
            membership_purchase_intent_key(&alipay, "sku-1", "6800", "CNY", 30)
        );
    }

    fn command_for_action(action: &str) -> CreateMembershipOrderCommand {
        // Seat expansion must target an organization scope; the other
        // actions exercise the personal scope here.
        let organization_id = if action == "add_seats" { "org-1" } else { "0" };
        CreateMembershipOrderCommand::new(
            "tenant-1",
            Some(organization_id),
            "user-1",
            "201",
            action,
            "wechat_pay",
            "wechat_native",
            "order-1",
            "item-1",
            "MB1",
            "MEMBERSHIP1",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-1",
            None,
            None,
            None,
            None,
            1,
        )
        .expect("membership command")
    }

    #[test]
    fn seat_quantity_changes_the_transport_fingerprint_for_every_seat_action() {
        for action in ["purchase", "renew", "upgrade", "add_seats"] {
            let single_seat = command_for_action(action);
            let mut five_seats = single_seat.clone();
            five_seats.quantity = 5;
            assert_ne!(
                membership_order_request_fingerprint(&single_seat),
                membership_order_request_fingerprint(&five_seats),
                "{action} must bind the seat quantity into the idempotency fingerprint"
            );
        }
    }

    #[test]
    fn identical_seat_replay_still_matches_but_a_different_quantity_conflicts() {
        let original = command_for_action("purchase");
        let persisted = membership_order_request_fingerprint(&original);
        ensure_membership_request_fingerprint_matches(
            &persisted,
            &membership_order_request_fingerprint(&original),
        )
        .expect("identical replay must match");

        let mut expanded = original.clone();
        expanded.quantity = 5;
        assert!(ensure_membership_request_fingerprint_matches(
            &persisted,
            &membership_order_request_fingerprint(&expanded)
        )
        .is_err());
    }

    #[test]
    fn recharge_idempotency_replay_requires_the_same_server_grant_rule() {
        let original = recharge_command();
        let persisted = membership_order_request_fingerprint(&original);
        ensure_membership_request_fingerprint_matches(&persisted, &persisted)
            .expect("identical replay");

        let mut changed = original.clone();
        changed.grant_quantity = Some(501);
        assert!(ensure_membership_request_fingerprint_matches(
            &persisted,
            &membership_order_request_fingerprint(&changed)
        )
        .is_err());
        assert_ne!(
            membership_purchase_intent_key(&original, "sku-recharge", "9900", "CNY", 0),
            membership_purchase_intent_key(&changed, "sku-recharge", "9900", "CNY", 0)
        );
    }
}
