//! Dispatch task creation port used by the payment-success notify handler.
//!
//! The handler runs inside the order settlement pipeline (service crate) and
//! must not depend on the SQL repository implementation, so task creation is
//! expressed as this port; `sdkwork-order-repository-sqlx` provides the
//! PostgreSQL implementation and the service host wires it into the composed
//! notify registry.

use std::future::Future;
use std::pin::Pin;

use sdkwork_contract_service::CommerceServiceError;

use crate::DispatchProfile;

/// Facts of one paid order handed to the dispatch store.
#[derive(Clone, Debug)]
pub struct DispatchCreateContext {
    pub tenant_id: String,
    pub organization_id: Option<String>,
    pub order_id: String,
    pub owner_user_id: String,
    pub paid_at: String,
    pub request_no: String,
    pub idempotency_key: String,
    pub profile: DispatchProfile,
}

/// Outcome of dispatch task creation (idempotent by order).
#[derive(Clone, Debug)]
pub struct DispatchCreateOutcome {
    pub task_id: String,
    pub created: bool,
    pub replayed: bool,
}

pub type DispatchCreateFuture<'a> =
    Pin<Box<dyn Future<Output = Result<DispatchCreateOutcome, CommerceServiceError>> + Send + 'a>>;

/// Creates the dispatch task for one paid service order, exactly once.
pub trait DispatchTaskStore: Send + Sync {
    fn create_task_for_paid_order<'a>(
        &'a self,
        context: DispatchCreateContext,
    ) -> DispatchCreateFuture<'a>;

    /// Q13-A handoff: create the record-type task mirroring an awarded
    /// demand claim whose delivery already happened on the claim itself
    /// (no stage duplication). Idempotent by order, like task creation.
    fn create_record_task_for_paid_order<'a>(
        &'a self,
        context: DispatchCreateContext,
    ) -> DispatchCreateFuture<'a>;
}

pub const DISPATCH_TASK_STORE_PORT: &str = "commerce.dispatch_task_store";

/// Idempotency key builders shared by the handler and the compensation sweep.
pub fn dispatch_create_idempotency_key(order_id: &str) -> String {
    format!("dispatch:create:{order_id}")
}

pub fn dispatch_cancel_refund_idempotency_key(task_id: &str) -> String {
    format!("dispatch-cancel:{task_id}")
}

pub fn dispatch_earning_credit_idempotency_key(earning_id: &str) -> String {
    format!("dispatch-earning:{earning_id}")
}
