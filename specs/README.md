# sdkwork-order Component Specs

Local specification index for the order capability (unified `commerce_order`, including account value orders).

## Spec map

| Document | Purpose |
| --- | --- |
| [component.spec.json](./component.spec.json) | Workspace manifest |
| [organization-global-fallback.json](./organization-global-fallback.json) | Machine declaration of the read-only base-data tenant-global (`organization_id = 0`) dispatch policy/stage-template configuration fallback under `API_SPEC.md` §10.4.2 |
| [PAYMENT_CALLBACK_NOTIFY_SPEC.md](./PAYMENT_CALLBACK_NOTIFY_SPEC.md) | **Normative** unified payment-success / failure / refund callback notification standard: URL contract, one pipeline, tenant + access-token isolation, virtual/physical fulfillment matrix, refund parity, app-startup integration |
| [ACCOUNT_VALUE_ORDER_SPEC.md](./ACCOUNT_VALUE_ORDER_SPEC.md) | Order-owned Token Bank recharge, plans, coupon redemption, refund, and withdrawal orchestration |
| [RECHARGE_ORDER_SPEC.md](./RECHARGE_ORDER_SPEC.md) | Recharge packages, recharge orders, unified order center |
| [APP_TEMPLATE_ORDER_SPEC.md](./APP_TEMPLATE_ORDER_SPEC.md) | Published app-template purchase: order, payment, and the settled-order entitlement |
| [DEMAND_CLAIM_SPEC.md](./DEMAND_CLAIM_SPEC.md) | Demand claim (抢单) lifecycle, delivery states, My Claims contract, and the demand → claim → order boundary |
| [commerce-recharge.spec.json](./commerce-recharge.spec.json) | Machine-readable recharge contract + migration from payment |
| [commerce-checkout-topology.spec.json](./commerce-checkout-topology.spec.json) | Order ↔ payment dependency and checkout flows |
| [commerce-payment-webhook.spec.json](./commerce-payment-webhook.spec.json) | Order-owned PSP webhooks and in-process settlement (machine contract; human standard is PAYMENT_CALLBACK_NOTIFY_SPEC.md) |

## Sibling specs

| Repository | Entry |
| --- | --- |
| `sdkwork-account` | `specs/COMMERCE_BOUNDARY_SPEC.md` |
| `sdkwork-payment` | `specs/PAYMENT_EXECUTOR_SPEC.md` |

## Verification

```powershell
cd ..\sdkwork-order
pnpm verify
cargo test --workspace
```
