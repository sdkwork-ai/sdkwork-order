# Dispatch (派单 / 抢单) Lifecycle Spec

Status: active
Owner: SDKWork order capability
Application: order
Domain: commerce
Table prefix: `commerce_`
Last updated: 2026-12-10
Plan: `docs/engineering/plans/PLAN-2026-1209-order-dispatch.md` (v3, Appendix E records implementation)

## 1. Purpose

Dispatch assigns a **paid** service order to exactly one provider (worker).
It serves two business tracks over one shared task/offer/event/earning
core, with `commerce_dispatch_task.profile` separating them:

- **Instant local track** (`profile='instant'`, order subject
  `local_service`): errand, delivery, home service. The axes are location,
  grab hall, arrival/start check-ins and delivery evidence.
- **Enterprise professional track** (`profile='professional'`, order
  subject `professional_service`): legal, company registration, trademark,
  patent, software copyright, algorithm filing, address service. The axes
  are credential-gated matching, bidirectional material flow, staged
  fulfillment with per-stage deadlines and deliverables. There is no
  arrival check-in.

`commerce_order.status` keeps its commercial/financial semantics;
dispatch progress is projected read-only onto `dispatch_status`, and
settlement writes `fulfillment_status='processing'` (instant delivery:
`delivered`, professional all-stages-confirmed: `fulfilled`).

## 2. Roles

| Role | Identity | Can do |
| --- | --- | --- |
| Requester | order `owner_user_id` | Track task, cancel before acceptance, accept/rework delivery, confirm/reject stages, submit own materials, rate at completion |
| Worker | `commerce_dispatch_worker.user_id` with `status='active'` | Apply, go online, report location, grab/accept/decline offers, arrive/start/deliver (instant), submit stages and review materials (professional), submit credentials, view earnings |
| Operator | backend API + `commerce.dispatch.*` permissions | Assign/reassign/reopen/cancel tasks, approve/suspend workers, verify/reject credentials, maintain policies/templates, freeze/release earnings |

A requester can never take their own task. Professional eligibility is
rechecked inside the arbitration transaction: required credential types
(policy) must exist as `verified` and unexpired credentials, the service
region and (when configured) the merchant organization must match, and
the concurrent-task capacity must not be exceeded.

## 3. Task lifecycle

```text
pending ──► offering ──► assigned ──► arrived ──► in_service ──► delivered ──► completed ──► settled
   │           │  ▲          │                                 ▲                     │
   │           └──┘          └── reassigning ──► offering      └── rework ───────────┘
   └──► cancelled        offering ──► expired (rounds exhausted; operator may reopen)
```

- `pending`: created but not yet published (future-scheduled window, or
  blocked with an operator-visible event: `dispatch.template_missing`,
  `dispatch.snapshot_invalid`, `dispatch.claim_conflict`).
- `offering`: grab hall open, or assign offer(s) outstanding.
- Professional tasks use the `assigned → in_service → delivered` subset;
  `arrived` is rejected for them.
- Every transition appends one `commerce_dispatch_event` row in the same
  transaction and updates `commerce_order.dispatch_status`.

### 3.1 Modes

| Mode | Meaning |
|---|---|
| `grab` | Open hall; first eligible worker to grab wins (task-row conditional UPDATE arbitration + partial unique index on accepted offers). |
| `assign` | Push offer to one worker (preferred worker from order snapshot, professional candidate pick, or operator assignment). Instant decline/timeout downgrades to `grab`; professional rounds repick candidates. |
| `auto` | Weighted automatic dispatch: online workers with a fresh heartbeat are scored (instant: distance 40% / acceptance 20% / on-time 20% / rating 10% / load 10%; professional: acceptance 25% / on-time 30% / rating 20% / load 25% with credential + region hard filters) and the top candidate receives a push offer with the score breakdown persisted on the offer row. Decline or round expiry repicks the next candidate excluding everyone already offered on the task. Instant tasks with no candidate downgrade to `grab`. |

### 3.2 Rounds and expiry

