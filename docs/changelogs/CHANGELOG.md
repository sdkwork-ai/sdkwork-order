# SDKWork Order Changelog

Status: active
Owner: SDKWork maintainers
Specs: DOCUMENTATION_SPEC.md, RELEASE_SPEC.md

## Unreleased

### Changed

- Registered the coupon-redemption domain error block `61101`–`61118` for
  `orders.couponRedemptions.create` per `API_SPEC.md` section 15.3. The
  endpoint now keeps distinct rejection reasons distinct instead of collapsing
  every conflict into `40901`.
- `ProblemDetail` carries the stable numeric `code`, matching HTTP `status`,
  explicit `title`, client-safe `detail`, `i18nKey`, and `traceId`. Organization
  scope mismatch is reported as `61102 PROMOTION_CODE_ORGANIZATION_MISMATCH`
  rather than the generic "invalid or unavailable" message.
- `61117 PROMOTION_CODE_BENEFIT_DELIVERY_FAILED` replaces the legacy `50302`
  code for the post-consumption delivery failure. The legacy
  `orders.coupon_redemptions.benefit_delivery_failed` i18n key is intentionally
  unchanged for already-deployed clients. Clients that matched `50302` must
  migrate to `61117` or the i18n key; retrying with the same `Idempotency-Key`
  remains safe.
- Coupon redemption no longer equates the issuer with the only allowed user.
  The order API passes the caller's `cityCode` through preview and fulfilment,
  persists it on the coupon order snapshot, and revalidates the stored city on
  retry. `61119 PROMOTION_CODE_CITY_REQUIRED` and
  `61120 PROMOTION_CODE_CITY_NOT_ELIGIBLE` give city-restricted coupons a
  precise, actionable failure.

### Coupon redemption error registry

| Code | Symbol | HTTP | Cause |
| --- | --- | --- | --- |
| `61101` | `PROMOTION_CODE_UNAVAILABLE` | `409` | Code is unknown or unavailable in the caller's tenant/scope |
| `61102` | `PROMOTION_CODE_ORGANIZATION_MISMATCH` | `409` | Code belongs to another organization |
| `61103` | `PROMOTION_CODE_NOT_STARTED` | `409` | Validity window has not started |
| `61104` | `PROMOTION_CODE_EXPIRED` | `409` | Validity window has ended |
| `61105` | `PROMOTION_CODE_DISABLED` | `409` | Code/stock/offer is disabled or unpublished |
| `61106` | `PROMOTION_CODE_ISSUE_LIMIT_REACHED` | `409` | Campaign stock or code issue cap is exhausted |
| `61107` | `PROMOTION_CODE_ALREADY_REDEEMED` | `409` | Another account already redeemed the single-use code |
| `61108` | `PROMOTION_CODE_ALREADY_REDEEMED_BY_SUBJECT` | `409` | This account already redeemed the single-use code |
| `61109` | `PROMOTION_CODE_SUBJECT_LIMIT_REACHED` | `409` | This account reached the per-user cap |
| `61110` | `PROMOTION_CODE_IDEMPOTENCY_CONFLICT` | `409` | The idempotency key is bound to a different coupon request |
| `61111` | `PROMOTION_CODE_REDEMPTION_IN_PROGRESS` | `409` | Another request with the same idempotency key is running |
| `61112` | `PROMOTION_CODE_BENEFIT_INVALID` | `422` | Offer benefit configuration is invalid |
| `61113` | `PROMOTION_CODE_RATE_LIMITED` | `429` | Too many failed redemption attempts |
| `61114` | `PROMOTION_CLAIMED_COUPON_NOT_REDEEMABLE` | `409` | A wallet coupon is no longer redeemable |
| `61115` | `PROMOTION_CLAIMED_COUPON_EXPIRED` | `409` | A wallet coupon has expired |
| `61116` | `PROMOTION_CODE_AUDIENCE_NOT_ELIGIBLE` | `409` | The account fails the campaign audience rule |
| `61117` | `PROMOTION_CODE_BENEFIT_DELIVERY_FAILED` | `503` | Coupon consumed, order created, benefit delivery failed (retry safe) |
| `61118` | `PROMOTION_CODE_BENEFIT_CHANGED` | `409` | Server-side benefit changed between preview and redemption |
| `61119` | `PROMOTION_CODE_CITY_REQUIRED` | `409` | Coupon has a city allow-list and the request omitted `cityCode` |
| `61120` | `PROMOTION_CODE_CITY_NOT_ELIGIBLE` | `409` | Supplied `cityCode` is outside the coupon's city allow-list |

OpenAPI authority: `apis/app-api/order/order-app-api.openapi.json`.
Machine-readable definition: `sdkwork-contract-service`'s
`PromotionCodeRedemptionFailure` in `sdkwork-account`.

### Verification

- `cargo test -p sdkwork-routes-order-app-api --lib recharge_router::tests`
- `node ../sdkwork-specs/tools/check-api-operation-patterns.mjs --workspace .`
- `node ../sdkwork-specs/tools/check-api-response-envelope.mjs --workspace .`
