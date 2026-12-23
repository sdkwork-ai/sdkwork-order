//! Order-side payment notify ports over the payment repository and provider
//! adapters.
//!
//! This adapter is the single implementation of the order-service notify
//! ports (`PaymentNotifyVerifyPort`, `PaymentNotifyIngestPort`,
//! `PaymentNotifyOrderContextPort`, `RefundNotifyIngestPort`) shared by every
//! ingest surface:
//!
//! - the HTTP webhook routers (`sdkwork-routes-order-app-api`) verify and
//!   ingest provider notifications through it, and
//! - the payment compensation worker re-enters the same notify processing
//!   framework with synthetic query events through it.
//!
//! Keeping the port implementations in the integration layer (instead of the
//! HTTP adapter layer) lets background and HTTP surfaces share one code path:
//! idempotent ingest, exact-attempt identity, terminal-conflict acks, and
//! rejected-webhook forensics behave identically on both paths.

use std::sync::Arc;

use sdkwork_contract_service::CommerceServiceError;
use sdkwork_database_sqlx::DatabasePool;
use sdkwork_order_repository_sqlx::{OrderPaymentSettlementContext, PostgresCommerceOrderStore};
use sdkwork_order_service::{
    PaymentNotifyAttemptContext, PaymentNotifyEvent, PaymentNotifyIngestOutcome,
    PaymentNotifyIngestPort, PaymentNotifyOrderContext, PaymentNotifyOrderContextPort,
    PaymentNotifyVerifyPort, RefundNotifyContext, RefundNotifyIngestFuture,
    RefundNotifyIngestOutcome, RefundNotifyIngestPort,
};
use sdkwork_payment_providers::{
    normalize_provider_code, peek_webhook_routing_fields, provider_registry_for_account,
    PaymentNormalizeWebhookRequest, PaymentProviderRegistry, PaymentVerifyWebhookRequest,
    ProviderCredentialBundle,
};
use sdkwork_payment_repository_sqlx::{
    apply_provider_app_id_snapshot, ingest_internal_converged_provider_webhook_postgres,
    ingest_internal_synthetic_provider_webhook_postgres, ingest_provider_refund_webhook_postgres,
    ingest_provider_webhook_postgres, list_active_provider_accounts_postgres,
    load_active_provider_account_by_merchant_id_postgres, load_active_provider_account_postgres,
    load_provider_account_for_existing_payment_postgres,
    load_webhook_attempt_context_by_out_trade_no_postgres, provider_account_binding,
    record_rejected_provider_webhook_postgres, resolve_webhook_verification_app_id_postgres,
    IngestProviderWebhookCommand, PaymentProviderAccountRecord, PaymentWebhookAttemptContext,
};
use sqlx::PgPool;

/// Shared notify ports over a PostgreSQL pool. Constructed by the webhook
/// routers and the compensation worker from the same credentials and
/// deployment registry so every ingest surface resolves provider accounts
/// identically.
#[derive(Clone)]
pub struct StorePaymentNotifyPorts {
    pool: PgPool,
    credentials: ProviderCredentialBundle,
    deployment_registry: Arc<PaymentProviderRegistry>,
}

