# Multi-period team seat-shrink refund (policy v2)

Scope: order-owned paid team seat shrink orchestration, its frozen quote/refund
obligations, and the membership receipt extension that authorizes future paid
period handling. No CloudRouter or IAM contract is changed.

## Policy

Policy version: `seat-shrink-multiperiod-v2`.

The order first enumerates every paid coverage period of the bound subscription:
the active current period and all contiguous prepaid future periods up to
`membership_subscription.expires_at`. For every period the order requires:

- one immutable `membership_team_term` for that period (source order/line,
  currency, term version, frozen price snapshot), and a period whose source
  order matches the term;
- exactly one `membership_purchase_fulfillment` in `purchase`/`renew` state for
  that period matching the term source order, seats, paid amount and currency;
- every `add_seats` fulfillment for the subscription mapped to exactly one
  frozen `commerce_membership_seat_quote` targeting the **current** period and
  matching quote fields (term version, seats added, quoted/paid amount, currency,
  coverage window);
- exactly one succeeded captured `commerce_payment_attempt` per paid order equal
  to the order total snapshot and currency, and a paid order row owned by the
  same tenant/organization/owner.

Any gap, overlap, unpaid/extra future period, missing term, multiple base
fulfillments, orphan expansion quote, currency difference, missing/ambiguous
payment, or paid-order snapshot mismatch rejects **before** the membership
shrink. No partial shrink is allowed.

### Allocation per paid order line

A quote line is one paid order (a purchase, renewal, or add_seats fulfillment).
Let `A` = actual captured paid amount for the order, `R` = nonfailed prior
refunds/allocations for that order, `B = A - R` (never negative), `prev` =
current `seats_purchased` before this shrink, `rem = prev - targetSeats`.

`R` counts each financial artifact once:

- non seat-shrink (`purpose <> 'membership_seat_shrink'`) nonfailed
  `commerce_order_refund_request` rows for the order;
- nonfailed `commerce_membership_seat_refund_obligation` rows for the order
  (status other than `failed`, including pending/submitted/completed);
- committed frozen shrink quote lines for the order whose request has no
  obligation yet (committing / inconsistent recovery state).

The dedicated refund request mirror rows are excluded from the generic sum so
an obligation and its request never double-count. Cumulative refunds for an
order can never exceed `A`: every line amount is bounded by `B`, and future
lines are capped by the remaining `B`.

**Current incomplete period.** For a line whose paid coverage window has length
`W` (base purchase/renew: full current period; add_seats: the frozen quote's
`remaining_time_micros`, i.e. from quote request time to period end) and whose
unexpired time at the shrink request is `remainingNow = period_end -
requestedAt`:

```
refund = floor(B * removedSeats / previousSeats * remainingNow / W)
```

For the base line `W = period_micros`, which is exactly the existing
single-period formula `floor((paid - prior) * removed / previous *
remainingMicros / periodMicros)`. For an add_seats line this is equivalent to
first allocating the actual paid amount to a full-period-equivalent
`A * periodMicros / W`, then applying `removed/previous * remainingNow /
periodMicros`; an expansion payment is not double-prorated.

