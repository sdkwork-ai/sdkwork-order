//! Standard contract tests for the refund notify orchestration building
//! block: verify → ingest → refund status dispatch (refunded / refund_failed
//! / accepted), with terminal-safe idempotency on the order side.

use std::sync::{Arc, Mutex};

use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::{
    process_refund_notify, process_refund_notify_verified, refund_notify_handler_registry_with,
    NoopAccountValueLedgerPort, OwnerOrderRefundStateFuture, OwnerOrderRefundStateOutcome,
    PaymentNotifyAttemptContext, PaymentNotifyEvent, PaymentNotifyVerifyFuture,
    PaymentNotifyVerifyPort, RefundNotifyContext, RefundNotifyHandler, RefundNotifyHandlerFuture,
    RefundNotifyHandlerRegistry, RefundNotifyIngestFuture, RefundNotifyIngestOutcome,
    RefundNotifyIngestPort, RefundNotifyStatePort, RefundRequestSettlementContext,
    RefundRequestSettlementFuture, RefundRequestSettlementPort,
    ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED, REFUND_NOTIFY_STATUS_ACCEPTED,
    REFUND_NOTIFY_STATUS_REFUNDED, REFUND_NOTIFY_STATUS_REFUND_FAILED,
};

fn notify_attempt(order_id: &str) -> PaymentNotifyAttemptContext {
    PaymentNotifyAttemptContext {
        payment_attempt_id: format!("attempt-{order_id}"),
        out_trade_no: format!("trade-{order_id}"),
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        order_id: order_id.to_owned(),
    }
}

fn refund_context(order_id: &str, status: &str) -> RefundNotifyContext {
    RefundNotifyContext {
        refund_id: format!("refund-{order_id}"),
        refund_no: format!("RF-{order_id}"),
        order_id: order_id.to_owned(),
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        status: status.to_owned(),
        amount: "100".to_owned(),
        business_type: sdkwork_order_service::REFUND_NOTIFY_BUSINESS_REFUND.to_owned(),
    }
}

fn refund_event(provider_code: &str) -> PaymentNotifyEvent {
    PaymentNotifyEvent {
        provider_code: provider_code.to_owned(),
        provider_event_id: Some("refund-evt-1".to_owned()),
        event_type: Some("REFUND.SUCCESS".to_owned()),
        out_trade_no: Some("trade-order-1".to_owned()),
        payment_status: None,
        converged_attempt: false,
        payload: serde_json::json!({}),
        tenant_id: Some("tenant-1".to_owned()),
        organization_id: Some("org-1".to_owned()),
    }
}

struct MockNotifyVerifyPort {
    event: PaymentNotifyEvent,
}

impl PaymentNotifyVerifyPort for MockNotifyVerifyPort {
    fn verify_and_normalize<'a>(
        &'a self,
        _provider_code: &'a str,
        _headers: &'a [(String, String)],
        _body: &'a [u8],
    ) -> PaymentNotifyVerifyFuture<'a> {
        let event = self.event.clone();
        Box::pin(async move { Ok(event) })
    }
}

struct MockRefundIngestPort {
    outcome: RefundNotifyIngestOutcome,
}

impl RefundNotifyIngestPort for MockRefundIngestPort {
    fn ingest<'a>(&'a self, _event: PaymentNotifyEvent) -> RefundNotifyIngestFuture<'a> {
        let outcome = self.outcome.clone();
        Box::pin(async move { Ok(outcome) })
    }
}

#[derive(Default)]
struct MockRefundStatePort {
    calls: Mutex<u32>,
    statuses: Mutex<Vec<String>>,
    reconciliation_calls: Mutex<Vec<(String, String)>>,
    terminal: bool,
    reject_refunded: bool,
    fail_reconciliation: bool,
}

impl MockRefundStatePort {
    fn calls(&self) -> u32 {
        *self.calls.lock().expect("state lock")
    }

    fn statuses(&self) -> Vec<String> {
        self.statuses.lock().expect("state lock").clone()
    }