impl StorePaymentNotifyPorts {
    pub fn postgres(
        pool: PgPool,
        credentials: ProviderCredentialBundle,
        deployment_registry: Arc<PaymentProviderRegistry>,
    ) -> Self {
        Self {
            pool,
            credentials,
            deployment_registry,
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn credentials(&self) -> &ProviderCredentialBundle {
        &self.credentials
    }

    pub fn deployment_registry(&self) -> &PaymentProviderRegistry {
        self.deployment_registry.as_ref()
    }

    pub fn from_database_pool(pool: &DatabasePool) -> Self {
        // 服务端权威持久化仅支持 PostgreSQL（DATABASE_SPEC：authoritative-server）
        #[allow(unreachable_patterns)]
        let pool = match pool {
            DatabasePool::Postgres(pool, _) => pool,
            _ => panic!("authoritative persistence requires a PostgreSQL pool (DATABASE_SPEC: authoritative-server)"),
        };
        Self::postgres(
            pool.clone(),
            ProviderCredentialBundle::from_env(),
            Arc::new(PaymentProviderRegistry::from_credentials(
                ProviderCredentialBundle::from_env(),
            )),
        )
    }
}

impl PaymentNotifyVerifyPort for StorePaymentNotifyPorts {
    fn verify_and_normalize<'a>(
        &'a self,
        provider_code: &'a str,
        headers: &'a [(String, String)],
        body: &'a [u8],
    ) -> sdkwork_order_service::PaymentNotifyVerifyFuture<'a> {
        Box::pin(async move {
            let provider_code = normalize_provider_code(provider_code);
            let resolution = resolve_webhook_provider_account_postgres(
                &self.pool,
                &self.credentials,
                self.deployment_registry.as_ref(),
                &provider_code,
                headers,
                body,
            )
            .await?;
            let adapter = match resolution.registry.resolve(&provider_code) {
                Some(adapter) => adapter,
                None => {
                    return Err(CommerceServiceError::validation(format!(
                        "payment provider {provider_code} is not configured"
                    )));
                }
            };

            let verify_request = PaymentVerifyWebhookRequest {
                headers: headers.to_vec(),
                body: body.to_vec(),
                metadata: serde_json::json!({ "provider_code": provider_code }),
            };
            match adapter.verify_webhook(verify_request).await {
                Ok(outcome) if outcome.verified => {}
                Ok(_) => {
                    let reason = "webhook signature verification failed";
                    tracing::warn!(target = "order.payment_notify", provider_code, reason);
                    record_rejection(&self.pool, &provider_code, body, reason).await;
                    return Err(CommerceServiceError::validation(
                        "webhook signature verification failed",
                    ));
                }
                Err(error) => {
                    tracing::warn!(
                        target = "order.payment_notify",
                        provider_code,
                        error = %format!("{error:?}"),
                        "webhook verification provider error"
                    );
                    record_rejection(
                        &self.pool,
                        &provider_code,
                        body,
                        "webhook verification provider error",
                    )
                    .await;
                    // Sanitized: internal provider error details stay in logs.
                    return Err(CommerceServiceError::validation(
                        "webhook signature verification failed",
                    ));
                }
            }

            let normalize_request = PaymentNormalizeWebhookRequest {
                headers: headers.to_vec(),
                body: body.to_vec(),
                metadata: serde_json::json!({ "provider_code": provider_code }),
            };
            let event = match adapter.normalize_webhook(normalize_request).await {
                Ok(event) => event,
                Err(error) => {
                    tracing::warn!(
                        target = "order.payment_notify",
                        provider_code,
                        error = %format!("{error:?}"),
                        "webhook normalization provider error"
                    );
                    record_rejection(
                        &self.pool,
                        &provider_code,
                        body,
                        "webhook normalization provider error",
                    )
                    .await;
                    return Err(CommerceServiceError::validation("bad request"));
                }
            };

            Ok(PaymentNotifyEvent {
                provider_code: event.provider_code,
                provider_event_id: event.provider_event_id,
                event_type: event.event_type,
                out_trade_no: event.out_trade_no,
                payment_status: event.payment_status,
                payload: event.payload,
                tenant_id: resolution
                    .scope
                    .as_ref()
                    .map(|scope| scope.tenant_id.clone()),
                organization_id: resolution
                    .scope
                    .as_ref()
                    .and_then(|scope| scope.organization_id.clone()),
                converged_attempt: false,
            })
        })
    }
}

