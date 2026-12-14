# AGENTS.md — sdkwork-order-flutter-mobile

## Capability Identity

- Repository: `sdkwork-order` (domain `commerce`, capability `order`)
- App root: `apps/sdkwork-order-flutter-mobile`
- Surface: app/user-facing Flutter mobile (`appType APP_FLUTTER`, `runtime.family = "mobile"`, `runtime.framework = "flutter"`)
- API: `/app/v3/api/orders`, `/app/v3/api/recharges`, `/app/v3/api/withdrawals` (order app-api only; never `backend-api`)

## Architecture Rules

- Root `lib/` stays thin: `main.dart` entry, `bootstrap/` (dart-define environment + provider composition), `shell/` (MaterialApp + bottom tabs). No screens or business logic here.
- All screens/widgets live in `packages/sdkwork_order_flutter_mobile_orders/`; transport, environment, session, and domain services live in `packages/sdkwork_order_flutter_mobile_core/`.
- Dart packages use lower snake case with the `flutter_mobile` segment (`sdkwork_order_flutter_mobile_*`), per `FLUTTER_APP_MOBILE_ARCHITECTURE_SPEC.md` section 3.
- UI -> service -> injected transport flow is mandatory. Widgets never construct clients, read dart-define, or touch `dart:io`. The transport seam is a single file: `packages/sdkwork_order_flutter_mobile_core/lib/src/transport/order_transport.dart`.
- Presentation state uses `setState` + `ChangeNotifier` only (documented in `docs/decisions.md`); no riverpod/bloc/provider packages.
- No pub.dev network libraries (dio/http); the seam uses `dart:io HttpClient` until the generated Dart SDK family for order lands (see `sdks/README.md` and `docs/decisions.md`).
- Wire contract (`API_SPEC.md` §4.5/§14/§15): success `{code: 0, data, traceId}` with `data.item` / `data.items + pageInfo`; errors are HTTP 4xx/5xx `application/problem+json`; int64 ids stay strings.
- Money amounts are minor-unit integer strings end to end (`"6990"` = ¥69.90); formatting lives in core `logic/money.dart`.
- Write commands (payments, cancellations, recharge orders, coupon redemptions, refund requests, withdrawal requests) send the `Idempotency-Key` header with a fresh UUID scoped to one user attempt.
- Lists are server-paginated (`page`/`page_size`, default 20, max 200); no full-download slicing in the UI.

## Environments

- `env/sdkwork.<deploymentProfile>.<environment>.json` (standalone|cloud × development|test|staging|demo|production, ten files) feeds `--dart-define-from-file`.
- Keys: `SDKWORK_ENVIRONMENT`, `SDKWORK_DEPLOYMENT_PROFILE`, `SDKWORK_PROFILE_ID`, `SDKWORK_RUNTIME_TARGET` (`mobile`), `SDKWORK_ORDER_APP_API_BASE_URL`.

## Verification

```bash
flutter pub get
flutter analyze   # 0 issues across root + packages/
flutter test      # root widget tests
# package-scoped gates:
(cd packages/sdkwork_order_flutter_mobile_core && flutter analyze && flutter test)
(cd packages/sdkwork_order_flutter_mobile_orders && flutter analyze && flutter test)
```

## Boundaries

- Do not edit anything outside this app root.
- Do not hand-edit platform output (`android/`, `ios/`); regenerate with `flutter create --platforms android,ios .` if needed.
- Do not add secrets to `env/`, `config/`, or the manifest; bootstrap-injected dev tokens stay in gitignored local files only.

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

<!-- SDKWORK-OEM-DEPLOYMENT-STANDARD: v1 -->
## OEM Deployment And Release (Progressive Loading)

An OEM/white-label build selects exactly one binding from `etc/oem/oem.catalog.json` and
`etc/oem/<key>/oem.json`. Load the following authority sections only when the current task
touches OEM binding, domain selection, release/packaging, access-token generation, operator
credentials, or deployment. Do not eagerly load them for unrelated work.

1. `../../../sdkwork-specs/OEM_DEPLOYMENT_SPEC.md` §2-§9 — catalog/binding, selection, lifecycle origins,
   surface anchors and set validation.
2. `../../../sdkwork-specs/OEM_SURFACE_CONFIG_SPEC.md` §2-§7 — explicit `--oem-domain`, domain-named
   surface-config sets, build context and artifact readback.
