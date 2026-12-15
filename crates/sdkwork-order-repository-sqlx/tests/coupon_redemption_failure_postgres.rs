//! Optional PostgreSQL evidence for coupon-redemption failure/retry semantics.
//! Skipped when `SDKWORK_DATABASE_TEST_POSTGRES_URL` is not configured.

use std::collections::HashMap;
use std::sync::Mutex;

use sdkwork_contract_service::{CommerceLedgerBusinessType, CommerceMoney};
use sdkwork_order_repository_sqlx::{
    order_points_recharge_e2e_postgres_pool_from_env, PostgresCommerceRechargeStore,
};
use sdkwork_order_service::{
    account_value_transaction_no, recover_account_value_credit_intent, AccountValueAssetCode,
    AccountValueCreditCompensationClaim, AccountValueCreditIntent, AccountValueCreditRecovery,
    AccountValueFulfillmentContext, AccountValueFulfillmentFuture, AccountValueLedgerCommand,
    AccountValueLedgerOutcome, AccountValueLedgerPort, AccountValueOrderSubject,
    FulfillAccountValueOrderCommand,
};
use sqlx::PgPool;

const TENANT_ID: &str = "tenant-coupon-retry";
const OWNER_USER_ID: &str = "user-coupon-retry";
const ORDER_ID: &str = "order-coupon-retry-1";

fn coupon_fulfillment_context(fulfillment_status: &str) -> AccountValueFulfillmentContext {
    AccountValueFulfillmentContext {
        city_code: None,
        order_id: ORDER_ID.to_owned(),
        order_no: "CP-RETRY-1".to_owned(),
        subject: AccountValueOrderSubject::CouponRecharge,
        target_asset: AccountValueAssetCode::TokenBank,
        order_status: "pending_payment".to_owned(),
        fulfillment_status: fulfillment_status.to_owned(),
        payment_status: "success".to_owned(),
        payment_attempt_status: "success".to_owned(),
        grant_amount: CommerceMoney::new("5000").expect("token bank grant amount"),
        asset_unit_code: "TOKEN_BANK".to_owned(),
        coupon_code: Some("COUPON-RETRY".to_owned()),
        coupon_benefit: None,
        credit_intent: None,
    }
}

async fn seed_order(pool: &PgPool, fulfillment_status: &str) {
    sqlx::query("DELETE FROM commerce_order WHERE id = $1")
        .bind(ORDER_ID)
        .execute(pool)
        .await
        .expect("clear coupon retry fixture");
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status,
             subject, currency_code, payment_status, fulfillment_status,
             request_no, idempotency_key, created_at, updated_at)
        VALUES
            ($1, $2, '0', $3, $1, 'pending_payment',
             'coupon_recharge', 'CNY', 'success', $4,
             'REQ-COUPON-RETRY', 'IDEMP-COUPON-RETRY',
             '1971-01-01T00:00:00.000Z', '1971-01-01T00:00:00.000Z')
        "#,
    )
    .bind(ORDER_ID)
    .bind(TENANT_ID)
    .bind(OWNER_USER_ID)
    .bind(fulfillment_status)
    .execute(pool)
    .await
    .expect("seed coupon retry order");
}

async fn fulfillment_status(pool: &PgPool, order_id: &str) -> String {
    sqlx::query_scalar("SELECT fulfillment_status FROM commerce_order WHERE id = $1")
        .bind(order_id)
        .fetch_one(pool)
        .await
        .expect("reload coupon retry order")
}