    fn reconciliation_calls(&self) -> Vec<(String, String)> {
        self.reconciliation_calls
            .lock()
            .expect("reconciliation lock")
            .clone()
    }
}

impl RefundNotifyStatePort for MockRefundStatePort {
    fn mark_owner_order_refund_status<'a>(
        &'a self,
        _attempt: &'a sdkwork_order_service::OrderPaymentSettlementAttempt,
        refund_status: &'a str,
    ) -> OwnerOrderRefundStateFuture<'a> {
        if self.reject_refunded && refund_status == "refunded" {
            return Box::pin(async {
                Err(CommerceServiceError::unsupported_capability(
                    "entitlement reversal is unavailable",
                ))
            });
        }
        *self.calls.lock().expect("state lock") += 1;
        self.statuses
            .lock()
            .expect("state lock")
            .push(refund_status.to_owned());
        let terminal = self.terminal;
        let refund_status = refund_status.to_owned();
        Box::pin(async move {
            Ok(OwnerOrderRefundStateOutcome {
                refund_status,
                terminal_preserved: terminal,
            })
        })
    }

    fn mark_owner_order_refund_reconciliation_required<'a>(
        &'a self,
        _attempt: &'a sdkwork_order_service::OrderPaymentSettlementAttempt,
        refund_id: &'a str,
        reason_code: &'a str,
    ) -> OwnerOrderRefundStateFuture<'a> {
        self.reconciliation_calls
            .lock()
            .expect("reconciliation lock")
            .push((refund_id.to_owned(), reason_code.to_owned()));
        let fail = self.fail_reconciliation;
        Box::pin(async move {
            if fail {
                Err(CommerceServiceError::provider_unavailable(
                    "reconciliation store is unavailable",
                ))
            } else {
                Ok(OwnerOrderRefundStateOutcome {
                    refund_status: ORDER_REFUND_STATUS_RECONCILIATION_REQUIRED.to_owned(),
                    terminal_preserved: false,
                })
            }
        })
    }
}

async fn run(
    verify: &MockNotifyVerifyPort,
    ingest: &MockRefundIngestPort,
    state: &MockRefundStatePort,
) -> Result<sdkwork_order_service::RefundNotifyProcessingOutcome, CommerceServiceError> {
    process_refund_notify(verify, ingest, state, "wechat_pay", &[], b"{}").await
}

#[tokio::test]
async fn refund_succeeded_marks_the_order_refunded() {
    let verify = MockNotifyVerifyPort {
        event: refund_event("wechat_pay"),
    };
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-r1".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-1", "succeeded")),
            payment_attempt: Some(notify_attempt("order-1")),
        },
    };
    let state = MockRefundStatePort::default();

    let outcome = run(&verify, &ingest, &state).await.expect("refund notify");

    assert_eq!(REFUND_NOTIFY_STATUS_REFUNDED, outcome.status);
    assert!(outcome.order_refund_marked);
    assert_eq!(1, state.calls());
    assert_eq!(vec!["refunded".to_owned()], state.statuses());
}

#[tokio::test]
async fn refund_failed_marks_the_order_refund_failed() {
    let verify = MockNotifyVerifyPort {
        event: refund_event("wechat_pay"),
    };
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-r2".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-2", "failed")),
            payment_attempt: Some(notify_attempt("order-2")),
        },
    };
    let state = MockRefundStatePort::default();

    let outcome = run(&verify, &ingest, &state).await.expect("refund notify");

    assert_eq!(REFUND_NOTIFY_STATUS_REFUND_FAILED, outcome.status);
    assert!(outcome.order_refund_marked);
    assert_eq!(vec!["refund_failed".to_owned()], state.statuses());
}

#[tokio::test]
async fn unmatched_refund_notify_is_accepted_without_order_effects() {
    let verify = MockNotifyVerifyPort {
        event: refund_event("stripe"),
    };
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-r3".to_owned(),
            replayed: false,
            refund: None,
            payment_attempt: Some(notify_attempt("order-3")),
        },
    };
    let state = MockRefundStatePort::default();

    let outcome = run(&verify, &ingest, &state).await.expect("refund notify");

    assert_eq!(REFUND_NOTIFY_STATUS_ACCEPTED, outcome.status);
    assert!(!outcome.order_refund_marked);
    assert_eq!(0, state.calls());
}

