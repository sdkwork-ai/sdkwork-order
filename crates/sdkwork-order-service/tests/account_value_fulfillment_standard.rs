use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sdkwork_contract_service::{CommerceLedgerBusinessType, CommerceMoney, CommerceServiceError};
use sdkwork_order_service::{
    account_value_transaction_no, default_fulfill_account_value_order_command,
    fulfill_account_value_order, recover_account_value_credit_intent,
    redeem_coupon_and_fulfill_account_value_order, redeem_coupon_and_fulfill_order,
    settle_owner_order_after_payment_success, AccountPointsCreditFuture, AccountPointsCreditPort,
    AccountValueAssetCode, AccountValueCreditCompensationClaim, AccountValueCreditIntent,
    AccountValueFulfillmentContext, AccountValueFulfillmentFuture, AccountValueFulfillmentStore,
    AccountValueFuture, AccountValueLedgerCommand, AccountValueLedgerOutcome,
    AccountValueLedgerPort, AccountValueOrderSubject, ConfirmOwnerOrderPaymentOutcome,
    CouponFulfillmentError, CouponRedemptionBenefit, CouponRedemptionOutcome, CouponRedemptionPort,
    CouponRedemptionRequest, CouponSubscriptionFulfillmentOutcome,
    CouponSubscriptionFulfillmentRequest, FulfillAccountValueOrderCommand,
    FulfillAccountValueOrderOutcome, FulfillPaidPhysicalOrderRequest,
    FulfillPointsRechargeOrderCommand, FulfillPointsRechargeOrderOutcome,
    MarkPointsRechargePaymentSucceededCommand, MembershipPurchaseFulfillmentFuture,
    MembershipPurchaseFulfillmentOutcome, MembershipPurchaseFulfillmentPort,
    MembershipPurchaseFulfillmentRequest, MembershipPurchaseSettlementSnapshot,
    MembershipQuotaRechargeFulfillmentOutcome, MembershipQuotaRechargeFulfillmentRequest,
    NoopAppTemplatePurchaseFulfillmentPort, NoopCouponRedemptionPort, NoopPromotionDiscountPort,
    OrderPaymentSettlementAttempt, OwnerOrderPaymentConfirmationFuture,
    OwnerOrderPaymentConfirmationPort, OwnerOrderPaymentStateOutcome, OwnerOrderPaymentStatePort,
    OwnerOrderSettlementPorts, PhysicalGoodsFulfillmentOutcome, PhysicalGoodsFulfillmentPort,
    PhysicalGoodsFuture, PointsRechargeCreditOutcome, PointsRechargeCreditRequest,
    PointsRechargeFulfillmentContext, PointsRechargeFulfillmentFuture,
    PointsRechargeFulfillmentStore, UnavailablePhysicalGoodsFulfillmentPort,
    UnavailableVirtualGoodsFulfillmentPort,
};

#[tokio::test]
async fn fulfill_token_bank_recharge_credits_account_value_ledger_then_commits_order() {
    let store = Arc::new(MockAccountValueFulfillmentStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());

    store.seed_context(AccountValueFulfillmentContext {
        city_code: None,
        order_id: "order-token-1".to_owned(),
        order_no: "ORD-TOKEN-1".to_owned(),
        subject: AccountValueOrderSubject::TokenBankRecharge,
        target_asset: AccountValueAssetCode::TokenBank,
        order_status: "pending_payment".to_owned(),
        fulfillment_status: "unfulfilled".to_owned(),
        payment_status: "success".to_owned(),
        payment_attempt_status: "succeeded".to_owned(),
        grant_amount: CommerceMoney::new("30000").expect("grant"),
        asset_unit_code: "TOKEN_BANK".to_owned(),
        coupon_code: None,
        coupon_benefit: None,
        credit_intent: None,
    });

    let command = default_fulfill_account_value_order_command(
        AccountValueOrderSubject::TokenBankRecharge,
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-token-1",
        "req-token-fulfill-1",
    )
    .expect("command");

    let outcome = fulfill_account_value_order(store.as_ref(), ledger.as_ref(), command)
        .await
        .expect("fulfillment");

    assert!(outcome.accepted);
    assert!(!outcome.replayed);
    assert_eq!(outcome.target_asset, AccountValueAssetCode::TokenBank);
    assert_eq!(outcome.amount.as_str(), "30000");
    assert_eq!(store.reserve_calls(), 1);
    assert_eq!(store.commit_calls(), 1);

    let calls = ledger.commands();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].asset, AccountValueAssetCode::TokenBank);
    assert_eq!(calls[0].amount.as_str(), "30000");
    assert_eq!(calls[0].currency_code, "TOKEN_BANK");
    assert_eq!(
        calls[0].business_type,
        CommerceLedgerBusinessType::TOKEN_BANK_PURCHASE_CREDIT
    );
    assert_eq!(calls[0].resource_id, "order-token-1");
    assert!(calls[0]
        .fencing_key
        .as_deref()
        .is_some_and(|value| !value.is_empty()));
    assert!(calls[0].compensation_of_idempotency_key.is_none());
    assert_eq!(
        account_value_transaction_no(&calls[0]),
        "token_bank_purchase_credit:order-token-1:req-token-fulfill-1"
    );
    let mut second_attempt = calls[0].clone();
    second_attempt.request_no = "req-token-fulfill-2".to_owned();
    assert_ne!(
        account_value_transaction_no(&calls[0]),
        account_value_transaction_no(&second_attempt)
    );
    assert_eq!(
        calls[0].idempotency_key,
        "token-bank-recharge:fulfill:order-token-1"
    );
}

#[tokio::test]
async fn fulfill_account_value_order_replays_without_duplicate_ledger_credit() {
    let store = Arc::new(MockAccountValueFulfillmentStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());

    store.seed_context(AccountValueFulfillmentContext {
        city_code: None,
        order_id: "order-token-replayed".to_owned(),
        order_no: "ORD-TOKEN-REPLAYED".to_owned(),
        subject: AccountValueOrderSubject::TokenBankPlanPurchase,
        target_asset: AccountValueAssetCode::TokenBank,
        order_status: "fulfilled".to_owned(),
        fulfillment_status: "fulfilled".to_owned(),
        payment_status: "success".to_owned(),
        payment_attempt_status: "succeeded".to_owned(),
        grant_amount: CommerceMoney::new("50000").expect("grant"),
        asset_unit_code: "TOKEN_BANK".to_owned(),
        coupon_code: None,
        coupon_benefit: None,
        credit_intent: None,
    });

    let command = default_fulfill_account_value_order_command(
        AccountValueOrderSubject::TokenBankPlanPurchase,
        "tenant-1",
        None,
        "user-1",
        "order-token-replayed",
        "req-token-fulfill-2",
    )
    .expect("command");

    let outcome = fulfill_account_value_order(store.as_ref(), ledger.as_ref(), command)
        .await
        .expect("fulfillment replay");

    assert!(outcome.replayed);
    assert_eq!(ledger.commands().len(), 0);
    assert_eq!(store.reserve_calls(), 0);
    assert_eq!(store.commit_calls(), 0);
}

