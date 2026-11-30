use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sdkwork_contract_service::{CommerceLedgerBusinessType, CommerceMoney, CommerceServiceError};
use sdkwork_order_service::{
    execute_account_value_request_review, AccountValueAssetCode, AccountValueFuture,
    AccountValueLedgerCommand, AccountValueLedgerOperation, AccountValueLedgerOutcome,
    AccountValueLedgerPort, AccountValueOrderSubject, AccountValueRequestExecutionStore,
    AccountValueRequestReviewAction, AccountValueRequestStatusCommand, AccountValueRequestView,
    CouponRedemptionReversalOutcome, CouponRedemptionReversalPort, CouponRedemptionReversalRequest,
    CouponSubscriptionRevokeOutcome, CouponSubscriptionRevokePort, CouponSubscriptionRevokeRequest,
    EntitlementRefundBasis, EntitlementRefundProgressCommand, EntitlementRefundSettlementCommand,
    MembershipPurchaseFulfillmentFuture, MembershipPurchaseRefundCommand,
    MembershipPurchaseRefundOutcome, MembershipPurchaseRefundPort, MembershipPurchaseRefundSubject,
    OriginalOrderRefundBasis, PaymentExecutorOutcome, PaymentPayoutExecutionRequest,
    PaymentPayoutExecutorPort, PaymentRefundExecutionRequest, PaymentRefundExecutorPort,
    PhysicalInventoryMutationOutcome, PhysicalInventoryReservationPort, PhysicalPurchaseFuture,
    ReleasePhysicalOrderInventoryRequest, ReservePhysicalOrderInventoryRequest,
    ReviewAccountValueRequestCommand,
};

#[tokio::test]
async fn approve_token_bank_refund_holds_account_value_then_refunds_and_settles_hold() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());

    let request = request_view(
        "refund-token-1",
        Some("order-token-1"),
        AccountValueOrderSubject::RefundRequest,
        AccountValueAssetCode::TokenBank,
        "32000",
        "TOKEN_BANK",
        "requested",
    )
    .with_provider_amount("9900", "CNY");
    store.seed(request);

    let command = review_command(
        AccountValueOrderSubject::RefundRequest,
        "refund-token-1",
        AccountValueRequestReviewAction::Approve,
    );

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        command,
    )
    .await
    .expect("refund execution");

    assert_eq!(outcome.status, "refunded");
    assert_eq!(
        outcome.provider_reference_id.as_deref(),
        Some("provider-refund-1")
    );
    assert_eq!(
        outcome.account_effect_reference_id.as_deref(),
        Some("account-hold-1")
    );

    let ledger_commands = ledger.commands();
    assert_eq!(ledger_commands.len(), 2);
    assert_eq!(
        ledger_commands[0].operation,
        AccountValueLedgerOperation::Hold
    );
    assert_eq!(ledger_commands[0].asset, AccountValueAssetCode::TokenBank);
    assert_eq!(ledger_commands[0].amount.as_str(), "32000");
    assert_eq!(
        ledger_commands[0].business_type,
        CommerceLedgerBusinessType::TOKEN_BANK_HOLD
    );
    assert_eq!(ledger_commands[0].resource_id, "refund-token-1");
    assert_eq!(
        ledger_commands[0].idempotency_key,
        "refund-request:account-hold:refund-token-1"
    );

    assert_eq!(
        ledger_commands[1].operation,
        AccountValueLedgerOperation::HoldSettle
    );
    assert_eq!(ledger_commands[1].resource_id, "account-hold-1");
    assert_eq!(
        ledger_commands[1].business_type,
        CommerceLedgerBusinessType::TOKEN_BANK_REVERSAL
    );
    assert_eq!(
        ledger_commands[1].idempotency_key,
        "refund-request:account-hold:refund-token-1:account-hold-1:settle"
    );

    let refund_requests = refunds.requests();
    assert_eq!(refund_requests.len(), 1);
    assert_eq!(refund_requests[0].owner_user_id, "user-1");
    assert_eq!(refund_requests[0].refund_request_id, "refund-token-1");
    assert_eq!(refund_requests[0].original_order_id, "order-token-1");
    assert_eq!(refund_requests[0].amount.as_str(), "9900");
    assert_eq!(refund_requests[0].currency_code, "CNY");
    assert_eq!(
        refund_requests[0].idempotency_key,
        "refund-request:payment-refund:refund-token-1"
    );
    assert!(payouts.requests().is_empty());

    let statuses = store.status_commands();
    assert_eq!(statuses.len(), 4);
    assert_eq!(statuses[0].status, "account_reversal_held");
    assert_eq!(
        statuses[0].account_effect_reference_id.as_deref(),
        Some("account-hold-1")
    );
    assert_eq!(statuses[1].status, "provider_refund_processing");
    assert_eq!(statuses[2].status, "refunded");
    assert_eq!(
        statuses[3].request_id, "refunded-order-order-token-1",
        "owner order refund status must be synced after a successful refund"
    );
}

#[tokio::test]
async fn processing_provider_refund_keeps_the_account_hold_unsettled() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::with_processing());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    store.seed(
        request_view(
            "refund-processing-1",
            Some("order-processing-1"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::TokenBank,
            "1200",
            "TOKEN_BANK",
            "requested",
        )
        .with_provider_amount("100", "USD"),
    );

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-processing-1",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("processing refund execution");

    assert_eq!(outcome.status, "provider_refund_processing");
    assert_eq!(
        ledger
            .commands()
            .iter()
            .map(|command| command.operation)
            .collect::<Vec<_>>(),
        vec![AccountValueLedgerOperation::Hold]
    );
    assert_eq!(
        store
            .status_commands()
            .last()
            .map(|command| command.status.as_str()),
        Some("provider_refund_processing")
    );
}

