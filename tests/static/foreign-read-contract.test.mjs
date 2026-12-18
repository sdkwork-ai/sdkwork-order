#!/usr/bin/env node
/**
 * Foreign-read contract gate for sdkwork-order.
 *
 * The order module shares one authoritative PostgreSQL database with the payment,
 * merchandise and membership modules. A handful of order queries intentionally
 * read tables owned by those modules; that coupling is a reviewed contract, not
 * an accident. This gate fails when order source touches a foreign table that
 * `specs/commerce-read-contracts.json` does not declare, and when a declaration
 * no longer appears in the source.
 *
 * Usage: node tests/static/foreign-read-contract.test.mjs
 */
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SPEC = path.join(ROOT, 'specs', 'commerce-read-contracts.json');
const SOURCE_ROOT = path.join(ROOT, 'crates', 'sdkwork-order-repository-sqlx', 'src');

/** Tables owned by sdkwork-order itself, never part of the foreign contract. */
const OWNED_TABLES = new Set([
  'commerce_order',
  'commerce_order_item',
  'commerce_order_amount_breakdown',
  'commerce_order_event',
  'commerce_order_promotion_settlement_retry',
  'commerce_order_asset_refund_reversal',
  'commerce_after_sales_request',
  'commerce_after_sales_request_item',
  'commerce_after_sales_event',
  'commerce_refund_request',
  'commerce_refund_request_event',
  'commerce_cart',
  'commerce_cart_item',
  'commerce_recharge_package',
  'commerce_account_value_package',
  'commerce_token_bank_plan',
  'commerce_exchange_rule',
  'commerce_checkout_session',
  'commerce_fulfillment_order',
  'commerce_carrier',
  'commerce_shipment',
  'commerce_shipment_package',
  'commerce_shipment_tracking_event',
  'commerce_order_cancellation',
  'commerce_order_refund_request',
  'commerce_order_withdrawal_request',
  'commerce_after_sales_return_shipment',
  'commerce_checkout_quote',
  'commerce_checkout_line',
  'commerce_demand_claim',
  'commerce_demand_claim_event',
  'commerce_exchange_currency_rate',
  'commerce_idempotency_key',
  'commerce_order_late_payment',
  // Order-owned membership seat pricing/shrink tables (migrations 0038-0041).
  // They live under the membership-named prefix for historical reasons but are
  // created and owned by the order module.
  'commerce_membership_seat_quote',
  'commerce_membership_seat_shrink_request',
  'commerce_membership_seat_refund_quote',
  'commerce_membership_seat_refund_quote_line',
  'commerce_membership_seat_refund_obligation',
  'commerce_dispatch_task',
  'commerce_dispatch_worker',
  'commerce_dispatch_event',
  'commerce_dispatch_policy',
  'commerce_dispatch_stage_template',
  'commerce_dispatch_stage_template_item',
  'commerce_dispatch_worker_credential',
  'commerce_dispatch_task_stage',
  'commerce_dispatch_material',
  'commerce_dispatch_offer',
  'commerce_dispatch_earning',
]);

function readSpec() {
  const document = JSON.parse(fs.readFileSync(SPEC, 'utf8'));
  assert.equal(document.schemaVersion, 1, 'foreign-read contract schema version');
  assert.equal(document.kind, 'sdkwork.order.foreign-read-contract', 'foreign-read contract kind');
  assert.ok(Array.isArray(document.tables), 'foreign-read contract tables');
  return document.tables;
}

function collectReferencedTables() {
  const referenced = new Map();
  const statement = /\b(?:FROM|JOIN|UPDATE|INSERT\s+INTO)\s+([a-z][a-z0-9_]*)/giu;
  for (const entry of fs.readdirSync(SOURCE_ROOT, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith('.rs')) continue;
    const file = path.join(SOURCE_ROOT, entry.name);
    const text = fs.readFileSync(file, 'utf8');
    for (const match of text.matchAll(statement)) {
      const table = match[1].toLowerCase();
      if (OWNED_TABLES.has(table)) continue;
      // Only tables that look like another module's commerce/membership surface.
      if (!/^(commerce_|membership_)/u.test(table)) continue;
      if (!referenced.has(table)) referenced.set(table, new Set());
      referenced.get(table).add(entry.name);
    }
  }
  return referenced;
}

test('every foreign table read by the order repository is declared', () => {
  const declared = new Set(readSpec().map((entry) => entry.table));
  const referenced = collectReferencedTables();
  const undeclared = [...referenced.keys()].filter((table) => !declared.has(table));
  assert.deepEqual(
    undeclared,
    [],
    `undeclared foreign tables: ${undeclared.map((table) => `${table} (${[...referenced.get(table)].join(', ')})`).join('; ')}`,
  );
});

test('every declared foreign table is still read by the order repository', () => {
  const referenced = collectReferencedTables();
  const stale = readSpec()
    .map((entry) => entry.table)
    .filter((table) => !referenced.has(table));
  assert.deepEqual(stale, [], 'declared foreign tables no longer referenced; remove the contract entry');
});