#[tokio::test]
async fn settlement_payment_success_dispatches_token_bank_recharge_to_account_value_ledger() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::default());
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let membership_port = Arc::new(UnsupportedMembershipPurchaseFulfillmentPort);
    let coupon_port = Arc::new(NoopCouponRedemptionPort);

    account_value_store.seed_context(AccountValueFulfillmentContext {
        city_code: None,
        order_id: "order-token-settle".to_owned(),
        order_no: "ORD-TOKEN-SETTLE".to_owned(),
        subject: AccountValueOrderSubject::TokenBankRecharge,
        target_asset: AccountValueAssetCode::TokenBank,
        order_status: "pending_payment".to_owned(),
        fulfillment_status: "unfulfilled".to_owned(),
        payment_status: "success".to_owned(),
        payment_attempt_status: "succeeded".to_owned(),
        grant_amount: CommerceMoney::new("120000").expect("grant"),
        asset_unit_code: "TOKEN_BANK".to_owned(),
        coupon_code: None,
        coupon_benefit: None,
        credit_intent: None,
    });

    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-token-settle".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: &UnavailablePhysicalGoodsFulfillmentPort,
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("token_bank_recharge"),
        None,
        "req-token-settle-1",
    )
    .await
    .expect("token bank settlement");

    assert!(outcome.payment_confirmed);
    assert!(outcome.fulfillment_accepted);
    assert!(!outcome.fulfillment_replayed);
    assert_eq!(outcome.points_credited, 0);
    assert_eq!(outcome.fulfillment_status, "fulfilled");
    assert_eq!(payment_store.confirm_calls(), 1);
    assert_eq!(order_state_store.mark_calls(), 1);
    assert_eq!(account_value_store.reserve_calls(), 1);
    assert_eq!(account_value_store.commit_calls(), 1);

    let commands = account_value_ledger.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].asset, AccountValueAssetCode::TokenBank);
    assert_eq!(commands[0].amount.as_str(), "120000");
    assert_eq!(commands[0].currency_code, "TOKEN_BANK");
}

#[tokio::test]
async fn late_payment_records_payment_but_suppresses_account_value_fulfillment() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::terminal("cancelled"));
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let membership_port = Arc::new(UnsupportedMembershipPurchaseFulfillmentPort);
    let coupon_port = Arc::new(NoopCouponRedemptionPort);
    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-late-payment".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: &UnavailablePhysicalGoodsFulfillmentPort,
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("token_bank_recharge"),
        None,
        "req-late-payment-1",
    )
    .await
    .expect("late payment settlement");

    assert!(outcome.payment_confirmed);
    assert!(!outcome.fulfillment_accepted);
    assert!(!outcome.fulfillment_replayed);
    assert_eq!(outcome.fulfillment_status, "late_payment_requires_recovery");
    assert_eq!(payment_store.confirm_calls(), 1);
    assert_eq!(order_state_store.mark_calls(), 1);
    assert_eq!(account_value_store.reserve_calls(), 0);
    assert_eq!(account_value_store.commit_calls(), 0);
    assert!(account_value_ledger.commands().is_empty());
}

#[tokio::test]
async fn ordinary_product_settlement_fails_closed_without_inventory_fulfillment() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::default());
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let membership_port = Arc::new(UnsupportedMembershipPurchaseFulfillmentPort);
    let coupon_port = Arc::new(NoopCouponRedemptionPort);
    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-product-settle".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: &UnavailablePhysicalGoodsFulfillmentPort,
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("physical_shipment"),
        None,
        "req-product-settle-1",
    )
    .await;

    assert!(outcome.is_err());
    assert_eq!(payment_store.confirm_calls(), 1);
    assert_eq!(order_state_store.mark_calls(), 1);
    assert!(account_value_ledger.commands().is_empty());
}

#[tokio::test]
async fn physical_product_settlement_consumes_inventory_and_opens_shipment_once() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::default());
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let membership_port = Arc::new(UnsupportedMembershipPurchaseFulfillmentPort);
    let coupon_port = Arc::new(NoopCouponRedemptionPort);
    let physical_port = Arc::new(CapturingPhysicalGoodsFulfillmentPort::default());
    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("buyer-org".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-physical-1".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: physical_port.as_ref(),
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("physical_shipment"),
        None,
        "request-physical-1",
    )
    .await
    .expect("physical fulfillment");

    assert!(outcome.fulfillment_accepted);
    assert_eq!(outcome.fulfillment_status, "awaiting_shipment");
    let requests = physical_port.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].order_id, "order-physical-1");
    assert_eq!(
        requests[0].idempotency_key,
        "physical-goods:fulfill:order-physical-1"
    );
}

#[tokio::test]
async fn membership_settlement_forwards_the_paid_order_snapshot_exactly_once() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::default());
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let membership_port = Arc::new(CapturingMembershipPurchaseFulfillmentPort::default());
    let coupon_port = Arc::new(NoopCouponRedemptionPort);
    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("0".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-membership-settle".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };
    let snapshot = MembershipPurchaseSettlementSnapshot {
        action: "upgrade".to_owned(),
        order_no: "MB-UPGRADE-1".to_owned(),
        package_id: 202,
        grant_quantity: None,
        quantity: 3,
        paid_amount: 6500,
        currency_code: "CNY".to_owned(),
        team_term: None,
        seat_expansion_quote: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: &UnavailablePhysicalGoodsFulfillmentPort,
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("membership"),
        Some(&snapshot),
        "request-membership-settle",
    )
    .await
    .expect("membership settlement");

    assert!(outcome.fulfillment_accepted);
    assert_eq!(outcome.fulfillment_status, "active");
    let requests = membership_port.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].action, "upgrade");
    assert_eq!(requests[0].order_no, "MB-UPGRADE-1");
    assert_eq!(requests[0].package_id, 202);
    assert_eq!(requests[0].quantity, 3);
    assert_eq!(requests[0].paid_amount, 6500);
    assert_eq!(requests[0].currency_code, "CNY");
    assert_eq!(requests[0].paid_at, "2026-07-08T00:00:00Z");
    assert_eq!(
        requests[0].idempotency_key,
        "membership-purchase:fulfill:order-membership-settle"
    );
}

#[tokio::test]
async fn membership_seat_expansion_settles_with_the_added_seat_quantity() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::default());
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let membership_port = Arc::new(CapturingMembershipPurchaseFulfillmentPort::default());
    let coupon_port = Arc::new(NoopCouponRedemptionPort);
    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-9".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-seat-expansion".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };
    // `add_seats` carries the number of seats to ADD, not a new seat total, and
    // never the quota-recharge payload.
    let snapshot = MembershipPurchaseSettlementSnapshot {
        action: "add_seats".to_owned(),
        order_no: "MB-SEATS-1".to_owned(),
        package_id: 303,
        grant_quantity: None,
        quantity: 5,
        paid_amount: 12000,
        currency_code: "USD".to_owned(),
        team_term: None,
        seat_expansion_quote: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: &UnavailablePhysicalGoodsFulfillmentPort,
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("membership"),
        Some(&snapshot),
        "request-seat-expansion",
    )
    .await
    .expect("seat expansion settlement");

    assert!(outcome.fulfillment_accepted);
    let requests = membership_port.requests();
    assert_eq!(requests.len(), 1);
    // The action reaches the membership port verbatim: fulfillment branches on
    // `add_seats` instead of reusing `renew`.
    assert_eq!(requests[0].action, "add_seats");
    assert_eq!(requests[0].quantity, 5);
    assert_eq!(requests[0].package_id, 303);
    assert_eq!(requests[0].paid_amount, 12000);
    assert_eq!(requests[0].currency_code, "USD");
    assert_eq!(
        requests[0].idempotency_key,
        "membership-purchase:fulfill:order-seat-expansion"
    );
}