#[tokio::test]
async fn approve_cash_withdrawal_holds_cash_then_payouts_and_settles_hold() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());

    let request = request_view(
        "withdrawal-cash-1",
        None,
        AccountValueOrderSubject::CashWithdrawal,
        AccountValueAssetCode::Cash,
        "8800",
        "CNY",
        "requested",
    )
    .with_provider_amount("8800", "CNY");
    store.seed(request);

    let command = review_command(
        AccountValueOrderSubject::CashWithdrawal,
        "withdrawal-cash-1",
        AccountValueRequestReviewAction::Approve,
    );

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        command,
    )
    .await
    .expect("withdrawal execution");

    assert_eq!(outcome.status, "paid_out");
    assert_eq!(
        outcome.provider_reference_id.as_deref(),
        Some("provider-payout-1")
    );

    let ledger_commands = ledger.commands();
    assert_eq!(ledger_commands.len(), 2);
    assert_eq!(
        ledger_commands[0].operation,
        AccountValueLedgerOperation::Hold
    );
    assert_eq!(ledger_commands[0].asset, AccountValueAssetCode::Cash);
    assert_eq!(ledger_commands[0].amount.as_str(), "8800");
    assert_eq!(
        ledger_commands[0].business_type,
        CommerceLedgerBusinessType::CASH_ADJUSTMENT
    );
    assert_eq!(
        ledger_commands[0].idempotency_key,
        "withdrawal:account-hold:withdrawal-cash-1"
    );
    assert_eq!(
        ledger_commands[1].operation,
        AccountValueLedgerOperation::HoldSettle
    );
    assert_eq!(ledger_commands[1].resource_id, "account-hold-1");
    assert_eq!(
        ledger_commands[1].idempotency_key,
        "withdrawal:account-hold:withdrawal-cash-1:account-hold-1:settle"
    );

    let payout_requests = payouts.requests();
    assert_eq!(payout_requests.len(), 1);
    assert_eq!(
        payout_requests[0].withdrawal_request_id,
        "withdrawal-cash-1"
    );
    assert_eq!(payout_requests[0].amount.as_str(), "8800");
    assert_eq!(
        payout_requests[0].idempotency_key,
        "withdrawal:payment-payout:withdrawal-cash-1"
    );
    assert!(refunds.requests().is_empty());

    let statuses = store.status_commands();
    assert_eq!(statuses.len(), 3);
    assert_eq!(statuses[0].status, "account_cash_held");
    assert_eq!(statuses[1].status, "provider_payout_processing");
    assert_eq!(statuses[2].status, "paid_out");
}

#[tokio::test]
async fn reject_refund_request_only_persists_rejected_status() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());

    store.seed(request_view(
        "refund-reject-1",
        Some("order-1"),
        AccountValueOrderSubject::RefundRequest,
        AccountValueAssetCode::Points,
        "100",
        "POINT",
        "requested",
    ));

    let command = review_command(
        AccountValueOrderSubject::RefundRequest,
        "refund-reject-1",
        AccountValueRequestReviewAction::Reject,
    );

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        command,
    )
    .await
    .expect("reject refund");

    assert_eq!(outcome.status, "rejected");
    assert!(ledger.commands().is_empty());
    assert!(refunds.requests().is_empty());
    assert!(payouts.requests().is_empty());
    assert_eq!(store.status_commands().len(), 1);
    assert_eq!(store.status_commands()[0].status, "rejected");
}

#[tokio::test]
async fn processing_provider_payout_keeps_the_cash_hold_unsettled() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::with_status("processing"));
    store.seed(request_view(
        "withdrawal-processing-1",
        None,
        AccountValueOrderSubject::CashWithdrawal,
        AccountValueAssetCode::Cash,
        "8800",
        "CNY",
        "requested",
    ));

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::CashWithdrawal,
            "withdrawal-processing-1",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("processing payout execution");

    assert_eq!(outcome.status, "provider_payout_processing");
    assert_eq!(ledger.commands().len(), 1);
    assert_eq!(
        ledger.commands()[0].operation,
        AccountValueLedgerOperation::Hold
    );
}

#[tokio::test]
async fn failed_provider_payout_releases_the_cash_hold() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::with_status("failed"));
    store.seed(request_view(
        "withdrawal-failed-1",
        None,
        AccountValueOrderSubject::CashWithdrawal,
        AccountValueAssetCode::Cash,
        "8800",
        "CNY",
        "requested",
    ));

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::CashWithdrawal,
            "withdrawal-failed-1",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("failed payout result");

    assert_eq!(outcome.status, "provider_payout_failed");
    assert_eq!(
        ledger
            .commands()
            .iter()
            .map(|command| command.operation)
            .collect::<Vec<_>>(),
        vec![
            AccountValueLedgerOperation::Hold,
            AccountValueLedgerOperation::HoldRelease,
        ]
    );
}

#[tokio::test]
async fn refund_provider_failure_releases_account_hold_and_marks_failure() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::with_failure());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());

    let request = request_view(
        "refund-fail-1",
        Some("order-fail-1"),
        AccountValueOrderSubject::RefundRequest,
        AccountValueAssetCode::TokenBank,
        "1200",
        "TOKEN_BANK",
        "requested",
    )
    .with_provider_amount("100", "USD");
    store.seed(request);

    let command = review_command(
        AccountValueOrderSubject::RefundRequest,
        "refund-fail-1",
        AccountValueRequestReviewAction::Approve,
    );

    let error = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        command,
    )
    .await
    .expect_err("provider refund failure");

    assert_eq!(error.message(), "provider refund failed");
    let ledger_commands = ledger.commands();
    assert_eq!(ledger_commands.len(), 2);
    assert_eq!(
        ledger_commands[0].operation,
        AccountValueLedgerOperation::Hold
    );
    assert_eq!(
        ledger_commands[1].operation,
        AccountValueLedgerOperation::HoldRelease
    );
    assert_eq!(ledger_commands[1].resource_id, "account-hold-1");
    assert_eq!(
        ledger_commands[1].idempotency_key,
        "refund-request:account-hold:refund-fail-1:account-hold-1:release"
    );
    assert_eq!(
        store
            .status_commands()
            .last()
            .expect("failure status")
            .status,
        "provider_refund_failed"
    );
}

