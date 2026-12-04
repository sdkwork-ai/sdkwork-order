# sdkwork-order-h5

H5 (mobile web) surface for SDKWork Order, per `APP_H5_ARCHITECTURE_SPEC.md`.
The root is a thin Vite React application shell: bootstrap, providers,
AuthGate wiring, route assembly, SDK client construction, IAM runtime wiring,
and runtime config selection. Business screens and services live in
`packages/`.

## Identity

- Application code: `order` (domain `commerce`, capability `order`)
- App API prefix: `/app/v3/api` through the generated `@sdkwork/order-app-sdk`
- Template: `sdkwork-mall/apps/sdkwork-mall-h5` (structure and import patterns);
  the auth shell mirrors `sdkwork-im/apps/sdkwork-im-h5` module assembly.

## Layer boundary (UI -> service -> SDK)

- UI packages (`@sdkwork/order-h5-subscription`, `@sdkwork/order-h5-withdraw`,
  `@sdkwork/order-mobile-react-orders`) never construct SDK clients or raw
  HTTP. They receive injected clients/services through props.
- `src/bootstrap/` owns the only SDK construction:
  `sdkClients.ts` + `iamRuntime.ts` build the token-manager-bound Order App SDK
  client, `orderRuntime.ts` calls `configureOrderMobileRuntime` and exposes the
  purchase/withdraw service resolvers injected into the pages.
- No backend SDK clients exist on this surface (app/user surface only).

## Surfaces

- `/orders`, `/orders/:orderId`, `/orders/:orderId/cashier`, `/orders/voucher`
  (order owner routes), `/value`, `/value/vip`, `/value/token-bank`,
  `/value/coupon` (account value), `/withdraw`. All routes are
  session-gated by `AuthGate` (all-routes-auth, see `docs/decisions.md`).

## Verification

```bash
pnpm --dir apps/sdkwork-order-h5 run typecheck
pnpm --dir apps/sdkwork-order-h5 run build:dev
pnpm --dir apps/sdkwork-order-h5 run build:dev:cloud
pnpm test:vitest
```

<!-- SDKWORK-TENANT-IDENTITY-STANDARD: v1 -->
## Tenant Identity Is Server-Resolved (API_SPEC §10, FRONTEND_SPEC §6)

The caller's tenant and organization are resolved by the server from the verified credential.
A client does not choose them.

- A client MUST NOT supply `tenantId`, `organizationId`, `tenant_id`, `organization_id`,
  `X-Tenant-Id`, or an equivalent value to identify **the caller's own** tenant or organization.
  Ordinary business traffic is authenticated by `Authorization` and `Access-Token` alone; the
  server resolves ambient scope from those credentials. Passing the caller's own tenant id is a
  defect even when the server would verify it, because it creates a second tenant authority that
  disagrees across surfaces — a desktop WebView and a browser tab hold separate token stores — and
  then fails closed for reasons unrelated to the request.
- A client MUST NOT decode a JWT to obtain `tenant_id`, `organization_id`, `user_id`, or any
  authorization-bearing claim and send it as request context. A tenant value the server
  *projected* into a session response MAY be read for display, but it is not a credential.
- The only permitted client-supplied tenant and organization ids are **target** ids of an
  administration operation: tenant or organization CRUD, cross-tenant membership, installation or
  application provisioning, or an organization-scoped business resource the caller is explicitly
  authorized to act in. Those operations are `backend-admin` or platform scoped, declare a
  platform/cross-tenant permission, and are verified server-side; a caller lacking the permission
  is rejected with `40301`/`40303`, never silently defaulted to a scope.
- When a client cannot resolve a tenant projection, it MUST still send the request with its
  credential and let the server resolve scope or reject it. A client-side throw before dispatch is
  a defect: it makes routing, account-group selection, and mock accounts unreachable and surfaces
  as "the request was never sent".

Authority: `../../../sdkwork-specs/API_SPEC.md` section 10, `../../../sdkwork-specs/FRONTEND_SPEC.md` section 6.

Verification (from the repository root):

```bash
node ../../../sdkwork-specs/tools/check-api-operation-patterns.mjs --workspace .
node ../../../sdkwork-specs/tools/sync-agent-tenant-identity-standard.mjs --root . --check
```

The first fails when a protected contract declares a current-tenant selector; the second fails
when this block is out of date.
<!-- /SDKWORK-TENANT-IDENTITY-STANDARD: v1 -->
