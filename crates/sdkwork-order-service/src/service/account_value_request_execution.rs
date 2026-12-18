use sdkwork_contract_service::{CommerceLedgerBusinessType, CommerceMoney, CommerceServiceError};

use crate::{
    coupon_redemption_reversal_idempotency_key, coupon_reversal_ledger_idempotency_key,
    membership_coupon_subscription_revoke_idempotency_key,
    physical_inventory_release_idempotency_key, refund_account_hold_idempotency_key,
    refund_payment_execution_idempotency_key, withdrawal_account_hold_idempotency_key,
    withdrawal_payment_execution_idempotency_key, AccountValueAssetCode, AccountValueLedgerCommand,
    AccountValueLedgerOutcome, AccountValueLedgerPort, AccountValueOrderSubject,
    AccountValueRequestExecutionStore, AccountValueRequestReviewAction,
    AccountValueRequestStatusCommand, AccountValueRequestView, CouponEntitlementRefundReversal,
    CouponRedemptionReversalOutcome, CouponRedemptionReversalPort, CouponRedemptionReversalRequest,
    CouponSubscriptionRevokePort, CouponSubscriptionRevokeRequest,
    EntitlementRefundProgressCommand, MembershipSeatShrinkRefundBasis,
    MembershipSeatShrinkRefundBeginCommand, MembershipSeatShrinkRefundOutcomeCommand,
    MembershipSeatShrinkRefundSettlementCommand, PaymentExecutorOutcome,
    PaymentPayoutExecutionRequest, PaymentPayoutExecutorPort, PaymentRefundExecutionRequest,
    PaymentRefundExecutorPort, PaymentRefundPurpose, PhysicalInventoryReservationPort,
    ReleasePhysicalOrderInventoryRequest, ReviewAccountValueRequestCommand,
};