#[tokio::test]
async fn ambiguous_refund_error_retains_the_account_hold_for_reconciliation() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::with_ambiguous_failure());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    store.seed(
        request_view(
            "refund-ambiguous-1",
            Some("order-ambiguous-1"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::TokenBank,
            "1200",
            "TOKEN_BANK",
            "requested",
        )
        .with_provider_amount("100", "USD"),
    );

    execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-ambiguous-1",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("ambiguous provider error remains retryable");

    assert_eq!(ledger.commands().len(), 1);
    assert_eq!(
        ledger.commands()[0].operation,
        AccountValueLedgerOperation::Hold
    );
    assert_eq!(
        store
            .status_commands()
            .last()
            .map(|command| command.status.as_str()),
        Some("provider_refund_processing")
    );
}

#[tokio::test]
async fn retry_after_failed_refund_uses_a_new_hold_identity() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let failing_refunds = Arc::new(MockPaymentRefundExecutorPort::with_failure());
    let successful_refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    store.seed(
        request_view(
            "refund-retry-1",
            Some("order-retry-1"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::TokenBank,
            "1200",
            "TOKEN_BANK",
            "requested",
        )
        .with_provider_amount("100", "USD"),
    );

    execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        failing_refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-retry-1",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("first deterministic attempt fails");

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        successful_refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-retry-1",
            AccountValueRequestReviewAction::Retry,
        ),
    )
    .await
    .expect("retry succeeds");

    assert_eq!(outcome.status, "refunded");
    let commands = ledger.commands();
    assert_eq!(commands.len(), 4);
    assert_eq!(commands[2].operation, AccountValueLedgerOperation::Hold);
    assert_eq!(
        commands[2].idempotency_key,
        "refund-request:account-hold:refund-retry-1:retry:review:refund-retry-1:retry"
    );
    assert_eq!(
        commands[3].operation,
        AccountValueLedgerOperation::HoldSettle
    );
    assert_eq!(commands[3].resource_id, "account-hold-2");
}

#[tokio::test]
async fn membership_refund_compensates_after_provider_success_with_the_linked_identity() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    store.seed(
        request_view(
            "refund-membership-1",
            Some("order-membership-1"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::Subscription,
            "6500",
            "CNY",
            "requested",
        )
        .with_provider_amount("6500", "CNY"),
    );
    store.seed_paid_membership("order-membership-1", 6500, "CNY", "purchase", None);
    store.seed_linked_refund_number("refund-membership-1", "RF-MEMBERSHIP-1");

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-membership-1",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("membership refund execution");

    assert_eq!(outcome.status, "refunded");
    assert_eq!(
        outcome.provider_reference_id.as_deref(),
        Some("provider-refund-1")
    );
    // The entitlement is not an account-value asset: no hold, no settlement.
    assert!(ledger.commands().is_empty());
    assert_eq!(refunds.requests().len(), 1);
    assert_eq!(
        refunds.requests()[0].idempotency_key,
        "refund-request:payment-refund:refund-membership-1"
    );

    let commands = membership.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].refund_id, "provider-refund-1");
    assert_eq!(commands[0].refund_no, "RF-MEMBERSHIP-1");
    assert_eq!(commands[0].order_id, "order-membership-1");
    assert_eq!(commands[0].amount, 6500);
    assert_eq!(commands[0].currency_code, "CNY");
    assert_eq!(commands[0].request_no, "RF-MEMBERSHIP-1");
    assert_eq!(
        commands[0].idempotency_key,
        "membership-refund:provider-refund-1"
    );
    assert_eq!(
        commands[0].subject,
        MembershipPurchaseRefundSubject {
            tenant_id: "tenant-1".to_owned(),
            organization_id: Some("org-1".to_owned()),
            owner_user_id: "user-1".to_owned(),
        }
    );
    assert_eq!(store.settle_commands().len(), 1);
}

#[tokio::test]
async fn replaying_a_settled_membership_refund_never_compensates_twice() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    store.seed(
        request_view(
            "refund-membership-replay",
            Some("order-membership-replay"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::Subscription,
            "6500",
            "CNY",
            "requested",
        )
        .with_provider_amount("6500", "CNY"),
    );
    store.seed_paid_membership("order-membership-replay", 6500, "CNY", "renew", None);
    store.seed_linked_refund_number("refund-membership-replay", "RF-MEMBERSHIP-REPLAY");

    execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-membership-replay",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("first membership refund");
    let replay = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-membership-replay",
            AccountValueRequestReviewAction::Retry,
        ),
    )
    .await
    .expect("settled membership refund replay");

    assert_eq!(replay.status, "refunded");
    assert_eq!(membership.commands().len(), 1);
    assert_eq!(refunds.requests().len(), 1);
    assert_eq!(store.settle_commands().len(), 1);
}

#[tokio::test]
async fn membership_refund_provider_failure_never_compensates() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::with_failure());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    store.seed(
        request_view(
            "refund-membership-fail",
            Some("order-membership-fail"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::Subscription,
            "6500",
            "CNY",
            "requested",
        )
        .with_provider_amount("6500", "CNY"),
    );
    store.seed_paid_membership("order-membership-fail", 6500, "CNY", "purchase", None);
    store.seed_linked_refund_number("refund-membership-fail", "RF-MEMBERSHIP-FAIL");

    let error = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-membership-fail",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("provider refund failure");

    assert_eq!(error.message(), "provider refund failed");
    assert!(membership.commands().is_empty());
    assert!(ledger.commands().is_empty());
    assert!(store.settle_commands().is_empty());
    assert_eq!(
        store
            .status_commands()
            .last()
            .map(|command| command.status.as_str()),
        Some("provider_refund_failed")
    );
}