async fn seed_recovery_order(pool: &PgPool, order_id: &str, status: &str, updated_at: &str) {
    sqlx::query("DELETE FROM commerce_order_item WHERE order_id = $1")
        .bind(order_id)
        .execute(pool)
        .await
        .expect("clear recovery order items");
    sqlx::query("DELETE FROM commerce_order WHERE id = $1")
        .bind(order_id)
        .execute(pool)
        .await
        .expect("clear recovery order");
    sqlx::query(
        r#"
        INSERT INTO commerce_order
            (id, tenant_id, organization_id, owner_user_id, order_no, status,
             subject, currency_code, payment_status, fulfillment_status,
             request_no, idempotency_key, created_at, updated_at)
        VALUES
            ($1, $2, '0', $3, $1, 'paid',
             'coupon_recharge', 'CNY', 'success', $4,
             'REQ-COUPON-RETRY', 'IDEMP-COUPON-RETRY',
             '1971-01-01T00:00:00.000Z', CAST($5 AS TIMESTAMPTZ))
        "#,
    )
    .bind(order_id)
    .bind(TENANT_ID)
    .bind(OWNER_USER_ID)
    .bind(status)
    .bind(updated_at)
    .execute(pool)
    .await
    .expect("seed account value recovery order");
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, organization_id, order_id, sku_id, sku_snapshot_json,
             title, quantity, fulfillment_status, created_at)
        VALUES
            ($1, $2, '0', $3, 'coupon-sku',
             '{"targetAsset":"token_bank","grantAmount":"5000","assetUnitCode":"TOKEN_BANK","couponCode":"COUPON-RETRY"}',
             'Coupon recharge', 1, 'unfulfilled', NOW())
        ON CONFLICT (id) DO UPDATE SET sku_snapshot_json = EXCLUDED.sku_snapshot_json
        "#,
    )
    .bind(format!("item-{order_id}"))
    .bind(TENANT_ID)
    .bind(order_id)
    .execute(pool)
    .await
    .expect("seed account value recovery item");
}

async fn seed_credit_intent(
    pool: &PgPool,
    order_id: &str,
    attempt: i64,
    request_no: &str,
    idempotency_key: &str,
    fencing_key: &str,
) {
    sqlx::query(
        r#"
        UPDATE commerce_order
        SET fulfillment_credit_attempt = $2,
            fulfillment_credit_request_no = $3,
            fulfillment_credit_idempotency_key = $4,
            fulfillment_recovery_fencing_key = $5
        WHERE id = $1
        "#,
    )
    .bind(order_id)
    .bind(attempt)
    .bind(request_no)
    .bind(idempotency_key)
    .bind(fencing_key)
    .execute(pool)
    .await
    .expect("seed durable credit intent");
}

fn recovery_context(order_id: &str, status: &str) -> AccountValueFulfillmentContext {
    AccountValueFulfillmentContext {
        city_code: None,
        order_id: order_id.to_owned(),
        order_no: order_id.to_owned(),
        subject: AccountValueOrderSubject::CouponRecharge,
        target_asset: AccountValueAssetCode::TokenBank,
        order_status: "paid".to_owned(),
        fulfillment_status: status.to_owned(),
        payment_status: "success".to_owned(),
        payment_attempt_status: "success".to_owned(),
        grant_amount: CommerceMoney::new("5000").expect("token bank grant amount"),
        asset_unit_code: "TOKEN_BANK".to_owned(),
        coupon_code: Some("COUPON-RETRY".to_owned()),
        coupon_benefit: None,
        credit_intent: None,
    }
}

fn recovery_command(order_id: &str) -> FulfillAccountValueOrderCommand {
    FulfillAccountValueOrderCommand::new(
        TENANT_ID,
        None,
        OWNER_USER_ID,
        order_id,
        "REQ-COUPON-RETRY",
        "IDEMP-COUPON-RETRY",
    )
    .expect("coupon recovery command")
}

fn credit_recovery(fencing_key: &str) -> AccountValueCreditRecovery {
    AccountValueCreditRecovery {
        stale_before: "2026-11-30T00:00:00Z".to_owned(),
        fencing_key: fencing_key.to_owned(),
    }
}