#[allow(clippy::too_many_arguments)]
pub async fn execute_account_value_request_review<S, L, R, P, I, M, C, V>(
    store: &S,
    ledger_port: &L,
    refund_executor: &R,
    payout_executor: &P,
    inventory: &I,
    membership_refund: &M,
    coupon_reversal: &C,
    coupon_subscription_revoke: &V,
    command: ReviewAccountValueRequestCommand,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
    R: PaymentRefundExecutorPort + ?Sized,
    P: PaymentPayoutExecutorPort + ?Sized,
    I: PhysicalInventoryReservationPort + ?Sized,
    M: crate::MembershipPurchaseRefundPort + ?Sized,
    C: CouponRedemptionReversalPort + ?Sized,
    V: CouponSubscriptionRevokePort + ?Sized,
{
    let Some(request) = store
        .load_account_value_request_for_execution(&command)
        .await?
    else {
        return Err(CommerceServiceError::not_found(
            "account value request was not found",
        ));
    };

    if command.action == AccountValueRequestReviewAction::Reject {
        if matches!(request.status.as_str(), "refunded" | "paid_out") {
            return Err(CommerceServiceError::invalid_state(
                "a completed account value request cannot be rejected",
            ));
        }
        if let Some(hold_id) = request.account_effect_reference_id.as_deref() {
            release_account_hold(ledger_port, &command, &request, hold_id).await?;
        }
        return mark_request_status(store, &command, "rejected", None, None).await;
    }

    match command.subject {
        AccountValueOrderSubject::RefundRequest => {
            execute_refund_request(
                store,
                ledger_port,
                refund_executor,
                membership_refund,
                inventory,
                coupon_reversal,
                coupon_subscription_revoke,
                command,
                request,
            )
            .await
        }
        AccountValueOrderSubject::CashWithdrawal => {
            execute_withdrawal_request(store, ledger_port, payout_executor, command, request).await
        }
        _ => Err(CommerceServiceError::validation(
            "unsupported account value request subject",
        )),
    }
}

async fn execute_refund_request<S, L, R, M, I, C, V>(
    store: &S,
    ledger_port: &L,
    refund_executor: &R,
    membership_refund: &M,
    inventory: &I,
    coupon_reversal: &C,
    coupon_subscription_revoke: &V,
    command: ReviewAccountValueRequestCommand,
    request: AccountValueRequestView,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
    R: PaymentRefundExecutorPort + ?Sized,
    M: crate::MembershipPurchaseRefundPort + ?Sized,
    I: PhysicalInventoryReservationPort + ?Sized,
    C: CouponRedemptionReversalPort + ?Sized,
    V: CouponSubscriptionRevokePort + ?Sized,
{
    if request.status == "refunded" {
        return Ok(request);
    }
    // Dedicated seat-shrink partial refunds carry their own frozen quote and
    // obligation. They must never fall into the full-purchase entitlement check
    // (which demands the whole paid amount and compensates the entitlement).
    if let Some(basis) = store
        .load_membership_seat_shrink_refund_basis(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &request.request_id,
        )
        .await?
    {
        return execute_membership_seat_shrink_refund(
            store,
            refund_executor,
            command,
            request,
            basis,
        )
        .await;
    }
    let original_order_id = request.original_order_id.clone().ok_or_else(|| {
        CommerceServiceError::validation("refund request requires original_order_id")
    })?;
    match store
        .load_original_order_refund_basis(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &original_order_id,
        )
        .await?
    {
        crate::OriginalOrderRefundBasis::CouponGrantedSubscription(basis) => {
            execute_coupon_granted_subscription_refund(
                store,
                ledger_port,
                refund_executor,
                coupon_reversal,
                coupon_subscription_revoke,
                command,
                request,
                &original_order_id,
                basis,
            )
            .await
        }
        crate::OriginalOrderRefundBasis::PaidMembership(basis) => {
            execute_entitlement_refund(
                store,
                refund_executor,
                membership_refund,
                command,
                request,
                &original_order_id,
                basis,
            )
            .await
        }
        crate::OriginalOrderRefundBasis::None => {
            execute_account_asset_refund_request(
                store,
                ledger_port,
                refund_executor,
                inventory,
                command,
                request,
                &original_order_id,
            )
            .await
        }
    }
}

/// Executes the dedicated team seat-shrink partial refund.
///
/// The membership owner already committed the irreversible shrink; this branch
/// only settles the frozen partial-refund quote. It re-uses the deterministic
/// refund-request identity and PSP idempotency key on every retry, and never
/// calls the full-purchase membership compensation port.
#[allow(clippy::too_many_arguments)]
async fn execute_membership_seat_shrink_refund<S, R>(
    store: &S,
    refund_executor: &R,
    command: ReviewAccountValueRequestCommand,
    request: AccountValueRequestView,
    basis: MembershipSeatShrinkRefundBasis,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    R: PaymentRefundExecutorPort + ?Sized,
{
    if request.status == "refunded" {
        return Ok(request);
    }
    if request.target_asset != AccountValueAssetCode::Subscription {
        return Err(CommerceServiceError::validation(
            "membership seat shrink refunds must target the subscription asset",
        ));
    }
    if basis.shrink_status != "refund_obligation_pending" {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund requires a committed membership shrink receipt",
        ));
    }
    if basis
        .membership_shrink_id
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .is_empty()
    {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund requires the membership shrink receipt id",
        ));
    }
    if basis.quoted_refund_minor <= 0
        || basis.captured_amount_minor <= 0
        || !basis
            .captured_currency_code
            .eq_ignore_ascii_case(&basis.currency_code)
        || !basis
            .currency_code
            .eq_ignore_ascii_case(&request.currency_code)
    {
        return Err(CommerceServiceError::conflict(
            "membership seat shrink refund evidence does not match the frozen quote",
        ));
    }
    let quoted = CommerceMoney::new(&basis.quoted_refund_minor.to_string())
        .map_err(CommerceServiceError::storage)?;
    if request.amount != quoted
        || request.provider_execution_amount() != quoted
        || !request
            .provider_execution_currency_code()
            .eq_ignore_ascii_case(&basis.currency_code)
    {
        return Err(CommerceServiceError::conflict(
            "membership seat shrink refund must equal the frozen partial-refund quote",
        ));
    }
    if basis.psp_idempotency_key != refund_payment_execution_idempotency_key(&request.request_id) {
        return Err(CommerceServiceError::invalid_state(
            "membership seat shrink refund PSP idempotency key is not deterministic",
        ));
    }
    if basis.obligation_status == "completed" {
        // The obligation already settled (for example a settlement crash after
        // the obligation write). Only finalize the same refund identity.
        let refund_reference = basis
            .psp_refund_reference
            .clone()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                CommerceServiceError::storage(
                    "completed membership seat shrink obligation has no provider refund reference",
                )
            })?;
        return store
            .settle_membership_seat_shrink_refund(MembershipSeatShrinkRefundSettlementCommand {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                request_id: request.request_id.clone(),
                owner_user_id: request.owner_user_id.clone(),
                source_order_id: basis.source_order_id.clone(),
                provider_reference_id: refund_reference,
                request_no: request.request_no.clone(),
                idempotency_key: command.idempotency_key.clone(),
            })
            .await;
    }
    if !matches!(
        basis.obligation_status.as_str(),
        "pending_psp" | "submitted" | "failed"
    ) {
        return Err(CommerceServiceError::invalid_state(format!(
            "membership seat shrink refund obligation status {} cannot be executed",
            basis.obligation_status
        )));
    }
    let begun = store
        .begin_membership_seat_shrink_refund_execution(MembershipSeatShrinkRefundBeginCommand {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            request_id: request.request_id.clone(),
            request_no: request.request_no.clone(),
            idempotency_key: command.idempotency_key.clone(),
        })
        .await?;
    if begun.status == "refunded" {
        return Ok(begun);
    }
    let provider_outcome = match refund_executor
        .execute_provider_refund(PaymentRefundExecutionRequest {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            owner_user_id: request.owner_user_id.clone(),
            refund_request_id: request.request_id.clone(),
            original_order_id: basis.source_order_id.clone(),
            payment_attempt_id: Some(basis.payment_attempt_id.clone()),
            purpose: PaymentRefundPurpose::MembershipSeatShrink,
            amount: quoted,
            currency_code: basis.currency_code.clone(),
            request_no: request.request_no.clone(),
            idempotency_key: basis.psp_idempotency_key.clone(),
        })
        .await
    {
        Ok(outcome) => outcome,
        Err(error) if provider_execution_error_is_deterministic(&error) => {
            store
                .record_membership_seat_shrink_refund_outcome(
                    MembershipSeatShrinkRefundOutcomeCommand {
                        tenant_id: command.tenant_id.clone(),
                        organization_id: command.organization_id.clone(),
                        request_id: request.request_id.clone(),
                        outcome: "failed".to_owned(),
                        provider_reference_id: None,
                        failure_message: Some(
                            error.message().chars().take(1000).collect::<String>(),
                        ),
                    },
                )
                .await?;
            return Err(error);
        }
        Err(error) => return Err(error),
    };
    match provider_refund_outcome_class(&provider_outcome.status) {
        ProviderRefundOutcomeClass::Succeeded => {
            let refund_id = provider_outcome
                .provider_reference_id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    CommerceServiceError::storage(
                        "provider partial refund succeeded without a refund reference",
                    )
                })?;
            store
                .settle_membership_seat_shrink_refund(MembershipSeatShrinkRefundSettlementCommand {
                    tenant_id: command.tenant_id.clone(),
                    organization_id: command.organization_id.clone(),
                    request_id: request.request_id.clone(),
                    owner_user_id: request.owner_user_id.clone(),
                    source_order_id: basis.source_order_id.clone(),
                    provider_reference_id: refund_id,
                    request_no: request.request_no.clone(),
                    idempotency_key: command.idempotency_key.clone(),
                })
                .await
        }
        ProviderRefundOutcomeClass::Processing => {
            store
                .record_membership_seat_shrink_refund_outcome(
                    MembershipSeatShrinkRefundOutcomeCommand {
                        tenant_id: command.tenant_id.clone(),
                        organization_id: command.organization_id.clone(),
                        request_id: request.request_id.clone(),
                        outcome: "submitted".to_owned(),
                        provider_reference_id: provider_outcome.provider_reference_id.clone(),
                        failure_message: None,
                    },
                )
                .await
        }
        ProviderRefundOutcomeClass::Failed => {
            store
                .record_membership_seat_shrink_refund_outcome(
                    MembershipSeatShrinkRefundOutcomeCommand {
                        tenant_id: command.tenant_id.clone(),
                        organization_id: command.organization_id.clone(),
                        request_id: request.request_id.clone(),
                        outcome: "failed".to_owned(),
                        provider_reference_id: provider_outcome.provider_reference_id.clone(),
                        failure_message: Some(
                            "provider reported the membership seat shrink partial refund as failed"
                                .to_owned(),
                        ),
                    },
                )
                .await
        }
        ProviderRefundOutcomeClass::Unknown => Err(CommerceServiceError::conflict(
            "payment refund executor returned an unsupported status",
        )),
    }
}

