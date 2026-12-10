# Order Invoice Capability — Design (2026-12-10)

Status: proposed for human API-contract review before implementation.
Owner (proposed): `sdkwork-order` (Order owns commercial order facts; invoices are
order-scoped fiscal documents). Console consumer: `sdkwork-enterprise-admin`
`commerce` page (Invoices tab) and the member-facing app surfaces.

## 1. Problem

WorkBuddy-class products let customers request, track, and download invoices for
paid orders. This workspace has no invoice operation in any API authority
(verified 2026-12-10 full-workspace scan: zero `invoice` operationIds). The
enterprise console therefore cannot offer invoice self-service, and finance
operations have no system of record in Order.

## 2. Scope

In scope (first slice):

- Tenant member applies for an invoice against a paid order (app-api).
- Tenant-scoped list/retrieve of own invoices (app-api).
- Platform/backend-admin list, issue (assign official invoice number + amount
  confirmation), void/reissue (backend-api), all tenant-scoped by principal.
- Download metadata: retrieve returns the issued invoice number, amount,
  currency, tax fields, and content reference when the finance file exists.
  The console never fabricates a PDF; when no file reference exists the
  download action is absent and the UI states the invoice is issued on paper/
  external channel.

Out of scope (explicit):

- Tax-authority filing/submission (golden tax system), red-flush tax logic,
  e-invoice PDF rendering, email delivery. These integrate later behind the
  same records with provider fields; they are not faked in slice one.
- Partial-order invoicing splits (one invoice per application covers one or
  more orders of the same currency with summed amount snapshot; splitting a
  paid order across multiple live invoices is rejected).

## 3. Domain model

New table `order_invoice` (migration `0038_order_invoice.up.sql`, additive):

| Column | Notes |
| --- | --- |
| `id` | Identity |
| `tenant_id`, `organization_id`, `owner_user_id` | Server-resolved principal scope (never client-supplied) |
| `invoice_no` (nullable) | Official number assigned at issue |
| `status` | `requested` → `issued` → (`voided` | `reissued` chain via `replaces_invoice_id`) |
| `title` | Invoice title (buyer name) |
| `tax_id` (nullable) | Buyer tax identification number |
| `invoice_type` | `vat_general` \| `vat_special` \| `electronic` (extensible by migration) |
| `amount_minor`, `currency_code` | Snapshot sum of covered orders, integer minor units + ISO currency (never summed across currencies) |
| `order_ids` (JSONB array) | Covered order ids, same tenant/order-owner scope |
| `content_ref` (nullable) | Finance file reference (storage key) when issued with a file |
| `delivery_email` (nullable) | Buyer contact for delivery |
| `version`, timestamps | Optimistic concurrency + audit |

Indexes: `(tenant_id, organization_id, owner_user_id, created_at)`,
unique partial index on non-voided `invoice_no` per tenant, unique constraint
preventing one order in more than one live (`requested`/`issued`) invoice.

State machine (service-enforced, tested):

- `requested` → `issued` (backend issue with invoice number; amount snapshot
  re-validated against current paid orders at issue time — mismatch fails closed);
- `issued` → `voided` (backend void with reason);
- `voided` → new `requested` row with `replaces_invoice_id` pointing to the
  voided invoice (reissue is a new application, never a status resurrection);
- terminal: `voided` (read-only forever).

## 4. API surface

App-api (`sdkwork-routes-order-app-api`, owner surface for members):

- `POST /app/v3/api/orders/invoices` — apply (`invoices.create`): body
  `{ orderIds, title, taxId?, invoiceType, deliveryEmail? }`; server resolves
  tenant/org/owner; validates every order is owned, paid, same currency, and
  not already in a live invoice.
- `GET /app/v3/api/orders/invoices` — `invoices.list` (own scope, status
  filter, offset pagination).
- `GET /app/v3/api/orders/invoices/{id}` — `invoices.retrieve` (own scope).

Backend-api (`sdkwork-routes-order-backend-api`, finance/ops):

- `GET /backend/v3/api/orders/invoices` — `invoices.admin.list`
  (tenant-scoped by principal, status/owner filters).
- `PATCH /backend/v3/api/orders/invoices/{id}/issue` — `invoices.admin.issue`
  `{ invoiceNo, contentRef?, expectedVersion }`.
- `PATCH /backend/v3/api/orders/invoices/{id}/void` — `invoices.admin.void`
  `{ reason, expectedVersion }`.

Permissions: declare `x-sdkwork-permission` following the existing Order
family (`commerce.orders.read` for reads at minimum; issue/void under the
existing manage permission family — exact codes to be confirmed against the
IAM permission catalog during implementation review, never invented in the
console).

## 5. Implementation plan (checklist)

1. Migration `0038_order_invoice.up.sql` + baseline fold-in per database
   framework standard; `metadata.json` update.
2. Domain: `crates/sdkwork-order-service/src/domain/invoice.rs` (entity,
   state machine, validation); service commands/queries under
   `commands/`/`queries/` following existing modules (e.g. after-sales).
3. Repository: `sdkwork-order-repository-sqlx` invoice store with
   tenant/organization/owner predicates on every query; uniqueness guard for
   live order coverage via transactional check + partial unique index.
4. Routes: app-api `invoice_router.rs` + backend-api admin routes; register
   in route manifests/assembly.
5. API authority: edit `apis/app-api` + `apis/backend-api` OpenAPI sources,
   materialize, regenerate app + backend TypeScript SDKs via the canonical
   generator (`pnpm api:materialize`, `pnpm sdk:generate:*` equivalents in
   this repo), `publish-core check/build` green.
6. Tests: service state-machine tests (issue amount revalidation, double
   coverage rejection, void→reissue chain, cross-tenant isolation),
   repository SQL contract tests, route standard tests mirroring
   `after_sales` coverage. PostgreSQL execution evidence required (no
   skip-as-pass claims).
7. Console: `commerce` page Invoices tab (tenant invoice list + apply dialog
   from paid orders; backend issue/void actions behind the existing
   commerce permissions), service + page tests, i18n parity, matrix update.

## 6. Open questions for review

1. Permission codes: reuse `commerce.orders.*` family or introduce
   `commerce.invoices.*` in the IAM catalog? (Recommendation: new
   `commerce.invoices.read` / `commerce.invoices.manage` for least privilege.)
2. Amount snapshot timing: apply-time snapshot with issue-time revalidation
   (proposed) vs issue-time only.
3. `content_ref` storage: Drive file reference vs provider URL — decide with
   the download implementation; slice one ships metadata-only retrieve.
4. Whether `electronic` invoices must be delivered by email mandatorily in
   slice one or recorded as `delivery_email` metadata only (proposed: metadata).