impl PaymentNotifyIngestPort for StorePaymentNotifyPorts {
    fn ingest<'a>(
        &'a self,
        event: PaymentNotifyEvent,
    ) -> sdkwork_order_service::PaymentNotifyIngestFuture<'a> {
        let pool = self.pool.clone();
        Box::pin(async move {
            let command = IngestProviderWebhookCommand {
                provider_code: event.provider_code,
                provider_event_id: event.provider_event_id.unwrap_or_default(),
                event_type: event.event_type,
                out_trade_no: event.out_trade_no,
                payment_status: event.payment_status,
                payload: event.payload,
                tenant_id: event.tenant_id,
                organization_id: event.organization_id,
            };
            let outcome = if event.converged_attempt {
                ingest_internal_converged_provider_webhook_postgres(&pool, command).await?
            } else if command.provider_code.trim().eq_ignore_ascii_case("sandbox") {
                // Sandbox has no signed provider amount fact; its simulations
                // remain on the existing authenticated synthetic boundary.
                ingest_internal_synthetic_provider_webhook_postgres(&pool, command).await?
            } else {
                ingest_provider_webhook_postgres(&pool, command).await?
            };
            Ok(PaymentNotifyIngestOutcome {
                webhook_event_id: outcome.webhook_event_id,
                replayed: outcome.replayed,
                applied_status: outcome.applied_status,
                applied: outcome.applied,
                attempt: outcome
                    .payment_attempt_context
                    .as_ref()
                    .map(payment_notify_attempt_context),
            })
        })
    }
}

impl PaymentNotifyOrderContextPort for StorePaymentNotifyPorts {
    fn load_order_settlement_context<'a>(
        &'a self,
        tenant_id: &'a str,
        organization_id: Option<&'a str>,
        order_id: &'a str,
    ) -> sdkwork_order_service::PaymentNotifyOrderContextFuture<'a> {
        let pool = self.pool.clone();
        Box::pin(async move {
            let store = PostgresCommerceOrderStore::new(pool);
            let context = store
                .load_order_payment_settlement_context(tenant_id, organization_id, order_id)
                .await?;
            Ok(context.map(payment_notify_order_context))
        })
    }
}

impl RefundNotifyIngestPort for StorePaymentNotifyPorts {
    fn ingest<'a>(&'a self, event: PaymentNotifyEvent) -> RefundNotifyIngestFuture<'a> {
        let pool = self.pool.clone();
        Box::pin(async move {
            let outcome = ingest_provider_refund_webhook_postgres(
                &pool,
                IngestProviderWebhookCommand {
                    provider_code: event.provider_code,
                    provider_event_id: event.provider_event_id.unwrap_or_default(),
                    event_type: event.event_type,
                    out_trade_no: event.out_trade_no,
                    payment_status: event.payment_status,
                    payload: event.payload,
                    tenant_id: event.tenant_id,
                    organization_id: event.organization_id,
                },
            )
            .await?;
            Ok(RefundNotifyIngestOutcome {
                webhook_event_id: outcome.webhook_event_id,
                replayed: outcome.replayed,
                refund: outcome.refund.as_ref().map(|refund| RefundNotifyContext {
                    refund_id: refund.refund_id.clone(),
                    refund_no: refund.refund_no.clone(),
                    order_id: refund.order_id.clone(),
                    tenant_id: refund.tenant_id.clone(),
                    organization_id: refund.organization_id.clone(),
                    status: refund.status.clone(),
                    amount: refund.amount.clone(),
                    business_type: sdkwork_order_service::REFUND_NOTIFY_BUSINESS_REFUND.to_owned(),
                }),
                payment_attempt: outcome.payment_attempt_context.as_ref().map(|attempt| {
                    PaymentNotifyAttemptContext {
                        payment_attempt_id: attempt.payment_attempt_id.clone(),
                        out_trade_no: attempt.out_trade_no.clone(),
                        tenant_id: attempt.tenant_id.clone(),
                        organization_id: attempt.organization_id.clone(),
                        owner_user_id: attempt.owner_user_id.clone(),
                        order_id: attempt.order_id.clone(),
                    }
                }),
            })
        })
    }
}

/// Records an unverifiable provider delivery for forensics without changing the
/// acknowledgement.
///
/// A rejected callback must answer 4xx so the PSP stops retrying it. A storage
/// failure while writing the forensic row used to propagate as a 5xx, which made
/// the PSP retry a forged callback forever and left no audit row at all; the
/// write is best-effort and its failure is logged instead.
async fn record_rejection(pool: &PgPool, provider_code: &str, body: &[u8], reason: &str) {
    if let Err(error) =
        record_rejected_provider_webhook_postgres(pool, provider_code, body, reason).await
    {
        tracing::warn!(
            target = "order.payment_notify",
            provider_code,
            error = %format!("{error:?}"),
            "failed to record the rejected webhook for forensics"
        );
    }
}