#[tokio::test]
async fn postgres_credit_started_accepts_identical_intent_and_rejects_same_attempt_drift() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping credit intent CAS PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let order_id = "order-coupon-identical-intent";
    seed_recovery_order(&pool, order_id, "processing", "1971-01-01T00:00:00Z").await;
    seed_credit_intent(
        &pool,
        order_id,
        1,
        "request-1",
        "coupon-recharge:fulfill:order-coupon-identical-intent",
        "worker-1",
    )
    .await;
    let mut context = recovery_context(order_id, "processing");
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-1".to_owned(),
        idempotency_key: "coupon-recharge:fulfill:order-coupon-identical-intent".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    store
        .mark_account_value_credit_started(&recovery_command(order_id), &context)
        .await
        .expect("identical persisted intent must be retryable");
    assert_eq!(fulfillment_status(&pool, order_id).await, "credit_started");

    seed_recovery_order(&pool, order_id, "processing", "1971-01-01T00:00:00Z").await;
    seed_credit_intent(&pool, order_id, 1, "request-1", "key-1", "worker-1").await;
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-1".to_owned(),
        idempotency_key: "different-key".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    let error = store
        .mark_account_value_credit_started(&recovery_command(order_id), &context)
        .await
        .expect_err("same attempt with drifted intent must conflict");
    assert_eq!(error.code(), "conflict");
    assert_eq!(fulfillment_status(&pool, order_id).await, "processing");
}

#[tokio::test]
async fn postgres_stale_credit_worker_cannot_commit_after_intent_rotation() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping stale commit fence PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let order_id = "order-coupon-stale-commit";
    seed_recovery_order(&pool, order_id, "credit_started", "1971-01-01T00:00:00Z").await;
    seed_credit_intent(&pool, order_id, 1, "request-1", "key-1", "worker-1").await;
    let command = recovery_command(order_id);
    let mut stale_context = recovery_context(order_id, "credit_started");
    stale_context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-1".to_owned(),
        idempotency_key: "key-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    let recovery = credit_recovery("recovery-1");
    assert_eq!(
        store
            .claim_account_value_credit_compensation(&command, &stale_context, Some(&recovery))
            .await
            .expect("claim stale credit"),
        AccountValueCreditCompensationClaim::Claimed
    );
    stale_context
        .credit_intent
        .as_mut()
        .expect("credit intent")
        .fencing_key = recovery.fencing_key;
    let recovered = store
        .mark_account_value_credit_compensated(&command, &stale_context)
        .await
        .expect("rotate recovered credit intent");
    assert_eq!(recovered.credit_intent.expect("rotated intent").attempt, 2);

    let error = store
        .commit_account_value_fulfillment(command, &stale_context)
        .await
        .expect_err("late worker with rotated intent must not commit");
    assert_eq!(error.code(), "conflict");
    assert_eq!(fulfillment_status(&pool, order_id).await, "processing");
}

#[tokio::test]
async fn postgres_concurrent_stale_claims_have_one_fenced_owner() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping credit recovery fence PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let order_id = "order-coupon-concurrent-recovery";
    seed_recovery_order(&pool, order_id, "credit_started", "1971-01-01T00:00:00Z").await;
    seed_credit_intent(&pool, order_id, 1, "request-1", "key-1", "worker-1").await;
    let stale_before =
        sqlx::query_scalar::<_, String>("SELECT (NOW() - INTERVAL '60 seconds')::TEXT")
            .fetch_one(&pool)
            .await
            .expect("database stale cutoff");
    let command = recovery_command(order_id);
    let mut context = recovery_context(order_id, "credit_started");
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-1".to_owned(),
        idempotency_key: "key-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    let recovery_a = AccountValueCreditRecovery {
        stale_before: stale_before.clone(),
        fencing_key: "recovery-a".to_owned(),
    };
    let recovery_b = AccountValueCreditRecovery {
        stale_before,
        fencing_key: "recovery-b".to_owned(),
    };
    let (first, second) = tokio::join!(
        store.claim_account_value_credit_compensation(&command, &context, Some(&recovery_a)),
        store.claim_account_value_credit_compensation(&command, &context, Some(&recovery_b)),
    );
    let first = first.expect("first recovery claim");
    let second = second.expect("second recovery claim");
    assert_ne!(first, second);
    assert!(
        first == AccountValueCreditCompensationClaim::Claimed
            || second == AccountValueCreditCompensationClaim::Claimed
    );
    let winner = if first == AccountValueCreditCompensationClaim::Claimed {
        &recovery_a
    } else {
        &recovery_b
    };
    context.credit_intent.as_mut().expect("intent").fencing_key = winner.fencing_key.clone();
    let recovered = store
        .mark_account_value_credit_compensated(&command, &context)
        .await
        .expect("winning recovery owner must rotate the intent");
    assert_eq!(recovered.fulfillment_status, "processing");
    assert_eq!(recovered.credit_intent.expect("rotated intent").attempt, 2);

    let lost_owner = recovery_context(order_id, "compensating");
    let error = store
        .mark_account_value_credit_compensated(&command, &lost_owner)
        .await
        .expect_err("missing fencing owner must not complete compensation");
    assert_eq!(error.code(), "conflict");
}

