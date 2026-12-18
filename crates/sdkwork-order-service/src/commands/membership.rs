use sdkwork_contract_service::CommerceServiceError;
use sdkwork_utils_rust::parse_datetime;

/// Upper bound for a single membership order's seat quantity.
///
/// Team/organization packages price one seat per billing period
/// (`price_unit='seat'`), so a buyer picks the seat count. The bound keeps one
/// order's total inside the minor-unit integer range of the money columns.
pub const MAX_MEMBERSHIP_ORDER_QUANTITY: i64 = 10_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateMembershipOrderCommand {
    pub action: String,
    pub client_request_no: Option<String>,
    pub expire_at: String,
    pub idempotency_key: String,
    pub method: String,
    pub order_id: String,
    pub order_item_id: String,
    pub order_no: String,
    pub organization_id: Option<String>,
    pub owner_user_id: String,
    pub package_id: String,
    pub payment_product: String,
    pub requested_at: String,
    pub source: Option<String>,
    pub tenant_id: String,
    pub out_trade_no: String,
    /// 订阅期额度充值数量（仅 action=recharge 使用）。
    pub grant_quantity: Option<i64>,
    /// Deprecated client-supplied recharge amount. Membership recharge is
    /// server-priced; the command constructor rejects every supplied value.
    pub amount: Option<String>,
    /// 席位数量：团队/组织套餐按席位计价（`price_unit='seat'`），默认 1。
    pub quantity: i64,
    /// Whether the caller supplied `quantity` explicitly.
    ///
    /// `renew` and `upgrade` must not change the licensed seat count. When this
    /// is false the order repository resolves the current team subscription's
    /// `seats_purchased` and prices the renewal for that count; `quantity` is
    /// only the placeholder used by the other actions. This mirrors the
    /// membership fulfillment contract, which distinguishes an omitted seat
    /// quantity from an explicit one.
    pub quantity_explicit: bool,
}

impl CreateMembershipOrderCommand {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tenant_id: &str,
        organization_id: Option<&str>,
        owner_user_id: &str,
        package_id: &str,
        action: &str,
        method: &str,
        payment_product: &str,
        order_id: &str,
        order_item_id: &str,
        order_no: &str,
        out_trade_no: &str,
        requested_at: &str,
        expire_at: &str,
        idempotency_key: &str,
        client_request_no: Option<&str>,
        source: Option<&str>,
        grant_quantity: Option<i64>,
        amount: Option<&str>,
        quantity: i64,
    ) -> Result<Self, CommerceServiceError> {
        crate::validation::require_non_empty("tenant_id", tenant_id)?;
        crate::validation::require_non_empty("owner_user_id", owner_user_id)?;
        crate::validation::require_non_empty("package_id", package_id)?;
        crate::validation::require_non_empty("action", action)?;
        crate::validation::require_non_empty("method", method)?;
        crate::validation::require_non_empty("payment_product", payment_product)?;
        crate::validation::require_non_empty("order_id", order_id)?;
        crate::validation::require_non_empty("order_item_id", order_item_id)?;
        crate::validation::require_non_empty("order_no", order_no)?;
        crate::validation::require_non_empty("out_trade_no", out_trade_no)?;
        crate::validation::require_non_empty("requested_at", requested_at)?;
        crate::validation::require_non_empty("expire_at", expire_at)?;
        crate::validation::require_non_empty("idempotency_key", idempotency_key)?;

        let action = action.trim().to_ascii_lowercase();
        if !matches!(
            action.as_str(),
            "purchase" | "renew" | "upgrade" | "recharge" | "add_seats"
        ) {
            return Err(CommerceServiceError::validation(
                "membership action must be one of: purchase, renew, upgrade, recharge, add_seats",
            ));
        }
        // `quantity` is the seat count for every seat-priced team action. For
        // `add_seats` (席位扩容) it is the number of seats to ADD to the buyer
        // organization's active subscription. The repository resolves an
        // immutable remaining-period quote against the frozen team term; the
        // subscription period is never extended.
        // `renew` and `upgrade` keep the current subscription's seat count; the
        // repository validates or resolves that count before pricing.
        if !(1..=MAX_MEMBERSHIP_ORDER_QUANTITY).contains(&quantity) {
            return Err(CommerceServiceError::validation(
                "membership order quantity must be between 1 and 10000",
            ));
        }
        if amount.is_some() {
            return Err(CommerceServiceError::validation(
                "membership order amount is server-priced and must not be supplied by the client",
            ));
        }
        if action == "recharge" {
            // 充值是额度包而不是按席位售卖的团队套餐，席位数量恒为 1。
            // 最终额度数量由服务端套餐的 ai_quota 权益规则校验。
            if quantity != 1 {
                return Err(CommerceServiceError::validation(
                    "membership quota recharge requires quantity to be 1",
                ));
            }
            if !matches!(grant_quantity, Some(quantity) if quantity > 0) {
                return Err(CommerceServiceError::validation(
                    "membership quota recharge requires a positive grantQuantity",
                ));
            }
        } else if grant_quantity.is_some() {
            return Err(CommerceServiceError::validation(
                "grantQuantity is only valid for membership quota recharge",
            ));
        }
        if action == "add_seats"
            && organization_id
                .map(str::trim)
                .filter(|value| !value.is_empty() && *value != "0")
                .is_none()
        {
            // Seat expansion grows the buyer organization's existing team
            // subscription, so it can never be started from a personal scope.
            return Err(CommerceServiceError::validation(
                "membership seat expansion requires an organization scope",
            ));
        }
        let requested_at_value = parse_datetime(requested_at.trim(), None).ok_or_else(|| {
            CommerceServiceError::validation("requested_at must be an RFC3339 timestamp")
        })?;
        let expire_at_value = parse_datetime(expire_at.trim(), None).ok_or_else(|| {
            CommerceServiceError::validation("expire_at must be an RFC3339 timestamp")
        })?;
        if expire_at_value <= requested_at_value {
            return Err(CommerceServiceError::validation(
                "expire_at must be later than requested_at",
            ));
        }

        Ok(Self {
            action,
            client_request_no: optional_text(client_request_no),
            expire_at: expire_at.trim().to_string(),
            idempotency_key: idempotency_key.trim().to_string(),
            method: method.trim().to_ascii_lowercase(),
            order_id: order_id.trim().to_string(),
            order_item_id: order_item_id.trim().to_string(),
            order_no: order_no.trim().to_string(),
            organization_id: organization_id
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            owner_user_id: owner_user_id.trim().to_string(),
            package_id: package_id.trim().to_string(),
            payment_product: payment_product.trim().to_ascii_lowercase(),
            requested_at: requested_at.trim().to_string(),
            source: optional_text(source),
            tenant_id: tenant_id.trim().to_string(),
            out_trade_no: out_trade_no.trim().to_string(),
            grant_quantity,
            amount: None,
            quantity,
            quantity_explicit: true,
        })
    }

    /// Marks the seat quantity as omitted by the caller.
    ///
    /// The router calls this for an omitted `renew`/`upgrade` quantity so the
    /// repository can adopt the current subscription's `seats_purchased`. `quantity` stays
    /// at its validated placeholder (1) for actions that do not resolve it.
    #[must_use]
    pub fn with_omitted_quantity(mut self) -> Self {
        self.quantity_explicit = false;
        self
    }
}