#[tokio::test]
async fn membership_refund_amount_must_equal_the_captured_amount_before_money_moves() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    store.seed(
        request_view(
            "refund-membership-partial",
            Some("order-membership-partial"),
            AccountValueOrderSubject::RefundRequest,
            AccountValueAssetCode::Subscription,
            "6400",
            "CNY",
            "requested",
        )
        .with_provider_amount("6400", "CNY"),
    );
    store.seed_paid_membership("order-membership-partial", 6500, "CNY", "purchase", None);
    store.seed_linked_refund_number("refund-membership-partial", "RF-MEMBERSHIP-PARTIAL");

    let error = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-membership-partial",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("partial membership refund must fail closed");

    assert_eq!(error.code(), "conflict");
    assert!(refunds.requests().is_empty());
    assert!(membership.commands().is_empty());
    assert!(ledger.commands().is_empty());
}

fn coupon_refund_request() -> AccountValueRequestView {
    request_view(
        "refund-coupon-subscription",
        Some("order-coupon-subscription"),
        AccountValueOrderSubject::RefundRequest,
        AccountValueAssetCode::Subscription,
        "0",
        "CNY",
        "requested",
    )
    .with_provider_amount("0", "CNY")
}

fn seed_coupon_basis(store: &MockAccountValueRequestStore, order_id: &str) {
    store.entitlement_bases.lock().expect("bases lock").insert(
        order_id.to_owned(),
        OriginalOrderRefundBasis::CouponGrantedSubscription(EntitlementRefundBasis {
            paid_amount: 0,
            currency_code: "CNY".to_owned(),
            membership_action: None,
            seat_quantity: None,
        }),
    );
}

#[tokio::test]
async fn coupon_granted_subscription_refund_reverses_coupon_then_revokes_subscription() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    let coupon = Arc::new(RecordingCouponReversalPort::with_subscription_benefit());
    let revoke = Arc::new(RecordingCouponRevokePort::default());
    store.seed(coupon_refund_request());
    seed_coupon_basis(store.as_ref(), "order-coupon-subscription");

    let outcome = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("coupon-granted subscription refund");

    assert_eq!(outcome.status, "refunded");
    assert_eq!(
        outcome.provider_reference_id.as_deref(),
        Some("refund-coupon-subscription"),
        "a zero-captured coupon refund settles on the refund request identity"
    );
    assert!(membership.commands().is_empty());
    assert!(
        refunds.requests().is_empty(),
        "a zero-captured coupon order moves no provider money"
    );
    assert!(
        ledger.commands().is_empty(),
        "the subscription coupon benefit credited the membership module, not the order ledger"
    );

    let reversals = coupon.commands();
    assert_eq!(reversals.len(), 1);
    assert_eq!(reversals[0].order_id, "order-coupon-subscription");
    assert_eq!(
        reversals[0].request_no, "order-request-order-coupon-subscription",
        "the owning-module request number is the original order's request number"
    );
    assert_eq!(
        reversals[0].idempotency_key,
        "coupon-redemption-reversal:refund-coupon-subscription"
    );
    assert_eq!(reversals[0].reason.as_deref(), Some("reviewed"));

    let revokes = revoke.commands();
    assert_eq!(revokes.len(), 1);
    assert_eq!(revokes[0].order_id, "order-coupon-subscription");
    assert_eq!(
        revokes[0].idempotency_key,
        "membership-coupon-revoke:refund-coupon-subscription"
    );
    assert_eq!(revokes[0].reason, "reviewed");

    let settlements = store.settle_commands();
    assert_eq!(settlements.len(), 1);
    assert_eq!(
        settlements[0].provider_reference_id,
        "refund-coupon-subscription"
    );
    let facts = settlements[0]
        .coupon_reversal
        .as_ref()
        .expect("coupon reversal facts travel into the settlement audit");
    assert_eq!(facts.user_coupon_id, "coupon-wallet-1");
    assert_eq!(facts.restored_status, "voided");
    assert!(!facts.asset_reversed);
    assert_eq!(facts.subscription_id, "subscription-coupon-1");
    assert_eq!(facts.revoked_grant_count, 2);
    assert!(store.progress_commands().is_empty());
}

#[tokio::test]
async fn replaying_a_settled_coupon_refund_never_reverses_twice() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    let coupon = Arc::new(RecordingCouponReversalPort::with_subscription_benefit());
    let revoke = Arc::new(RecordingCouponRevokePort::default());
    store.seed(coupon_refund_request());
    seed_coupon_basis(store.as_ref(), "order-coupon-subscription");

    execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("first coupon refund");
    let replay = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Retry,
        ),
    )
    .await
    .expect("settled coupon refund replay");

    assert_eq!(replay.status, "refunded");
    assert_eq!(coupon.commands().len(), 1);
    assert_eq!(revoke.commands().len(), 1);
    assert_eq!(store.settle_commands().len(), 1);
}

#[tokio::test]
async fn coupon_refund_promotion_failure_fails_closed_before_the_membership_revoke() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    let coupon = Arc::new(RecordingCouponReversalPort::with_failure());
    let revoke = Arc::new(RecordingCouponRevokePort::default());
    store.seed(coupon_refund_request());
    seed_coupon_basis(store.as_ref(), "order-coupon-subscription");

    let error = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("promotion reversal failure must fail closed");

    assert_eq!(error.message(), "promotion coupon reversal failed");
    assert!(revoke.commands().is_empty());
    assert!(store.settle_commands().is_empty());
    assert!(store.progress_commands().is_empty());
    assert_eq!(
        store
            .status_commands()
            .last()
            .map(|command| command.status.as_str()),
        Some("provider_refund_processing"),
        "the request stays resumable"
    );
}

