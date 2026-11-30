//! Best-effort promotion discount release for terminal order states.
//!
//! The promotion module reserves coupon budget when a discount is applied to an
//! unpaid order. Payment success settles that reservation; a buyer cancel or an
//! admin cancel/close must release it, otherwise the budget stays reserved
//! until the promotion stale sweeper catches it. Release is idempotent at the
//! promotion boundary: a replay after the reservation was already released
//! returns `0`.

use sdkwork_contract_service::CommerceServiceError;

use crate::{PromotionDiscountPort, PromotionDiscountSettlementRequest};

/// Releases every promotion discount reservation attached to an order that
/// reached a terminal non-paid state (`cancelled` / `closed`).
///
/// Returns the number of reservations released. A replay after release returns
/// `Ok(0)` instead of failing, so a cancel/close command stays idempotent.
pub async fn release_order_promotion_discount(
    promotion: &dyn PromotionDiscountPort,
    tenant_id: &str,
    organization_id: Option<&str>,
    order_id: &str,
) -> Result<usize, CommerceServiceError> {
    promotion
        .release_discounts(PromotionDiscountSettlementRequest {
            tenant_id: tenant_id.to_owned(),
            organization_id: organization_id.map(str::to_owned),
            order_id: order_id.to_owned(),
        })
        .await
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Mutex;

    use sdkwork_contract_service::CommerceServiceError;

    use crate::{
        PromotionDiscountFuture, PromotionDiscountOutcome, PromotionDiscountPort,
        PromotionDiscountRequest, PromotionDiscountSettlementRequest,
    };

    use super::release_order_promotion_discount;

    /// An idempotent promotion boundary: the first release of an order reports
    /// one released reservation, every replay reports zero.
    #[derive(Default)]
    struct RecordingReleasePromotion {
        requests: Mutex<Vec<PromotionDiscountSettlementRequest>>,
        released: Mutex<HashSet<String>>,
    }

    impl PromotionDiscountPort for RecordingReleasePromotion {
        fn apply_discount<'a>(
            &'a self,
            _request: PromotionDiscountRequest,
        ) -> PromotionDiscountFuture<'a, PromotionDiscountOutcome> {
            Box::pin(async move {
                Err(CommerceServiceError::storage(
                    "apply is not part of the release test",
                ))
            })
        }

        fn settle_discounts<'a>(
            &'a self,
            _request: PromotionDiscountSettlementRequest,
        ) -> PromotionDiscountFuture<'a, usize> {
            Box::pin(async move {
                Err(CommerceServiceError::storage(
                    "settle is not part of the release test",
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
                let newly_released = self
                    .released
                    .lock()
                    .expect("released orders")
                    .insert(request.order_id);
                Ok(usize::from(newly_released))
            })
        }
    }

    #[tokio::test]
    async fn cancelling_an_order_releases_once_and_a_replay_is_a_no_op() {
        let promotion = RecordingReleasePromotion::default();

        let released =
            release_order_promotion_discount(&promotion, "tenant-1", Some("org-1"), "order-1")
                .await
                .expect("first release");
        assert_eq!(released, 1);

        let replayed =
            release_order_promotion_discount(&promotion, "tenant-1", Some("org-1"), "order-1")
                .await
                .expect("replayed release");
        assert_eq!(replayed, 0, "a second release must be a no-op");

        let requests = promotion.requests.lock().expect("release requests");
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| {
            request.tenant_id == "tenant-1"
                && request.organization_id.as_deref() == Some("org-1")
                && request.order_id == "order-1"
        }));
    }
}
