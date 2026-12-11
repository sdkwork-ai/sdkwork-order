# ADR-20261212-order-dispatch — Dual-track order dispatch (instant + professional)

Status: accepted
Requirement: PRD Phase 12 (`docs/product/prd/PRD.md`)
Owner: sdkwork-order
Date: 2026-12-12
Specs: ARCHITECTURE_DECISION_SPEC.md, `specs/DISPATCH_SPEC.md`
- Related: `specs/DISPATCH_SPEC.md`,
  `docs/engineering/plans/PLAN-2026-1209-order-dispatch.md` (v3 + appendices D/E),
  `database/migrations/postgres/0035_dispatch_tasks.up.sql`,
  `0036_dispatch_professional.up.sql`, `0037_dispatch_business_days.up.sql`,
  `crates/sdkwork-order-service/src/domain/dispatch.rs`,
  `crates/sdkwork-order-repository-sqlx/src/postgres_dispatch.rs`,
  `crates/sdkwork-routes-order-app-api/src/dispatch_task_router.rs`,
  `crates/sdkwork-routes-order-backend-api/src/backend_dispatch_router.rs`,
  `crates/sdkwork-order-service-host/src/dispatch_runtime.rs`

## Context

The order capability needs a commercial dispatch system with two different
fulfillment shapes sharing one commercial core: instant local tasks
(errands, delivery, home service — location, grabbing, arrival, delivery)
and enterprise professional services (legal, company registration,
trademark/patent/software-copyright, algorithm filing, address service —
credential matching, material flow, staged handling, deadlines and
deliverables, no arrival check-in). Payment-first, fixed-price MVP: no
rideshare pricing or compliance scope in this round.

## Decision

### 1. Dispatch is a sub-domain of sdkwork-order

`commerce_order.status` semantics are unchanged. A read-only projection
`commerce_order.dispatch_status` mirrors dispatch progress for order lists.
Dispatch owns its tables (`commerce_dispatch_*`, migrations 0035–0037,
folded into the consolidated baseline for fresh installs).

### 2. One task + offer model for assign, grab, and auto

Assignment, hall grabbing, and weighted auto-dispatch all materialize as
rows in `commerce_dispatch_offer`. Single-winner arbitration is a guarded
task-row UPDATE (`WHERE status = 'offering' AND assigned_worker_id IS
NULL`) backed by a partial unique index on accepted offers; losers receive
`409` and refresh. Grab/accept/assign all pass one eligibility gate:
active worker, service-type registration, credit floor, organization
restriction, required verified credentials, capacity — and a requester
can never take or be assigned their own task.

### 3. Two tracks, one core via `profile`

`commerce_dispatch_task.profile` is `instant` or `professional`. The
instant track uses arrive/start/deliver milestones. The professional
track instantiates stage rows from an activated template snapshot
(weights sum to 10000bp), tracks materials per stage, and supports
business-day deadlines (migration 0037, holidays via
`SDKWORK_ORDER_DISPATCH_HOLIDAYS`). `arrive` is rejected for professional
tasks. Overdue stages emit events only — government review cycles are
not platform-controllable, so overdue never auto-cancels or auto-refunds.

### 4. Payment success creates tasks through a composed registry

All four settlement entry points (app webhook, host compensation,
backend payment confirmations, integration-payment compensation) use
`composed_payment_notify_registry_with_dispatch`. The default registry
deliberately excludes dispatch handlers, so no entry point can silently
skip dispatch creation. A scheduler compensation sweep recreates missing
tasks for paid orders (idempotent by order).

### 5. Money only through the existing rails

Refunds always go through `commerce_order_refund_request` — never direct
provider calls. Requester cancellation pre-acceptance refunds in full;
operator cancellation after acceptance refunds the unconfirmed-stage
share on the professional track. Earnings settle through
`AccountValueLedgerPort` (Credit/cash, idempotency key
`dispatch-earning:{id}`): instant at completion, professional per-stage
tranches summing to the net earning. Bank payout stays behind
`PaymentPayoutExecutorPort`, fail-closed until the host wires a real
executor — the UI must not promise instant cash-out.

### 6. Demand-claim handoff is Q13-A (record type)

The backend operation `POST /backend/v3/api/orders/dispatch_claim_handoffs`
(idempotent by claim) creates the `pending_payment` order and links the
claim; payment success then creates a record-type dispatch task mirroring
claim status (`source = 'demand_claim'`, no duplicated stages). Awarded
claims under other subjects stay blocked fail-closed.

### 7. Realtime is polling in the MVP

Hall refresh (5s), requester waiting-room refresh (3s), and location
heartbeat (60s while a worker surface is open) carry the live experience
on all four client surfaces. SSE/WebSocket and virtual numbers are
Phase 2+ platform capabilities.

## Alternatives

- Separate dispatch microservice: rejected for this round — payment
  settlement, refunds, and account-value settlement already live in this
  repository, and a network boundary would put task creation on the
  wrong side of the payment transaction.
- Duplicating professional stages onto demand-claim rows: rejected
  (Q13-B) — two writable stage models for one fulfillment flow invites
  divergence; the record-type mirror (Q13-A) keeps one writable truth.
- SSE/WebSocket realtime for the MVP: deferred — polling (5s hall /
  3s waiting room / 60s heartbeat) meets the fixed-price MVP latency
  budget without new platform capability.

## Consequences

- Fresh installs get the full dispatch schema from the consolidated
  baseline (folded 0033–0037); upgrades apply the migrations in order.
- Suspended workers keep read access but lose write actions; terminal
  tasks reject stage/material writes.
- Deployments must configure and activate stage templates and dispatch
  policies per service type before professional orders can publish;
  missing templates fail closed into the operator queue.

## Verification

- PostgreSQL integration suite (`postgres_dispatch_tests`, 15 tests):
  single-winner arbitration, expiry/redispatch, professional stages +
  tranches, partial refunds, claim handoff end-to-end, scheduler ticks.
- Static gates: `test:node` baseline/table contracts,
  `check-database-framework-standard`, API operation-pattern /
  envelope / pagination governance, OpenAPI route-mount tests.
- Fresh-install proof: consolidated baseline applied to an empty
  database creates all dispatch tables and columns.

## Supersedes / Superseded By

None. Supersedes the dispatch-relevant parts of the v1/v2 plan drafts
in `docs/engineering/plans/PLAN-2026-1209-order-dispatch.md` appendices.
