#!/usr/bin/env node
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const baseline = readFileSync(path.join(ROOT, 'database/ddl/baseline/postgres/0001_order_baseline.sql'), 'utf8');
const up = readFileSync(path.join(ROOT, 'database/migrations/postgres/0048_order_owner_aware_foreign_keys.up.sql'), 'utf8');

const indexes = [
  'uk_commerce_cart_scope_id',
  'uk_commerce_membership_seat_shrink_request_scope_id',
  'uk_commerce_membership_seat_refund_quote_line_scope_id',
];
const foreignKeys = [
  'fk_commerce_cart_item_cart',
  'fk_commerce_membership_seat_refund_quote_request',
  'fk_commerce_membership_seat_refund_quote_line_request',
  'fk_commerce_membership_seat_refund_obligation_request',
  'fk_commerce_membership_seat_refund_obligation_quote_line',
];

for (const name of indexes) {
  assert.ok(up.includes(`CREATE UNIQUE INDEX IF NOT EXISTS ${name}`), `migration 0048 missing ${name}`);
  assert.ok(baseline.includes(`CREATE UNIQUE INDEX IF NOT EXISTS ${name}`), `baseline missing ${name}`);
}
assert.ok(baseline.includes('-- folded migration: migrations/postgres/0048_order_owner_aware_foreign_keys.up.sql'), 'baseline missing folded 0048 block');
for (const name of foreignKeys) {
  assert.ok(up.includes(`DROP CONSTRAINT IF EXISTS ${name};`), `migration 0048 missing drop for ${name}`);
  assert.ok(up.includes(`ADD CONSTRAINT ${name}\n    FOREIGN KEY (tenant_id, organization_id,`), `${name} must include tenant and organization columns in the foreign key`);
  assert.ok(baseline.includes(`ADD CONSTRAINT ${name}\n    FOREIGN KEY (tenant_id, organization_id,`), `baseline missing owner-aware ${name}`);
}
assert.equal((up.match(/ADD CONSTRAINT fk_/g) || []).length, foreignKeys.length, 'all listed order foreign keys must be owner-aware');
assert.ok(!/FOREIGN KEY \((?!tenant_id, organization_id,)[^)]*\) REFERENCES commerce_/.test(up), 'no id-only order foreign key may remain in migration 0048');

process.stdout.write(`0048_order_owner_aware_foreign_keys.contract.test.mjs passed (${indexes.length} indexes, ${foreignKeys.length} foreign keys)\n`);