**Future full prepaid period.** Let `S` be that period's own frozen paid seat
basis (its base fulfillment seats — a period may have been bought with fewer
seats than today's current seats). Let `removedApplied = min(rem, S)`:

```
attributable = floor(A * removedApplied / S)
refund       = min(attributable, B)
```

So removed seats are taken from the current subscription seats, but each
future period is valued on its own frozen paid seat basis. If the current
licensed seats exceed a future period's paid basis, removals beyond that basis
simply cap at 100% of that order's paid pool. Repeating the operation subtracts
the prior allocations, so the sum over operations never exceeds actual captured
paid for any order.

Seat changes across periods are therefore deterministic: current-period
denominator is `previousSeats`; a future period's denominator is its own frozen
paid basis. All arithmetic is integer minor units with per-line floor; the
aggregate equals the exact sum of line amounts.

## Schema and provenance

Order migration `0041_membership_seat_shrink_multi_period`:

- new `commerce_membership_seat_refund_quote_line`: one row per
  request/order with line number, period id/kind, period and coverage windows,
  source order/order item/action, seats basis, paid amount, prior refunds,
  refundable-before, removed seats applied, currency, captured payment
  attempt/method/provider/amount/currency, quoted refund and policy version;
- `commerce_membership_seat_refund_obligation` gains `quote_line_id` and
  `period_id`; uniqueness becomes per request/line instead of per request;
- `commerce_membership_seat_refund_quote` remains the aggregate summary
  (`paid/prior/refundable/quoted` are sums over lines; current-period window
  fields are retained); single-line quotes still carry their payment snapshot,
  multi-line quotes keep payment snapshot on each line;
- `commerce_order_refund_request` uniqueness becomes per obligation; the old
  request-wide unique index is removed. Each line creates its own dedicated
  refund request and PSP idempotency key.

The quote response keeps `lines[]` with the full provenance (period id/kind,
source order id/action/item, seats basis, paid/prior/refundable/removed,
coverage and remaining microseconds, quoted amount, currency, payment attempt,
method, provider and captured amount/currency). `paidAmountMinor`,
`priorRefundsMinor`, `refundableBeforeMinor` and `quotedRefundMinor` on the quote
are their sums. `refundObligationIds` lists every dedicated obligation.

Membership migration `0020_membership_team_seat_shrink_periods` adds
`membership_team_seat_shrink_period` (shrink id, period id, source order,
previous/target seats, handling ref, accepted time). The membership
`TeamSubscriptionShrinkCommand` now accepts optional `handlingRef` and
`futurePeriods[{periodId, sourceOrderId, targetSeats}]`. Membership validates
the exact contiguous future period set and records it in the same transaction
and immutable receipt as the subscription-wide `seats_purchased` update. A
receipt replay returns the same confirmed future periods. A shrink that spans
future paid periods without exact confirmation is rejected. An equal-target
request is still an idempotent no-op and records no future handling. Membership
does not recompute refund amounts; the order remains the sole money owner.

## Payment execution

After the membership receipt commits, the order creates one pending obligation
and one dedicated `purpose = membership_seat_shrink` refund request per quote
line whose amount is positive. The request/obligation ids and PSP idempotency
key are deterministic per line (line 0 keeps the historical single-order id;
later lines add `-{lineNo}`). Execution walks lines sequentially by line number,
using the existing refund-review executor and the dedicated PSP purpose gate —
never the generic full-purchase refund or compensation port. A failed line is
recorded on only that obligation/request; earlier completed lines stay
completed and are skipped on retry. Retries reuse the same request and PSP
idempotency keys. The parent shrink request becomes `refunded` only when every
nonfailed line obligation is completed.

## Verification

- `cargo check -p sdkwork-order-repository-sqlx -p sdkwork-order-service --lib`
- `cargo check -p sdkwork-routes-order-app-api --lib`
- `cargo check` membership repository/routes crates (lib targets)
- `cargo test -p sdkwork-order-repository-sqlx --test
  membership_seat_shrink_postgres -- --ignored --test-threads=1` — 14 passed:
  the 9 prior single-order cases plus multi-order renewal+expansion, future
  own-basis / prior-refund cap, later-shrink cumulative cap, missing and
  ambiguous future payment rejection before shrink, and PSP partial-failure
  retry with stable per-line keys.
- Membership `team_seat_renewal_live_postgres`: existing shrink floor/credit-cap
  case and the new future-period confirmation/idempotent receipt case pass.
- `node ../sdkwork-specs/tools/check-database-framework-standard.mjs --root .`
  passes for order and membership (migration rollback tokens normalized to
  `down-migration`).
- Order `pnpm test:node` passes; foreign-read contract declares
  `membership_team_term` and owns the new quote-line table; the order baseline
  folds 0041.

## Limitations / explicit boundaries

- Only contiguous prepaid future periods up to the subscription expiry are
  supported; a gap or another nonterminal period fails closed.
- `add_seats` is only attributable to the current period, matching the frozen
  quote contract. Expansion evidence targeting a future period is rejected as
  ambiguous rather than guessed.
- All periods/orders for one shrink must share one currency; mixed-currency
  coverage is rejected.
- Only one succeeded captured payment attempt per paid order is accepted;
  missing or multiple succeeded attempts reject. Provider refunds remain
  anchored to that captured attempt.
- The existing team-credit cap posting covers the current credit cycle; future
  credit cycles are materialized later from the already-reduced
  `seats_purchased`, and no separate future-cycle cap row is fabricated.
- The pre-existing `membership` OpenAPI `visibleOnStorefront` query parameter
  naming failure from the API-pattern gate is unrelated and unchanged.
