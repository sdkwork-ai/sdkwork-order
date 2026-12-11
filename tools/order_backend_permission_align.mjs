#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HTTP_METHODS = new Set(["get", "post", "put", "patch", "delete"]);

/**
 * Operations whose enforced permission is narrower than the coarse
 * read/manage rule enforced by the backend router permission constants
 * (see `crates/sdkwork-routes-order-backend-api`). These are pinned by
 * operationId and must stay aligned with the Rust permission constants and
 * the product specs; the blanket rule below must never overwrite them.
 */
const PERMISSION_OVERRIDES = new Map([
  ["orders.paymentConfirmations.create", "commerce.orders.fulfill"],
  ["backend.accountValuePackages.list", "commerce.accountValue.read"],
  ["backend.accountValuePackages.create", "commerce.accountValue.manage"],
  ["backend.accountValuePackages.update", "commerce.accountValue.manage"],
  ["backend.accountValuePackages.retire", "commerce.accountValue.manage"],
  ["backend.tokenBankPlans.list", "commerce.accountValue.read"],
  ["backend.tokenBankPlans.create", "commerce.accountValue.manage"],
  ["backend.tokenBankPlans.update", "commerce.accountValue.manage"],
  ["backend.tokenBankPlans.retire", "commerce.accountValue.manage"],
  ["backend.refundRequests.list", "commerce.accountValue.read"],
  ["backend.refundRequests.approve", "commerce.accountValue.review"],
  ["backend.refundRequests.reject", "commerce.accountValue.review"],
  ["backend.refundRequests.retry", "commerce.accountValue.review"],
  ["backend.withdrawalRequests.list", "commerce.accountValue.read"],
  ["backend.withdrawalRequests.approve", "commerce.accountValue.review"],
  ["backend.withdrawalRequests.reject", "commerce.accountValue.review"],
  ["backend.withdrawalRequests.retry", "commerce.accountValue.review"],
  ["afterSales.management.list", "commerce.afterSales.read"],
  ["afterSales.management.retrieve", "commerce.afterSales.read"],
  ["afterSales.reviews.create", "commerce.afterSales.review"],
  ["backend.dispatchCredentials.list", "commerce.dispatch.workers.read"],
  ["backend.dispatchCredentials.reject", "commerce.dispatch.workers.manage"],
  ["backend.dispatchCredentials.verify", "commerce.dispatch.workers.manage"],
  ["backend.dispatchEarnings.freeze", "commerce.dispatch.earnings.manage"],
  ["backend.dispatchEarnings.list", "commerce.dispatch.earnings.read"],
  ["backend.dispatchEarnings.settle", "commerce.dispatch.earnings.manage"],
  ["backend.dispatchPolicies.create", "commerce.dispatch.policies.manage"],
  ["backend.dispatchPolicies.list", "commerce.dispatch.policies.read"],
  ["backend.dispatchPolicies.update", "commerce.dispatch.policies.manage"],
  ["backend.dispatchStageTemplates.activate", "commerce.dispatch.templates.manage"],
  ["backend.dispatchStageTemplates.create", "commerce.dispatch.templates.manage"],
  ["backend.dispatchStageTemplates.list", "commerce.dispatch.templates.read"],
  ["backend.dispatchStageTemplates.update", "commerce.dispatch.templates.manage"],
  ["backend.dispatchTasks.assign", "commerce.dispatch.tasks.assign"],
  ["backend.dispatchTasks.cancel", "commerce.dispatch.tasks.manage"],
  ["backend.dispatchTasks.claimHandoffs.create", "commerce.dispatch.tasks.manage"],
  ["backend.dispatchTasks.create", "commerce.dispatch.tasks.manage"],
  ["backend.dispatchTasks.list", "commerce.dispatch.tasks.read"],
  ["backend.dispatchTasks.reassign", "commerce.dispatch.tasks.assign"],
  ["backend.dispatchTasks.reopen", "commerce.dispatch.tasks.manage"],
  ["backend.dispatchTasks.retrieve", "commerce.dispatch.tasks.read"],
  ["backend.dispatchWorkers.approve", "commerce.dispatch.workers.manage"],
  ["backend.dispatchWorkers.list", "commerce.dispatch.workers.read"],
  ["backend.dispatchWorkers.suspend", "commerce.dispatch.workers.manage"],
]);

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const sourcePath = path.join(root, "apis/backend-api/order/order-backend-api.openapi.json");
const authorityPath = path.join(root, "sdks/sdkwork-order-backend-sdk/openapi/sdkwork-order-backend-api.openapi.json");
const checkMode = process.argv.includes("--check");

const openapi = JSON.parse(readFileSync(sourcePath, "utf8").replace(/^\uFEFF/u, ""));
for (const pathItem of Object.values(openapi.paths ?? {})) {
  for (const [method, operation] of Object.entries(pathItem ?? {})) {
    if (!HTTP_METHODS.has(method)) continue;
    operation["x-sdkwork-owner"] = "sdkwork-order";
    operation["x-sdkwork-api-authority"] = "sdkwork-order-backend-api";
    operation["x-sdkwork-permission"] =
      PERMISSION_OVERRIDES.get(operation.operationId) ??
      (method === "get" ? "commerce.orders.read" : "commerce.orders.manage");
  }
}

const expected = `${JSON.stringify(openapi, null, 2)}\n`;
for (const target of [sourcePath, authorityPath]) {
  const current = readFileSync(target, "utf8").replace(/^\uFEFF/u, "");
  if (checkMode && current !== expected) {
    throw new Error(`${path.relative(root, target)} is not aligned with the Order backend permission contract`);
  }
  if (!checkMode && current !== expected) {
    writeFileSync(target, expected, "utf8");
  }
}

console.log(`[order_backend_permission_align] ${checkMode ? "check passed" : "aligned"}`);