#[tokio::test]
async fn postgres_fresh_credit_and_coupon_failure_marker_preserve_active_stages() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!("SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping fresh credit PG test");
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let order_id = "order-coupon-fresh-credit";
    seed_recovery_order(&pool, order_id, "credit_started", "2099-01-01T00:00:00Z").await;
    seed_credit_intent(&pool, order_id, 1, "request-1", "key-1", "worker-1").await;
    let mut context = recovery_context(order_id, "credit_started");
    context.credit_intent = Some(AccountValueCreditIntent {
        attempt: 1,
        request_no: "request-1".to_owned(),
        idempotency_key: "key-1".to_owned(),
        fencing_key: "worker-1".to_owned(),
    });
    let claim = store
        .claim_account_value_credit_compensation(
            &recovery_command(order_id),
            &context,
            Some(&credit_recovery("recovery-1")),
        )
        .await
        .expect("fresh claim result");
    assert_eq!(claim, AccountValueCreditCompensationClaim::InProgress);

    for status in ["processing", "credit_started", "compensating"] {
        seed_recovery_order(&pool, order_id, status, "1971-01-01T00:00:00Z").await;
        let marked = store
            .mark_coupon_redemption_fulfillment_failed(
                TENANT_ID,
                None,
                OWNER_USER_ID,
                order_id,
                "dependency failed",
            )
            .await
            .expect("coupon failure marker");
        assert!(!marked, "{status} must not be downgraded");
        assert_eq!(fulfillment_status(&pool, order_id).await, status);
    }
}

#[tokio::test]
async fn postgres_stale_credit_listing_includes_coupon_recharge() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping stale coupon listing PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let order_id = "order-coupon-stale-listing";
    seed_recovery_order(&pool, order_id, "credit_started", "1971-01-01T00:00:00Z").await;
    let stale_before = sqlx::query_scalar::<_, String>("SELECT NOW()::TEXT")
        .fetch_one(&pool)
        .await
        .expect("database cutoff");
    let intents = store
        .list_stale_account_value_credit_intents(&stale_before, 100)
        .await
        .expect("stale intent listing");
    assert!(intents.iter().any(|(_, _, _, id)| id == order_id));
}

#[derive(Default)]
struct IdempotentAccountLedger {
    commands: Mutex<Vec<AccountValueLedgerCommand>>,
    applied_keys: Mutex<HashMap<String, AccountValueLedgerCommand>>,
}

impl IdempotentAccountLedger {
    fn commands(&self) -> Vec<AccountValueLedgerCommand> {
        self.commands.lock().expect("ledger commands").clone()
    }
}

impl AccountValueLedgerPort for IdempotentAccountLedger {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        command: AccountValueLedgerCommand,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueLedgerOutcome> {
        let mut applied = self.applied_keys.lock().expect("applied ledger keys");
        let replayed = applied.contains_key(&command.idempotency_key);
        if !replayed {
            applied.insert(command.idempotency_key.clone(), command.clone());
            self.commands.lock().expect("ledger commands").push(command);
        }
        Box::pin(async move {
            Ok(AccountValueLedgerOutcome {
                accepted: true,
                replayed,
                ledger_entry_id: Some("ledger-pg-1".to_owned()),
                account_effect_reference_id: None,
            })
        })
    }
}

