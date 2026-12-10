# Dispatch Runbook

Scope: dual-track dispatch tasks (instant + enterprise professional).
Tracing target: `order.dispatch`. Contract: `specs/DISPATCH_SPEC.md`.

## Signals

- Tasks stuck in `offering` beyond policy TTL rounds → check scheduler
  liveness (`SDKWORK_ORDER_DISPATCH_SCHEDULER_ENABLED`, tick logs) and the
  `dispatch.redispatch` / `dispatch.expired` event flow.
- Paid `local_service`/`professional_service` orders with
  `dispatch_status IS NULL` → the compensation sweep recreates tasks each
  tick; if it persists, check that every settlement entry point uses the
  composed registry (`order_dispatch_notify_registry`) and that the
  startup resolve assertions pass.
- `pending` tasks with `dispatch.template_missing` events → activate a
  stage template for that `(tenant, organization, service_type)` in
  `/admin/dispatch`; the scheduler publishes the task on its next tick.
- `dispatch.stage.overdue` events → operator queue; overdue never
  auto-cancels. Contact the worker, record the intervention as a task
  event via operator actions, or cancel with the stage-weight refund rule.
- Earnings stuck in `available` → the scheduler credits through
  `AccountValueLedgerPort`; repeated failures log
  `dispatch earning settlement credit failed` and retry next tick
  (idempotent by earning id). Payout to bank remains fail-closed until
  `sdkwork-payment` ships a payout executor — do not promise instant cash-out.

## Manual recovery

- Reassign: `POST /backend/v3/api/orders/dispatch_tasks/{taskId}/assign`
  with `commerce.dispatch.tasks.assign`.
- Reopen expired: `.../reopen` (resets rounds; check no refund was already
  approved for the order before reopening).
- Backfill a missing task: `POST /backend/v3/api/orders/{orderId}/dispatch_tasks`
  (idempotent).
- Freeze a disputed earning: `POST .../dispatch_earnings/{earningId}/freeze`;
  release with `.../settle`.
- Worker credential problems: review queue at
  `GET /backend/v3/api/orders/dispatch_workers/credentials`.
