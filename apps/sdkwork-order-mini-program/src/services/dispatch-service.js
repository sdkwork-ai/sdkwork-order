/**
 * Dispatch domain service (dual-track: instant local tasks and enterprise
 * professional services).
 *
 * Wire contract: apis/app-api/order/order-app-api.openapi.json
 * (`/orders/dispatch_tasks`, `/orders/dispatch_hall`,
 * `/orders/dispatch_workers`, `/orders/dispatch_earnings`).
 * Tenant/organization are resolved by the server from the credential;
 * this service never sends tenant selectors. Write commands carry a fresh
 * Idempotency-Key per user attempt.
 */
const { request, unwrapResource, unwrapList, uuid } = require("./transport");

const TASKS = "/orders/dispatch_tasks";

function mapTask(value) {
  const record = value && typeof value === "object" ? value : {};
  return {
    id: String(record.id ?? ""),
    dispatchNo: String(record.dispatchNo ?? ""),
    orderId: String(record.orderId ?? ""),
    profile: String(record.profile ?? "instant"),
    serviceType: String(record.serviceType ?? ""),
    mode: String(record.mode ?? "grab"),
    status: String(record.status ?? ""),
    amount: String(record.amount ?? "0"),
    currency: String(record.currency ?? "CNY"),
    workerEarning: String(record.workerEarning ?? "0"),
    assignedWorkerId: record.assignedWorkerId != null ? String(record.assignedWorkerId) : undefined,
    workerNickname: record.workerNickname != null ? String(record.workerNickname) : undefined,
    workerRating: record.workerRating != null ? String(record.workerRating) : undefined,
    pickupAddress: record.pickupAddress != null ? String(record.pickupAddress) : undefined,
    serviceRegionCode: record.serviceRegionCode != null ? String(record.serviceRegionCode) : undefined,
    offerExpiresAt: record.offerExpiresAt != null ? String(record.offerExpiresAt) : undefined,
    role: String(record.role ?? ""),
    createdAt: String(record.createdAt ?? ""),
    updatedAt: String(record.updatedAt ?? ""),
  };
}

function mapStage(value) {
  const record = value && typeof value === "object" ? value : {};
  return {
    id: String(record.id ?? ""),
    taskId: String(record.taskId ?? ""),
    stageCode: String(record.stageCode ?? ""),
    name: String(record.name ?? ""),
    seq: Number(record.seq ?? 0),
    status: String(record.status ?? "pending"),
    dueAt: record.dueAt != null ? String(record.dueAt) : undefined,
    reworkCount: Number(record.reworkCount ?? 0),
  };
}

function mapMaterial(value) {
  const record = value && typeof value === "object" ? value : {};
  return {
    id: String(record.id ?? ""),
    taskId: String(record.taskId ?? ""),
    stageId: record.stageId != null ? String(record.stageId) : undefined,
    materialCode: String(record.materialCode ?? ""),
    name: String(record.name ?? ""),
    required: record.required !== false,
    source: String(record.source ?? "requester"),
    status: String(record.status ?? "pending"),
    reviewNote: record.reviewNote != null ? String(record.reviewNote) : undefined,
  };
}

async function listMyTasks(input) {
  const query = {
    role: (input && input.role) || "requester",
    page: String((input && input.page) || 1),
    page_size: String((input && input.pageSize) || 20),
  };
  if (input && input.status) query.status = input.status;
  if (input && input.profile) query.profile = input.profile;
  const page = unwrapList(await request({ path: TASKS, query }));
  return { items: page.items.map(mapTask), pageInfo: page.pageInfo };
}

async function taskAction(taskId, action, body) {
  const item = unwrapResource(
    await request({
      path: `${TASKS}/${taskId}/${action}`,
      method: "POST",
      body: body || {},
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  return mapTask(item);
}

async function listStages(taskId) {
  const page = unwrapList(await request({ path: `${TASKS}/${taskId}/stages` }));
  return page.items.map(mapStage);
}

async function confirmStage(taskId, stageId) {
  const item = unwrapResource(
    await request({
      path: `${TASKS}/${taskId}/stages/${stageId}/confirm`,
      method: "POST",
      body: {},
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  const list = Array.isArray(item) ? item : (item && item.items) || [];
  return list.map(mapStage);
}

async function rejectStage(taskId, stageId, reason) {
  const item = unwrapResource(
    await request({
      path: `${TASKS}/${taskId}/stages/${stageId}/reject`,
      method: "POST",
      body: { reason },
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  const list = Array.isArray(item) ? item : (item && item.items) || [];
  return list.map(mapStage);
}

async function listMaterials(taskId) {
  const page = unwrapList(await request({ path: `${TASKS}/${taskId}/materials` }));
  return page.items.map(mapMaterial);
}

async function submitMaterial(taskId, materialId, attachmentUrls) {
  const item = unwrapResource(
    await request({
      path: `${TASKS}/${taskId}/materials/${materialId}/submit`,
      method: "POST",
      body: { attachmentUrls },
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  const list = Array.isArray(item) ? item : (item && item.items) || [];
  return list.map(mapMaterial);
}

module.exports = {
  listMyTasks,
  cancelTask: (taskId, reason) =>
    taskAction(taskId, "cancel", reason ? { reason } : {}),
  completeTask: (taskId, rating) =>
    taskAction(taskId, "complete", rating ? { rating } : {}),
  reworkTask: (taskId, reason) =>
    taskAction(taskId, "rework", reason ? { reason } : {}),
  listStages,
  confirmStage,
  rejectStage,
  listMaterials,
  submitMaterial,
};