#[tokio::test]
async fn refund_without_original_attempt_is_accepted_without_order_effects() {
    let verify = MockNotifyVerifyPort {
        event: refund_event("alipay"),
    };
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-r4".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-4", "succeeded")),
            payment_attempt: None,
        },
    };
    let state = MockRefundStatePort::default();

    let outcome = run(&verify, &ingest, &state).await.expect("refund notify");

    assert_eq!(REFUND_NOTIFY_STATUS_ACCEPTED, outcome.status);
    assert!(!outcome.order_refund_marked);
    assert_eq!(0, state.calls());
}

#[tokio::test]
async fn terminal_refunded_order_is_preserved_on_late_failure_notify() {
    let verify = MockNotifyVerifyPort {
        event: refund_event("wechat_pay"),
    };
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-r5".to_owned(),
            replayed: true,
            refund: Some(refund_context("order-5", "failed")),
            payment_attempt: Some(notify_attempt("order-5")),
        },
    };
    let state = MockRefundStatePort {
        terminal: true,
        ..Default::default()
    };

    let outcome = run(&verify, &ingest, &state).await.expect("refund notify");

    // The state port reported the terminal preservation; the outcome
    // reflects that no order write happened.
    assert!(!outcome.order_refund_marked);
    assert_eq!(1, state.calls());
    assert_eq!(vec!["refund_failed".to_owned()], state.statuses());
}

#[tokio::test]
async fn missing_provider_event_id_derives_stable_fallback_identity() {
    let mut event = refund_event("alipay");
    event.provider_event_id = None;
    let verify = MockNotifyVerifyPort { event };
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-r6".to_owned(),
            replayed: false,
            refund: None,
            payment_attempt: None,
        },
    };
    let state = MockRefundStatePort::default();

    // The derived identity flows into the ingest port; with no refund match
    // the outcome is accepted. The derivation itself is covered by the
    // payment notify tests; here we just verify the flow stays consistent.
    let outcome = run(&verify, &ingest, &state).await.expect("refund notify");
    assert_eq!(REFUND_NOTIFY_STATUS_ACCEPTED, outcome.status);
    assert_eq!(0, state.calls());
}

#[derive(Default)]
struct RecordingRefundHandler {
    calls: Mutex<Vec<&'static str>>,
    reject_validation: bool,
    state_calls_before_handle: Mutex<Vec<u32>>,
    state: Option<Arc<MockRefundStatePort>>,
}
impl RefundNotifyHandler for RecordingRefundHandler {
    fn business_type(&self) -> &'static str {
        sdkwork_order_service::REFUND_NOTIFY_BUSINESS_REFUND
    }

    fn validate<'a>(
        &'a self,
        _ctx: &'a RefundNotifyContext,
        _attempt: &'a PaymentNotifyAttemptContext,
    ) -> RefundNotifyHandlerFuture<'a> {
        self.calls.lock().expect("handler lock").push("validate");
        let reject = self.reject_validation;
        Box::pin(async move {
            if reject {
                Err(CommerceServiceError::unsupported_capability(
                    "entitlement reversal is unavailable",
                ))
            } else {
                Ok(())
            }
        })
    }

    fn handle<'a>(
        &'a self,
        _ctx: &'a RefundNotifyContext,
        _attempt: &'a PaymentNotifyAttemptContext,
    ) -> RefundNotifyHandlerFuture<'a> {
        let state_calls = self
            .state
            .as_ref()
            .map_or(0, |state| MockRefundStatePort::calls(state.as_ref()));
        self.state_calls_before_handle
            .lock()
            .expect("handler lock")
            .push(state_calls);
        self.calls.lock().expect("handler lock").push("handle");
        Box::pin(async { Ok(()) })
    }
}

struct SingleHandlerRegistry(Arc<dyn RefundNotifyHandler>);

