//! Owner-initiated order cancel orchestration (payments before order state).

use sdkwork_contract_service::CommerceServiceError;
use sdkwork_order_service::{
    physical_inventory_release_idempotency_key, physical_order_fulfillment_requires_release,
    release_order_promotion_discount, CancelOwnerOrderCommand, OrderOwnerDetailQuery,
    PhysicalInventoryReservationPort, PromotionDiscountPort, ReleasePhysicalOrderInventoryRequest,
};

use crate::order_router::{CommerceOrderStore, OwnerOrderPaymentStore};

/// Close payment intents first, then cancel the order.
///
/// Payment cancellation is attempted before mutating order status so a PSP
/// failure does not leave a cancelled order with still-open payment attempts.
pub async fn cancel_owner_order_with_payments(
    orders: &dyn CommerceOrderStore,
    payments: &dyn OwnerOrderPaymentStore,
    command: CancelOwnerOrderCommand,
) -> Result<(), CommerceServiceError> {
    payments
        .cancel_owner_order_payments(command.clone())
        .await?;
    orders.cancel_owner_order(command).await
}

pub async fn cancel_owner_order_with_payments_and_inventory(
    orders: &dyn CommerceOrderStore,
    payments: &dyn OwnerOrderPaymentStore,
    inventory: &dyn PhysicalInventoryReservationPort,
    promotion: &dyn PromotionDiscountPort,
    command: CancelOwnerOrderCommand,
    request_no: &str,
) -> Result<(), CommerceServiceError> {
    // Only orders that successfully reserved physical inventory need a
    // release. Skipping the inventory port for non-physical orders keeps
    // their cancellation independent of the inventory schema.
    let requires_inventory_release = orders
        .retrieve_owner_order_fulfillment_status(OrderOwnerDetailQuery {
            tenant_id: command.tenant_id.clone(),
            organization_id: command.organization_id.clone(),
            owner_user_id: command.owner_user_id.clone(),
            order_id: command.order_id.clone(),
        })
        .await?
        .map(|status| physical_order_fulfillment_requires_release(Some(status.as_str())))
        .unwrap_or(false);
    let release = ReleasePhysicalOrderInventoryRequest {
        tenant_id: command.tenant_id.clone(),
        order_id: command.order_id.clone(),
        reason_code: command
            .cancel_type
            .clone()
            .unwrap_or_else(|| "buyer_cancelled".to_owned()),
        request_no: request_no.to_owned(),
        idempotency_key: physical_inventory_release_idempotency_key(&command.order_id),
    };
    let organization_id = command.organization_id.clone();
    cancel_owner_order_with_payments(orders, payments, command).await?;
    // The order is cancelled, so its promotion discount reservation must not
    // keep budget reserved. Release is idempotent and best-effort: a promotion
    // outage is logged because the promotion stale sweeper is the backstop, and
    // the cancellation itself must not be rolled back for a cross-module
    // failure.
    if let Err(error) = release_order_promotion_discount(
        promotion,
        &release.tenant_id,
        organization_id.as_deref(),
        &release.order_id,
    )
    .await
    {
        tracing::warn!(
            target = "order.cancel",
            order_id = %release.order_id,
            error = ?error,
            "failed to release promotion discount reservations for the cancelled order"
        );
    }
    if requires_inventory_release {
        inventory.release_physical_order_inventory(release).await?;
    }
    Ok(())
}

