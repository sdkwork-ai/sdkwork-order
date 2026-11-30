use sdkwork_contract_service::CommerceServiceError;

use crate::{
    AccountValueCreditCompensationClaim, AccountValueCreditIntent, AccountValueCreditRecovery,
    AccountValueFulfillmentContext, AccountValueFulfillmentStore, AccountValueLedgerCommand,
    AccountValueLedgerPort, AccountValueOrderSubject, FulfillAccountValueOrderCommand,
    FulfillAccountValueOrderOutcome,
};

pub async fn fulfill_account_value_order<S, L>(
    store: &S,
    ledger_port: &L,
    command: FulfillAccountValueOrderCommand,
) -> Result<FulfillAccountValueOrderOutcome, CommerceServiceError>
where
    S: AccountValueFulfillmentStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
{
    fulfill_account_value_order_inner(store, ledger_port, command, None).await
}

/// Recovers a stale durable credit intent, compensates it once, and redelivers.
///
/// # Errors
/// Returns a conflict when the intent is fresh or another worker owns its fence.
pub async fn recover_account_value_credit_intent<S, L>(
    store: &S,
    ledger_port: &L,
    command: FulfillAccountValueOrderCommand,
    recovery: AccountValueCreditRecovery,
) -> Result<FulfillAccountValueOrderOutcome, CommerceServiceError>
where
    S: AccountValueFulfillmentStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
{
    fulfill_account_value_order_inner(store, ledger_port, command, Some(recovery)).await
}

async fn fulfill_account_value_order_inner<S, L>(
    store: &S,
    ledger_port: &L,
    command: FulfillAccountValueOrderCommand,
    recover_stale_credit: Option<AccountValueCreditRecovery>,
) -> Result<FulfillAccountValueOrderOutcome, CommerceServiceError>
where
    S: AccountValueFulfillmentStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
{
    let Some(context) = store
        .load_account_value_fulfillment_context(&command)
        .await?
    else {
        return Err(CommerceServiceError::not_found(
            "account value order was not found",
        ));
    };

    let mut context = context;
    if context.already_fulfilled() {
        return Ok(FulfillAccountValueOrderOutcome::replayed(&context));
    }

    context.validate_for_fulfillment()?;
    if matches!(
        context.fulfillment_status.as_str(),
        "credit_started" | "compensating"
    ) {
        if recover_stale_credit.is_none() {
            return Err(CommerceServiceError::conflict(
                "account value credit is owned by another fulfillment worker",
            ));
        };
        if context.credit_intent.is_none() {
            context.credit_intent = Some(initial_credit_intent(&command, &context)?);
        }
        match compensate_account_value_credit(
            store,
            ledger_port,
            &command,
            &context,
            recover_stale_credit.as_ref(),
        )
        .await?
        {
            Some(recovered_context) => context = recovered_context,
            None => return Ok(FulfillAccountValueOrderOutcome::replayed(&context)),
        }
    }
    if context.credit_intent.is_none() {
        context.credit_intent = Some(initial_credit_intent(&command, &context)?);
    }
    store
        .reserve_account_value_fulfillment(&command, &context)
        .await?;
    store
        .mark_account_value_credit_started(&command, &context)
        .await?;

    let credit_command = build_credit_command(&command, &context)?;
    let ledger_outcome = match ledger_port
        .apply_account_value_ledger_command(credit_command.clone())
        .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            let _ = store
                .release_account_value_fulfillment_reservation(&command, &context)
                .await;
            return Err(error);
        }
    };

    match store
        .commit_account_value_fulfillment(command.clone(), &context)
        .await
    {
        Ok(mut outcome) => {
            if !outcome.replayed {
                outcome.replayed = ledger_outcome.replayed;
            }
            Ok(outcome)
        }
        Err(error) => {
            tracing::error!(
                target = "order.account_value_fulfillment",
                order_id = %context.order_id,
                ?error,
                "account value fulfillment commit failed after account ledger credit; compensating"
            );
            if let Err(compensation_error) =
                compensate_account_value_credit(store, ledger_port, &command, &context, None).await
            {
                tracing::error!(
                    target = "order.account_value_fulfillment",
                    order_id = %context.order_id,
                    ?compensation_error,
                    "account value fulfillment compensation failed; durable credit_started stage retained"
                );
            }
            Err(error)
        }
    }
}