/// Settles a refund of an account-value asset (points, Token Bank, cash): the
/// amount is held in the account ledger, refunded by the provider, and the hold
/// is settled once the money left.
#[allow(clippy::too_many_arguments)]
async fn execute_account_asset_refund_request<S, L, R, I>(
    store: &S,
    ledger_port: &L,
    refund_executor: &R,
    inventory: &I,
    command: ReviewAccountValueRequestCommand,
    request: AccountValueRequestView,
    original_order_id: &str,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
    R: PaymentRefundExecutorPort + ?Sized,
    I: PhysicalInventoryReservationPort + ?Sized,
{
    if request.target_asset == AccountValueAssetCode::Subscription {
        return Err(CommerceServiceError::validation(
            "a subscription refund request requires a membership/subscription order",
        ));
    }
    let hold_id = ensure_account_hold(
        store,
        ledger_port,
        &command,
        &request,
        "account_reversal_held",
        &refund_account_hold_idempotency_key(&request.request_id),
    )
    .await?;

    mark_request_status(
        store,
        &command,
        "provider_refund_processing",
        None,
        Some(&hold_id),
    )
    .await?;

    let provider_outcome = match refund_executor
        .execute_provider_refund(PaymentRefundExecutionRequest {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            owner_user_id: request.owner_user_id.clone(),
            refund_request_id: request.request_id.clone(),
            original_order_id: original_order_id.to_owned(),
            payment_attempt_id: None,
            purpose: PaymentRefundPurpose::OrderRefund,
            amount: request.provider_execution_amount(),
            currency_code: request.provider_execution_currency_code().to_owned(),
            request_no: command.request_no.clone(),
            idempotency_key: refund_payment_execution_idempotency_key(&request.request_id),
        })
        .await
    {
        Ok(outcome) => outcome,
        Err(error) if provider_execution_error_is_deterministic(&error) => {
            release_account_hold(ledger_port, &command, &request, &hold_id).await?;
            mark_request_status(
                store,
                &command,
                "provider_refund_failed",
                None,
                Some(&hold_id),
            )
            .await?;
            return Err(error);
        }
        Err(error) => return Err(error),
    };

    match provider_refund_outcome_class(&provider_outcome.status) {
        ProviderRefundOutcomeClass::Succeeded => {
            settle_account_hold(ledger_port, &command, &request, &hold_id).await?;
            let view = mark_final_provider_status(
                store,
                &command,
                &provider_outcome,
                "refunded",
                &hold_id,
            )
            .await?;
            // Keep the owner order in sync with the real refund lifecycle so
            // order views expose `refund_status = refunded`.
            if let Err(error) = store
                .mark_owner_order_refunded(
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &request.owner_user_id,
                    original_order_id,
                    "refunded",
                )
                .await
            {
                tracing::warn!(
                    target = "order.refund",
                    order_id = original_order_id,
                    error = ?error,
                    "failed to sync refunded status on owner order"
                );
            }
            // Physical orders refunded before shipment still hold an
            // inventory reservation; release it once the money is back.
            // Idempotent release semantics make this safe for virtual and
            // already-shipped orders (no reservation / consumed rows are
            // skipped), so no order-type lookup is required.
            if let Err(error) = inventory
                .release_physical_order_inventory(ReleasePhysicalOrderInventoryRequest {
                    tenant_id: command.tenant_id.clone(),
                    order_id: original_order_id.to_owned(),
                    reason_code: "refund".to_owned(),
                    request_no: format!("refund-{}", request.request_id),
                    idempotency_key: physical_inventory_release_idempotency_key(original_order_id),
                })
                .await
            {
                tracing::warn!(
                    target = "order.refund",
                    order_id = original_order_id,
                    error = ?error,
                    "failed to release physical inventory after refund"
                );
            }
            Ok(view)
        }
        ProviderRefundOutcomeClass::Processing => {
            mark_final_provider_status(
                store,
                &command,
                &provider_outcome,
                "provider_refund_processing",
                &hold_id,
            )
            .await
        }
        ProviderRefundOutcomeClass::Failed => {
            release_account_hold(ledger_port, &command, &request, &hold_id).await?;
            mark_final_provider_status(
                store,
                &command,
                &provider_outcome,
                "provider_refund_failed",
                &hold_id,
            )
            .await
        }
        ProviderRefundOutcomeClass::Unknown => Err(CommerceServiceError::conflict(
            "payment refund executor returned an unsupported status",
        )),
    }
}

/// Settles a refund of a membership/subscription entitlement.
///
/// The captured paid amount is validated before any money moves (the
/// membership owner compares it exactly too), the provider refund runs first,
/// and the entitlement is compensated only after the provider refund
/// succeeded. The compensation carries the PSP-webhook identity
/// (`membership-refund:{refundId}` over the linked merchant refund number), so
/// a webhook that races this path is a membership-owned replay, and the
/// refund-request/owner-order/audit transition is written in one transaction.
#[allow(clippy::too_many_arguments)]
async fn execute_entitlement_refund<S, R, M>(
    store: &S,
    refund_executor: &R,
    membership_refund: &M,
    command: ReviewAccountValueRequestCommand,
    request: AccountValueRequestView,
    original_order_id: &str,
    basis: crate::EntitlementRefundBasis,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    R: PaymentRefundExecutorPort + ?Sized,
    M: crate::MembershipPurchaseRefundPort + ?Sized,
{
    if request.target_asset != AccountValueAssetCode::Subscription {
        return Err(CommerceServiceError::validation(
            "membership refund requests must target the subscription asset",
        ));
    }
    let paid_amount = CommerceMoney::new(&basis.paid_amount.to_string())
        .map_err(CommerceServiceError::storage)?;
    if request.provider_execution_amount() != paid_amount {
        return Err(CommerceServiceError::conflict(
            "membership refund must equal the captured paid order amount",
        ));
    }
    if !request
        .provider_execution_currency_code()
        .eq_ignore_ascii_case(&basis.currency_code)
    {
        return Err(CommerceServiceError::conflict(
            "membership refund currency must match the captured paid order currency",
        ));
    }

    // The entitlement is not an account-value asset: no account hold exists to
    // place or settle. The request only tracks the provider refund lifecycle.
    mark_request_status(store, &command, "provider_refund_processing", None, None).await?;

    let provider_outcome = match refund_executor
        .execute_provider_refund(PaymentRefundExecutionRequest {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            owner_user_id: request.owner_user_id.clone(),
            refund_request_id: request.request_id.clone(),
            original_order_id: original_order_id.to_owned(),
            payment_attempt_id: None,
            purpose: PaymentRefundPurpose::OrderRefund,
            amount: request.provider_execution_amount(),
            currency_code: request.provider_execution_currency_code().to_owned(),
            request_no: command.request_no.clone(),
            idempotency_key: refund_payment_execution_idempotency_key(&request.request_id),
        })
        .await
    {
        Ok(outcome) => outcome,
        Err(error) if provider_execution_error_is_deterministic(&error) => {
            mark_request_status(store, &command, "provider_refund_failed", None, None).await?;
            return Err(error);
        }
        Err(error) => return Err(error),
    };

    match provider_refund_outcome_class(&provider_outcome.status) {
        ProviderRefundOutcomeClass::Succeeded => {
            let refund_id = provider_outcome
                .provider_reference_id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    CommerceServiceError::storage(
                        "provider refund succeeded without a refund reference",
                    )
                })?;
            let refund_no = store
                .load_linked_refund_number(
                    &command.tenant_id,
                    command.organization_id.as_deref(),
                    &request.request_id,
                )
                .await?;
            let compensation = membership_refund
                .compensate_paid_purchase(crate::MembershipPurchaseRefundCommand {
                    subject: crate::MembershipPurchaseRefundSubject {
                        tenant_id: command.tenant_id.clone(),
                        organization_id: command.organization_id.clone(),
                        owner_user_id: request.owner_user_id.clone(),
                    },
                    refund_id: refund_id.clone(),
                    refund_no: refund_no.clone(),
                    order_id: original_order_id.to_owned(),
                    amount: basis.paid_amount,
                    currency_code: basis.currency_code.clone(),
                    request_no: refund_no,
                    idempotency_key: format!("membership-refund:{refund_id}"),
                })
                .await?;
            if !compensation.accepted {
                return Err(CommerceServiceError::invalid_state(
                    "membership refund compensation was not accepted",
                ));
            }
            // The request stays in-flight until this terminal transition commits;
            // a failure here leaves a replayable request whose retry hits the
            // membership receipt as a replay instead of a second compensation.
            store
                .settle_entitlement_refund(crate::EntitlementRefundSettlementCommand {
                    tenant_id: command.tenant_id.clone(),
                    organization_id: command.organization_id.clone(),
                    request_id: request.request_id.clone(),
                    original_order_id: original_order_id.to_owned(),
                    owner_user_id: request.owner_user_id.clone(),
                    provider_reference_id: refund_id,
                    reason_code: command.reason_code.clone(),
                    review_comment: command.review_comment.clone(),
                    request_no: command.request_no.clone(),
                    idempotency_key: command.idempotency_key.clone(),
                    coupon_reversal: None,
                })
                .await
        }
        ProviderRefundOutcomeClass::Processing => {
            mark_request_status(
                store,
                &command,
                "provider_refund_processing",
                provider_outcome.provider_reference_id.as_deref(),
                None,
            )
            .await
        }
        ProviderRefundOutcomeClass::Failed => {
            mark_request_status(
                store,
                &command,
                "provider_refund_failed",
                provider_outcome.provider_reference_id.as_deref(),
                None,
            )
            .await
        }
        ProviderRefundOutcomeClass::Unknown => Err(CommerceServiceError::conflict(
            "payment refund executor returned an unsupported status",
        )),
    }
}

