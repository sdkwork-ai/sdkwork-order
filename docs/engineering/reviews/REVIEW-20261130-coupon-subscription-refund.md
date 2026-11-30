# REVIEW-20261130 — Coupon-granted subscription refunds through the order refund workflow

Task tree: `tree-7162357396074683` / task `ent-refund`.
Scope: `D:\sdkwork-space\sdkwork-order` (`main`). Sibling modules inspected read-only:
`sdkwork-promotion` (reversal contract, commit `ac96b78`), `sdkwork-membership` (coupon
subscription revoke contract, commit `9867b6c`).

Supersedes the "Missing contract" section of
`REVIEW-20261130-membership-entitlement-refund.md`: both owning-module capabilities now
exist, so the order refund workflow no longer rejects the target.

## Defect

`load_original_order_refund_basis` reported a coupon-granted subscription
(`coupon_recharge` order + item snapshot `couponBenefit.kind = subscription`) as a basis
the execution path rejected with `COUPON_SUBSCRIPTION_REFUND_REQUIRES_REVOKE`, because
promotion had no coupon-redemption reversal and membership had no coupon-subscription
revoke. A refund could therefore never withdraw a coupon-granted entitlement, and a
partially reversed refund had no resumable state.

## Change

1. **Order-side ports.**
   - `CouponRedemptionReversalPort` (promotion): `CouponRedemptionReversalRequest` →
     `CouponRedemptionReversalOutcome`; the outcome reports the recorded benefit kind,
     granted amount/currency, restored coupon status/quantity and `replayed`.
   - `CouponSubscriptionRevokePort` (membership): `CouponSubscriptionRevokeRequest` →
     `CouponSubscriptionRevokeOutcome`; the outcome reports the revocation id,
     subscription id, revoked grant count and `replayed`.
   - `Noop*` adapters fail closed; both ports are wired through `OrderServiceHost`
     (`coupon_redemption_reversal_port`, `coupon_subscription_revoke_port`) and the
     backend commerce-admin router state exactly like `MembershipPurchaseRefundPort`.
2. **Adapters.** `sdkwork-order-integration-promotion` calls
   `PostgresCommercePromotionStore::reverse_promotion_code_redemption_for_order`;
   `sdkwork-order-integration-membership` calls
   `MembershipCouponSubscriptionRevokePort::revoke_coupon_subscription` with the raw
   tenant/organization/owner strings mapped onto `AppMembershipSubject`. The promotion
   adapter maps the recorded benefit kind onto the order asset enum and parses the
   granted amount as integer minor units.
3. **Creation/approval.** `OriginalOrderRefundBasis::CouponGrantedSubscription` now
   carries the captured `order_total` amount and currency. Creation/approval require
   `target_asset = subscription`, the exact captured amount and currency. A coupon
   redemption order normally captured zero money; a future mixed coupon/payment order
   with a positive captured amount is carried through the same path.
4. **Execution (`execute_coupon_granted_subscription_refund`).**
   - A captured amount of 0 moves no provider money, so the provider refund executor is
     not called and the refund request id becomes the stable `refundId`; a positive
     captured amount still runs the provider refund first with the unchanged
     deterministic payment identity.
   - Promotion reversal runs first (`coupon-redemption-reversal:{refundId}`), then an
     order-side asset credit is reversed only when the reversal outcome says the coupon
     fulfilment credited one (`coupon-redemption-asset-reversal:{refundId}`); a
     subscription benefit credits the membership module, so the order ledger is
     untouched.
   - Membership revoke runs last (`membership-coupon-revoke:{refundId}`).
   - Both owning-module calls carry the original order's `request_no` as their
     `request_no` evidence (falling back to the review request number only for legacy
     orders that did not record one), so the promotion/membership audit rows point at
     the order that granted the entitlement.
   - A failure after an earlier step committed leaves the request in
     `provider_refund_processing` (never `refunded`), writes an
     `entitlement_refund_progress` order audit event carrying the applied coupon facts
     and the failed stage, and returns the error. `Retry` replays the same owning-module
     identities.
   - On success, `settle_entitlement_refund` writes the refund request, the owner order
     `refund_status` and the `refund_succeeded` / `entitlement_refund_succeeded` audit
     events in one transaction. The entitlement event `payload_json` records
     `couponReversal` (wallet coupon, restored status/quantity, replayed flags, whether an
     order asset was reversed, subscription id, revoked grant count).