/// Best-effort rollback when a recharge checkout create succeeded but pay failed.
pub async fn compensate_failed_recharge_pay(
    orders: &dyn CommerceOrderStore,
    payments: &dyn OwnerOrderPaymentStore,
    command: CancelOwnerOrderCommand,
) {
    let _ = cancel_owner_order_with_payments(orders, payments, command).await;
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Mutex;

    use sdkwork_order_service::{
        CancelOwnerOrderCommand, OrderOwnerDetail, OrderOwnerDetailQuery, OrderOwnerEventListQuery,
        OrderOwnerEventPage, OrderOwnerListPage, OrderOwnerListQuery, OrderOwnerPaymentStatus,
        OrderOwnerStatistics, PromotionDiscountFuture, PromotionDiscountOutcome,
        PromotionDiscountPort, PromotionDiscountRequest, PromotionDiscountSettlementRequest,
        UnavailablePhysicalInventoryReservationPort,
    };

    use crate::order_router::{CommerceOrderFuture, CommerceOrderStore, OwnerOrderPaymentStore};

    use super::cancel_owner_order_with_payments_and_inventory;

    #[derive(Default)]
    struct RecordingOrderStore {
        cancelled: Mutex<Vec<String>>,
    }

    impl CommerceOrderStore for RecordingOrderStore {
        fn list_owner_orders<'a>(
            &'a self,
            _query: OrderOwnerListQuery,
        ) -> CommerceOrderFuture<'a, OrderOwnerListPage> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }

        fn retrieve_owner_order<'a>(
            &'a self,
            _query: OrderOwnerDetailQuery,
        ) -> CommerceOrderFuture<'a, Option<OrderOwnerDetail>> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }

        fn retrieve_owner_order_payment_status<'a>(
            &'a self,
            _query: OrderOwnerDetailQuery,
        ) -> CommerceOrderFuture<'a, Option<OrderOwnerPaymentStatus>> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }

        fn retrieve_owner_order_fulfillment_status<'a>(
            &'a self,
            _query: OrderOwnerDetailQuery,
        ) -> CommerceOrderFuture<'a, Option<String>> {
            // No physical reservation: the inventory release stays out of this
            // test without hiding the promotion release.
            Box::pin(async move { Ok(None) })
        }

        fn retrieve_owner_order_statistics<'a>(
            &'a self,
            _tenant_id: String,
            _organization_id: Option<String>,
            _owner_user_id: String,
        ) -> CommerceOrderFuture<'a, OrderOwnerStatistics> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }

        fn list_owner_order_events<'a>(
            &'a self,
            _query: OrderOwnerEventListQuery,
        ) -> CommerceOrderFuture<'a, OrderOwnerEventPage> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }

        fn cancel_owner_order<'a>(
            &'a self,
            command: CancelOwnerOrderCommand,
        ) -> CommerceOrderFuture<'a, ()> {
            Box::pin(async move {
                self.cancelled
                    .lock()
                    .expect("cancelled orders")
                    .push(command.order_id);
                Ok(())
            })
        }

        fn confirm_owner_order_receipt<'a>(
            &'a self,
            _query: OrderOwnerDetailQuery,
            _request_no: String,
        ) -> CommerceOrderFuture<'a, ()> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }
    }

    struct NoopOwnerOrderPayments;

    impl OwnerOrderPaymentStore for NoopOwnerOrderPayments {
        fn pay_owner_order<'a>(
            &'a self,
            _command: sdkwork_order_service::PayOwnerOrderCommand,
        ) -> CommerceOrderFuture<'a, sdkwork_order_service::PayOwnerOrderOutcome> {
            Box::pin(async move { unimplemented!("not used by the cancel path") })
        }

        fn cancel_owner_order_payments<'a>(
            &'a self,
            _command: CancelOwnerOrderCommand,
        ) -> CommerceOrderFuture<'a, ()> {
            Box::pin(async move { Ok(()) })
        }
    }

    /// Promotion boundary double: the first release of an order reports one
    /// released reservation, every replay reports zero.
    #[derive(Default)]
    struct RecordingPromotionRelease {
        requests: Mutex<Vec<PromotionDiscountSettlementRequest>>,
        released: Mutex<HashSet<String>>,
    }

    impl PromotionDiscountPort for RecordingPromotionRelease {
        fn apply_discount<'a>(
            &'a self,
            _request: PromotionDiscountRequest,
        ) -> PromotionDiscountFuture<'a, PromotionDiscountOutcome> {
            Box::pin(async move {
                Err(sdkwork_contract_service::CommerceServiceError::storage(
                    "apply is not part of the cancel test",
                ))
            })
        }

        fn settle_discounts<'a>(
            &'a self,
            _request: PromotionDiscountSettlementRequest,
        ) -> PromotionDiscountFuture<'a, usize> {
            Box::pin(async move {
                Err(sdkwork_contract_service::CommerceServiceError::storage(
                    "settle is not part of the cancel test",
                ))
            })
        }

        fn release_discounts<'a>(
            &'a self,
            request: PromotionDiscountSettlementRequest,
        ) -> PromotionDiscountFuture<'a, usize> {
            Box::pin(async move {
                self.requests
                    .lock()
                    .expect("release requests")
                    .push(request.clone());
                Ok(usize::from(
                    self.released
                        .lock()
                        .expect("released orders")
                        .insert(request.order_id),
                ))
            })
        }
    }

    fn cancel_command() -> CancelOwnerOrderCommand {
        CancelOwnerOrderCommand::with_cancel_type(
            "tenant-1",
            Some("org-1"),
            "user-1",
            "order-1",
            Some("buyer changed mind"),
            Some("user_request"),
        )
        .expect("cancel command")
    }

    #[tokio::test]
    async fn owner_cancel_releases_the_discount_reservation_once() {
        let store = RecordingOrderStore::default();
        let payments = NoopOwnerOrderPayments;
        let promotion = RecordingPromotionRelease::default();
        let inventory = UnavailablePhysicalInventoryReservationPort;

        cancel_owner_order_with_payments_and_inventory(
            &store,
            &payments,
            &inventory,
            &promotion,
            cancel_command(),
            "cancel-order-1",
        )
        .await
        .expect("first cancel");
        assert_eq!(
            *store.cancelled.lock().expect("cancelled orders"),
            vec!["order-1".to_owned()]
        );
        assert_eq!(
            promotion.requests.lock().expect("release requests").len(),
            1,
            "cancelling the order must release its promotion discount reservation"
        );

        cancel_owner_order_with_payments_and_inventory(
            &store,
            &payments,
            &inventory,
            &promotion,
            cancel_command(),
            "cancel-order-1",
        )
        .await
        .expect("replayed cancel");
        let requests = promotion.requests.lock().expect("release requests");
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].tenant_id, "tenant-1");
        assert_eq!(requests[1].organization_id.as_deref(), Some("org-1"));
        assert_eq!(requests[1].order_id, "order-1");
        assert_eq!(
            promotion.released.lock().expect("released orders").len(),
            1,
            "a second release must be a no-op"
        );
        assert_eq!(
            store.cancelled.lock().expect("cancelled orders").len(),
            2,
            "the order-store replay stays idempotent at its own boundary"
        );
    }
}