#[tokio::test]
async fn membership_recharge_settlement_forwards_authoritative_paid_amount() {
    let payment_store = Arc::new(MockOwnerOrderPaymentStore::default());
    let order_state_store = Arc::new(MockOwnerOrderPaymentStateStore::default());
    let account_value_store = Arc::new(MockAccountValueFulfillmentStore::default());
    let points_store = Arc::new(UnsupportedPointsRechargeStore);
    let points_port = Arc::new(UnsupportedAccountPointsCreditPort);
    let account_value_ledger = Arc::new(MockAccountValueLedgerPort::default());
    let membership_port = Arc::new(CapturingMembershipPurchaseFulfillmentPort::default());
    let coupon_port = Arc::new(NoopCouponRedemptionPort);
    let attempt = OrderPaymentSettlementAttempt {
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("0".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: "order-membership-recharge".to_owned(),
        payment_attempt_id: None,
        out_trade_no: None,
    };
    let snapshot = MembershipPurchaseSettlementSnapshot {
        action: "recharge".to_owned(),
        order_no: "MB-RECHARGE-1".to_owned(),
        package_id: 0,
        grant_quantity: Some(1000),
        quantity: 1,
        paid_amount: 2990,
        currency_code: "CNY".to_owned(),
        team_term: None,
        seat_expansion_quote: None,
    };

    let outcome = settle_owner_order_after_payment_success(
        OwnerOrderSettlementPorts {
            payment_store: payment_store.as_ref(),
            order_state_store: order_state_store.as_ref(),
            recharge_store: points_store.as_ref(),
            account_value_store: account_value_store.as_ref(),
            credit_port: points_port.as_ref(),
            account_value_ledger_port: account_value_ledger.as_ref(),
            coupon_redemption_port: coupon_port.as_ref(),
            membership_port: membership_port.as_ref(),
            app_template_port: &NoopAppTemplatePurchaseFulfillmentPort,
            physical_goods_port: &UnavailablePhysicalGoodsFulfillmentPort,
            virtual_goods_port: &UnavailableVirtualGoodsFulfillmentPort,
            promotion_discount_port: &NoopPromotionDiscountPort,
        },
        &attempt,
        Some("membership"),
        Some(&snapshot),
        "request-membership-recharge",
    )
    .await
    .expect("membership recharge settlement");

    assert!(outcome.fulfillment_accepted);
    let requests = membership_port.recharge_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].quantity, 1000);
    assert_eq!(requests[0].paid_amount, 2990);
    assert_eq!(requests[0].currency_code, "CNY");
    assert!(membership_port.requests().is_empty());
}

#[tokio::test]
async fn coupon_recharge_consumes_coupon_before_crediting_token_bank() {
    let store = MockAccountValueFulfillmentStore::default();
    store.seed_context(coupon_context("50"));
    let coupon = MockCouponRedemptionPort::new("50");
    let ledger = MockAccountValueLedgerPort::default();
    let command = default_fulfill_account_value_order_command(
        AccountValueOrderSubject::CouponRecharge,
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-coupon-1",
        "request-coupon-1",
    )
    .expect("coupon fulfillment command");

    let outcome = redeem_coupon_and_fulfill_account_value_order(&store, &coupon, &ledger, command)
        .await
        .expect("coupon recharge fulfillment");

    assert!(outcome.accepted);
    assert_eq!(1, coupon.requests().len());
    assert_eq!("WELCOME", coupon.requests()[0].coupon_code);
    assert_eq!("order-coupon-1", coupon.requests()[0].request_no);
    assert_eq!(1, ledger.commands().len());
    assert_eq!("50", ledger.commands()[0].amount.as_str());
}

#[tokio::test]
async fn coupon_recharge_fails_closed_when_promotion_benefit_changes() {
    let store = MockAccountValueFulfillmentStore::default();
    store.seed_context(coupon_context("50"));
    let coupon = MockCouponRedemptionPort::new("49");
    let ledger = MockAccountValueLedgerPort::default();
    let command = default_fulfill_account_value_order_command(
        AccountValueOrderSubject::CouponRecharge,
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-coupon-1",
        "request-coupon-1",
    )
    .expect("coupon fulfillment command");

    let error = redeem_coupon_and_fulfill_account_value_order(&store, &coupon, &ledger, command)
        .await
        .expect_err("benefit mismatch must fail");

    assert_eq!("conflict", error.code());
    assert!(ledger.commands().is_empty());
}

fn coupon_command() -> FulfillAccountValueOrderCommand {
    default_fulfill_account_value_order_command(
        AccountValueOrderSubject::CouponRecharge,
        "tenant-1",
        Some("org-1"),
        "user-1",
        "order-coupon-1",
        "request-coupon-1",
    )
    .expect("coupon fulfillment command")
}

fn stale_recovery() -> sdkwork_order_service::AccountValueCreditRecovery {
    sdkwork_order_service::AccountValueCreditRecovery {
        stale_before: "2026-11-30T00:00:00Z".to_owned(),
        fencing_key: "recovery-1".to_owned(),
    }
}

#[tokio::test]
async fn coupon_redemption_replay_returns_the_same_order_without_a_second_redemption() {
    let store = MockAccountValueFulfillmentStore::default();
    store.seed_context(coupon_context("50"));
    let coupon = MockCouponRedemptionPort::new("50");
    let ledger = MockAccountValueLedgerPort::default();
    let membership = UnsupportedMembershipPurchaseFulfillmentPort;

    let first =
        redeem_coupon_and_fulfill_order(&store, &coupon, &ledger, &membership, coupon_command())
            .await
            .expect("initial coupon redemption");
    assert!(!first.replayed);
    let replay =
        redeem_coupon_and_fulfill_order(&store, &coupon, &ledger, &membership, coupon_command())
            .await
            .expect("coupon redemption replay");

    assert!(replay.replayed);
    assert_eq!(first.order_id, replay.order_id);
    assert_eq!(1, coupon.consumed_redemptions());
    assert_eq!(1, ledger.commands().len());
    assert_eq!(1, ledger.attempts());
}

#[tokio::test]
async fn coupon_redemption_failure_preserves_credit_intent_until_stale_recovery() {
    let store = MockAccountValueFulfillmentStore::default();
    store.seed_context(coupon_context("50"));
    let coupon = MockCouponRedemptionPort::new("50");
    let ledger = MockAccountValueLedgerPort::default();
    ledger.fail_next("SDKWORK_ACCESS_TOKEN is required for account value ledger commands");
    let membership = UnsupportedMembershipPurchaseFulfillmentPort;

    let error =
        redeem_coupon_and_fulfill_order(&store, &coupon, &ledger, &membership, coupon_command())
            .await
            .expect_err("benefit delivery must fail");
    assert!(error.coupon_consumed());
    assert!(matches!(error, CouponFulfillmentError::BenefitDelivery(_)));
    assert_eq!(1, coupon.consumed_redemptions());

    let marked = store
        .mark_coupon_redemption_fulfillment_failed(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "order-coupon-1",
            error.service_error().message(),
        )
        .await
        .expect("failure evidence");
    assert!(!marked);
    assert!(store.failure_evidence("order-coupon-1").is_none());
    assert_eq!(store.fulfillment_status("order-coupon-1"), "credit_started");
    assert!(ledger.commands().is_empty());

    let replay =
        redeem_coupon_and_fulfill_order(&store, &coupon, &ledger, &membership, coupon_command())
            .await
            .expect_err("ordinary retry must not compensate an active credit");
    assert_eq!(replay.service_error().code(), "conflict");
    assert_eq!(1, ledger.attempts());

    store.updated_at.lock().expect("updated at lock").insert(
        "order-coupon-1".to_owned(),
        "1971-01-01T00:00:00Z".to_owned(),
    );
    let recovered =
        recover_account_value_credit_intent(&store, &ledger, coupon_command(), stale_recovery())
            .await
            .expect("stale recovery redelivers the benefit");
    assert_eq!(recovered.fulfillment_status, "fulfilled");
    assert_eq!(1, coupon.consumed_redemptions());
    let commands = ledger.commands();
    assert_eq!(commands.len(), 2);
    assert_eq!(
        commands[0].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Debit
    );
    assert!(commands[0]
        .fencing_key
        .as_deref()
        .is_some_and(|value| !value.is_empty() && value != "recovery-1"));
    assert_eq!(
        commands[0].compensation_of_idempotency_key.as_deref(),
        Some("coupon-recharge:fulfill:order-coupon-1")
    );
    assert_eq!(
        commands[0].superseded_by_fencing_key.as_deref(),
        Some("recovery-1")
    );
    assert_eq!(
        commands[0].request_no,
        "request-coupon-1:compensate:recover:recovery-1"
    );
    assert_eq!(
        commands[0].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-1:compensate:recover:recovery-1"
    );
    assert_eq!(
        commands[1].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Credit
    );
    assert_eq!(
        commands[1].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-1:credit:2"
    );
}