#[tokio::test]
async fn coupon_refund_membership_failure_after_promotion_success_records_progress_and_resumes() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    let coupon = Arc::new(RecordingCouponReversalPort::with_subscription_benefit());
    let failing_revoke = Arc::new(RecordingCouponRevokePort::with_failure());
    store.seed(coupon_refund_request());
    seed_coupon_basis(store.as_ref(), "order-coupon-subscription");

    let error = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        failing_revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("membership revoke failure must fail closed");

    assert_eq!(error.message(), "membership coupon revoke failed");
    assert!(store.settle_commands().is_empty(), "never mark refunded");
    assert_eq!(
        store
            .status_commands()
            .last()
            .map(|command| command.status.as_str()),
        Some("provider_refund_processing")
    );
    let progress = store.progress_commands();
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].stage, "membership_coupon_revoke_failed");
    let applied = progress[0]
        .coupon_reversal
        .as_ref()
        .expect("partial progress records the applied coupon facts");
    assert_eq!(applied.user_coupon_id, "coupon-wallet-1");
    assert_eq!(
        progress[0].failure_message.as_deref(),
        Some("membership coupon revoke failed")
    );

    // The retry sees the same coupon identity and completes the revoke.
    let retry_revoke = Arc::new(RecordingCouponRevokePort::default());
    let replay = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        retry_revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Retry,
        ),
    )
    .await
    .expect("coupon refund retry");

    assert_eq!(replay.status, "refunded");
    let reversals = coupon.commands();
    assert_eq!(reversals.len(), 2);
    assert_eq!(
        reversals[1].idempotency_key, reversals[0].idempotency_key,
        "the retry replays the promotion reversal identity"
    );
    assert_eq!(
        retry_revoke.commands()[0].idempotency_key,
        "membership-coupon-revoke:refund-coupon-subscription"
    );
    assert_eq!(store.settle_commands().len(), 1);
}

#[tokio::test]
async fn coupon_refund_reverses_an_order_side_asset_credit_when_the_benefit_credited_one() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    let membership = Arc::new(RecordingMembershipRefundPort::default());
    let coupon = Arc::new(RecordingCouponReversalPort::with_token_bank_benefit());
    let revoke = Arc::new(RecordingCouponRevokePort::default());
    store.seed(coupon_refund_request());
    seed_coupon_basis(store.as_ref(), "order-coupon-subscription");

    execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        membership.as_ref(),
        coupon.as_ref(),
        revoke.as_ref(),
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-coupon-subscription",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect("coupon refund with an asset benefit");

    let commands = ledger.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].operation, AccountValueLedgerOperation::Reversal);
    assert_eq!(commands[0].asset, AccountValueAssetCode::TokenBank);
    assert_eq!(commands[0].amount.as_str(), "130000000");
    assert_eq!(commands[0].currency_code, "TOKEN_BANK");
    assert_eq!(
        commands[0].business_type,
        CommerceLedgerBusinessType::TOKEN_BANK_REVERSAL
    );
    assert_eq!(commands[0].resource_id, "order-coupon-subscription");
    assert_eq!(
        commands[0].idempotency_key,
        "coupon-redemption-asset-reversal:refund-coupon-subscription"
    );
    assert!(
        store.settle_commands()[0]
            .coupon_reversal
            .as_ref()
            .expect("facts")
            .asset_reversed
    );
}

#[tokio::test]
async fn subscription_target_on_a_non_entitlement_order_is_rejected_before_money_moves() {
    let store = Arc::new(MockAccountValueRequestStore::default());
    let ledger = Arc::new(MockAccountValueLedgerPort::default());
    let refunds = Arc::new(MockPaymentRefundExecutorPort::default());
    let payouts = Arc::new(MockPaymentPayoutExecutorPort::default());
    store.seed(request_view(
        "refund-subscription-target",
        Some("order-subscription-target"),
        AccountValueOrderSubject::RefundRequest,
        AccountValueAssetCode::Subscription,
        "9900",
        "CNY",
        "requested",
    ));

    let error = execute_account_value_request_review(
        store.as_ref(),
        ledger.as_ref(),
        refunds.as_ref(),
        payouts.as_ref(),
        &NoopPhysicalInventoryPort,
        &NoopMembershipRefundPort,
        &NoopCouponReversalPort,
        &NoopCouponRevokePort,
        review_command(
            AccountValueOrderSubject::RefundRequest,
            "refund-subscription-target",
            AccountValueRequestReviewAction::Approve,
        ),
    )
    .await
    .expect_err("subscription target refund must fail closed");

    assert_eq!(error.code(), "validation");
    assert!(refunds.requests().is_empty());
    assert!(ledger.commands().is_empty());
    assert!(store.status_commands().is_empty());
}

#[derive(Default)]
struct MockAccountValueRequestStore {
    requests: Mutex<HashMap<String, AccountValueRequestView>>,
    status_commands: Mutex<Vec<AccountValueRequestStatusCommand>>,
    entitlement_bases: Mutex<HashMap<String, OriginalOrderRefundBasis>>,
    linked_refund_numbers: Mutex<HashMap<String, String>>,
    settle_commands: Mutex<Vec<EntitlementRefundSettlementCommand>>,
    progress_commands: Mutex<Vec<EntitlementRefundProgressCommand>>,
}

impl MockAccountValueRequestStore {
    fn seed(&self, view: AccountValueRequestView) {
        self.requests
            .lock()
            .expect("requests lock")
            .insert(view.request_id.clone(), view);
    }

    fn seed_paid_membership(
        &self,
        order_id: &str,
        paid_amount: i64,
        currency_code: &str,
        action: &str,
        seat_quantity: Option<i64>,
    ) {
        self.entitlement_bases.lock().expect("bases lock").insert(
            order_id.to_owned(),
            OriginalOrderRefundBasis::PaidMembership(EntitlementRefundBasis {
                paid_amount,
                currency_code: currency_code.to_owned(),
                membership_action: Some(action.to_owned()),
                seat_quantity,
            }),
        );
    }