Each offering round carries `offer_expires_at`. On expiry the scheduler
(in-process, `FOR UPDATE SKIP LOCKED` claim per task) expires outstanding
offers and advances `round_no`; radius widening for the instant track is
policy-driven. After `max_rounds` the task becomes `expired`: instant
tasks open a full-refund request (operator-approved through the existing
refund center); professional tasks never auto-refund.

## 4. Professional track

- **Stage templates** (`commerce_dispatch_stage_template` + `_item`) are
  versioned per `(tenant, organization, service_type)`; at most one
  `active` version. Task creation snapshots the active template into
  per-task stage instances (`commerce_dispatch_task_stage`) with
  cumulative `due_at`. A professional order without an active template is
  created `pending` with a `dispatch.template_missing` event (fail-closed,
  never a bare task).
- **Stage machine**: `pending → active/blocked → submitted → confirmed`,
  `submitted → active` on requester reject (rework counter). Stages run
  in `seq` order. A stage whose required materials are incomplete enters
  `blocked`; material acceptance can unblock it.
- **Materials** (`commerce_dispatch_material`) are bidirectional
  (`source=requester|worker`) with states
  `pending → submitted → accepted|rejected|waived`. Required materials
  gate stage submission. Attachments are external URLs only.
- **Deadlines**: `due_at` is an internal SLA computed from the template
  snapshot at creation; a stage item may count business days
  (`durationIsBusinessDays`, migration 0037; Mon–Fri minus
  `SDKWORK_ORDER_DISPATCH_HOLIDAYS`) instead of calendar days. The scheduler emits
  `dispatch.stage.due_soon` / `dispatch.stage.overdue` events into the
  operator queue; overdue never auto-cancels or auto-refunds (government
  review cycles are not platform-controllable).
- **Tranches**: each confirmed stage with `earning_weight_bp > 0` creates
  one earning row (`stage_id` set); the last stage takes the remainder so
  tranches sum to the task net earning. Instant tasks create one earning
  at completion. Earnings move `pending → available` (instant +7d,
  professional stage +3d, or immediately when an operator releases) →
  `settled` when the scheduler credits the worker's cash account through
  `AccountValueLedgerPort` (`Credit`, asset `cash`, idempotency key
  `dispatch-earning:{earning_id}`), or `frozen`/`reversed` on dispute.

- **Eligibility & state guards**: grab/accept/assign require an `active`
  worker matching service type, credit floor, org restriction, required
  credentials and capacity; a requester can never take or be assigned
  their own task. Suspended workers keep read access but write actions
  (milestones, stage/material writes) fail closed. Stage/material writes
  are rejected unless the task is `assigned`/`in_service`. Single-winner
  arbitration is a guarded task-row update plus a partial unique index
  on accepted offers; losers receive `409` and refresh.

### 4.1 Declared Dispatch Configuration Fallback (Base Data)

`commerce_dispatch_policy`, `commerce_dispatch_stage_template`, and
`commerce_dispatch_stage_template_item` are read-only **base-data**
configuration/reference resources under `API_SPEC.md` §10.4.2. Policy and
active-template resolution selects the organization-owned configuration row
first and consults the tenant-global `organization_id = 0` configuration row
only when the organization tier has no applicable row; the lookup returns one
tier (organization first), and `tenant_id` always stays bound to the verified
tenant. This fallback never applies to dispatch tasks, offers, stages,
materials, earnings, workers, credentials, orders, or any other business
record, and writes always target the caller's own organization row. The
machine declaration is
[organization-global-fallback.json](./organization-global-fallback.json).

## 5. Money rules

- Amounts are snapshotted at task creation (minor units in DB, major-unit
  decimal strings on the wire). `platform_fee = round(gross × bp / 10000)`,
  `worker_earning = gross − fee`.
- Requester cancellation is allowed pre-acceptance and refunds in full
  through `commerce_order_refund_request` (created before the task
  transition, idempotency key `dispatch-cancel:{task_id}`).
- Operator cancellation after acceptance refunds the unconfirmed-stage
  share on the professional track (basis-point weights) and never executes
  provider refunds directly.