#[tokio::test]
async fn concurrent_coupon_redemption_replay_cannot_double_consume() {
    let store = MockAccountValueFulfillmentStore::default();
    store.seed_context(coupon_context("50"));
    let coupon = MockCouponRedemptionPort::new("50");
    let ledger = MockAccountValueLedgerPort::default();
    let membership = UnsupportedMembershipPurchaseFulfillmentPort;

    let (first, second) = tokio::join!(
        redeem_coupon_and_fulfill_order(&store, &coupon, &ledger, &membership, coupon_command()),
        redeem_coupon_and_fulfill_order(&store, &coupon, &ledger, &membership, coupon_command()),
    );
    let outcomes = [first, second];
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    for outcome in outcomes {
        if let Err(error) = outcome {
            assert_eq!(error.service_error().code(), "conflict");
        }
    }
    assert_eq!(
        store
            .contexts
            .lock()
            .expect("contexts lock")
            .get("order-coupon-1")
            .expect("coupon context")
            .order_id,
        "order-coupon-1"
    );
    assert_eq!(1, coupon.consumed_redemptions());
    assert_eq!(1, ledger.commands().len());
}

#[tokio::test]
async fn stale_credit_recovery_compensates_once_then_redelivers_idempotently() {
    let store = MockAccountValueFulfillmentStore::default();
    let mut context = coupon_context("50");
    context.fulfillment_status = "credit_started".to_owned();
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-coupon-1".to_owned(),
        idempotency_key: "coupon-recharge:fulfill:order-coupon-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    store.seed_context(context);
    let ledger = MockAccountValueLedgerPort::default();
    ledger
        .apply_account_value_ledger_command(
            AccountValueLedgerCommand::credit(
                "tenant-1",
                Some("org-1"),
                "user-1",
                AccountValueAssetCode::TokenBank,
                CommerceMoney::new("50").expect("credit"),
                "TOKEN_BANK",
                CommerceLedgerBusinessType::TOKEN_BANK_GRANT,
                "order-coupon-1",
                "request-coupon-1",
                "coupon-recharge:fulfill:order-coupon-1",
            )
            .expect("original credit"),
        )
        .await
        .expect("original credit applied");

    let recovered =
        recover_account_value_credit_intent(&store, &ledger, coupon_command(), stale_recovery())
            .await
            .expect("stale credit recovery");
    assert!(!recovered.replayed);
    assert_eq!(recovered.fulfillment_status, "fulfilled");

    let commands = ledger.commands();
    assert_eq!(commands.len(), 3);
    assert_eq!(
        commands[0].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Credit
    );
    assert_eq!(
        commands[1].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Debit
    );
    assert_eq!(
        commands[2].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Credit
    );
    assert_eq!(commands[1].fencing_key.as_deref(), Some("worker-1"));
    assert_eq!(
        commands[1].compensation_of_idempotency_key.as_deref(),
        Some("coupon-recharge:fulfill:order-coupon-1")
    );
    assert_eq!(
        commands[1].superseded_by_fencing_key.as_deref(),
        Some("recovery-1")
    );
    assert_eq!(
        commands[1].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-1:compensate:recover:recovery-1"
    );
    assert_eq!(commands[2].fencing_key.as_deref(), Some("recovery-1"));
    assert_eq!(
        commands[2].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-1:credit:2"
    );

    let replay =
        recover_account_value_credit_intent(&store, &ledger, coupon_command(), stale_recovery())
            .await
            .expect("completed recovery replay");
    assert!(replay.replayed);
    assert_eq!(ledger.commands().len(), 3);
}

#[tokio::test]
async fn ordinary_post_credit_commit_failure_compensates_without_superseding_fence() {
    let store = MockAccountValueFulfillmentStore::default();
    let ledger = MockAccountValueLedgerPort::default();
    let mut context = coupon_context("50");
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-coupon-1".to_owned(),
        idempotency_key: "coupon-recharge:fulfill:order-coupon-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    store.seed_context(context);
    store.fail_next_commit();

    let error = fulfill_account_value_order(&store, &ledger, coupon_command())
        .await
        .expect_err("local commit failure");
    assert_eq!(error.code(), "storage");
    let commands = ledger.commands();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[1].fencing_key.as_deref(), Some("worker-1"));
    assert_eq!(
        commands[1].compensation_of_idempotency_key.as_deref(),
        Some("coupon-recharge:fulfill:order-coupon-1")
    );
    assert_eq!(commands[1].superseded_by_fencing_key, None);
    assert_eq!(commands[1].request_no, "request-coupon-1:compensate");
    assert_eq!(
        commands[1].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-1:compensate"
    );
}

#[tokio::test]
async fn fresh_credit_intent_is_not_recoverable() {
    let store = MockAccountValueFulfillmentStore::default();
    let ledger = MockAccountValueLedgerPort::default();
    let mut context = coupon_context("50");
    context.fulfillment_status = "credit_started".to_owned();
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-coupon-1".to_owned(),
        idempotency_key: "coupon-recharge:fulfill:order-coupon-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    store.seed_context(context);
    store.updated_at.lock().expect("updated at lock").insert(
        "order-coupon-1".to_owned(),
        "9999-12-31T23:59:59Z".to_owned(),
    );

    let error =
        recover_account_value_credit_intent(&store, &ledger, coupon_command(), stale_recovery())
            .await
            .expect_err("fresh credit must retain its original owner");
    assert_eq!(error.code(), "conflict");
    assert_eq!(ledger.commands().len(), 0);
    assert_eq!(store.fulfillment_status("order-coupon-1"), "credit_started");
}