3. `../../../sdkwork-specs/APP_ACCESS_TOKEN_SPEC.md` §2.1, §8 — OEM token matrix and runtime API refresh.
4. `../../../sdkwork-specs/IAM_APPLICATION_BOOTSTRAP_SPEC.md` §5.2 — domain-isolated local operator profile.
5. `../../../sdkwork-specs/PACKAGING_SPEC.md` §4.0, `../../../sdkwork-specs/RELEASE_SPEC.md` §4, and
   `../../../sdkwork-specs/GITHUB_WORKFLOW_SPEC.md` §4 — access-token env hook, artifact identity, and
   release preflight.
6. `../../../sdkwork-specs/SDKWORK_DEPLOY_SPEC.md` §16 — OEM deployment and remote access.
7. `../../../sdkwork-specs/OEM_BRANDING_SPEC.md` — only when installed/desktop brand identity is touched.

Rules (the linked specs remain authoritative):

- Release, package, and public-token generation MUST pass `--oem-domain <domain>` or
  `SDKWORK_OEM_DOMAIN`; the catalog default is never a release input.
- Before building, packaging, creating an image/installer, or deploying, materialize/verify the
  selected domain's build context:
  `node ../../../sdkwork-specs/tools/oem-build-context.mjs --root . --oem-domain <domain>`
  (add `--check` in a read-only gate). This writes the canonical carriers and the
  domain-named OEM env set `etc/oem/<key>/config/<domain>/<domain>.<surfaceId>.<profileId>.<env|json>`.
- The OEM env file is the build input. It carries the selected binding's API base URL, application
  entry base URL, and public application token. Build, package, and deploy MUST use the file for
  the same domain; never build from the canonical default-brand env and rewrite its base URL or
  token after compilation. That pairs another brand's token with the customer IAM and fails with
  `40103 invalid or expired IAM access token`.
- Build and package wrappers MUST accept/forward `--oem-domain <domain>` (or export
  `SDKWORK_OEM_DOMAIN` to every child tool), including `sdkwork-app build`, browser/app builds,
  `bin/apps-build.sh`, `bin/apps-package.sh`, `bin/apps-pkg-installer.sh`, and
  `bin/docker-image.sh build`. A missing domain for an OEM-hosting module fails before output and
  names the OEM env path to use.
- The GitHub packaging entrypoint MUST pass the `oem_domain` input to the reusable
  `sdkwork-package.yml` workflow (falling back to the repository variable
  `SDKWORK_OEM_DOMAIN`). A reusable workflow run for a module with `etc/oem/oem.catalog.json`
  and no domain fails at the release-token preflight.
- Public application tokens are generated locally but require the OEM domain. A signed runtime
  token refresh MUST call the selected binding's `environments.<environment>.iamBaseUrl` at
  `appAccessTokens.create`; a missing local operator fails closed.
- Local operator profiles live only at `~/.sdkwork/iam-bootstrap/<domain>/<profile>.json`;
  issued credential bundles live only at
  `~/.sdkwork/oem/<domain>/<application-code>/credentials/<profile-id>.json`. Never read the
  flat/legacy profile or a sibling domain's credential.
- Packaging of every application architecture/OS runs `../../../sdkwork-specs/tools/release-access-token-hook.mjs`
  (or the reusable workflow's release-token preflight) before build, with anchor enforcement;
  a missing, stale, foreign or placeholder token env file blocks the run.
- Remote deployment for a selected OEM domain uses key-based non-interactive
  `ssh ubuntu@api.<brand.primaryDomain>` (production API role host; tier hosts use
  `api-<tier>.<brand.primaryDomain>`). Never deploy to another OEM's host, prompt for a password,
  or fall back when the key/operator is missing.
- Deployment entrypoints (`bin/apps-deploy.sh`, `bin/docker-deploy.sh`, and the bundle
  `deploy.sh`) MUST require `--oem-domain <domain>` for an OEM-hosting module, verify the built
  artifact/runtime document records that OEM key, binding digest, API origin, and application
  origin (and, for browser artifacts, that the dist embeds the selected OEM env token), and print
  the OEM env configuration paths they verified. A deployment without a domain or with an
  artifact from a sibling/default OEM fails before SSH or mutation.
- The server's default invite-free login (`login_required=false`) never substitutes for the
  domain-local operator credential.

Do not hand-edit this block; edit the owning sync tool or authority spec and rerun:
`node ../../../sdkwork-specs/tools/sync-agent-oem-standard.mjs --root . --apply`.
<!-- /SDKWORK-OEM-DEPLOYMENT-STANDARD: v1 -->