impl RefundNotifyHandlerRegistry for SingleHandlerRegistry {
    fn resolve(&self, business_type: &str) -> Option<Arc<dyn RefundNotifyHandler>> {
        (business_type == sdkwork_order_service::REFUND_NOTIFY_BUSINESS_REFUND)
            .then(|| self.0.clone())
    }
}

#[tokio::test]
async fn entitlement_validation_failure_prevents_order_settlement_and_business_effects() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-entitlement".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-entitlement", "succeeded")),
            payment_attempt: Some(notify_attempt("order-entitlement")),
        },
    };
    let state = MockRefundStatePort::default();
    let handler = Arc::new(RecordingRefundHandler {
        reject_validation: true,
        ..Default::default()
    });
    let registry = SingleHandlerRegistry(handler.clone());

    let error =
        process_refund_notify_verified(refund_event("wechat_pay"), &ingest, &state, &registry)
            .await
            .expect_err("unsupported entitlement refund must fail closed");

    assert_eq!(error.code(), "unsupported-capability");
    assert_eq!(
        vec!["validate"],
        *handler.calls.lock().expect("handler lock")
    );
    assert_eq!(0, state.calls());
    assert_eq!(
        vec![(
            "refund-order-entitlement".to_owned(),
            "entitlement_reversal_unavailable".to_owned()
        )],
        state.reconciliation_calls()
    );
}

#[tokio::test]
async fn order_settlement_guard_failure_records_reconciliation_without_business_effects() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-order-guard".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-guard", "succeeded")),
            payment_attempt: Some(notify_attempt("order-guard")),
        },
    };
    let state = MockRefundStatePort {
        reject_refunded: true,
        ..Default::default()
    };
    let handler = Arc::new(RecordingRefundHandler::default());
    let registry = SingleHandlerRegistry(handler.clone());

    let error =
        process_refund_notify_verified(refund_event("wechat_pay"), &ingest, &state, &registry)
            .await
            .expect_err("order settlement guard must fail closed");

    assert_eq!(error.code(), "unsupported-capability");
    assert_eq!(0, state.calls());
    assert_eq!(
        vec!["validate"],
        *handler.calls.lock().expect("handler lock")
    );
    assert_eq!(
        vec![(
            "refund-order-guard".to_owned(),
            "entitlement_reversal_unavailable".to_owned()
        )],
        state.reconciliation_calls()
    );
}

#[tokio::test]
async fn non_success_refund_rejection_does_not_record_success_reconciliation() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-refund-failed".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-failed", "failed")),
            payment_attempt: Some(notify_attempt("order-failed")),
        },
    };
    let state = MockRefundStatePort::default();
    let handler = Arc::new(RecordingRefundHandler {
        reject_validation: true,
        ..Default::default()
    });
    let registry = SingleHandlerRegistry(handler);

    let error =
        process_refund_notify_verified(refund_event("wechat_pay"), &ingest, &state, &registry)
            .await
            .expect_err("validation failure remains retryable");

    assert_eq!(error.code(), "unsupported-capability");
    assert!(state.reconciliation_calls().is_empty());
}

#[tokio::test]
async fn reconciliation_persistence_failure_does_not_ack_the_refund() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-reconciliation-failure".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-reconciliation-failure", "succeeded")),
            payment_attempt: Some(notify_attempt("order-reconciliation-failure")),
        },
    };
    let state = MockRefundStatePort {
        reject_refunded: true,
        fail_reconciliation: true,
        ..Default::default()
    };

    let error = process_refund_notify_verified(
        refund_event("wechat_pay"),
        &ingest,
        &state,
        &SingleHandlerRegistry(Arc::new(RecordingRefundHandler::default())),
    )
    .await
    .expect_err("reconciliation persistence failure must not be acked");

    assert_eq!(error.code(), "provider-unavailable");
    assert_eq!(1, state.reconciliation_calls().len());
}