#[tokio::test]
async fn concurrent_stale_recovery_has_one_fenced_owner() {
    let store = Arc::new(MockAccountValueFulfillmentStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let mut context = coupon_context("50");
    context.fulfillment_status = "credit_started".to_owned();
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-coupon-1".to_owned(),
        idempotency_key: "coupon-recharge:fulfill:order-coupon-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    store.seed_context(context);
    store.updated_at.lock().expect("updated at lock").insert(
        "order-coupon-1".to_owned(),
        "1971-01-01T00:00:00Z".to_owned(),
    );
    ledger
        .apply_account_value_ledger_command(
            AccountValueLedgerCommand::credit(
                "tenant-1",
                Some("org-1"),
                "user-1",
                AccountValueAssetCode::TokenBank,
                CommerceMoney::new("50").expect("grant"),
                "TOKEN_BANK",
                CommerceLedgerBusinessType::TOKEN_BANK_GRANT,
                "order-coupon-1",
                "request-coupon-1",
                "coupon-recharge:fulfill:order-coupon-1",
            )
            .expect("credit command"),
        )
        .await
        .expect("original credit");

    let first_store = store.clone();
    let first_ledger = ledger.clone();
    let second_store = store.clone();
    let second_ledger = ledger.clone();
    let (first, second) = tokio::join!(
        recover_account_value_credit_intent(
            first_store.as_ref(),
            first_ledger.as_ref(),
            coupon_command(),
            sdkwork_order_service::AccountValueCreditRecovery {
                stale_before: "2026-11-30T00:00:00Z".to_owned(),
                fencing_key: "recovery-a".to_owned(),
            },
        ),
        recover_account_value_credit_intent(
            second_store.as_ref(),
            second_ledger.as_ref(),
            coupon_command(),
            sdkwork_order_service::AccountValueCreditRecovery {
                stale_before: "2026-11-30T00:00:00Z".to_owned(),
                fencing_key: "recovery-b".to_owned(),
            },
        ),
    );

    assert_ne!(first.is_ok(), second.is_ok());
    assert_eq!(ledger.commands().len(), 3);
    assert_eq!(store.fulfillment_status("order-coupon-1"), "fulfilled");
    let commands = ledger.commands();
    assert_eq!(
        commands[1].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Debit
    );
    assert_eq!(
        commands[2].operation,
        sdkwork_order_service::AccountValueLedgerOperation::Credit
    );
    assert_eq!(
        commands[2].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-1:credit:2"
    );
}

#[tokio::test]
async fn coupon_failure_marker_preserves_active_credit_and_compensation_stages() {
    let store = MockAccountValueFulfillmentStore::default();
    for status in ["processing", "credit_started", "compensating"] {
        let mut context = coupon_context("50");
        context.fulfillment_status = status.to_owned();
        store.seed_context(context);
        let marked = store
            .mark_coupon_redemption_fulfillment_failed(
                "tenant-1",
                Some("org-1"),
                "user-1",
                "order-coupon-1",
                "dependency failed",
            )
            .await
            .expect("failure marker");
        assert!(!marked, "{status} must retain its durable stage");
        assert_eq!(store.fulfillment_status("order-coupon-1"), status);
    }
}

#[tokio::test]
async fn failed_credit_attempt_retains_intent_until_explicit_stale_recovery() {
    let store = MockAccountValueFulfillmentStore::default();
    store.seed_context(coupon_context("50"));
    let ledger = MockAccountValueLedgerPort::default();
    ledger.fail_next("ledger transport failed");

    let error = fulfill_account_value_order(&store, &ledger, coupon_command())
        .await
        .expect_err("credit must fail");
    assert_eq!(error.code(), "provider-unavailable");
    assert_eq!(
        store
            .contexts
            .lock()
            .expect("contexts lock")
            .get("order-coupon-1")
            .expect("coupon context")
            .fulfillment_status,
        "credit_started"
    );

    let active = fulfill_account_value_order(&store, &ledger, coupon_command())
        .await
        .expect_err("active credit must not be compensated by a normal retry");
    assert_eq!(active.code(), "conflict");
    assert_eq!(ledger.commands().len(), 0);
}

fn coupon_context(grant_amount: &str) -> AccountValueFulfillmentContext {
    AccountValueFulfillmentContext {
        city_code: None,
        order_id: "order-coupon-1".to_owned(),
        order_no: "CP1001".to_owned(),
        subject: AccountValueOrderSubject::CouponRecharge,
        target_asset: AccountValueAssetCode::TokenBank,
        order_status: "paid".to_owned(),
        fulfillment_status: "unfulfilled".to_owned(),
        payment_status: "succeeded".to_owned(),
        payment_attempt_status: "succeeded".to_owned(),
        grant_amount: CommerceMoney::new(grant_amount).expect("coupon grant"),
        asset_unit_code: "TOKEN_BANK".to_owned(),
        coupon_code: Some("WELCOME".to_owned()),
        coupon_benefit: Some(CouponRedemptionBenefit::TokenBankCredit {
            grant_amount: CommerceMoney::new(grant_amount).expect("coupon benefit grant"),
        }),
        credit_intent: None,
    }
}

struct MockCouponRedemptionPort {
    grant_amount: CommerceMoney,
    benefit: Option<CouponRedemptionBenefit>,
    requests: Mutex<Vec<CouponRedemptionRequest>>,
    consumed_request_nos: Mutex<Vec<String>>,
}

impl MockCouponRedemptionPort {
    fn new(grant_amount: &str) -> Self {
        Self {
            grant_amount: CommerceMoney::new(grant_amount).expect("coupon grant"),
            benefit: None,
            requests: Mutex::new(Vec::new()),
            consumed_request_nos: Mutex::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<CouponRedemptionRequest> {
        self.requests.lock().expect("coupon requests lock").clone()
    }

    fn consumed_redemptions(&self) -> usize {
        self.consumed_request_nos
            .lock()
            .expect("consumed locks")
            .len()
    }
}

impl CouponRedemptionPort for MockCouponRedemptionPort {
    fn preview_coupon<'a>(
        &'a self,
        request: CouponRedemptionRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionOutcome> {
        self.redeem_coupon(request)
    }

    fn redeem_coupon<'a>(
        &'a self,
        request: CouponRedemptionRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionOutcome> {
        self.requests
            .lock()
            .expect("coupon requests lock")
            .push(request.clone());
        let mut consumed = self.consumed_request_nos.lock().expect("consumed locks");
        let replayed = consumed.iter().any(|value| value == &request.request_no);
        if !replayed {
            consumed.push(request.request_no);
        }
        let grant_amount = self.grant_amount.clone();
        let benefit = self
            .benefit
            .clone()
            .unwrap_or(CouponRedemptionBenefit::TokenBankCredit { grant_amount });
        Box::pin(async move {
            // Yield so a concurrent replay reaches redemption before this
            // attempt finishes fulfilment.
            tokio::task::yield_now().await;
            Ok(CouponRedemptionOutcome {
                accepted: true,
                replayed,
                benefit,
            })
        })
    }
}

struct SuccessfulSubscriptionMembershipPort {
    requests: Mutex<Vec<CouponSubscriptionFulfillmentRequest>>,
}

impl MembershipPurchaseFulfillmentPort for SuccessfulSubscriptionMembershipPort {
    fn fulfill_membership_purchase<'a>(
        &'a self,
        _request: MembershipPurchaseFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseFulfillmentOutcome> {
        Box::pin(async { Err(CommerceServiceError::unsupported_capability("not used")) })
    }

    fn fulfill_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionFulfillmentOutcome> {
        self.requests
            .lock()
            .expect("membership requests")
            .push(request);
        Box::pin(async {
            Ok(CouponSubscriptionFulfillmentOutcome {
                accepted: true,
                replayed: false,
                subscription_id: "sub-1".to_owned(),
                starts_at: "2026-01-01T00:00:00Z".to_owned(),
                expires_at: "2026-02-01T00:00:00Z".to_owned(),
                fulfillment_status: "fulfilled".to_owned(),
            })
        })
    }

    fn fulfill_membership_quota_recharge<'a>(
        &'a self,
        _request: MembershipQuotaRechargeFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipQuotaRechargeFulfillmentOutcome> {
        Box::pin(async { Err(CommerceServiceError::unsupported_capability("not used")) })
    }
}

#[tokio::test]
async fn coupon_subscription_local_commit_failure_preserves_remote_grant_stage() {
    let store = Arc::new(MockAccountValueFulfillmentStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let benefit = CouponRedemptionBenefit::Subscription {
        product_id: "product-1".to_owned(),
        sku_id: "sku-1".to_owned(),
        package_id: 1,
        period: sdkwork_order_service::CouponSubscriptionPeriod::Month,
        duration_days: 30,
        daily_quota: 10,
        total_quota: 300,
    };
    let mut context = coupon_context("300");
    context.target_asset = AccountValueAssetCode::Subscription;
    context.asset_unit_code = "SUBSCRIPTION_QUOTA".to_owned();
    context.coupon_benefit = Some(benefit.clone());
    store.seed_context(context);
    let mut coupon = MockCouponRedemptionPort::new("300");
    coupon.benefit = Some(benefit);
    let membership = SuccessfulSubscriptionMembershipPort {
        requests: Mutex::new(Vec::new()),
    };
    store.fail_next_commit();

    let error = redeem_coupon_and_fulfill_order(
        store.as_ref(),
        &coupon,
        ledger.as_ref(),
        &membership,
        coupon_command(),
    )
    .await
    .expect_err("local commit failure");
    assert!(matches!(error, CouponFulfillmentError::BenefitDelivery(_)));
    assert_eq!(
        store.fulfillment_status("order-coupon-1"),
        "processing_membership_granted"
    );
    assert_eq!(membership.requests.lock().expect("requests").len(), 1);
    assert_eq!(store.release_calls(), 0);
    // Retry reuses the deterministic membership idempotency key, then commits.
    redeem_coupon_and_fulfill_order(
        store.as_ref(),
        &coupon,
        ledger.as_ref(),
        &membership,
        coupon_command(),
    )
    .await
    .expect("idempotent membership replay and local commit");
    let requests = membership.requests.lock().expect("requests");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].idempotency_key, requests[1].idempotency_key);
}

#[derive(Default)]
struct MockAccountValueFulfillmentStore {
    contexts: Mutex<HashMap<String, AccountValueFulfillmentContext>>,
    failure_evidence: Mutex<HashMap<String, String>>,
    updated_at: Mutex<HashMap<String, String>>,
    reserve_calls: Mutex<u32>,
    commit_calls: Mutex<u32>,
    release_calls: Mutex<u32>,
    fail_next_commit: Mutex<bool>,
}

impl MockAccountValueFulfillmentStore {
    fn seed_context(&self, context: AccountValueFulfillmentContext) {
        self.contexts
            .lock()
            .expect("contexts lock")
            .insert(context.order_id.clone(), context);
    }

    fn reserve_calls(&self) -> u32 {
        *self.reserve_calls.lock().expect("reserve lock")
    }

    fn commit_calls(&self) -> u32 {
        *self.commit_calls.lock().expect("commit lock")
    }

    fn release_calls(&self) -> u32 {
        *self.release_calls.lock().expect("release lock")
    }

    fn failure_evidence(&self, order_id: &str) -> Option<String> {
        self.failure_evidence
            .lock()
            .expect("failure evidence lock")
            .get(order_id)
            .cloned()
    }

    fn fail_next_commit(&self) {
        *self.fail_next_commit.lock().expect("commit failure lock") = true;
    }

    fn fulfillment_status(&self, order_id: &str) -> String {
        self.contexts
            .lock()
            .expect("contexts lock")
            .get(order_id)
            .expect("context")
            .fulfillment_status
            .clone()
    }
}

#[derive(Default)]
struct MockOwnerOrderPaymentStore {
    confirm_calls: Mutex<u32>,
}

#[derive(Default)]
struct MockOwnerOrderPaymentStateStore {
    mark_calls: Mutex<u32>,
    order_status: Option<String>,
}

impl MockOwnerOrderPaymentStateStore {
    fn terminal(order_status: &str) -> Self {
        Self {
            mark_calls: Mutex::new(0),
            order_status: Some(order_status.to_owned()),
        }
    }

    fn mark_calls(&self) -> u32 {
        *self.mark_calls.lock().expect("mark lock")
    }
}

impl OwnerOrderPaymentStatePort for MockOwnerOrderPaymentStateStore {
    fn mark_owner_order_payment_succeeded<'a>(
        &'a self,
        _attempt: &'a OrderPaymentSettlementAttempt,
        _paid_at: &'a str,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, OwnerOrderPaymentStateOutcome> {
        *self.mark_calls.lock().expect("mark lock") += 1;
        let order_status = self
            .order_status
            .clone()
            .unwrap_or_else(|| "paid".to_owned());
        let terminal_order_preserved = self.order_status.is_some();
        Box::pin(async move {
            Ok(OwnerOrderPaymentStateOutcome {
                order_status,
                terminal_order_preserved,
            })
        })
    }
}

impl MockOwnerOrderPaymentStore {
    fn confirm_calls(&self) -> u32 {
        *self.confirm_calls.lock().expect("confirm lock")
    }
}

impl OwnerOrderPaymentConfirmationPort for MockOwnerOrderPaymentStore {
    fn confirm_owner_order_payment<'a>(
        &'a self,
        attempt: &'a OrderPaymentSettlementAttempt,
    ) -> OwnerOrderPaymentConfirmationFuture<'a, ConfirmOwnerOrderPaymentOutcome> {
        *self.confirm_calls.lock().expect("confirm lock") += 1;
        Box::pin(async move {
            Ok(ConfirmOwnerOrderPaymentOutcome {
                tenant_id: attempt.tenant_id.clone(),
                organization_id: attempt.organization_id.clone(),
                owner_user_id: attempt.owner_user_id.clone(),
                order_id: attempt.order_id.clone(),
                paid_at: "2026-07-08T00:00:00Z".to_owned(),
                replayed: false,
            })
        })
    }
}