fn optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::{CreateMembershipOrderCommand, MAX_MEMBERSHIP_ORDER_QUANTITY};

    fn command(
        action: &str,
        requested_at: &str,
        expire_at: &str,
    ) -> Result<CreateMembershipOrderCommand, sdkwork_contract_service::CommerceServiceError> {
        CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "package-1",
            action,
            "wechat_pay",
            "wechat_native",
            "order-1",
            "item-1",
            "MB1",
            "MEMBERSHIP1",
            requested_at,
            expire_at,
            "idem-1",
            None,
            None,
            None,
            None,
            1,
        )
    }

    #[test]
    fn membership_time_window_compares_actual_rfc3339_instants() {
        let value = command(
            " PURCHASE ",
            "2026-07-26T08:00:00+08:00",
            "2026-07-26T00:30:00Z",
        )
        .expect("valid membership command");

        assert_eq!(value.action, "purchase");
    }

    #[test]
    fn membership_time_window_rejects_invalid_or_non_increasing_values() {
        assert!(command("purchase", "not-a-time", "2026-07-26T00:30:00Z").is_err());
        assert!(command("purchase", "2026-07-26T00:00:00Z", "invalid").is_err());
        assert!(command(
            "purchase",
            "2026-07-26T08:00:00+08:00",
            "2026-07-26T00:00:00Z"
        )
        .is_err());
    }

    #[test]
    fn membership_command_rejects_unknown_actions() {
        assert!(command("downgrade", "2026-07-26T00:00:00Z", "2026-07-26T00:30:00Z").is_err());
    }

    #[test]
    fn membership_command_accepts_server_priced_recharge_without_client_amount() {
        let value = CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "201",
            "recharge",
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
            Some(1000),
            None,
            1,
        )
        .expect("valid server-priced recharge command");
        assert_eq!(value.action, "recharge");
        assert_eq!(value.grant_quantity, Some(1000));
        assert_eq!(value.amount, None);
    }

    #[test]
    fn membership_command_rejects_client_recharge_amounts() {
        for amount in ["0.01", "-1.00", "10.00"] {
            let error = CreateMembershipOrderCommand::new(
                "tenant-1",
                Some("0"),
                "user-1",
                "201",
                "recharge",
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
                Some(1000),
                Some(amount),
                1,
            )
            .expect_err("client amount must be rejected");
            assert_eq!(
                error.kind(),
                &sdkwork_contract_service::CommerceServiceErrorKind::Validation
            );
            assert!(error.message().contains("server-priced"));
        }
    }

    #[test]
    fn membership_command_rejects_recharge_without_grant_quantity() {
        assert!(CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "201",
            "recharge",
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
        .is_err());
    }

    #[test]
    fn membership_command_rejects_non_recharge_with_quantity_or_amount() {
        assert!(
            command("purchase", "2026-07-26T00:00:00Z", "2026-07-26T00:30:00Z")
                .unwrap()
                .grant_quantity
                .is_none()
        );
        assert!(CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "package-1",
            "purchase",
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
            Some(100),
            Some("10.00"),
            1,
        )
        .is_err());
    }

    #[test]
    fn membership_command_records_the_seat_quantity() {
        let value = CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "team-package-1",
            "purchase",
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
            3,
        )
        .expect("valid multi-seat membership command");

        assert_eq!(value.quantity, 3);
        assert_eq!(
            command("purchase", "2026-07-26T00:00:00Z", "2026-07-26T00:30:00Z")
                .expect("single-seat command")
                .quantity,
            1
        );
    }

    #[test]
    fn membership_command_distinguishes_an_omitted_renew_or_upgrade_quantity() {
        for action in ["renew", "upgrade"] {
            let explicit = command(action, "2026-07-26T00:00:00Z", "2026-07-26T00:30:00Z")
                .expect("valid seat-locked command");
            assert!(explicit.quantity_explicit);
            assert_eq!(explicit.quantity, 1);

            let omitted = explicit.with_omitted_quantity();
            assert!(!omitted.quantity_explicit);
            // The placeholder is replaced with the current subscription seat
            // count by the repository; the omitted state itself is the contract.
            assert_eq!(omitted.quantity, 1);
        }
    }

    #[test]
    fn membership_command_rejects_out_of_range_seat_quantity() {
        for quantity in [0, -1, MAX_MEMBERSHIP_ORDER_QUANTITY + 1] {
            assert!(
                CreateMembershipOrderCommand::new(
                    "tenant-1",
                    Some("0"),
                    "user-1",
                    "team-package-1",
                    "purchase",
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
                    quantity,
                )
                .is_err(),
                "quantity {quantity} must be rejected"
            );
        }
        assert!(CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "team-package-1",
            "purchase",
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
            MAX_MEMBERSHIP_ORDER_QUANTITY,
        )
        .is_ok());
    }

    #[test]
    fn membership_command_rejects_multi_seat_quota_recharge() {
        assert!(CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("0"),
            "user-1",
            "201",
            "recharge",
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
            Some(1000),
            None,
            3,
        )
        .is_err());
    }

    #[test]
    fn membership_command_accepts_seat_expansion_without_recharge_fields() {
        let value = CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "team-package-1",
            " ADD_SEATS ",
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
            5,
        )
        .expect("valid seat expansion command");

        // The action is normalized and the quantity is the number of seats to
        // ADD; seat expansion never carries the quota-recharge fields.
        assert_eq!(value.action, "add_seats");
        assert_eq!(value.quantity, 5);
        assert_eq!(value.grant_quantity, None);
        assert_eq!(value.amount, None);
    }

    #[test]
    fn membership_command_rejects_seat_expansion_with_recharge_fields() {
        assert!(CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "team-package-1",
            "add_seats",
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
            Some(100),
            None,
            5,
        )
        .is_err());
        assert!(CreateMembershipOrderCommand::new(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "team-package-1",
            "add_seats",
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
            Some("10.00"),
            5,
        )
        .is_err());
    }

    #[test]
    fn membership_command_requires_an_organization_scope_for_seat_expansion() {
        for organization_id in [None, Some("   ")] {
            assert!(
                CreateMembershipOrderCommand::new(
                    "tenant-1",
                    organization_id,
                    "user-1",
                    "team-package-1",
                    "add_seats",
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
                    5,
                )
                .is_err(),
                "add_seats must reject a personal (organization-less) scope"
            );
        }
    }

    #[test]
    fn membership_command_bounds_the_added_seat_quantity() {
        for quantity in [0, -1, MAX_MEMBERSHIP_ORDER_QUANTITY + 1] {
            assert!(
                CreateMembershipOrderCommand::new(
                    "tenant-1",
                    Some("org-1"),
                    "user-1",
                    "team-package-1",
                    "add_seats",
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
                    quantity,
                )
                .is_err(),
                "add_seats quantity {quantity} must be rejected"
            );
        }
        assert_eq!(
            CreateMembershipOrderCommand::new(
                "tenant-1",
                Some("org-1"),
                "user-1",
                "team-package-1",
                "add_seats",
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
                MAX_MEMBERSHIP_ORDER_QUANTITY,
            )
            .expect("maximum seat expansion command")
            .quantity,
            MAX_MEMBERSHIP_ORDER_QUANTITY
        );
    }
}