#[derive(Default)]
struct NoAppliedCreditAccountLedger {
    commands: Mutex<Vec<AccountValueLedgerCommand>>,
}

impl AccountValueLedgerPort for NoAppliedCreditAccountLedger {
    fn apply_account_value_ledger_command<'a>(
        &'a self,
        command: AccountValueLedgerCommand,
    ) -> AccountValueFulfillmentFuture<'a, AccountValueLedgerOutcome> {
        self.commands
            .lock()
            .expect("ledger commands")
            .push(command.clone());
        Box::pin(async move {
            Ok(AccountValueLedgerOutcome {
                accepted: true,
                replayed: false,
                // Account accepts compensation before a late credit exists and
                // therefore returns no compensation ledger entry.
                ledger_entry_id: if command.operation.as_str() == "debit" {
                    None
                } else {
                    Some("ledger-pg-redelivery".to_owned())
                },
                account_effect_reference_id: None,
            })
        })
    }
}

#[tokio::test]
async fn postgres_stale_recovery_accepts_compensation_before_credit_arrives() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping no-op compensation PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let ledger = NoAppliedCreditAccountLedger::default();
    let order_id = "order-coupon-late-credit";
    seed_recovery_order(&pool, order_id, "credit_started", "1971-01-01T00:00:00Z").await;
    seed_credit_intent(
        &pool,
        order_id,
        1,
        "request-late-credit",
        "coupon-recharge:fulfill:order-coupon-late-credit",
        "worker-late",
    )
    .await;
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, organization_id, order_id, sku_snapshot_json, created_at)
        VALUES ($1, $2, '0', $3, $4, NOW())
        ON CONFLICT (id) DO UPDATE SET sku_snapshot_json = EXCLUDED.sku_snapshot_json
        "#,
    )
    .bind(format!("item-{order_id}"))
    .bind(TENANT_ID)
    .bind(order_id)
    .bind(r#"{"targetAsset":"token_bank","grantAmount":"5000","assetUnitCode":"TOKEN_BANK"}"#)
    .execute(&pool)
    .await
    .expect("seed late-credit coupon asset snapshot");

    let outcome = recover_account_value_credit_intent(
        &store,
        &ledger,
        recovery_command(order_id),
        credit_recovery("recovery-late"),
    )
    .await
    .expect("no-op compensation permits redelivery");
    assert_eq!(outcome.fulfillment_status, "fulfilled");
    let commands = ledger.commands.lock().expect("ledger commands").clone();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].operation.as_str(), "debit");
    assert_eq!(commands[0].fencing_key.as_deref(), Some("worker-late"));
    assert_eq!(
        commands[0].superseded_by_fencing_key.as_deref(),
        Some("recovery-late")
    );
    assert_eq!(commands[1].operation.as_str(), "credit");
    assert_eq!(commands[1].fencing_key.as_deref(), Some("recovery-late"));
}

