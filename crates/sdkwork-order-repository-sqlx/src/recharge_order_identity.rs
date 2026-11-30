use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::{
    CreateAccountRechargeOrderCommand, CreateCouponRechargeOrderCommand,
    CreatePointsRechargeOrderCommand,
};
use sdkwork_utils_rust::sha256_hash;

/// Business-intent identity for a points recharge order.
///
/// Only client-visible business fields are bound. Server-generated identity
/// (`order_id`, `order_no`, `out_trade_no`), payment ids, and per-attempt
/// timestamps (`requested_at`, `expire_at`) are deliberately excluded: a
/// legitimate retry regenerates them, while a reused idempotency key with a
/// different amount, currency, package, or payment selection must never replay
/// the old order.
pub(crate) fn points_recharge_request_fingerprint(
    command: &CreatePointsRechargeOrderCommand,
) -> String {
    let fingerprint = serde_json::json!({
        "amountMinorUnits": command.amount.as_str(),
        "clientRequestNo": command.client_request_no,
        "currencyCode": command.currency_code,
        "organizationId": command.organization_id,
        "ownerUserId": command.owner_user_id,
        "packageId": command.package_id,
        "paymentMethod": command.method,
        "source": command.source,
        "subject": "points_recharge",
        "tenantId": command.tenant_id,
    });
    sha256_hash(fingerprint.to_string().as_bytes())
}

/// Business-intent identity for an account-value recharge order.
///
/// `grant_amount` is server-priced (catalog or exchange rule); binding it means
/// a retry whose server-side grant changed is a different order rather than a
/// silent replay of the previous grant.
pub(crate) fn account_value_recharge_request_fingerprint(
    command: &CreateAccountRechargeOrderCommand,
) -> String {
    let fingerprint = serde_json::json!({
        "amountMinorUnits": command.amount.as_str(),
        "clientRequestNo": command.client_request_no,
        "currencyCode": command.currency_code,
        "grantAmountMinorUnits": command.grant_amount.as_str(),
        "organizationId": command.organization_id,
        "ownerUserId": command.owner_user_id,
        "packageId": command.package_id,
        "planCode": command.plan_code,
        "planPeriod": command.plan_period.map(|period| period.as_str()),
        "subject": command.subject.as_str(),
        "targetAsset": command.target_asset.as_str(),
        "tenantId": command.tenant_id,
    });
    sha256_hash(fingerprint.to_string().as_bytes())
}

/// Business-intent identity for a coupon recharge order.
pub(crate) fn coupon_recharge_request_fingerprint(
    command: &CreateCouponRechargeOrderCommand,
) -> String {
    let fingerprint = serde_json::json!({
        "amountMinorUnits": command.amount.as_str(),
        "couponCode": command.coupon_code,
        "currencyCode": command.currency_code,
        "grantAmountMinorUnits": command.grant_amount.as_str(),
        "organizationId": command.organization_id,
        "ownerUserId": command.owner_user_id,
        "paymentRequired": command.payment_required,
        "subject": command.subject.as_str(),
        "targetAsset": command.target_asset.as_str(),
        "tenantId": command.tenant_id,
    });
    sha256_hash(fingerprint.to_string().as_bytes())
}

/// Rejects an idempotency replay whose request differs from the persisted one.
pub(crate) fn ensure_points_recharge_request_fingerprint_matches(
    persisted: &str,
    expected: &str,
) -> Result<(), CommerceServiceError> {
    if persisted == expected {
        return Ok(());
    }
    Err(CommerceServiceError::conflict(
        "idempotency key was already used with a different request",
    ))
}