struct UnsupportedPointsRechargeStore;

impl PointsRechargeFulfillmentStore for UnsupportedPointsRechargeStore {
    fn load_points_recharge_fulfillment_context<'a>(
        &'a self,
        _command: &'a FulfillPointsRechargeOrderCommand,
    ) -> PointsRechargeFulfillmentFuture<'a, Option<PointsRechargeFulfillmentContext>> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points recharge store should not be called for token_bank_recharge",
            ))
        })
    }

    fn reserve_points_recharge_fulfillment<'a>(
        &'a self,
        _command: &'a FulfillPointsRechargeOrderCommand,
        _context: &'a PointsRechargeFulfillmentContext,
    ) -> PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points recharge reservation should not be called for token_bank_recharge",
            ))
        })
    }

    fn release_points_recharge_fulfillment_reservation<'a>(
        &'a self,
        _command: &'a FulfillPointsRechargeOrderCommand,
        _context: &'a PointsRechargeFulfillmentContext,
    ) -> PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points recharge release should not be called for token_bank_recharge",
            ))
        })
    }

    fn commit_points_recharge_fulfillment<'a>(
        &'a self,
        _command: FulfillPointsRechargeOrderCommand,
        _context: &'a PointsRechargeFulfillmentContext,
    ) -> PointsRechargeFulfillmentFuture<'a, FulfillPointsRechargeOrderOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points recharge commit should not be called for token_bank_recharge",
            ))
        })
    }

    fn rollback_points_recharge_fulfillment<'a>(
        &'a self,
        _command: &'a FulfillPointsRechargeOrderCommand,
        _context: &'a PointsRechargeFulfillmentContext,
    ) -> PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points recharge rollback should not be called for token_bank_recharge",
            ))
        })
    }

    fn mark_points_recharge_payment_succeeded<'a>(
        &'a self,
        _command: MarkPointsRechargePaymentSucceededCommand,
    ) -> PointsRechargeFulfillmentFuture<'a, ()> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points recharge payment success should not be called for token_bank_recharge",
            ))
        })
    }
}

struct UnsupportedAccountPointsCreditPort;

impl AccountPointsCreditPort for UnsupportedAccountPointsCreditPort {
    fn credit_points_recharge<'a>(
        &'a self,
        _request: PointsRechargeCreditRequest,
    ) -> AccountPointsCreditFuture<'a, PointsRechargeCreditOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points credit port should not be called for token_bank_recharge",
            ))
        })
    }

    fn reverse_points_recharge_credit<'a>(
        &'a self,
        _request: PointsRechargeCreditRequest,
    ) -> AccountPointsCreditFuture<'a, PointsRechargeCreditOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "points reverse port should not be called for token_bank_recharge",
            ))
        })
    }
}

struct UnsupportedMembershipPurchaseFulfillmentPort;