#[tokio::test]
async fn postgres_stale_coupon_recovery_compensates_once_then_redelivers_with_new_key() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping coupon credit recovery PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let ledger = IdempotentAccountLedger::default();
    let order_id = "order-coupon-full-recovery";
    seed_recovery_order(&pool, order_id, "credit_started", "1971-01-01T00:00:00Z").await;
    seed_credit_intent(
        &pool,
        order_id,
        1,
        "request-1",
        "coupon-recharge:fulfill:order-coupon-full-recovery",
        "worker-1",
    )
    .await;
    sqlx::query(
        r#"
        INSERT INTO commerce_order_item
            (id, tenant_id, organization_id, order_id, sku_snapshot_json, created_at)
        VALUES
            ($1, $2, '0', $3, $4, NOW())
        ON CONFLICT (id) DO UPDATE SET sku_snapshot_json = EXCLUDED.sku_snapshot_json
        "#,
    )
    .bind(format!("item-{order_id}"))
    .bind(TENANT_ID)
    .bind(order_id)
    .bind(r#"{"targetAsset":"token_bank","grantAmount":"5000","assetUnitCode":"TOKEN_BANK"}"#)
    .execute(&pool)
    .await
    .expect("seed coupon asset snapshot");
    let original = AccountValueLedgerCommand::credit(
        TENANT_ID,
        None,
        OWNER_USER_ID,
        AccountValueAssetCode::TokenBank,
        CommerceMoney::new("5000").expect("grant"),
        "TOKEN_BANK",
        CommerceLedgerBusinessType::TOKEN_BANK_GRANT,
        order_id,
        "request-1",
        "coupon-recharge:fulfill:order-coupon-full-recovery",
    )
    .expect("original credit command")
    .with_fence("worker-1")
    .expect("original credit fence");
    ledger
        .apply_account_value_ledger_command(original)
        .await
        .expect("apply original credit");

    let outcome = recover_account_value_credit_intent(
        &store,
        &ledger,
        recovery_command(order_id),
        credit_recovery("recovery-1"),
    )
    .await
    .expect("stale coupon recovery");
    assert!(outcome.accepted);
    assert_eq!(outcome.fulfillment_status, "fulfilled");
    let commands = ledger.commands();
    assert_eq!(commands.len(), 3);
    assert_eq!(commands[0].operation.as_str(), "credit");
    assert_eq!(commands[1].operation.as_str(), "debit");
    assert_eq!(commands[2].operation.as_str(), "credit");
    assert_eq!(commands[1].fencing_key.as_deref(), Some("worker-1"));
    assert_eq!(
        commands[1].compensation_of_idempotency_key.as_deref(),
        Some("coupon-recharge:fulfill:order-coupon-full-recovery")
    );
    assert_eq!(
        commands[1].superseded_by_fencing_key.as_deref(),
        Some("recovery-1")
    );
    assert_eq!(
        commands[1].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-full-recovery:compensate:recover:recovery-1"
    );
    assert_eq!(
        account_value_transaction_no(&commands[2]),
        format!("token_bank_grant:{order_id}:request-1:recovery:recovery-1")
    );
    assert_eq!(commands[2].fencing_key.as_deref(), Some("recovery-1"));
    assert_eq!(
        commands[2].idempotency_key,
        "coupon-recharge:fulfill:order-coupon-full-recovery:credit:2"
    );
    assert_eq!(fulfillment_status(&pool, order_id).await, "fulfilled");

    let replay = recover_account_value_credit_intent(
        &store,
        &ledger,
        recovery_command(order_id),
        credit_recovery("recovery-2"),
    )
    .await
    .expect("completed recovery replay");
    assert!(replay.replayed);
    assert_eq!(ledger.commands().len(), 3);
}

#[tokio::test]
async fn postgres_reserve_accepts_failed_coupon_fulfillment_and_retries_to_processing() {
    let Some(pool) = order_points_recharge_e2e_postgres_pool_from_env().await else {
        eprintln!(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is unset; skipping coupon failure retry PG test"
        );
        return;
    };
    let store = PostgresCommerceRechargeStore::new(pool.clone());
    let command = FulfillAccountValueOrderCommand::new(
        TENANT_ID,
        None,
        OWNER_USER_ID,
        ORDER_ID,
        "REQ-COUPON-RETRY",
        "IDEMP-COUPON-RETRY",
    )
    .expect("coupon retry command");

    // A failed fulfilment attempt must stay reservable: the reservation claim
    // only excludes fulfilled|completed|processing.
    seed_order(&pool, "failed").await;
    store
        .reserve_account_value_fulfillment(&command, &coupon_fulfillment_context("failed"))
        .await
        .expect("reserve must accept an order marked failed");
    assert_eq!("processing", fulfillment_status(&pool, ORDER_ID).await);

    // The same idempotency key must be able to retry after another failure.
    seed_order(&pool, "failed").await;
    store
        .reserve_account_value_fulfillment(&command, &coupon_fulfillment_context("failed"))
        .await
        .expect("a retry must claim the failed order again");
    assert_eq!("processing", fulfillment_status(&pool, ORDER_ID).await);
}