/// Legacy rows written before `request_fingerprint` existed carry `NULL`; they
/// must still replay, otherwise upgrading the service would break in-flight
/// retries. Only a persisted, non-NULL fingerprint is compared.
pub(crate) fn ensure_optional_request_fingerprint_matches(
    persisted: Option<&str>,
    expected: &str,
) -> Result<(), CommerceServiceError> {
    match persisted {
        Some(persisted) => ensure_points_recharge_request_fingerprint_matches(persisted, expected),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use sdkwork_contract_service::CommerceMoney;
    use sdkwork_order_service::{
        AccountValueAssetCode, AccountValueOrderSubject, CreateAccountRechargeOrderCommand,
        CreateCouponRechargeOrderCommand, CreatePointsRechargeOrderCommand,
    };

    use super::{
        account_value_recharge_request_fingerprint, coupon_recharge_request_fingerprint,
        ensure_optional_request_fingerprint_matches,
        ensure_points_recharge_request_fingerprint_matches, points_recharge_request_fingerprint,
    };

    fn points_command() -> CreatePointsRechargeOrderCommand {
        CreatePointsRechargeOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            CommerceMoney::new("5000").expect("amount"),
            "CNY",
            "wechat_pay",
            "order-1",
            "item-1",
            "intent-1",
            "attempt-1",
            "PO-1",
            "TRADE-1",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-1",
            Some("package-1"),
            Some("client-1"),
            Some("checkout"),
        )
        .expect("points recharge command")
    }

    fn account_value_command() -> CreateAccountRechargeOrderCommand {
        CreateAccountRechargeOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            AccountValueOrderSubject::TokenBankRecharge,
            AccountValueAssetCode::TokenBank,
            CommerceMoney::new("5000").expect("amount"),
            "CNY",
            "order-1",
            "item-1",
            "AV-1",
            "TRADE-1",
            "2026-07-26T00:00:00Z",
            "2026-07-26T00:30:00Z",
            "idem-1",
            Some("package-1"),
            None,
            Some("client-1"),
        )
        .expect("account value command")
    }

    fn coupon_command() -> CreateCouponRechargeOrderCommand {
        CreateCouponRechargeOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            AccountValueAssetCode::TokenBank,
            CommerceMoney::new("5000").expect("amount"),
            "CNY",
            "order-1",
            "item-1",
            "CP-1",
            "TRADE-1",
            "COUPON-1",
            "idem-1",
            false,
        )
        .expect("coupon command")
    }

    #[test]
    fn identical_requests_match() {
        let original = points_command();
        let persisted = points_recharge_request_fingerprint(&original);
        ensure_points_recharge_request_fingerprint_matches(
            &persisted,
            &points_recharge_request_fingerprint(&original),
        )
        .expect("identical replay");
    }

    #[test]
    fn amount_package_and_method_changes_conflict() {
        let original = points_command();
        let persisted = points_recharge_request_fingerprint(&original);

        let mut changed_amount = original.clone();
        changed_amount.amount = CommerceMoney::new("5001").expect("amount");
        assert!(ensure_points_recharge_request_fingerprint_matches(
            &persisted,
            &points_recharge_request_fingerprint(&changed_amount)
        )
        .is_err());

        let mut changed_package = original.clone();
        changed_package.package_id = Some("package-2".to_owned());
        assert!(ensure_points_recharge_request_fingerprint_matches(
            &persisted,
            &points_recharge_request_fingerprint(&changed_package)
        )
        .is_err());

        let mut changed_method = original.clone();
        changed_method.method = "alipay".to_owned();
        assert!(ensure_points_recharge_request_fingerprint_matches(
            &persisted,
            &points_recharge_request_fingerprint(&changed_method)
        )
        .is_err());
    }

    #[test]
    fn server_generated_identity_and_attempt_timestamps_do_not_change_the_fingerprint() {
        let original = points_command();
        let mut retry = original.clone();
        retry.order_id = "order-2".to_owned();
        retry.order_no = "PO-2".to_owned();
        retry.out_trade_no = "TRADE-2".to_owned();
        retry.payment_intent_id = "intent-2".to_owned();
        retry.payment_attempt_id = "attempt-2".to_owned();
        retry.requested_at = "2026-07-26T00:01:00Z".to_owned();
        retry.expire_at = "2026-07-26T00:31:00Z".to_owned();

        assert_eq!(
            points_recharge_request_fingerprint(&original),
            points_recharge_request_fingerprint(&retry)
        );
    }

    #[test]
    fn legacy_null_fingerprint_is_accepted_but_a_persisted_mismatch_is_rejected() {
        let expected = points_recharge_request_fingerprint(&points_command());
        ensure_optional_request_fingerprint_matches(None, &expected)
            .expect("legacy NULL rows must still replay");
        assert!(
            ensure_optional_request_fingerprint_matches(Some("stale-fingerprint"), &expected)
                .is_err()
        );
    }

    #[test]
    fn account_value_amount_and_grant_changes_conflict() {
        let original = account_value_command();
        let persisted = account_value_recharge_request_fingerprint(&original);
        ensure_optional_request_fingerprint_matches(
            Some(&persisted),
            &account_value_recharge_request_fingerprint(&original),
        )
        .expect("identical replay");

        let mut changed_amount = original.clone();
        changed_amount.amount = CommerceMoney::new("5001").expect("amount");
        assert!(ensure_optional_request_fingerprint_matches(
            Some(&persisted),
            &account_value_recharge_request_fingerprint(&changed_amount)
        )
        .is_err());

        let mut changed_grant = original;
        changed_grant.grant_amount = CommerceMoney::new("500000001").expect("grant");
        assert!(ensure_optional_request_fingerprint_matches(
            Some(&persisted),
            &account_value_recharge_request_fingerprint(&changed_grant)
        )
        .is_err());
    }

    #[test]
    fn coupon_recharge_fingerprint_binds_the_coupon_and_payment_requirement() {
        let original = coupon_command();
        let persisted = coupon_recharge_request_fingerprint(&original);
        ensure_optional_request_fingerprint_matches(
            Some(&persisted),
            &coupon_recharge_request_fingerprint(&original),
        )
        .expect("identical replay");

        let mut changed_coupon = original.clone();
        changed_coupon.coupon_code = "COUPON-2".to_owned();
        assert!(ensure_optional_request_fingerprint_matches(
            Some(&persisted),
            &coupon_recharge_request_fingerprint(&changed_coupon)
        )
        .is_err());

        let mut changed_payment = original;
        changed_payment.payment_required = true;
        assert!(ensure_optional_request_fingerprint_matches(
            Some(&persisted),
            &coupon_recharge_request_fingerprint(&changed_payment)
        )
        .is_err());
    }
}