#[tokio::test]
async fn validated_refund_runs_business_effects_after_order_settlement() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-validated".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-validated", "succeeded")),
            payment_attempt: Some(notify_attempt("order-validated")),
        },
    };
    let state = Arc::new(MockRefundStatePort::default());
    let handler = Arc::new(RecordingRefundHandler {
        state: Some(state.clone()),
        ..Default::default()
    });
    let registry = SingleHandlerRegistry(handler.clone());

    let outcome = process_refund_notify_verified(
        refund_event("wechat_pay"),
        &ingest,
        state.as_ref(),
        &registry,
    )
    .await
    .expect("validated refund");

    assert!(outcome.order_refund_marked);
    assert_eq!(1, state.calls());
    assert_eq!(
        vec!["validate", "handle"],
        *handler.calls.lock().expect("handler lock")
    );
    assert_eq!(
        vec![1],
        *handler
            .state_calls_before_handle
            .lock()
            .expect("handler lock")
    );
}

struct MockRefundSettlementPort {
    request: Option<RefundRequestSettlementContext>,
}

impl RefundRequestSettlementPort for MockRefundSettlementPort {
    fn load_refund_request_for_settlement<'a>(
        &'a self,
        _tenant_id: &'a str,
        _refund_no: &'a str,
    ) -> RefundRequestSettlementFuture<'a, Option<RefundRequestSettlementContext>> {
        let request = self.request.clone();
        Box::pin(async move { Ok(request) })
    }

    fn mark_refund_request_settled<'a>(
        &'a self,
        _tenant_id: &'a str,
        _organization_id: Option<&'a str>,
        _request_id: &'a str,
        _target_status: &'a str,
        _provider_reference_id: Option<&'a str>,
    ) -> RefundRequestSettlementFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }
}

fn subscription_refund_request() -> RefundRequestSettlementContext {
    RefundRequestSettlementContext {
        request_id: "refund-request-subscription".to_owned(),
        tenant_id: "tenant-1".to_owned(),
        organization_id: Some("org-1".to_owned()),
        owner_user_id: "user-1".to_owned(),
        original_order_id: "order-subscription".to_owned(),
        target_asset: "subscription".to_owned(),
        amount: "100".to_owned(),
        currency_code: "CNY".to_owned(),
        request_no: "refund-request-subscription".to_owned(),
        status: "provider_refund_processing".to_owned(),
        hold_id: Some("hold-subscription".to_owned()),
    }
}

#[tokio::test]
async fn account_value_handler_rejects_succeeded_subscription_target_before_order_state() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-subscription-target".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-subscription", "succeeded")),
            payment_attempt: Some(notify_attempt("order-subscription")),
        },
    };
    let state = MockRefundStatePort::default();
    let registry = refund_notify_handler_registry_with(
        Arc::new(MockRefundSettlementPort {
            request: Some(subscription_refund_request()),
        }),
        Arc::new(NoopAccountValueLedgerPort),
        None,
        None,
    );

    let error = process_refund_notify_verified(
        refund_event("wechat_pay"),
        &ingest,
        &state,
        registry.as_ref(),
    )
    .await
    .expect_err("subscription target must fail closed");

    assert_eq!(error.code(), "unsupported-capability");
    assert_eq!(0, state.calls());
}

#[tokio::test]
async fn account_value_handler_allows_processing_subscription_refund_without_side_effects() {
    let ingest = MockRefundIngestPort {
        outcome: RefundNotifyIngestOutcome {
            webhook_event_id: "webhook-subscription-processing".to_owned(),
            replayed: false,
            refund: Some(refund_context("order-subscription", "processing")),
            payment_attempt: Some(notify_attempt("order-subscription")),
        },
    };
    let state = MockRefundStatePort::default();
    let registry = refund_notify_handler_registry_with(
        Arc::new(MockRefundSettlementPort {
            request: Some(subscription_refund_request()),
        }),
        Arc::new(NoopAccountValueLedgerPort),
        None,
        None,
    );

    let outcome = process_refund_notify_verified(
        refund_event("wechat_pay"),
        &ingest,
        &state,
        registry.as_ref(),
    )
    .await
    .expect("processing refund carries no settled money movement");

    assert_eq!("refunding", outcome.status);
    assert_eq!(1, state.calls());
}