#[derive(Default)]
struct CapturingPhysicalGoodsFulfillmentPort {
    requests: Mutex<Vec<FulfillPaidPhysicalOrderRequest>>,
}

impl CapturingPhysicalGoodsFulfillmentPort {
    fn requests(&self) -> Vec<FulfillPaidPhysicalOrderRequest> {
        self.requests
            .lock()
            .expect("physical requests lock")
            .clone()
    }
}

impl PhysicalGoodsFulfillmentPort for CapturingPhysicalGoodsFulfillmentPort {
    fn fulfill_paid_physical_order<'a>(
        &'a self,
        request: FulfillPaidPhysicalOrderRequest,
    ) -> PhysicalGoodsFuture<'a, PhysicalGoodsFulfillmentOutcome> {
        self.requests
            .lock()
            .expect("physical requests lock")
            .push(request);
        Box::pin(async {
            Ok(PhysicalGoodsFulfillmentOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "awaiting_shipment".to_owned(),
            })
        })
    }
}

#[derive(Default)]
struct CapturingMembershipPurchaseFulfillmentPort {
    requests: Mutex<Vec<MembershipPurchaseFulfillmentRequest>>,
    recharge_requests: Mutex<Vec<MembershipQuotaRechargeFulfillmentRequest>>,
}

impl CapturingMembershipPurchaseFulfillmentPort {
    fn requests(&self) -> Vec<MembershipPurchaseFulfillmentRequest> {
        self.requests.lock().expect("requests lock").clone()
    }

    fn recharge_requests(&self) -> Vec<MembershipQuotaRechargeFulfillmentRequest> {
        self.recharge_requests
            .lock()
            .expect("recharge requests lock")
            .clone()
    }
}

impl MembershipPurchaseFulfillmentPort for CapturingMembershipPurchaseFulfillmentPort {
    fn fulfill_membership_purchase<'a>(
        &'a self,
        request: MembershipPurchaseFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseFulfillmentOutcome> {
        self.requests.lock().expect("requests lock").push(request);
        Box::pin(async {
            Ok(MembershipPurchaseFulfillmentOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "active".to_owned(),
            })
        })
    }

    fn fulfill_coupon_subscription<'a>(
        &'a self,
        _request: CouponSubscriptionFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionFulfillmentOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "coupon subscription should not be called for membership purchase",
            ))
        })
    }

    fn fulfill_membership_quota_recharge<'a>(
        &'a self,
        request: MembershipQuotaRechargeFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipQuotaRechargeFulfillmentOutcome> {
        self.recharge_requests
            .lock()
            .expect("recharge requests lock")
            .push(request);
        Box::pin(async {
            Ok(MembershipQuotaRechargeFulfillmentOutcome {
                accepted: true,
                replayed: false,
                subscription_id: "subscription-1".to_owned(),
                balance_after: 2000,
                fulfillment_status: "fulfilled".to_owned(),
            })
        })
    }
}

impl MembershipPurchaseFulfillmentPort for UnsupportedMembershipPurchaseFulfillmentPort {
    fn fulfill_membership_purchase<'a>(
        &'a self,
        _request: MembershipPurchaseFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseFulfillmentOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "membership port should not be called for token_bank_recharge",
            ))
        })
    }

    fn fulfill_coupon_subscription<'a>(
        &'a self,
        _request: CouponSubscriptionFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionFulfillmentOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "membership coupon port should not be called for token_bank_recharge",
            ))
        })
    }

    fn fulfill_membership_quota_recharge<'a>(
        &'a self,
        _request: MembershipQuotaRechargeFulfillmentRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipQuotaRechargeFulfillmentOutcome> {
        Box::pin(async {
            Err(CommerceServiceError::unsupported_capability(
                "membership quota recharge port should not be called for token_bank_recharge",
            ))
        })
    }
}