- Worker payout to bank remains behind `PaymentPayoutExecutorPort`
  (fail-closed until payment ships an executor); earnings settle into the
  worker's in-platform cash account and exit through the existing
  `cash_withdrawal` flow.

## 6. API surface

App (`/app/v3/api/orders/...`): `dispatch_tasks` list/retrieve/statistics/
events, grab/accept/decline/arrive/start/deliver/complete/rework/release/
cancel, `stages` list/submit/confirm/reject, `materials`
list/submit/review, `dispatch_hall` list/statistics, `dispatch_workers/me`
apply/retrieve/update/online/offline/location, `me/credentials`
list/create, `dispatch_earnings` list/summary.

Backend (`/backend/v3/api/orders/...`): `dispatch_tasks` list/retrieve/
create-for-order/assign/reassign/reopen/cancel, `dispatch_claim_handoffs`
create (demand-claim → order handoff, idempotent by claim), `dispatch_workers`
list/approve/suspend, `dispatch_workers/credentials` review queue +
verify/reject, `dispatch_policies` list/create/update,
`dispatch_stage_templates` list/create/update/activate,
`dispatch_earnings` list/settle/freeze. Permissions:
`commerce.dispatch.tasks.read|manage|assign`,
`commerce.dispatch.workers.read|manage`,
`commerce.dispatch.policies.read|manage`,
`commerce.dispatch.templates.read|manage`,
`commerce.dispatch.earnings.read|manage`.

All responses use the `SdkWorkApiResponse` envelope; writes are
idempotent (state-guard replay + `Idempotency-Key` on command endpoints);
lists are SQL-paginated (`page`/`page_size`, max 200).

### Client entrances (acceptance + grab centers)

- PC app: `/app/dispatch` （接单中心）, `/app/dispatch/grab` （抢单中心） and
  `/app/dispatch/requester` （我的派单） in `@sdkwork/order-pc-dispatch`,
  linked from the PC shell navigation; centers cross-link to 我的派单.
- H5: bottom-tab「派单」→ `/dispatch/worker` (segmented 接单中心/抢单中心）,
  `/dispatch` is the requester tracking page; both pages cross-link.
- Flutter: profile services card entries「我的派单」(`/dispatch`) and
 「接单/抢单中心」(`/dispatch/worker`, segmented tabs).
- Mini-program: profile menu entries 我的派单 / 抢单中心 / 接单中心
  (`pages/dispatch`, `pages/grab`, `pages/worker`).
- Operator console remains PC backend-admin `/admin/dispatch`.

## 7. Known boundaries

- `demand_claim` handoff (`subject='demand_claim'`, DEMAND_CLAIM_SPEC §9)
  is implemented as Q13-A with two steps: the backend operation
  `POST /backend/v3/api/orders/dispatch_claim_handoffs`
  (`backend.dispatchTasks.claimHandoffs.create`, idempotent by claim)
  creates the `pending_payment` handoff order (item + amount breakdown
  from the awarded quote) and links `commerce_demand_claim.order_id`;
  payment success then creates a **record task** mirroring the claim
  (`source='demand_claim'`, no duplicated stages); a completed claim
  mints the worker earning. Missing/premature claim links stay
  `pending` with `claim_missing`/`claim_conflict` events.
  Awarded-claim orders under other subjects remain blocked from task
  creation (fail-closed `claimConflict` event).
- Auto dispatch (`mode='auto'`, weighted scoring rounds) is implemented
  for both tracks. SSE/WebSocket realtime and virtual phone numbers are
  Phase 2+; MVP uses polling (hall 5s, requester waiting-room 3s,
  location heartbeat 60s while a worker surface is open).
- Worker offer inbox: `GET /orders/dispatch_workers/me/offers` lists
  outstanding push offers (accept/decline by task id). Earnings list is
  server-paginated (`page`/`page_size`).
- Worker location reporting is heartbeat-based (no continuous tracking);
  hall geography is bbox + exact distance ordering, with geohash stored
  for coarse filtering.
- Notifications are consumers of `commerce_dispatch_event`, produced
  outside the dispatch transaction.