    fn seed_linked_refund_number(&self, request_id: &str, refund_no: &str) {
        self.linked_refund_numbers
            .lock()
            .expect("refund numbers lock")
            .insert(request_id.to_owned(), refund_no.to_owned());
    }

    fn status_commands(&self) -> Vec<AccountValueRequestStatusCommand> {
        self.status_commands.lock().expect("status lock").clone()
    }

    fn settle_commands(&self) -> Vec<EntitlementRefundSettlementCommand> {
        self.settle_commands.lock().expect("settle lock").clone()
    }

    fn progress_commands(&self) -> Vec<EntitlementRefundProgressCommand> {
        self.progress_commands
            .lock()
            .expect("progress lock")
            .clone()
    }
}

impl AccountValueRequestExecutionStore for MockAccountValueRequestStore {
    fn load_original_order_refund_basis<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> AccountValueFuture<'a, OriginalOrderRefundBasis> {
        let basis = self
            .entitlement_bases
            .lock()
            .expect("bases lock")
            .get(order_id)
            .cloned()
            .unwrap_or(OriginalOrderRefundBasis::None);
        Box::pin(async move { Ok(basis) })
    }

    fn load_linked_refund_number<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        request_id: &'a str,
    ) -> AccountValueFuture<'a, String> {
        let refund_no = self
            .linked_refund_numbers
            .lock()
            .expect("refund numbers lock")
            .get(request_id)
            .cloned()
            .unwrap_or_else(|| format!("provider-refund-no-{request_id}"));
        Box::pin(async move { Ok(refund_no) })
    }

    fn load_original_order_request_no<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> AccountValueFuture<'a, Option<String>> {
        let request_no = format!("order-request-{order_id}");
        Box::pin(async move { Ok(Some(request_no)) })
    }

    fn load_account_value_request_for_execution<'a>(
        &'a self,
        command: &'a ReviewAccountValueRequestCommand,
    ) -> AccountValueFuture<'a, Option<AccountValueRequestView>> {
        let request = self
            .requests
            .lock()
            .expect("requests lock")
            .get(&command.request_id)
            .cloned()
            .filter(|request| request.subject == command.subject);
        Box::pin(async move { Ok(request) })
    }

    fn mark_account_value_request_status<'a>(
        &'a self,
        command: AccountValueRequestStatusCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        self.status_commands
            .lock()
            .expect("status lock")
            .push(command.clone());
        let mut requests = self.requests.lock().expect("requests lock");
        let request = requests
            .get_mut(&command.request_id)
            .expect("seeded request");
        request.status = command.status.clone();
        if command.provider_reference_id.is_some() {
            request.provider_reference_id = command.provider_reference_id.clone();
        }
        if command.account_effect_reference_id.is_some() {
            request.account_effect_reference_id = command.account_effect_reference_id.clone();
        }
        request.updated_at = "2026-07-08 00:01:00".to_owned();
        let view = request.clone();
        Box::pin(async move { Ok(view) })
    }

    fn mark_owner_order_refunded<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        _owner_user_id: &'a str,
        order_id: &'a str,
        refund_status: &'a str,
    ) -> AccountValueFuture<'a, ()> {
        self.status_commands
            .lock()
            .expect("status lock")
            .push(AccountValueRequestStatusCommand {
                request_id: format!("refunded-order-{order_id}"),
                status: refund_status.to_owned(),
                provider_reference_id: None,
                account_effect_reference_id: None,
                tenant_id: _tenant_id.to_owned(),
                organization_id: _organization_id.map(str::to_owned),
                subject: AccountValueOrderSubject::RefundRequest,
                action: AccountValueRequestReviewAction::Approve,
                reason_code: None,
                review_comment: None,
                request_no: String::new(),
                idempotency_key: String::new(),
            });
        Box::pin(async move { Ok(()) })
    }

    fn settle_entitlement_refund<'a>(
        &'a self,
        command: EntitlementRefundSettlementCommand,
    ) -> AccountValueFuture<'a, AccountValueRequestView> {
        self.settle_commands
            .lock()
            .expect("settle lock")
            .push(command.clone());
        let mut requests = self.requests.lock().expect("requests lock");
        let request = requests
            .get_mut(&command.request_id)
            .expect("seeded request");
        request.status = "refunded".to_owned();
        request.provider_reference_id = Some(command.provider_reference_id);
        request.updated_at = "2026-07-08 00:02:00".to_owned();
        let view = request.clone();
        Box::pin(async move { Ok(view) })
    }

    fn record_entitlement_refund_progress<'a>(
        &'a self,
        command: EntitlementRefundProgressCommand,
    ) -> AccountValueFuture<'a, ()> {
        self.progress_commands
            .lock()
            .expect("progress lock")
            .push(command);
        Box::pin(async move { Ok(()) })
    }
}

#[derive(Default)]
struct NoopMembershipRefundPort;

impl MembershipPurchaseRefundPort for NoopMembershipRefundPort {
    fn compensate_paid_purchase<'a>(
        &'a self,
        _command: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome> {
        Box::pin(async move {
            Ok(MembershipPurchaseRefundOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "compensated".to_owned(),
                compensation_id: "compensation-noop-1".to_owned(),
            })
        })
    }
}

#[derive(Default)]
struct RecordingMembershipRefundPort {
    commands: Mutex<Vec<MembershipPurchaseRefundCommand>>,
}

impl RecordingMembershipRefundPort {
    fn commands(&self) -> Vec<MembershipPurchaseRefundCommand> {
        self.commands
            .lock()
            .expect("membership commands lock")
            .clone()
    }
}