/// Settles a refund of a coupon-granted membership subscription.
///
/// A coupon redemption order captures no money: the coupon grants the
/// subscription itself. Refunding it therefore withdraws the entitlement rather
/// than moving provider money, and the three owning-module steps run in order:
///
/// 1. reverse the promotion coupon-code redemption (restores/voids the wallet
///    coupon and its counters);
/// 2. reverse an order-side asset credit when the coupon benefit credited one
///    (a subscription benefit credits only the membership module, so this is a
///    no-op for the normal coupon-granted subscription);
/// 3. revoke the membership coupon subscription and exactly its grants.
///
/// Every step is idempotent on the same refund identity, so a crash or a
/// retried approval resumes instead of applying twice. A failure after an
/// earlier step committed leaves the request in `provider_refund_processing`,
/// records the applied facts in the order audit payload, and returns the error
/// so the existing retry path resumes.
#[allow(clippy::too_many_arguments)]
async fn execute_coupon_granted_subscription_refund<S, L, R, C, V>(
    store: &S,
    ledger_port: &L,
    refund_executor: &R,
    coupon_reversal: &C,
    coupon_subscription_revoke: &V,
    command: ReviewAccountValueRequestCommand,
    request: AccountValueRequestView,
    original_order_id: &str,
    basis: crate::EntitlementRefundBasis,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
    R: PaymentRefundExecutorPort + ?Sized,
    C: CouponRedemptionReversalPort + ?Sized,
    V: CouponSubscriptionRevokePort + ?Sized,
{
    if request.target_asset != AccountValueAssetCode::Subscription {
        return Err(CommerceServiceError::validation(
            "coupon-granted subscription refunds must target the subscription asset",
        ));
    }
    let captured_amount = CommerceMoney::new(&basis.paid_amount.to_string())
        .map_err(CommerceServiceError::storage)?;
    if request.provider_execution_amount() != captured_amount {
        return Err(CommerceServiceError::conflict(
            "coupon-granted subscription refund must equal the captured order amount",
        ));
    }
    if !request
        .provider_execution_currency_code()
        .eq_ignore_ascii_case(&basis.currency_code)
    {
        return Err(CommerceServiceError::conflict(
            "coupon-granted subscription refund currency must match the captured order currency",
        ));
    }
    // The owning-module audit rows point at the order that granted the
    // entitlement; the review request number is only a fallback for legacy
    // orders that did not record one.
    let order_request_no = store
        .load_original_order_request_no(
            &command.tenant_id,
            command.organization_id.as_deref(),
            original_order_id,
        )
        .await?
        .unwrap_or_else(|| command.request_no.clone());

    mark_request_status(store, &command, "provider_refund_processing", None, None).await?;

    // A coupon-granted order captured no money; only an order that did capture
    // money needs a provider refund before the entitlement is withdrawn.
    let refund_id = if basis.paid_amount > 0 {
        let provider_outcome = match refund_executor
            .execute_provider_refund(PaymentRefundExecutionRequest {
                tenant_id: command.tenant_id.clone(),
                organization_id: command.organization_id.clone(),
                owner_user_id: request.owner_user_id.clone(),
                refund_request_id: request.request_id.clone(),
                original_order_id: original_order_id.to_owned(),
                payment_attempt_id: None,
                purpose: PaymentRefundPurpose::OrderRefund,
                amount: request.provider_execution_amount(),
                currency_code: request.provider_execution_currency_code().to_owned(),
                request_no: command.request_no.clone(),
                idempotency_key: refund_payment_execution_idempotency_key(&request.request_id),
            })
            .await
        {
            Ok(outcome) => outcome,
            Err(error) if provider_execution_error_is_deterministic(&error) => {
                mark_request_status(store, &command, "provider_refund_failed", None, None).await?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        match provider_refund_outcome_class(&provider_outcome.status) {
            ProviderRefundOutcomeClass::Succeeded => provider_outcome
                .provider_reference_id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    CommerceServiceError::storage(
                        "provider refund succeeded without a refund reference",
                    )
                })?,
            ProviderRefundOutcomeClass::Processing => {
                return mark_request_status(
                    store,
                    &command,
                    "provider_refund_processing",
                    provider_outcome.provider_reference_id.as_deref(),
                    None,
                )
                .await;
            }
            ProviderRefundOutcomeClass::Failed => {
                return mark_request_status(
                    store,
                    &command,
                    "provider_refund_failed",
                    provider_outcome.provider_reference_id.as_deref(),
                    None,
                )
                .await;
            }
            ProviderRefundOutcomeClass::Unknown => {
                return Err(CommerceServiceError::conflict(
                    "payment refund executor returned an unsupported status",
                ));
            }
        }
    } else {
        // No money moved: the refund request is the stable refund identity the
        // coupon/subscription reversals and the terminal settlement use.
        request.request_id.clone()
    };

    let reversal = coupon_reversal
        .reverse_coupon_redemption(CouponRedemptionReversalRequest {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            owner_user_id: request.owner_user_id.clone(),
            order_id: original_order_id.to_owned(),
            user_coupon_id: None,
            request_no: order_request_no.clone(),
            idempotency_key: coupon_redemption_reversal_idempotency_key(&refund_id),
            reason: Some(coupon_refund_reason(&command)),
        })
        .await?;

    let mut facts = CouponEntitlementRefundReversal {
        user_coupon_id: reversal.user_coupon_id.clone(),
        coupon_code: reversal.coupon_code.clone(),
        restored_status: reversal.restored_status.clone(),
        restored_quantity: reversal.restored_quantity,
        reversal_replayed: reversal.replayed,
        asset_reversed: false,
        subscription_id: String::new(),
        revoked_grant_count: 0,
        revoke_replayed: false,
    };

    // The coupon fulfilment credited the order's account ledger only for asset
    // coupons. A subscription benefit credits the membership module, so the
    // reversal outcome reports no order-side credit and nothing is debited here.
    if let Some((asset, amount, currency_code)) = coupon_asset_credit(&reversal)? {
        if let Err(error) = reverse_coupon_asset_credit(
            ledger_port,
            &command,
            &request,
            original_order_id,
            &refund_id,
            asset,
            &amount,
            &currency_code,
        )
        .await
        {
            record_coupon_refund_progress(
                store,
                &command,
                &request,
                original_order_id,
                "coupon_asset_reversal_failed",
                Some(&facts),
                &error,
            )
            .await;
            return Err(error);
        }
        facts.asset_reversed = true;
    }

    let revoke = match coupon_subscription_revoke
        .revoke_coupon_subscription(CouponSubscriptionRevokeRequest {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            owner_user_id: request.owner_user_id.clone(),
            order_id: original_order_id.to_owned(),
            request_no: order_request_no.clone(),
            idempotency_key: membership_coupon_subscription_revoke_idempotency_key(&refund_id),
            reason: coupon_refund_reason(&command),
        })
        .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            record_coupon_refund_progress(
                store,
                &command,
                &request,
                original_order_id,
                "membership_coupon_revoke_failed",
                Some(&facts),
                &error,
            )
            .await;
            return Err(error);
        }
    };
    if !revoke.accepted {
        let error = CommerceServiceError::invalid_state(
            "membership coupon subscription revoke was not accepted",
        );
        record_coupon_refund_progress(
            store,
            &command,
            &request,
            original_order_id,
            "membership_coupon_revoke_rejected",
            Some(&facts),
            &error,
        )
        .await;
        return Err(error);
    }
    facts.subscription_id = revoke.subscription_id;
    facts.revoked_grant_count = revoke.revoked_grant_count;
    facts.revoke_replayed = revoke.replayed;

    // The coupon reversal, the subscription revoke and the terminal
    // refund-request/owner-order/audit transition are each idempotent; the
    // settlement writes the last group in one transaction.
    store
        .settle_entitlement_refund(crate::EntitlementRefundSettlementCommand {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            request_id: request.request_id.clone(),
            original_order_id: original_order_id.to_owned(),
            owner_user_id: request.owner_user_id.clone(),
            provider_reference_id: refund_id,
            reason_code: command.reason_code.clone(),
            review_comment: command.review_comment.clone(),
            request_no: command.request_no.clone(),
            idempotency_key: command.idempotency_key.clone(),
            coupon_reversal: Some(facts),
        })
        .await
}

