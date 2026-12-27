#!/usr/bin/env node
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const baseline = readFileSync(path.join(ROOT, 'database/ddl/baseline/postgres/0001_order_baseline.sql'), 'utf8');
const up = readFileSync(path.join(ROOT, 'database/migrations/postgres/0046_order_reference_indexes.up.sql'), 'utf8');
const down = readFileSync(path.join(ROOT, 'database/migrations/postgres/0046_order_reference_indexes.down.sql'), 'utf8');
const expected = ["idx_commerce_after_sales_request_item_tenant_scope","idx_commerce_after_sales_event_after_sales_id","idx_commerce_after_sales_return_shipment_after_sales_id","idx_commerce_shipment_tracking_event_tenant_scope","idx_commerce_cart_item_tenant_scope","idx_commerce_membership_seat_refund_quote_tenant_scope","idx_commerce_membership_seat_refund_obligation_request_id","idx_commerce_membership_seat_refund_quote_line_request_id"];
for (const name of expected) {
  assert.ok(name.length <= 63, `index name too long: ${name}`);
  assert.ok(baseline.includes(`CREATE INDEX IF NOT EXISTS ${name}`), `baseline missing ${name}`);
  assert.ok(up.includes(`CREATE INDEX CONCURRENTLY IF NOT EXISTS ${name}`), `up missing ${name}`);
  assert.ok(down.includes(`DROP INDEX CONCURRENTLY IF EXISTS ${name}`), `down missing ${name}`);
}
process.stdout.write('0046_order_reference_indexes-indexes.contract.test.mjs passed (' + expected.length + ' indexes)\n');