async fn compensate_account_value_credit<S, L>(
    store: &S,
    ledger_port: &L,
    command: &FulfillAccountValueOrderCommand,
    context: &AccountValueFulfillmentContext,
    recovery: Option<&AccountValueCreditRecovery>,
) -> Result<Option<AccountValueFulfillmentContext>, CommerceServiceError>
where
    S: AccountValueFulfillmentStore + ?Sized,
    L: AccountValueLedgerPort + ?Sized,
{
    let compensation = build_compensation_command(command, context, recovery)?;
    match store
        .claim_account_value_credit_compensation(command, context, recovery)
        .await?
    {
        AccountValueCreditCompensationClaim::AlreadyFulfilled => return Ok(None),
        AccountValueCreditCompensationClaim::InProgress => {
            return Err(CommerceServiceError::conflict(
                "account value credit compensation is owned by another worker",
            ));
        }
        AccountValueCreditCompensationClaim::Claimed => {}
    }
    ledger_port
        .apply_account_value_ledger_command(compensation)
        .await?;
    let mut recovered_context = context.clone();
    if let Some(recovery) = recovery {
        let intent =
            recovered_context
                .credit_intent
                .get_or_insert_with(|| AccountValueCreditIntent {
                    attempt: 0,
                    request_no: command.request_no.clone(),
                    idempotency_key: String::new(),
                    fencing_key: recovery.fencing_key.clone(),
                });
        intent.fencing_key = recovery.fencing_key.clone();
    }
    Ok(Some(
        store
            .mark_account_value_credit_compensated(command, &recovered_context)
            .await?,
    ))
}

fn initial_credit_intent(
    command: &FulfillAccountValueOrderCommand,
    context: &AccountValueFulfillmentContext,
) -> Result<AccountValueCreditIntent, CommerceServiceError> {
    Ok(AccountValueCreditIntent {
        attempt: 1,
        request_no: command.request_no.clone(),
        idempotency_key: context
            .subject
            .fulfillment_idempotency_key(&context.order_id)?,
        fencing_key: sdkwork_utils_rust::uuid(),
    })
}

pub fn default_fulfill_account_value_order_command(
    subject: AccountValueOrderSubject,
    tenant_id: &str,
    organization_id: Option<&str>,
    owner_user_id: &str,
    order_id: &str,
    request_no: &str,
) -> Result<FulfillAccountValueOrderCommand, CommerceServiceError> {
    FulfillAccountValueOrderCommand::new(
        tenant_id,
        organization_id,
        owner_user_id,
        order_id,
        request_no,
        &subject.fulfillment_idempotency_key(order_id)?,
    )
}

fn build_credit_command(
    command: &FulfillAccountValueOrderCommand,
    context: &AccountValueFulfillmentContext,
) -> Result<AccountValueLedgerCommand, CommerceServiceError> {
    let business_type = context
        .subject
        .fulfillment_business_type(context.target_asset);
    let intent = context
        .credit_intent
        .as_ref()
        .ok_or_else(|| CommerceServiceError::conflict("account value credit intent is missing"))?;
    AccountValueLedgerCommand::credit(
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.owner_user_id,
        context.target_asset,
        context.grant_amount.clone(),
        ledger_unit_code(context)?,
        business_type,
        &context.order_id,
        &intent.request_no,
        &intent.idempotency_key,
    )?
    .with_fence(&intent.fencing_key)
}

fn build_compensation_command(
    command: &FulfillAccountValueOrderCommand,
    context: &AccountValueFulfillmentContext,
    recovery: Option<&AccountValueCreditRecovery>,
) -> Result<AccountValueLedgerCommand, CommerceServiceError> {
    let business_type = context
        .subject
        .compensation_business_type(context.target_asset);
    let intent = context
        .credit_intent
        .as_ref()
        .ok_or_else(|| CommerceServiceError::conflict("account value credit intent is missing"))?;
    // Account rejects a reused global idempotency key when its request hash
    // changes. Ordinary failure compensation therefore keeps the old stable
    // identity; explicit stale recovery adds its new fence owner to both
    // request and idempotency identity. Account treats an already-compensated
    // fence's explicit supersede as a semantic replay, not another debit.
    let recovery_suffix = recovery.map(|recovery| format!(":recover:{}", recovery.fencing_key));
    let request_no = format!(
        "{}:compensate{}",
        intent.request_no,
        recovery_suffix.as_deref().unwrap_or_default()
    );
    let idempotency_key = format!(
        "{}:compensate{}",
        intent.idempotency_key,
        recovery_suffix.as_deref().unwrap_or_default()
    );
    AccountValueLedgerCommand::debit(
        &command.tenant_id,
        command.organization_id.as_deref(),
        &command.owner_user_id,
        context.target_asset,
        context.grant_amount.clone(),
        ledger_unit_code(context)?,
        business_type,
        &context.order_id,
        &request_no,
        &idempotency_key,
    )?
    .with_fence(&intent.fencing_key)?
    .with_compensation(
        &intent.idempotency_key,
        recovery.map(|recovery| recovery.fencing_key.as_str()),
    )
}

fn ledger_unit_code(
    context: &AccountValueFulfillmentContext,
) -> Result<&str, CommerceServiceError> {
    let configured = context.asset_unit_code.trim();
    if !configured.is_empty() {
        return Ok(configured);
    }
    let default = context.target_asset.default_unit_code();
    if default.is_empty() {
        return Err(CommerceServiceError::validation(
            "account value fulfillment requires asset unit code",
        ));
    }
    Ok(default)
}