/// Mirrors the owning-module revoke identity onto the order audit reason.
fn coupon_refund_reason(command: &ReviewAccountValueRequestCommand) -> String {
    command
        .review_comment
        .as_deref()
        .or(command.reason_code.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "coupon-granted subscription order refunded".to_owned())
}

/// Order-side asset the coupon fulfilment credited, when it credited one.
///
/// `None` means the benefit was delivered only to the membership module (the
/// normal coupon-granted subscription) and the order ledger must not change.
fn coupon_asset_credit(
    reversal: &CouponRedemptionReversalOutcome,
) -> Result<Option<(AccountValueAssetCode, CommerceMoney, String)>, CommerceServiceError> {
    let Some(asset) = reversal.granted_asset else {
        return Ok(None);
    };
    if asset == AccountValueAssetCode::Subscription {
        return Ok(None);
    }
    let Some(amount) = reversal.granted_amount.as_ref() else {
        return Ok(None);
    };
    if amount.as_str().trim() == "0" {
        return Ok(None);
    }
    let currency_code = reversal
        .granted_currency_code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| asset.default_unit_code().to_owned());
    if currency_code.is_empty() {
        return Err(CommerceServiceError::invalid_state(
            "coupon asset reversal requires the credited asset unit",
        ));
    }
    Ok(Some((asset, amount.clone(), currency_code)))
}

