//! Payment-success handler for dispatch subjects (`local_service` instant
//! track and `professional_service` enterprise track).
//!
//! The handler captures the dispatch task store at construction, so the
//! settlement port bundle (`OwnerOrderSettlementPorts`) stays unchanged. The
//! composed registry built by the service host registers one handler
//! instance per business type; task creation is idempotent by order, so
//! webhook redelivery and the compensation sweep replay safely.

use std::sync::Arc;

use crate::service::payment_notify::{
    PaymentNotifyContext, PaymentNotifyHandler, PaymentNotifyHandlerFuture,
    PaymentNotifyHandlingOutcome,
};
use crate::{
    dispatch_create_idempotency_key, DispatchCreateContext, DispatchProfile, DispatchTaskStore,
};

/// Fulfillment outcome status returned to the settlement pipeline. This is a
/// settlement-local string only; it is never written to
/// `commerce_order.fulfillment_status` (the 0034 CHECK whitelist has no such
/// value).
pub const DISPATCH_FULFILLMENT_STATUS: &str = "dispatch_pending";

/// Notify handler creating the dispatch task for one paid service order.
pub struct DispatchNotifyHandler {
    business_type: &'static str,
    profile: DispatchProfile,
    store: Arc<dyn DispatchTaskStore>,
}

impl DispatchNotifyHandler {
    pub fn new(
        business_type: &'static str,
        profile: DispatchProfile,
        store: Arc<dyn DispatchTaskStore>,
    ) -> Self {
        Self {
            business_type,
            profile,
            store,
        }
    }
}

/// Demand-claim handoff handler (Q13-A): the awarded claim already ran its
/// own delivery lifecycle, so payment success only records the mirrored
/// task (and its earning when the claim completed) through the store's
/// record path. Stages are never duplicated onto the claim path.
pub struct DemandClaimRecordNotifyHandler {
    store: Arc<dyn DispatchTaskStore>,
}

impl DemandClaimRecordNotifyHandler {
    pub fn new(store: Arc<dyn DispatchTaskStore>) -> Self {
        Self { store }
    }
}

impl PaymentNotifyHandler for DemandClaimRecordNotifyHandler {
    fn business_type(&self) -> &'static str {
        crate::service::payment_notify::PAYMENT_NOTIFY_BUSINESS_DEMAND_CLAIM
    }

    fn handle<'ports, 'data>(
        &'ports self,
        ctx: PaymentNotifyContext<'ports, 'data>,
    ) -> PaymentNotifyHandlerFuture<'ports, 'data>
    where
        'data: 'ports,
    {
        Box::pin(async move {
            let outcome = self
                .store
                .create_record_task_for_paid_order(DispatchCreateContext {
                    tenant_id: ctx.attempt.tenant_id.clone(),
                    organization_id: ctx.attempt.organization_id.clone(),
                    order_id: ctx.attempt.order_id.clone(),
                    owner_user_id: ctx.attempt.owner_user_id.clone(),
                    paid_at: ctx.paid_at.to_owned(),
                    request_no: ctx.request_no.to_owned(),
                    idempotency_key: dispatch_create_idempotency_key(&ctx.attempt.order_id),
                    profile: DispatchProfile::Professional,
                })
                .await?;
            Ok(PaymentNotifyHandlingOutcome {
                accepted: true,
                replayed: outcome.replayed,
                points_credited: 0,
                status: DISPATCH_FULFILLMENT_STATUS.to_owned(),
            })
        })
    }
}

impl PaymentNotifyHandler for DispatchNotifyHandler {
    fn business_type(&self) -> &'static str {
        self.business_type
    }

    fn handle<'ports, 'data>(
        &'ports self,
        ctx: PaymentNotifyContext<'ports, 'data>,
    ) -> PaymentNotifyHandlerFuture<'ports, 'data>
    where
        'data: 'ports,
    {
        Box::pin(async move {
            let outcome = self
                .store
                .create_task_for_paid_order(DispatchCreateContext {
                    tenant_id: ctx.attempt.tenant_id.clone(),
                    organization_id: ctx.attempt.organization_id.clone(),
                    order_id: ctx.attempt.order_id.clone(),
                    owner_user_id: ctx.attempt.owner_user_id.clone(),
                    paid_at: ctx.paid_at.to_owned(),
                    request_no: ctx.request_no.to_owned(),
                    idempotency_key: dispatch_create_idempotency_key(&ctx.attempt.order_id),
                    profile: self.profile,
                })
                .await?;
            Ok(PaymentNotifyHandlingOutcome {
                accepted: true,
                replayed: outcome.replayed,
                points_credited: 0,
                status: DISPATCH_FULFILLMENT_STATUS.to_owned(),
            })
        })
    }
}