impl AccountValueFulfillmentStore for MockAccountValueFulfillmentStore {
    fn load_account_value_fulfillment_context<'a>(
        &'a self,
        command: &'a FulfillAccountValueOrderCommand,
    ) -> AccountValueFulfillmentFuture<'a, Option<AccountValueFulfillmentContext>> {
        let context = self
            .contexts
            .lock()
            .expect("contexts lock")
            .get(&command.order_id)
            .cloned();
        Box::pin(async move { Ok(context) })
    }

    fn reserve_account_value_fulfillment<'a>(
        &'a self,
        _command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()> {
        *self.reserve_calls.lock().expect("reserve lock") += 1;
        let mut contexts = self.contexts.lock().expect("contexts lock");
        match contexts.get_mut(&context.order_id) {
            Some(current) if !current.already_fulfilled() && !current.fulfillment_in_progress() => {
                current.fulfillment_status = "processing".to_owned();
                Box::pin(async { Ok(()) })
            }
            Some(current) if current.already_fulfilled() || current.fulfillment_in_progress() => {
                Box::pin(async { Ok(()) })
            }
            Some(_) => Box::pin(async {
                Err(CommerceServiceError::conflict(
                    "account value fulfillment reservation could not be claimed",
                ))
            }),
            None => Box::pin(async {
                Err(CommerceServiceError::not_found(
                    "account value order was not found",
                ))
            }),
        }
    }

    fn mark_coupon_redemption_fulfillment_failed<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        _owner_user_id: &'a str,
        order_id: &'a str,
        reason: &'a str,
    ) -> AccountValueFulfillmentFuture<'a, bool> {
        let mut contexts = self.contexts.lock().expect("contexts lock");
        let Some(context) = contexts.get_mut(order_id) else {
            return Box::pin(async { Ok(false) });
        };
        if context.already_fulfilled()
            || !matches!(
                context.fulfillment_status.as_str(),
                "unfulfilled" | "failed" | "processing_membership_granted"
            )
        {
            return Box::pin(async { Ok(false) });
        }
        context.fulfillment_status = "failed".to_owned();
        self.failure_evidence
            .lock()
            .expect("failure evidence lock")
            .insert(order_id.to_owned(), reason.to_owned());
        Box::pin(async { Ok(true) })
    }

    fn mark_coupon_subscription_remote_fulfilled<'a>(
        &'a self,
        _command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()> {
        let mut contexts = self.contexts.lock().expect("contexts lock");
        if let Some(current) = contexts.get_mut(&context.order_id) {
            current.fulfillment_status = "processing_membership_granted".to_owned();
        }
        Box::pin(async { Ok(()) })
    }

    fn mark_account_value_credit_started<'a>(
        &'a self,
        _command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()> {
        let mut contexts = self.contexts.lock().expect("contexts lock");
        let result = match contexts.get_mut(&context.order_id) {
            Some(current)
                if current.fulfillment_status == "processing"
                    && (current
                        .credit_intent
                        .as_ref()
                        .map(|intent| intent.attempt)
                        .unwrap_or(0)
                        .checked_add(1)
                        == context.credit_intent.as_ref().map(|intent| intent.attempt)
                        || (current.credit_intent.is_some()
                            && current.credit_intent == context.credit_intent)) =>
            {
                current.fulfillment_status = "credit_started".to_owned();
                current.credit_intent = context.credit_intent.clone();
                self.updated_at
                    .lock()
                    .expect("updated at lock")
                    .insert(context.order_id.clone(), "9999-12-31T23:59:59Z".to_owned());
                Ok(())
            }
            Some(current)
                if matches!(
                    current.fulfillment_status.as_str(),
                    "credit_started" | "processing_membership_granted"
                ) && current.credit_intent == context.credit_intent =>
            {
                Ok(())
            }
            _ => Err(CommerceServiceError::conflict(
                "account value credit intent could not be persisted",
            )),
        };
        Box::pin(async move { result })
    }

    fn claim_account_value_credit_compensation<'a>(
        &'a self,
        _command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
        recovery: Option<&'a sdkwork_order_service::AccountValueCreditRecovery>,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueCreditCompensationClaim> {
        let mut contexts = self.contexts.lock().expect("contexts lock");
        let mut updated_at = self.updated_at.lock().expect("updated at lock");
        let claim = match contexts.get_mut(&context.order_id) {
            Some(current)
                if matches!(
                    current.fulfillment_status.as_str(),
                    "credit_started" | "compensating"
                ) && recovery.is_none()
                    && current
                        .credit_intent
                        .as_ref()
                        .map(|intent| intent.fencing_key.as_str())
                        == context
                            .credit_intent
                            .as_ref()
                            .map(|intent| intent.fencing_key.as_str()) =>
            {
                current.fulfillment_status = "compensating".to_owned();
                AccountValueCreditCompensationClaim::Claimed
            }
            Some(current)
                if matches!(
                    current.fulfillment_status.as_str(),
                    "credit_started" | "compensating"
                ) && recovery.is_some_and(|recovery| {
                    updated_at
                        .get(&context.order_id)
                        .is_none_or(|updated| updated < &recovery.stale_before)
                }) =>
            {
                current.fulfillment_status = "compensating".to_owned();
                if let Some(intent) = current.credit_intent.as_mut() {
                    intent.fencing_key = recovery.expect("matched recovery").fencing_key.clone();
                } else {
                    current.credit_intent = context.credit_intent.clone();
                }
                updated_at.insert(context.order_id.clone(), "9999-12-31T23:59:59Z".to_owned());
                AccountValueCreditCompensationClaim::Claimed
            }
            Some(current) if current.already_fulfilled() => {
                AccountValueCreditCompensationClaim::AlreadyFulfilled
            }
            _ => AccountValueCreditCompensationClaim::InProgress,
        };
        Box::pin(async move { Ok(claim) })
    }

    fn mark_account_value_credit_compensated<'a>(
        &'a self,
        _command: &'a FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueFulfillmentContext> {
        let mut contexts = self.contexts.lock().expect("contexts lock");
        let Some(current) = contexts.get_mut(&context.order_id) else {
            return Box::pin(async {
                Err(CommerceServiceError::not_found(
                    "account value order was not found",
                ))
            });
        };
        if current.fulfillment_status != "compensating"
            || current
                .credit_intent
                .as_ref()
                .map(|intent| intent.fencing_key.as_str())
                != context
                    .credit_intent
                    .as_ref()
                    .map(|intent| intent.fencing_key.as_str())
        {
            return Box::pin(async {
                Err(CommerceServiceError::conflict(
                    "account value compensation fencing key is no longer current",
                ))
            });
        }
        let mut recovered_context = context.clone();
        if let Some(current) = contexts.get_mut(&context.order_id) {
            if current.fulfillment_status == "compensating"
                && current
                    .credit_intent
                    .as_ref()
                    .map(|intent| intent.fencing_key.as_str())
                    == context
                        .credit_intent
                        .as_ref()
                        .map(|intent| intent.fencing_key.as_str())
            {
                let previous = current.credit_intent.clone().unwrap_or(
                    sdkwork_order_service::AccountValueCreditIntent {
                        attempt: 0,
                        request_no: String::new(),
                        idempotency_key: String::new(),
                        fencing_key: context
                            .credit_intent
                            .as_ref()
                            .map(|intent| intent.fencing_key.clone())
                            .unwrap_or_default(),
                    },
                );
                let attempt = previous.attempt.max(
                    context
                        .credit_intent
                        .as_ref()
                        .map(|intent| intent.attempt)
                        .unwrap_or(0),
                ) + 1;
                let idempotency_key = format!(
                    "{}:credit:{}",
                    context
                        .subject
                        .fulfillment_idempotency_key(&context.order_id)
                        .expect("fulfillment key"),
                    attempt
                );
                current.fulfillment_status = "processing".to_owned();
                current.credit_intent = Some(sdkwork_order_service::AccountValueCreditIntent {
                    attempt,
                    request_no: format!("{}:credit:{}", context.order_id, attempt),
                    idempotency_key: idempotency_key.clone(),
                    fencing_key: context
                        .credit_intent
                        .as_ref()
                        .map(|intent| intent.fencing_key.clone())
                        .unwrap_or_default(),
                });
                recovered_context = current.clone();
            }
        }
        Box::pin(async move { Ok(recovered_context) })
    }

    fn release_account_value_fulfillment_reservation<'a>(
        &'a self,
        _command: &'a FulfillAccountValueOrderCommand,
        _context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, ()> {
        *self.release_calls.lock().expect("release lock") += 1;
        Box::pin(async { Ok(()) })
    }

    fn commit_account_value_fulfillment<'a>(
        &'a self,
        _command: FulfillAccountValueOrderCommand,
        context: &'a AccountValueFulfillmentContext,
    ) -> AccountValueFulfillmentFuture<'a, FulfillAccountValueOrderOutcome> {
        if *self.fail_next_commit.lock().expect("commit failure lock") {
            *self.fail_next_commit.lock().expect("commit failure lock") = false;
            return Box::pin(async {
                Err(CommerceServiceError::storage(
                    "injected local commit failure",
                ))
            });
        }
        *self.commit_calls.lock().expect("commit lock") += 1;
        let mut contexts = self.contexts.lock().expect("contexts lock");
        let Some(current) = contexts.get_mut(&context.order_id) else {
            return Box::pin(async {
                Err(CommerceServiceError::not_found(
                    "account value order was not found",
                ))
            });
        };
        if current.already_fulfilled() {
            return Box::pin(async move { Ok(FulfillAccountValueOrderOutcome::replayed(context)) });
        }
        current.fulfillment_status = "fulfilled".to_owned();
        self.failure_evidence
            .lock()
            .expect("failure evidence lock")
            .remove(&context.order_id);
        Box::pin(async move { Ok(FulfillAccountValueOrderOutcome::fulfilled(context)) })
    }
}

#[derive(Default)]
struct MockAccountValueLedgerPort {
    commands: Mutex<Vec<AccountValueLedgerCommand>>,
    applied_keys: Mutex<Vec<String>>,
    attempts: Mutex<u32>,
    fail_next: Mutex<Option<String>>,
}

impl MockAccountValueLedgerPort {
    fn commands(&self) -> Vec<AccountValueLedgerCommand> {
        self.commands.lock().expect("commands lock").clone()
    }

    fn attempts(&self) -> u32 {
        *self.attempts.lock().expect("attempts lock")
    }

    fn fail_next(&self, message: &str) {
        *self.fail_next.lock().expect("fail next lock") = Some(message.to_owned());
    }
}

impl AccountValueLedgerPort for MockAccountValueLedgerPort {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        command: AccountValueLedgerCommand,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueLedgerOutcome> {
        *self.attempts.lock().expect("attempts lock") += 1;
        if let Some(message) = self.fail_next.lock().expect("fail next lock").take() {
            return Box::pin(
                async move { Err(CommerceServiceError::provider_unavailable(message)) },
            );
        }
        Box::pin(async move {
            // Yield so a concurrent replay reaches the idempotency guard too.
            tokio::task::yield_now().await;
            let mut applied_keys = self.applied_keys.lock().expect("applied keys lock");
            let replayed = applied_keys
                .iter()
                .any(|key| key == &command.idempotency_key);
            if !replayed {
                applied_keys.push(command.idempotency_key.clone());
                self.commands.lock().expect("commands lock").push(command);
            }
            Ok(AccountValueLedgerOutcome {
                accepted: true,
                replayed,
                ledger_entry_id: Some("ledger-1".to_owned()),
                account_effect_reference_id: None,
            })
        })
    }
}