5. **Store.** `entitlement_refund_basis` resolves the captured amount for both membership
   shapes; refund creation validates the coupon basis exactly like the paid membership
   basis. `record_entitlement_refund_progress` writes the resumable audit event, and
   `insert_order_event_with_payload_postgres` is the one event writer that accepts a JSON
   payload (the default writer still writes `{}`).
6. **App surface.** Owner refund creation accepts a zero amount for the `subscription`
   target (a coupon-granted subscription captured no money); every other target keeps the
   positive-amount rule and the store still enforces the exact captured amount.

## Verification

PostgreSQL URL: `postgresql://postgres@127.0.0.1:55441/postgres`.

- `cargo test -p sdkwork-order-service --lib` — 101 passed.
- `cargo test -p sdkwork-order-service` — 101 + 21 + 19 + 19 + 8 + 11 + 9 + 13 passed
  (new `account_value_request_execution_standard` coupon tests: happy path, replay,
  promotion failure, membership failure after promotion success + retry, order-side asset
  reversal).
- `cargo test -p sdkwork-order-repository-sqlx --lib` (URL set) — 84 passed.
- `cargo test -p sdkwork-order-repository-sqlx` (URL set) — 14 integration binaries green,
  including new `coupon_subscription_refund_postgres.rs` (3) and the updated membership
  refund / lifecycle suites.
- `cargo test -p sdkwork-order-integration-promotion` — 3 passed (new benefit-kind and
  minor-unit mapping tests).
- `cargo test -p sdkwork-order-integration-membership` — 4 passed.
- `cargo test -p sdkwork-routes-order-backend-api` — 15 + 4 + 3 passed.
- `cargo test -p sdkwork-routes-order-app-api` — 75 + 2 + 3 + 4 passed.
- `node tests/static/openapi-contract.test.mjs` — 9 passed / 0 failed.
- `node ../sdkwork-specs/tools/check-database-framework-standard.mjs --root .` — passed.
- `cargo fmt -p <changed packages> -- --check` — clean.

## PostgreSQL coverage level

The order repository owns the order tables. Promotion and membership tables are owned and
migrated by their own repositories; the order test bootstrap cannot install them without
coupling to sibling migration files. The live order-level suite therefore runs the real
order store (refund creation, basis resolution, resumable progress audit, one-transaction
settlement, deterministic replay) against a real PostgreSQL schema, and asserts the exact
promotion-reversal / membership-revoke boundary calls (order id, request no, refund
identity, reason) with recording fake ports. The real reversal/revoke SQL is covered by
the owning repositories' live PostgreSQL suites:
`sdkwork-promotion/crates/sdkwork-commerce-promotion-repository-sqlx/tests/pg_coupon_redemption_reversal.rs`
and
`sdkwork-membership/crates/sdkwork-membership-repository-sqlx/tests/membership_coupon_subscription_revoke_live_postgres.rs`.

## Residual risk / deferred

- Backend admin refund creation still defaults `targetAsset` to `token_bank` and its
  OpenAPI schema does not expose `targetAsset`, so an operator cannot create a
  subscription-target refund from that surface. Wiring it needs an OpenAPI/contract change
  and SDK regeneration, which is outside this round.
- The PSP-refund-webhook entitlement path still compensates only paid membership
  purchases; a coupon-granted order produces no provider refund, so no webhook path is
  expected. If a future mixed coupon/payment order refunds at the provider, its webhook
  reversal is not implemented.
- A refund rejected after the promotion reversal committed would leave the coupon reversed
  without the membership revoke. The reject path does not reverse coupon progress; it is
  an explicit operator decision and should be handled with a dedicated coupon-restore
  operation if the product needs it.