impl MembershipPurchaseRefundPort for RecordingMembershipRefundPort {
    fn compensate_paid_purchase<'a>(
        &'a self,
        command: MembershipPurchaseRefundCommand,
    ) -> MembershipPurchaseFulfillmentFuture<'a, MembershipPurchaseRefundOutcome> {
        self.commands
            .lock()
            .expect("membership commands lock")
            .push(command);
        Box::pin(async move {
            Ok(MembershipPurchaseRefundOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "compensated".to_owned(),
                compensation_id: "compensation-1".to_owned(),
            })
        })
    }
}

#[derive(Default)]
struct NoopCouponReversalPort;

impl CouponRedemptionReversalPort for NoopCouponReversalPort {
    fn reverse_coupon_redemption<'a>(
        &'a self,
        _request: CouponRedemptionReversalRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionReversalOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "coupon redemption reversal is not part of this test",
            ))
        })
    }
}

#[derive(Default)]
struct NoopCouponRevokePort;

impl CouponSubscriptionRevokePort for NoopCouponRevokePort {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        _request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome> {
        Box::pin(async move {
            Err(CommerceServiceError::unsupported_capability(
                "coupon subscription revoke is not part of this test",
            ))
        })
    }
}

#[derive(Default)]
struct RecordingCouponReversalPort {
    commands: Mutex<Vec<CouponRedemptionReversalRequest>>,
    failure: Option<CommerceServiceError>,
    granted_asset: Option<AccountValueAssetCode>,
    granted_amount: Option<&'static str>,
}

impl RecordingCouponReversalPort {
    fn with_subscription_benefit() -> Self {
        Self {
            commands: Mutex::new(Vec::new()),
            failure: None,
            granted_asset: Some(AccountValueAssetCode::Subscription),
            granted_amount: Some("1000"),
        }
    }

    fn with_token_bank_benefit() -> Self {
        Self {
            commands: Mutex::new(Vec::new()),
            failure: None,
            granted_asset: Some(AccountValueAssetCode::TokenBank),
            granted_amount: Some("130000000"),
        }
    }

    fn with_failure() -> Self {
        Self {
            commands: Mutex::new(Vec::new()),
            failure: Some(CommerceServiceError::conflict(
                "promotion coupon reversal failed",
            )),
            granted_asset: None,
            granted_amount: None,
        }
    }

    fn commands(&self) -> Vec<CouponRedemptionReversalRequest> {
        self.commands.lock().expect("coupon commands lock").clone()
    }
}

impl CouponRedemptionReversalPort for RecordingCouponReversalPort {
    fn reverse_coupon_redemption<'a>(
        &'a self,
        request: CouponRedemptionReversalRequest,
    ) -> AccountValueFuture<'a, CouponRedemptionReversalOutcome> {
        self.commands
            .lock()
            .expect("coupon commands lock")
            .push(request.clone());
        Box::pin(async move {
            if let Some(error) = self.failure.clone() {
                return Err(error);
            }
            Ok(CouponRedemptionReversalOutcome {
                order_id: request.order_id,
                user_coupon_id: "coupon-wallet-1".to_owned(),
                coupon_code: "COUPON-1".to_owned(),
                restored_status: "voided".to_owned(),
                restored_quantity: 1,
                benefit_kind: Some(
                    if self.granted_asset == Some(AccountValueAssetCode::Subscription) {
                        "subscription".to_owned()
                    } else {
                        "token_bank_credit".to_owned()
                    },
                ),
                granted_asset: self.granted_asset,
                granted_amount: self
                    .granted_amount
                    .map(|value| CommerceMoney::new(value).expect("granted amount")),
                granted_currency_code: None,
                replayed: false,
            })
        })
    }
}

#[derive(Default)]
struct RecordingCouponRevokePort {
    commands: Mutex<Vec<CouponSubscriptionRevokeRequest>>,
    failure: Option<CommerceServiceError>,
}

impl RecordingCouponRevokePort {
    fn with_failure() -> Self {
        Self {
            commands: Mutex::new(Vec::new()),
            failure: Some(CommerceServiceError::conflict(
                "membership coupon revoke failed",
            )),
        }
    }

    fn commands(&self) -> Vec<CouponSubscriptionRevokeRequest> {
        self.commands.lock().expect("revoke commands lock").clone()
    }
}

impl CouponSubscriptionRevokePort for RecordingCouponRevokePort {
    fn revoke_coupon_subscription<'a>(
        &'a self,
        request: CouponSubscriptionRevokeRequest,
    ) -> MembershipPurchaseFulfillmentFuture<'a, CouponSubscriptionRevokeOutcome> {
        self.commands
            .lock()
            .expect("revoke commands lock")
            .push(request);
        Box::pin(async move {
            if let Some(error) = self.failure.clone() {
                return Err(error);
            }
            Ok(CouponSubscriptionRevokeOutcome {
                accepted: true,
                replayed: false,
                fulfillment_status: "revoked".to_owned(),
                revocation_id: "revocation-1".to_owned(),
                subscription_id: "subscription-coupon-1".to_owned(),
                revoked_grant_count: 2,
            })
        })
    }
}

#[derive(Default)]
struct MockAccountValueLedgerPort {
    commands: Mutex<Vec<AccountValueLedgerCommand>>,
}

impl MockAccountValueLedgerPort {
    fn commands(&self) -> Vec<AccountValueLedgerCommand> {
        self.commands.lock().expect("commands lock").clone()
    }
}

impl AccountValueLedgerPort for MockAccountValueLedgerPort {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        command: AccountValueLedgerCommand,
    ) -> AccountValueFuture<'a, AccountValueLedgerOutcome> {
        let mut commands = self.commands.lock().expect("commands lock");
        commands.push(command);
        let hold_count = commands
            .iter()
            .filter(|command| command.operation == AccountValueLedgerOperation::Hold)
            .count();
        let account_effect_reference_id = format!("account-hold-{hold_count}");
        Box::pin(async move {
            Ok(AccountValueLedgerOutcome {
                accepted: true,
                replayed: false,
                ledger_entry_id: Some("ledger-1".to_owned()),
                account_effect_reference_id: Some(account_effect_reference_id),
            })
        })
    }
}

