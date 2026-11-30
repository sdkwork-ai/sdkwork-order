use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::{
    account_value_transaction_no, AccountValueLedgerCommand, AccountValueLedgerOperation,
};
use serde_json::{json, Value};

/// Builds the exact adjustment JSON shared by HTTP and store request hashing.
pub(crate) fn account_value_adjustment_body(
    command: &AccountValueLedgerCommand,
) -> Result<Value, CommerceServiceError> {
    let mut body = json!({
        "tenantId": command.tenant_id,
        "organizationId": command.organization_id,
        "ownerUserId": command.owner_user_id,
        "assetType": command.asset.as_str(),
        "currencyCode": command.currency_code,
        "direction": command.direction.as_str(),
        "amount": command.amount.as_str(),
        "businessType": command.business_type,
        "transactionNo": account_value_transaction_no(command),
        "requestNo": command.request_no,
        "idempotencyKey": command.idempotency_key,
    });
    if command.operation == AccountValueLedgerOperation::Credit {
        if let Some(fencing_key) = &command.fencing_key {
            body["fencingKey"] = json!(fencing_key);
            body["fenceResourceId"] = json!(command.resource_id);
        }
    }
    Ok(body)
}

/// Builds the exact compensation JSON shared by HTTP and store request hashing.
pub(crate) fn ledger_fence_compensation_body(
    command: &AccountValueLedgerCommand,
) -> Result<Value, CommerceServiceError> {
    let fencing_key = command.fencing_key.as_deref().ok_or_else(|| {
        CommerceServiceError::validation("fenced credit compensation requires fencing_key")
    })?;
    let compensates_idempotency_key = command
        .compensation_of_idempotency_key
        .as_deref()
        .ok_or_else(|| {
            CommerceServiceError::validation(
                "fenced debit/reversal compensation requires compensatesIdempotencyKey",
            )
        })?;
    if !matches!(
        command.operation,
        AccountValueLedgerOperation::Debit | AccountValueLedgerOperation::Reversal
    ) {
        return Err(CommerceServiceError::validation(
            "only fenced debit/reversal commands can compensate a credit",
        ));
    }
    let organization_id = command.organization_id.as_deref().ok_or_else(|| {
        CommerceServiceError::validation(
            "organization_id is required for ledger fence compensation",
        )
    })?;
    let mut body = json!({
        "tenantId": command.tenant_id,
        "organizationId": organization_id,
        "ownerUserId": command.owner_user_id,
        "resourceId": command.resource_id,
        "fencingKey": fencing_key,
        "compensatesIdempotencyKey": compensates_idempotency_key,
        "requestNo": command.request_no,
        "idempotencyKey": command.idempotency_key,
    });
    if let Some(superseded_by) = &command.superseded_by_fencing_key {
        body["supersededByFencingKey"] = json!(superseded_by);
    }
    Ok(body)
}

pub(crate) fn is_fenced_credit_compensation(command: &AccountValueLedgerCommand) -> bool {
    command.fencing_key.is_some() && command.compensation_of_idempotency_key.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdkwork_contract_service::{CommerceLedgerBusinessType, CommerceMoney};
    use sdkwork_order_service::AccountValueAssetCode;

    fn debit() -> AccountValueLedgerCommand {
        AccountValueLedgerCommand::debit(
            "tenant-1",
            Some("org-1"),
            "user-1",
            AccountValueAssetCode::TokenBank,
            CommerceMoney::new("10").expect("money"),
            "TOKEN_BANK",
            CommerceLedgerBusinessType::TOKEN_BANK_REVERSAL,
            "order-1",
            "req-compensate-1",
            "idem-compensate-1",
        )
        .expect("command")
    }

    #[test]
    fn adjustment_hash_input_contains_paired_credit_fence_fields() {
        let body = account_value_adjustment_body(
            &AccountValueLedgerCommand::credit(
                "tenant-1",
                Some("org-1"),
                "user-1",
                AccountValueAssetCode::TokenBank,
                CommerceMoney::new("10").expect("money"),
                "TOKEN_BANK",
                CommerceLedgerBusinessType::TOKEN_BANK_GRANT,
                "order-1",
                "req-credit-1",
                "idem-credit-1",
            )
            .expect("command")
            .with_fence("fence-1")
            .expect("fence"),
        )
        .expect("body");
        assert_eq!(body["fencingKey"], "fence-1");
        assert_eq!(body["fenceResourceId"], "order-1");
        assert_eq!(
            body["transactionNo"],
            "token_bank_grant:order-1:req-credit-1"
        );
    }

    #[test]
    fn compensation_hash_input_matches_wire_and_omits_absent_supersede() {
        let body = ledger_fence_compensation_body(
            &debit()
                .with_fence("fence-old")
                .expect("fence")
                .with_compensation("idem-credit-old", None)
                .expect("compensation"),
        )
        .expect("body");
        assert_eq!(body["fencingKey"], "fence-old");
        assert_eq!(body["compensatesIdempotencyKey"], "idem-credit-old");
        assert!(body.get("supersededByFencingKey").is_none());
    }
}
