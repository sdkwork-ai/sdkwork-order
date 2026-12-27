#!/usr/bin/env node
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const baseline = readFileSync(path.join(ROOT, 'database/ddl/baseline/postgres/0001_order_baseline.sql'), 'utf8');
const up = readFileSync(path.join(ROOT, 'database/migrations/postgres/0047_order_owner_inclusive_keys.up.sql'), 'utf8');

const expected = [
  ['uk_account_value_package_code', 'commerce_account_value_package (tenant_id, organization_id, package_code)'],
  ['uk_account_value_package_idempotency', 'commerce_account_value_package (tenant_id, organization_id, idempotency_key)'],
  ['uk_membership_order_active_purchase_intent', 'commerce_order (tenant_id, organization_id, owner_user_id, subject, purchase_intent_key)'],
  ['uk_order_owner_idempotency', 'commerce_order (tenant_id, organization_id, owner_user_id, idempotency_key)'],
  ['uk_order_refund_request_idempotency', 'commerce_order_refund_request (tenant_id, organization_id, owner_user_id, idempotency_key)'],
  ['uk_order_withdrawal_request_idempotency', 'commerce_order_withdrawal_request (tenant_id, organization_id, owner_user_id, idempotency_key)'],
  ['uk_recharge_package_idempotency', 'commerce_recharge_package (tenant_id, organization_id, idempotency_key)'],
  ['uk_recharge_package_no', 'commerce_recharge_package (tenant_id, organization_id, package_no)'],
  ['uk_token_bank_plan_code', 'commerce_token_bank_plan (tenant_id, organization_id, plan_code)'],
  ['uk_token_bank_plan_idempotency', 'commerce_token_bank_plan (tenant_id, organization_id, idempotency_key)'],
  ['uk_commerce_cart_item_cart_sku', 'commerce_cart_item (tenant_id, organization_id, cart_id, sku_id)'],
  ['uk_commerce_membership_seat_refund_obligation_line', 'commerce_membership_seat_refund_obligation (tenant_id, organization_id, quote_line_id)'],
  ['uk_fulfillment_order_type', 'commerce_fulfillment_order (tenant_id, organization_id, order_id, fulfillment_type)'],
  ['uk_order_refund_request_seat_shrink_obligation', 'commerce_order_refund_request (tenant_id, organization_id, membership_seat_refund_obligation_id)'],
  ['uq_commerce_demand_claim_awarded_demand', 'commerce_demand_claim (tenant_id, organization_id, demand_id)'],
  ['uq_commerce_demand_claim_bidder_demand', 'commerce_demand_claim (tenant_id, organization_id, demand_id, bidder_user_id)'],
];

for (const [name, columns] of expected) {
  const create = `CREATE UNIQUE INDEX IF NOT EXISTS ${name}\n    ON ${columns}`;
  assert.ok(up.includes(create), `migration 0047 missing owner-inclusive create for ${name}`);
  assert.ok(up.includes(`DROP INDEX IF EXISTS ${name};`), `migration 0047 missing drop for ${name}`);
  assert.ok(baseline.includes(`-- folded migration: migrations/postgres/0047_order_owner_inclusive_keys.up.sql`), 'baseline missing folded 0047 block');
  assert.ok(baseline.includes(create), `baseline missing owner-inclusive end state for ${name}`);
}

process.stdout.write(`0047_order_owner_inclusive_keys.contract.test.mjs passed (${expected.length} indexes)\n`);