fn payment_notify_attempt_context(
    attempt: &PaymentWebhookAttemptContext,
) -> PaymentNotifyAttemptContext {
    PaymentNotifyAttemptContext {
        payment_attempt_id: attempt.payment_attempt_id.clone(),
        out_trade_no: attempt.out_trade_no.clone(),
        tenant_id: attempt.tenant_id.clone(),
        organization_id: attempt.organization_id.clone(),
        owner_user_id: attempt.owner_user_id.clone(),
        order_id: attempt.order_id.clone(),
    }
}

fn payment_notify_order_context(
    context: OrderPaymentSettlementContext,
) -> PaymentNotifyOrderContext {
    PaymentNotifyOrderContext {
        subject: context.subject,
        membership_purchase: context.membership_purchase,
        paid_amount: context.paid_amount,
        currency_code: context.currency_code,
    }
}

struct WebhookProviderScope {
    tenant_id: String,
    organization_id: Option<String>,
}

struct WebhookProviderResolution {
    registry: PaymentProviderRegistry,
    scope: Option<WebhookProviderScope>,
}

async fn resolve_webhook_provider_account_postgres(
    pool: &PgPool,
    credentials: &ProviderCredentialBundle,
    deployment_registry: &PaymentProviderRegistry,
    provider_code: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<WebhookProviderResolution, CommerceServiceError> {
    let peek = peek_webhook_routing_fields(provider_code, body);
    let attempt_context = if let Some(out_trade_no) = peek.out_trade_no.as_deref() {
        load_webhook_attempt_context_by_out_trade_no_postgres(pool, provider_code, out_trade_no)
            .await?
    } else {
        None
    };
    let fallback_scope = attempt_context
        .as_ref()
        .map(|context| WebhookProviderScope {
            tenant_id: context.tenant_id.clone(),
            organization_id: context.organization_id.clone(),
        });
    let account = if let Some(context) = attempt_context.as_ref() {
        if let Some(provider_account_id) = context.provider_account_id.as_deref() {
            let mut account = load_provider_account_for_existing_payment_postgres(
                pool,
                &context.tenant_id,
                context.organization_id.as_deref(),
                provider_account_id,
            )
            .await?;
            if let Some(record) = account.as_mut() {
                apply_provider_app_id_snapshot(
                    record,
                    &context.provider_code,
                    context.provider_app_id.as_deref(),
                )?;
            }
            account
        } else {
            load_active_provider_account_postgres(
                pool,
                &context.tenant_id,
                context.organization_id.as_deref(),
                &context.provider_code,
            )
            .await?
        }
    } else if let Some(merchant_id) = peek.merchant_id.as_deref() {
        load_active_provider_account_by_merchant_id_postgres(pool, provider_code, merchant_id)
            .await?
    } else {
        None
    };
    // WeChat Pay v3 encrypts the notification resource, so no tenant can be
    // peeked from the body and the deployment-level credentials are the only
    // remaining verifier. A SaaS deployment whose WeChat merchants live in
    // tenant-scoped provider accounts instead verifies by enumeration: the
    // resource ciphertext only decrypts (AES-GCM authenticates) under the
    // owning account's API v3 key, so the first account whose verification
    // succeeds IS the tenant routing answer.
    if provider_code.eq_ignore_ascii_case("wechat_pay") && account.is_none() {
        if let Some(account) =
            resolve_wechat_account_by_verification(pool, credentials, provider_code, headers, body)
                .await?
        {
            return Ok(webhook_provider_resolution(
                deployment_registry,
                credentials,
                Some(account),
                fallback_scope,
            ));
        }
    }
    Ok(webhook_provider_resolution(
        deployment_registry,
        credentials,
        account,
        fallback_scope,
    ))
}

/// Upper bound on candidate accounts tried per webhook; a deployment with
/// more active WeChat accounts than this must scope notify domains so the
/// body peek path (attempt lookup) resolves the tenant instead.
const WECHAT_VERIFICATION_CANDIDATE_LIMIT: i64 = 100;

async fn resolve_wechat_account_by_verification(
    pool: &PgPool,
    credentials: &ProviderCredentialBundle,
    provider_code: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Option<PaymentProviderAccountRecord>, CommerceServiceError> {
    let candidates = list_active_provider_accounts_postgres(
        pool,
        provider_code,
        WECHAT_VERIFICATION_CANDIDATE_LIMIT,
    )
    .await?;
    if candidates.len() >= WECHAT_VERIFICATION_CANDIDATE_LIMIT as usize {
        tracing::warn!(
            target = "order.payment_notify",
            provider_code,
            limit = WECHAT_VERIFICATION_CANDIDATE_LIMIT,
            "wechat webhook tenant enumeration hit the candidate cap; configure a notify domain or env credentials"
        );
    }
    let verify_request = PaymentVerifyWebhookRequest {
        headers: headers.to_vec(),
        body: body.to_vec(),
        metadata: serde_json::json!({ "provider_code": provider_code }),
    };
    for mut account in candidates {
        if let Some(provider_app_id) = resolve_webhook_verification_app_id_postgres(
            pool,
            &account.tenant_id,
            account.organization_id.as_deref(),
            &account.id,
        )
        .await?
        {
            apply_provider_app_id_snapshot(&mut account, provider_code, Some(&provider_app_id))?;
        } else {
            continue;
        }
        let registry =
            provider_registry_for_account(credentials, Some(provider_account_binding(&account)));
        let Some(adapter) = registry.resolve(provider_code) else {
            continue;
        };
        let verified = match adapter.verify_webhook(verify_request.clone()).await {
            Ok(outcome) => outcome.verified,
            // A candidate account with incomplete credentials fails its own
            // verification; that must not abort the enumeration.
            Err(error) => {
                tracing::debug!(
                    target = "order.payment_notify",
                    provider_code,
                    account_id = %account.id,
                    error = %format!("{error:?}"),
                    "wechat candidate account verification error; trying next"
                );
                continue;
            }
        };
        if verified {
            tracing::info!(
                target = "order.payment_notify",
                provider_code,
                account_id = %account.id,
                tenant_id = %account.tenant_id,
                "wechat webhook tenant resolved by per-account verification"
            );
            return Ok(Some(account));
        }
    }
    Ok(None)
}

fn webhook_provider_resolution(
    deployment_registry: &PaymentProviderRegistry,
    credentials: &ProviderCredentialBundle,
    account: Option<PaymentProviderAccountRecord>,
    fallback_scope: Option<WebhookProviderScope>,
) -> WebhookProviderResolution {
    let scope = account
        .as_ref()
        .map(|record| WebhookProviderScope {
            tenant_id: record.tenant_id.clone(),
            organization_id: record.organization_id.clone(),
        })
        .or(fallback_scope);
    let registry = account.as_ref().map_or_else(
        || deployment_registry.clone(),
        |record| provider_registry_for_account(credentials, Some(provider_account_binding(record))),
    );
    WebhookProviderResolution { registry, scope }
}

#[cfg(test)]
mod tests {
    use super::payment_notify_order_context;
    use sdkwork_order_repository_sqlx::OrderPaymentSettlementContext;
    use sdkwork_order_service::MembershipPurchaseSettlementSnapshot;

    #[test]
    fn payment_notify_context_preserves_membership_paid_amount_and_currency() {
        let snapshot = MembershipPurchaseSettlementSnapshot {
            action: "purchase".to_owned(),
            order_no: "MB-1".to_owned(),
            package_id: 21,
            grant_quantity: None,
            quantity: 1,
            paid_amount: 6500,
            currency_code: "CNY".to_owned(),
            team_term: None,
            seat_expansion_quote: None,
        };
        let context = payment_notify_order_context(OrderPaymentSettlementContext {
            membership_purchase: Some(snapshot),
            owner_user_id: "42".to_owned(),
            subject: "membership".to_owned(),
            paid_amount: Some(6500),
            currency_code: Some("CNY".to_owned()),
        });

        assert_eq!(context.paid_amount, Some(6500));
        assert_eq!(context.currency_code.as_deref(), Some("CNY"));
        assert_eq!(
            context
                .membership_purchase
                .expect("membership snapshot")
                .paid_amount,
            6500
        );
    }
}
