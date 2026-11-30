# REVIEW-20261130 — Membership entitlement refunds through the order refund workflow

Task tree: `tree-7162357396074683` / task `ent-refund`.
Scope: `D:\sdkwork-space\sdkwork-order` (`main`). Sibling modules inspected read-only:
`sdkwork-membership`, `sdkwork-promotion`.

## Defect

Order refund creation/approval failed closed for `membership`/`subscription` targets:
`ensure_order_entitlement_refund_supported` rejected the order subject, the account
value store rejected `target_asset = subscription`, and the execution service rejected
the asset again. Only the PSP-initiated refund webhook compensated membership, and it
could not advance `commerce_order.refund_status` because the same guard ran inside the
state-port write. Coupon-granted subscriptions had no reversal at all.

## Change

1. **Entitlement refund basis.** `AccountValueRequestExecutionStore` now resolves the
   original order's refund basis (`OriginalOrderRefundBasis::{None, PaidMembership,
   CouponGrantedSubscription}`) from order-owned tables: subject, item snapshot
   (`targetAsset` / `assetCode` / `action` / `quantity` / `couponBenefit.kind`), the
   single `order_total` breakdown (captured amount + currency) and payment-attempt
   callback evidence.
2. **Creation/approval enabled for paid membership orders.** The blanket rejections
   were removed. A membership order refund must target `subscription` and equal the
   captured `order_total` amount exactly; the existing per-order advisory lock and
   `payable >= in_flight + this refund` insert predicate are unchanged. Other orders
   may not claim the subscription target.
3. **Execution routes through `MembershipPurchaseRefundPort`.** The provider refund
   runs first; only on `succeeded` is `compensate_paid_purchase` invoked with
   `refund_id = commerce_refund.id`, `refund_no` resolved from the linked
   `commerce_refund` row, `amount = captured amount`, and idempotency identity
   `membership-refund:{refundId}` — the same identity the PSP webhook path uses, so a
   racing/replayed webhook is a membership-owned replay. `add_seats` orders resolve
   `action = add_seats` and the seat quantity; the membership owner performs the seat
   removal.
4. **Terminal settlement is one transaction.** `settle_entitlement_refund` writes the
   refund-request terminal status, the owner-order `refund_status = refunded` and both
   audit events (`refund_succeeded`, `entitlement_refund_succeeded`) in one commit.
   `refund_succeeded` keeps the notify path's stable event identity, so either path
   produces exactly one row.
5. **Notify state port no longer blanket-rejects entitlement orders.** The refund
   handler's `validate` already enforces compensation before the order state advances;
   the redundant guard is removed so a compensated webhook refund can reach `refunded`.
6. Wired `MembershipPurchaseRefundPort` through `OrderServiceHost` into the backend
   commerce-admin router.

## Missing contract (task 3 — coupon-granted subscriptions)

Coupon-granted subscriptions (`coupon_recharge` order + `couponBenefit.kind =
subscription`, delivered by `MembershipPurchaseFulfillmentPort::fulfill_coupon_subscription`)
have **no reversal contract in either owning module**:

- The promotion module records the grant as a **coupon code redemption**
  (`promotion_user_coupon.status = redeemed` + coupon ledger/attempt rows). Its only
  reversal write is `promotions.discountApplications.reversals.create`
  (`reverse_promotion_discount`), which requires a live `promotion_discount_application`
  row and only restores an order-discount coupon. The backend-only `void_user_coupon`
  explicitly rejects redeemed coupons. No coupon-redemption reversal operation exists.
- The membership module grants the subscription through an internal purchase whose
  `membership_purchase_fulfillment` snapshot has no captured money;
  `CompensateMembershipPurchaseCommand` requires a positive paid amount, and no
  coupon-subscription revoke command exists.

Required contract to unblock: a promotion-owned redemption reversal keyed by the coupon
order/redemption (restore the user coupon and its stock/budget counters) **and** a
membership-owned coupon-subscription revoke (cancel the coupon-granted subscription and
its quota grants), both idempotent. Until both exist, the order refund workflow rejects
the target with `unsupported_capability` and the exact message in
`COUPON_SUBSCRIPTION_REFUND_REQUIRES_REVOKE`; no compensation is invented locally.

> Follow-up (2026-11-30): both owning-module contracts now exist and are wired into the
> order refund workflow. This section is retained as the historical gap record; see
> `REVIEW-20261130-coupon-subscription-refund.md` for the implemented flow and evidence.

## Verification

- `cargo test -p sdkwork-order-service --lib` — 101 passed.
- `cargo test -p sdkwork-order-service` — 101 + 21 + 19 + 15 + 8 + 11 + 9 + 13 passed.
- `cargo test -p sdkwork-order-repository-sqlx --lib` (URL set) — 84 passed.
- `cargo test -p sdkwork-order-repository-sqlx` (URL set) — all 12 integration binaries green,
  including new `membership_refund_postgres.rs` (3) and the rewritten
  `order_lifecycle_state_machine.rs` (10).
- `cargo test -p sdkwork-routes-order-backend-api --lib` — 15 passed;
  `--test backend_openapi_routes` — 4 passed.
- `cargo test -p sdkwork-routes-order-app-api --lib` — 75 passed.
- `node tests/static/openapi-contract.test.mjs` — 9 passed / 0 failed.
- `node ../sdkwork-specs/tools/check-database-framework-standard.mjs --root .` — passed.
- `pnpm db:materialize:contract` run twice — 31 tables materialized, no working-tree diff.

## Residual risk

- After-sales refunds (`execute_after_sales_refund`) still hardcode the `token_bank`
  target; a membership after-sales case now fails with the target validation instead of
  the old unsupported-capability. Enabling that surface needs the after-sales path to
  resolve the order basis first (not in scope).
- The webhook path relies on the configured refund handler registry to compensate before
  the order state advances; a deployment that registers no handler for `refund` would
  advance order state without compensation (pre-existing pipeline contract for all
  asset refunds).
