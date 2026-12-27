//! Source-level guard for the order organization-scope SQL standard.
//!
//! Production SQL binds a concrete non-null organization scope and compares
//! `organization_id = CAST($n AS TEXT)`. A reintroduced nullable sentinel
//! predicate such as `((organization_id = CAST($n AS TEXT)) OR
//! (organization_id = '0' AND $n IS NULL))` would silently widen one
//! organization's request into the tenant-global partition
//! (`PAYMENT_SCOPE_SPEC.md` §1/§5, `DATABASE_SPEC.md` §16).

fn assert_no_nullable_organization_sentinel(name: &str, source: &str) {
    for forbidden in [
        "organization_id = '0' AND $",
        "organization_id IS NOT DISTINCT FROM",
        "IS NULL OR organization_id",
        "organization_id = COALESCE(",
    ] {
        assert!(
            !source.contains(forbidden),
            "{name} must not contain nullable organization sentinel text `{forbidden}`"
        );
    }
}

#[test]
fn migrated_order_repository_sql_has_no_nullable_organization_sentinel() {
    for (name, source) in [
        (
            "postgres_recharge.rs",
            include_str!("../src/postgres_recharge.rs"),
        ),
        (
            "postgres_account_value.rs",
            include_str!("../src/postgres_account_value.rs"),
        ),
        (
            "postgres_after_sales.rs",
            include_str!("../src/postgres_after_sales.rs"),
        ),
        (
            "postgres_shipment.rs",
            include_str!("../src/postgres_shipment.rs"),
        ),
        (
            "order_payment_settlement.rs",
            include_str!("../src/order_payment_settlement.rs"),
        ),
        (
            "postgres_order.rs",
            include_str!("../src/postgres_order.rs"),
        ),
        (
            "postgres_membership_order.rs",
            include_str!("../src/postgres_membership_order.rs"),
        ),
        (
            "postgres_management.rs",
            include_str!("../src/postgres_management.rs"),
        ),
        (
            "postgres_fulfillment.rs",
            include_str!("../src/postgres_fulfillment.rs"),
        ),
        (
            "membership_seat_shrink.rs",
            include_str!("../src/membership_seat_shrink.rs"),
        ),
        (
            "postgres_expiration.rs",
            include_str!("../src/postgres_expiration.rs"),
        ),
        (
            "postgres_dispatch.rs",
            include_str!("../src/postgres_dispatch.rs"),
        ),
        (
            "postgres_demand_claim.rs",
            include_str!("../src/postgres_demand_claim.rs"),
        ),
        (
            "postgres_checkout.rs",
            include_str!("../src/postgres_checkout.rs"),
        ),
        (
            "postgres_carrier.rs",
            include_str!("../src/postgres_carrier.rs"),
        ),
        (
            "postgres_app_template_order.rs",
            include_str!("../src/postgres_app_template_order.rs"),
        ),
        (
            "postgres_refund_request_settlement.rs",
            include_str!("../src/postgres_refund_request_settlement.rs"),
        ),
        (
            "sdkwork-order-integration-physical-commerce/virtual_fulfillment.rs",
            include_str!(
                "../../sdkwork-order-integration-physical-commerce/src/virtual_fulfillment.rs"
            ),
        ),
        (
            "sdkwork-order-integration-physical-commerce/inventory.rs",
            include_str!("../../sdkwork-order-integration-physical-commerce/src/inventory.rs"),
        ),
        (
            "sdkwork-order-integration-physical-commerce/fulfillment.rs",
            include_str!("../../sdkwork-order-integration-physical-commerce/src/fulfillment.rs"),
        ),
        (
            "sdkwork-order-integration-deployments/lib.rs",
            include_str!("../../sdkwork-order-integration-deployments/src/lib.rs"),
        ),
    ] {
        assert_no_nullable_organization_sentinel(name, source);
    }
}
