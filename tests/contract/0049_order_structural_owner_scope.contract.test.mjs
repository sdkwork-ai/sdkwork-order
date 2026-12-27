#!/usr/bin/env node
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const baseline = readFileSync(path.join(ROOT, 'database/ddl/baseline/postgres/0001_order_baseline.sql'), 'utf8');
const up = readFileSync(path.join(ROOT, 'database/migrations/postgres/0049_order_structural_owner_scope.up.sql'), 'utf8');

for (const expected of [
  "ALTER TABLE commerce_exchange_currency_rate\n    ADD COLUMN IF NOT EXISTS tenant_id TEXT NOT NULL DEFAULT '0';",
  "ALTER TABLE commerce_exchange_currency_rate\n    ADD COLUMN IF NOT EXISTS organization_id TEXT NOT NULL DEFAULT '0';",
  "ALTER TABLE commerce_demand_claim_event\n    ADD COLUMN IF NOT EXISTS organization_id TEXT NOT NULL DEFAULT '0';",
  "ALTER TABLE commerce_order_cancellation\n    ADD COLUMN IF NOT EXISTS organization_id TEXT NOT NULL DEFAULT '0';",
  'ON commerce_exchange_currency_rate (tenant_id, organization_id, rule_id, currency_code)',
  'ON commerce_exchange_currency_rate (tenant_id, organization_id, rule_id)',
  'ON commerce_demand_claim_event (tenant_id, organization_id, claim_id, created_at ASC, id ASC)',
  'ON commerce_demand_claim_event (tenant_id, organization_id, event_type, created_at DESC, id DESC)',
  'ON commerce_order_cancellation (tenant_id, organization_id, order_id, status, created_at DESC, id DESC)',
]) {
  assert.ok(up.includes(expected), `migration 0049 missing ${expected}`);
}
assert.ok(up.includes('UPDATE commerce_demand_claim_event AS event\nSET organization_id = claim.organization_id\nFROM commerce_demand_claim AS claim'));
assert.ok(up.includes('UPDATE commerce_order_cancellation AS cancellation\nSET organization_id = order_row.organization_id\nFROM commerce_order AS order_row'));
assert.ok(up.includes('UPDATE commerce_exchange_currency_rate AS rate_row\nSET tenant_id = rule.tenant_id,\n    organization_id = rule.organization_id\nFROM commerce_exchange_rule AS rule'));
assert.ok(baseline.includes('-- folded migration: migrations/postgres/0049_order_structural_owner_scope.up.sql'), 'baseline missing folded 0049 block');

const rateTables = baseline.split('CREATE TABLE IF NOT EXISTS commerce_exchange_currency_rate (').slice(1);
assert.ok(rateTables.length >= 2, 'expected baseline exchange-rate definitions');
for (const block of rateTables) {
  const table = block.slice(0, block.indexOf(');'));
  assert.ok(table.includes("organization_id TEXT NOT NULL DEFAULT '0'"), 'baseline exchange rate missing organization_id');
  assert.ok(table.includes("tenant_id TEXT NOT NULL DEFAULT '0'"), 'baseline exchange rate missing tenant_id');
}
const eventTables = baseline.split('CREATE TABLE IF NOT EXISTS commerce_demand_claim_event (').slice(1);
assert.ok(eventTables.length >= 2, 'expected baseline demand-claim event definitions');
for (const block of eventTables) {
  const table = block.slice(0, block.indexOf(');'));
  assert.ok(table.includes("organization_id TEXT NOT NULL DEFAULT '0'"), 'baseline demand-claim event missing organization_id');
}
const cancellationTables = baseline.split('CREATE TABLE IF NOT EXISTS commerce_order_cancellation (').slice(1);
assert.ok(cancellationTables.length >= 2, 'expected baseline order cancellation definitions');
for (const block of cancellationTables) {
  const table = block.slice(0, block.indexOf(');'));
  assert.ok(table.includes("organization_id TEXT NOT NULL DEFAULT '0'"), 'baseline order cancellation missing organization_id');
}
for (const indexDef of [
  'ON commerce_exchange_currency_rate(tenant_id, organization_id, rule_id, currency_code)',
  'ON commerce_exchange_currency_rate(tenant_id, organization_id, rule_id)',
  'ON commerce_demand_claim_event(tenant_id, organization_id, claim_id, created_at ASC, id ASC)',
  'ON commerce_demand_claim_event(tenant_id, organization_id, event_type, created_at DESC, id DESC)',
  'ON commerce_order_cancellation(tenant_id, organization_id, order_id, status, created_at DESC, id DESC)',
]) {
  assert.ok(baseline.includes(indexDef), `baseline missing owner-inclusive index ${indexDef}`);
}

process.stdout.write('0049_order_structural_owner_scope.contract.test.mjs passed\n');