async fn reverse_coupon_asset_credit<L>(
    ledger_port: &L,
    command: &ReviewAccountValueRequestCommand,
    request: &AccountValueRequestView,
    original_order_id: &str,
    refund_id: &str,
    asset: AccountValueAssetCode,
    amount: &CommerceMoney,
    currency_code: &str,
) -> Result<AccountValueLedgerOutcome, CommerceServiceError>
where
    L: AccountValueLedgerPort + ?Sized,
{
    ledger_port
        .apply_account_value_ledger_command(AccountValueLedgerCommand::reversal(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &request.owner_user_id,
            asset,
            amount.clone(),
            currency_code,
            command.subject.compensation_business_type(asset),
            original_order_id,
            &format!("{}:coupon-reversal", command.request_no),
            &coupon_reversal_ledger_idempotency_key(refund_id),
        )?)
        .await
}

/// Best-effort partial-progress audit; the refund stays fail-closed regardless.
async fn record_coupon_refund_progress<S>(
    store: &S,
    command: &ReviewAccountValueRequestCommand,
    request: &AccountValueRequestView,
    original_order_id: &str,
    stage: &str,
    facts: Option<&CouponEntitlementRefundReversal>,
    failure: &CommerceServiceError,
) where
    S: AccountValueRequestExecutionStore + ?Sized,
{
    let progress = EntitlementRefundProgressCommand {
        tenant_id: command.tenant_id.clone(),
        organization_id: command.organization_id.clone(),
        request_id: request.request_id.clone(),
        original_order_id: original_order_id.to_owned(),
        owner_user_id: request.owner_user_id.clone(),
        stage: stage.to_owned(),
        coupon_reversal: facts.cloned(),
        failure_message: Some(failure.message().to_owned()),
        request_no: command.request_no.clone(),
        idempotency_key: command.idempotency_key.clone(),
    };
    if let Err(error) = store.record_entitlement_refund_progress(progress).await {
        tracing::warn!(
            target = "order.refund",
            order_id = original_order_id,
            request_id = %request.request_id,
            stage,
            error = ?error,
            "failed to record coupon entitlement refund partial progress"
        );
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProviderRefundOutcomeClass {
    Processing,
    Succeeded,
    Failed,
    Unknown,
}

fn provider_execution_error_is_deterministic(error: &CommerceServiceError) -> bool {
    matches!(
        error.code(),
        "unauthenticated"
            | "unauthorized"
            | "not-found"
            | "conflict"
            | "invalid-state"
            | "validation"
            | "unsupported-capability"
    )
}

fn provider_refund_outcome_class(status: &str) -> ProviderRefundOutcomeClass {
    match status.trim().to_ascii_lowercase().as_str() {
        "submitted" | "pending" | "processing" => ProviderRefundOutcomeClass::Processing,
        "succeeded" | "success" | "refunded" => ProviderRefundOutcomeClass::Succeeded,
        "failed" | "canceled" | "cancelled" => ProviderRefundOutcomeClass::Failed,
        _ => ProviderRefundOutcomeClass::Unknown,
    }
}

async fn execute_withdrawal_request<S, L, P>(
    store: &S,
    ledger_port: &L,
    payout_executor: &P,
    command: ReviewAccountValueRequestCommand,
    request: AccountValueRequestView,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
    P: PaymentPayoutExecutorPort + ?Sized,
{
    if request.status == "paid_out" {
        return Ok(request);
    }
    let hold_id = ensure_account_hold(
        store,
        ledger_port,
        &command,
        &request,
        "account_cash_held",
        &withdrawal_account_hold_idempotency_key(&request.request_id),
    )
    .await?;

    mark_request_status(
        store,
        &command,
        "provider_payout_processing",
        None,
        Some(&hold_id),
    )
    .await?;

    let provider_outcome = match payout_executor
        .execute_provider_payout(PaymentPayoutExecutionRequest {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            withdrawal_request_id: request.request_id.clone(),
            amount: request.provider_execution_amount(),
            currency_code: request.provider_execution_currency_code().to_owned(),
            request_no: command.request_no.clone(),
            idempotency_key: withdrawal_payment_execution_idempotency_key(&request.request_id),
        })
        .await
    {
        Ok(outcome) => outcome,
        Err(error) if provider_execution_error_is_deterministic(&error) => {
            release_account_hold(ledger_port, &command, &request, &hold_id).await?;
            mark_request_status(
                store,
                &command,
                "provider_payout_failed",
                None,
                Some(&hold_id),
            )
            .await?;
            return Err(error);
        }
        Err(error) => return Err(error),
    };

    match provider_refund_outcome_class(&provider_outcome.status) {
        ProviderRefundOutcomeClass::Succeeded => {
            settle_account_hold(ledger_port, &command, &request, &hold_id).await?;
            mark_final_provider_status(store, &command, &provider_outcome, "paid_out", &hold_id)
                .await
        }
        ProviderRefundOutcomeClass::Processing => {
            mark_final_provider_status(
                store,
                &command,
                &provider_outcome,
                "provider_payout_processing",
                &hold_id,
            )
            .await
        }
        ProviderRefundOutcomeClass::Failed => {
            release_account_hold(ledger_port, &command, &request, &hold_id).await?;
            mark_final_provider_status(
                store,
                &command,
                &provider_outcome,
                "provider_payout_failed",
                &hold_id,
            )
            .await
        }
        ProviderRefundOutcomeClass::Unknown => Err(CommerceServiceError::conflict(
            "payment payout executor returned an unsupported status",
        )),
    }
}

async fn ensure_account_hold<S, L>(
    store: &S,
    ledger_port: &L,
    command: &ReviewAccountValueRequestCommand,
    request: &AccountValueRequestView,
    held_status: &str,
    idempotency_key: &str,
) -> Result<String, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
{
    let retry_after_released_hold = matches!(
        request.status.as_str(),
        "provider_refund_failed" | "provider_payout_failed"
    );
    if !retry_after_released_hold {
        if let Some(reference_id) = request.account_effect_reference_id.as_deref() {
            return Ok(reference_id.to_owned());
        }
    }
    let hold_idempotency_key = if retry_after_released_hold {
        format!("{idempotency_key}:retry:{}", command.idempotency_key)
    } else {
        idempotency_key.to_owned()
    };
    let outcome = ledger_port
        .apply_account_value_ledger_command(AccountValueLedgerCommand::hold(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &request.owner_user_id,
            request.target_asset,
            request.amount.clone(),
            &request.currency_code,
            hold_business_type(command.subject, request.target_asset),
            &request.request_id,
            &command.request_no,
            &hold_idempotency_key,
        )?)
        .await?;
    let hold_id = account_effect_reference(&outcome, "account hold")?;
    mark_request_status(store, command, held_status, None, Some(&hold_id)).await?;
    Ok(hold_id)
}

async fn settle_account_hold<L>(
    ledger_port: &L,
    command: &ReviewAccountValueRequestCommand,
    request: &AccountValueRequestView,
    hold_id: &str,
) -> Result<AccountValueLedgerOutcome, CommerceServiceError>
where
    L: AccountValueLedgerPort + ?Sized,
{
    ledger_port
        .apply_account_value_ledger_command(AccountValueLedgerCommand::hold_settle(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &request.owner_user_id,
            request.target_asset,
            request.amount.clone(),
            &request.currency_code,
            settle_business_type(command.subject, request.target_asset),
            hold_id,
            &format!("{}:settle", command.request_no),
            &format!(
                "{}:{hold_id}:settle",
                account_hold_idempotency_key(command.subject, &request.request_id)?
            ),
        )?)
        .await
}

async fn release_account_hold<L>(
    ledger_port: &L,
    command: &ReviewAccountValueRequestCommand,
    request: &AccountValueRequestView,
    hold_id: &str,
) -> Result<AccountValueLedgerOutcome, CommerceServiceError>
where
    L: AccountValueLedgerPort + ?Sized,
{
    ledger_port
        .apply_account_value_ledger_command(AccountValueLedgerCommand::hold_release(
            &command.tenant_id,
            command.organization_id.as_deref(),
            &request.owner_user_id,
            request.target_asset,
            request.amount.clone(),
            &request.currency_code,
            release_business_type(request.target_asset),
            hold_id,
            &format!("{}:release", command.request_no),
            &format!(
                "{}:{hold_id}:release",
                account_hold_idempotency_key(command.subject, &request.request_id)?
            ),
        )?)
        .await
}

async fn mark_final_provider_status<S>(
    store: &S,
    command: &ReviewAccountValueRequestCommand,
    provider_outcome: &PaymentExecutorOutcome,
    status: &str,
    hold_id: &str,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
{
    mark_request_status(
        store,
        command,
        status,
        provider_outcome.provider_reference_id.as_deref(),
        Some(hold_id),
    )
    .await
}

async fn mark_request_status<S>(
    store: &S,
    command: &ReviewAccountValueRequestCommand,
    status: &str,
    provider_reference_id: Option<&str>,
    account_effect_reference_id: Option<&str>,
) -> Result<AccountValueRequestView, CommerceServiceError>
where
    S: AccountValueRequestExecutionStore + ?Sized,
{
    store
        .mark_account_value_request_status(AccountValueRequestStatusCommand {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            subject: command.subject,
            request_id: command.request_id.clone(),
            action: command.action,
            status: status.to_owned(),
            reason_code: command.reason_code.clone(),
            review_comment: command.review_comment.clone(),
            provider_reference_id: provider_reference_id.map(str::to_owned),
            account_effect_reference_id: account_effect_reference_id.map(str::to_owned),
            request_no: command.request_no.clone(),
            idempotency_key: format!("{}:{status}", command.idempotency_key),
        })
        .await
}

fn account_effect_reference(
    outcome: &AccountValueLedgerOutcome,
    effect_name: &str,
) -> Result<String, CommerceServiceError> {
    outcome
        .account_effect_reference_id
        .clone()
        .or_else(|| outcome.ledger_entry_id.clone())
        .ok_or_else(|| {
            CommerceServiceError::invalid_state(format!(
                "{effect_name} command did not return account effect reference id"
            ))
        })
}

fn hold_business_type(
    subject: AccountValueOrderSubject,
    asset: AccountValueAssetCode,
) -> &'static str {
    match (subject, asset) {
        (AccountValueOrderSubject::RefundRequest, AccountValueAssetCode::TokenBank) => {
            CommerceLedgerBusinessType::TOKEN_BANK_HOLD
        }
        (_, AccountValueAssetCode::TokenBank) => CommerceLedgerBusinessType::TOKEN_BANK_HOLD,
        (_, AccountValueAssetCode::Points) => CommerceLedgerBusinessType::POINTS_CLAWBACK,
        (_, AccountValueAssetCode::Subscription) => CommerceLedgerBusinessType::MANUAL_ADJUSTMENT,
        (_, AccountValueAssetCode::Cash) => CommerceLedgerBusinessType::CASH_ADJUSTMENT,
    }
}

fn settle_business_type(
    subject: AccountValueOrderSubject,
    asset: AccountValueAssetCode,
) -> &'static str {
    match subject {
        AccountValueOrderSubject::RefundRequest => subject.compensation_business_type(asset),
        AccountValueOrderSubject::CashWithdrawal => CommerceLedgerBusinessType::CASH_ADJUSTMENT,
        _ => CommerceLedgerBusinessType::MANUAL_ADJUSTMENT,
    }
}

fn release_business_type(asset: AccountValueAssetCode) -> &'static str {
    match asset {
        AccountValueAssetCode::TokenBank => CommerceLedgerBusinessType::TOKEN_BANK_HOLD_RELEASE,
        AccountValueAssetCode::Points => CommerceLedgerBusinessType::POINTS_CLAWBACK,
        AccountValueAssetCode::Subscription => CommerceLedgerBusinessType::MANUAL_ADJUSTMENT,
        AccountValueAssetCode::Cash => CommerceLedgerBusinessType::CASH_ADJUSTMENT,
    }
}

fn account_hold_idempotency_key(
    subject: AccountValueOrderSubject,
    request_id: &str,
) -> Result<String, CommerceServiceError> {
    match subject {
        AccountValueOrderSubject::RefundRequest => {
            Ok(refund_account_hold_idempotency_key(request_id))
        }
        AccountValueOrderSubject::CashWithdrawal => {
            Ok(withdrawal_account_hold_idempotency_key(request_id))
        }
        _ => Err(CommerceServiceError::validation(
            "unsupported account value request subject",
        )),
    }
}

#[allow(dead_code)]
fn require_positive_amount(
    amount: &CommerceMoney,
    field_name: &str,
) -> Result<(), CommerceServiceError> {
    if amount.as_str() == "0" {
        return Err(CommerceServiceError::validation(format!(
            "{field_name} must be greater than zero"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod refund_outcome_tests {
    use super::{provider_refund_outcome_class, ProviderRefundOutcomeClass};

    #[test]
    fn provider_refund_processing_does_not_mean_funds_were_refunded() {
        assert_eq!(
            provider_refund_outcome_class("processing"),
            ProviderRefundOutcomeClass::Processing
        );
        assert_eq!(
            provider_refund_outcome_class("succeeded"),
            ProviderRefundOutcomeClass::Succeeded
        );
        assert_eq!(
            provider_refund_outcome_class("unexpected"),
            ProviderRefundOutcomeClass::Unknown
        );
    }
}