#[derive(Default)]
struct MockPaymentRefundExecutorPort {
    requests: Mutex<Vec<PaymentRefundExecutionRequest>>,
    error: Option<CommerceServiceError>,
    processing: bool,
}

impl MockPaymentRefundExecutorPort {
    fn with_failure() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            error: Some(CommerceServiceError::validation("provider refund failed")),
            processing: false,
        }
    }

    fn with_ambiguous_failure() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            error: Some(CommerceServiceError::storage(
                "provider refund response was not observed",
            )),
            processing: false,
        }
    }

    fn with_processing() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            error: None,
            processing: true,
        }
    }

    fn requests(&self) -> Vec<PaymentRefundExecutionRequest> {
        self.requests.lock().expect("refund lock").clone()
    }
}

impl PaymentRefundExecutorPort for MockPaymentRefundExecutorPort {
    fn execute_provider_refund<'a>(
        &'a self,
        request: PaymentRefundExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        self.requests.lock().expect("refund lock").push(request);
        Box::pin(async move {
            if let Some(error) = self.error.clone() {
                return Err(error);
            }
            Ok(PaymentExecutorOutcome {
                accepted: true,
                replayed: false,
                provider_reference_id: Some("provider-refund-1".to_owned()),
                status: if self.processing {
                    "processing".to_owned()
                } else {
                    "succeeded".to_owned()
                },
            })
        })
    }
}

#[derive(Default)]
struct MockPaymentPayoutExecutorPort {
    requests: Mutex<Vec<PaymentPayoutExecutionRequest>>,
    status: Option<&'static str>,
}

impl MockPaymentPayoutExecutorPort {
    fn with_status(status: &'static str) -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            status: Some(status),
        }
    }

    fn requests(&self) -> Vec<PaymentPayoutExecutionRequest> {
        self.requests.lock().expect("payout lock").clone()
    }
}

impl PaymentPayoutExecutorPort for MockPaymentPayoutExecutorPort {
    fn execute_provider_payout<'a>(
        &'a self,
        request: PaymentPayoutExecutionRequest,
    ) -> AccountValueFuture<'a, PaymentExecutorOutcome> {
        self.requests.lock().expect("payout lock").push(request);
        Box::pin(async {
            Ok(PaymentExecutorOutcome {
                accepted: true,
                replayed: false,
                provider_reference_id: Some("provider-payout-1".to_owned()),
                status: self.status.unwrap_or("succeeded").to_owned(),
            })
        })
    }
}

fn review_command(
    subject: AccountValueOrderSubject,
    request_id: &str,
    action: AccountValueRequestReviewAction,
) -> ReviewAccountValueRequestCommand {
    ReviewAccountValueRequestCommand::new(
        "tenant-1",
        Some("org-1"),
        subject,
        request_id,
        action,
        Some("business-review"),
        Some("reviewed"),
        "review-request-no",
        &format!("review:{request_id}:{}", action.as_str()),
    )
    .expect("review command")
}

fn request_view(
    request_id: &str,
    original_order_id: Option<&str>,
    subject: AccountValueOrderSubject,
    target_asset: AccountValueAssetCode,
    account_amount: &str,
    account_unit_code: &str,
    status: &str,
) -> AccountValueRequestView {
    AccountValueRequestView::new(
        request_id,
        request_id,
        original_order_id,
        "user-1",
        subject,
        target_asset,
        CommerceMoney::new(account_amount).expect("amount"),
        account_unit_code,
        status,
        None,
        "2026-07-08 00:00:00",
        "2026-07-08 00:00:00",
    )
    .expect("request view")
}

trait RequestProviderAmountExt {
    fn with_provider_amount(self, amount: &str, currency_code: &str) -> Self;
}

impl RequestProviderAmountExt for AccountValueRequestView {
    fn with_provider_amount(mut self, amount: &str, currency_code: &str) -> Self {
        self.provider_amount = Some(CommerceMoney::new(amount).expect("provider amount"));
        self.provider_currency_code = Some(currency_code.to_owned());
        self
    }
}

#[derive(Default)]
struct NoopPhysicalInventoryPort;

impl PhysicalInventoryReservationPort for NoopPhysicalInventoryPort {
    fn reserve_physical_order_inventory<'a>(
        &'a self,
        _request: ReservePhysicalOrderInventoryRequest,
    ) -> PhysicalPurchaseFuture<'a, PhysicalInventoryMutationOutcome> {
        Box::pin(async move {
            Ok(PhysicalInventoryMutationOutcome {
                accepted: true,
                replayed: true,
            })
        })
    }

    fn release_physical_order_inventory<'a>(
        &'a self,
        _request: ReleasePhysicalOrderInventoryRequest,
    ) -> PhysicalPurchaseFuture<'a, PhysicalInventoryMutationOutcome> {
        Box::pin(async move {
            Ok(PhysicalInventoryMutationOutcome {
                accepted: true,
                replayed: true,
            })
        })
    }

    fn restock_consumed_order_inventory<'a>(
        &'a self,
        _request: ReleasePhysicalOrderInventoryRequest,
    ) -> PhysicalPurchaseFuture<'a, PhysicalInventoryMutationOutcome> {
        Box::pin(async move {
            Ok(PhysicalInventoryMutationOutcome {
                accepted: true,
                replayed: true,
            })
        })
    }

    fn sweep_expired_inventory_reservations<'a>(
        &'a self,
        _limit: i64,
    ) -> PhysicalPurchaseFuture<'a, i64> {
        Box::pin(async move { Ok(0) })
    }
}
