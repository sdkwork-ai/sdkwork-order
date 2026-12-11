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

function mapHallItem(value) {
  const record = value && typeof value === "object" ? value : {};
  return {
    id: String(record.id ?? ""),
    dispatchNo: String(record.dispatchNo ?? ""),
    profile: String(record.profile ?? "instant"),
    serviceType: String(record.serviceType ?? ""),
    pickupArea: record.pickupArea != null ? String(record.pickupArea) : undefined,
    distanceMeters: record.distanceMeters != null ? Number(record.distanceMeters) : undefined,
    amount: String(record.amount ?? "0"),
    workerEarning: String(record.workerEarning ?? "0"),
    currency: String(record.currency ?? "CNY"),
    offerExpiresAt: record.offerExpiresAt != null ? String(record.offerExpiresAt) : undefined,
  };
}

function mapOffer(value) {
  const record = value && typeof value === "object" ? value : {};
  return {
    id: String(record.id ?? ""),
    taskId: String(record.taskId ?? ""),
    dispatchNo: String(record.dispatchNo ?? ""),
    profile: String(record.profile ?? "instant"),
    serviceType: String(record.serviceType ?? ""),
    amount: String(record.amount ?? "0"),
    workerEarning: String(record.workerEarning ?? "0"),
    currency: String(record.currency ?? "CNY"),
    pickupArea: record.pickupArea != null ? String(record.pickupArea) : undefined,
    expiresAt: record.expiresAt != null ? String(record.expiresAt) : undefined,
  };
}

function mapWorker(value) {
  const record = value && typeof value === "object" ? value : {};
  return {
    id: String(record.id ?? ""),
    userId: String(record.userId ?? ""),
    workerNo: String(record.workerNo ?? ""),
    status: String(record.status ?? ""),
    onlineStatus: String(record.onlineStatus ?? "offline"),
    rating: String(record.rating ?? "0"),
    completedCount: Number(record.completedCount ?? 0),
    serviceTypes: Array.isArray(record.serviceTypes) ? record.serviceTypes.map(String) : [],
  };
}

async function listHall(input) {
  const query = {
    page: String((input && input.page) || 1),
    page_size: String((input && input.pageSize) || 20),
  };
  if (input && input.serviceType) query.service_type = input.serviceType;
  if (input && input.profile) query.profile = input.profile;
  if (input && input.lat !== undefined) query.lat = String(input.lat);
  if (input && input.lng !== undefined) query.lng = String(input.lng);
  const page = unwrapList(await request({ path: "/orders/dispatch_hall", query }));
  return { items: page.items.map(mapHallItem), pageInfo: page.pageInfo };
}

async function listMyOffers() {
  const page = unwrapList(
    await request({ path: "/orders/dispatch_workers/me/offers" }),
  );
  return page.items.map(mapOffer);
}

async function myWorker() {
  try {
    const item = unwrapResource(
      await request({ path: "/orders/dispatch_workers/me" }),
    );
    return item && item.id ? mapWorker(item) : null;
  } catch (error) {
    if (error && error.statusCode === 404) {
      return null;
    }
    throw error;
  }
}

async function applyWorker(serviceTypes) {
  const item = unwrapResource(
    await request({
      path: "/orders/dispatch_workers/me/apply",
      method: "POST",
      body: { serviceTypes, serviceAreaCodes: [] },
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  return mapWorker(item);
}

async function setWorkerOnline(online) {
  const item = unwrapResource(
    await request({
      path: `/orders/dispatch_workers/me/${online ? "online" : "offline"}`,
      method: "POST",
      body: {},
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  return mapWorker(item);
}

async function updateLocation(lat, lng) {
  const item = unwrapResource(
    await request({
      path: "/orders/dispatch_workers/me/location",
      method: "PUT",
      body: { lat, lng },
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  return mapWorker(item);
}

function mapCredential(record) {
  const source = record && typeof record === "object" ? record : {};
  return {
    id: String(source.id ?? ""),
    credentialType: String(source.credentialType ?? ""),
    certNo: String(source.certNo ?? ""),
    issuingAuthority: String(source.issuingAuthority ?? ""),
    status: String(source.status ?? "pending"),
    expiresAt: String(source.expiresAt ?? ""),
    rejectReason: String(source.rejectReason ?? ""),
  };
}

async function listCredentials() {
  const page = unwrapList(
    await request({ path: "/orders/dispatch_workers/me/credentials" }),
  );
  return page.items.map(mapCredential);
}

async function createCredential(input) {
  const item = unwrapResource(
    await request({
      path: "/orders/dispatch_workers/me/credentials",
      method: "POST",
      body: {
        credentialType: input.credentialType,
        certNo: input.certNo,
        issuingAuthority: input.issuingAuthority || undefined,
        attachmentUrls: input.attachmentUrls || [],
      },
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  return mapCredential(item);
}

function mapEarning(record) {
  const source = record && typeof record === "object" ? record : {};
  return {
    id: String(source.id ?? ""),
    taskId: String(source.taskId ?? ""),
    stageId: String(source.stageId ?? ""),
    netAmount: String(source.netAmount ?? "0"),
    status: String(source.status ?? "pending"),
    createdAt: String(source.createdAt ?? ""),
  };
}

async function listEarnings() {
  const page = unwrapList(
    await request({
      path: "/orders/dispatch_earnings",
      query: { page: "1", page_size: "20" },
    }),
  );
  return page.items.map(mapEarning);
}

async function earningSummary() {
  const item = unwrapResource(
    await request({ path: "/orders/dispatch_earnings/summary" }),
  );
  const record = item && typeof item === "object" ? item : {};
  return {
    pendingAmount: String(record.pendingAmount ?? "0"),
    availableAmount: String(record.availableAmount ?? "0"),
    frozenAmount: String(record.frozenAmount ?? "0"),
    settledAmount: String(record.settledAmount ?? "0"),
  };
}

async function submitStage(taskId, stageId, deliverableNote, attachmentUrls) {
  const item = unwrapResource(
    await request({
      path: `${TASKS}/${taskId}/stages/${stageId}/submit`,
      method: "POST",
      body: { deliverableNote: deliverableNote || undefined, attachmentUrls: attachmentUrls || [] },
      headers: { "Idempotency-Key": uuid() },
    }),
  );
  const list = Array.isArray(item) ? item : (item && item.items) || [];
  return list.map(mapStage);
}

async function reviewMaterial(taskId, materialId, action, reviewNote) {
  const item = unwrapResource(
    await request({
      path: `${TASKS}/${taskId}/materials/${materialId}/review`,
      method: "POST",
      body: { action, reviewNote: reviewNote || undefined },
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
  grabTask: (taskId) => taskAction(taskId, "grab", {}),
  acceptTask: (taskId) => taskAction(taskId, "accept", {}),
  declineTask: (taskId, reason) =>
    taskAction(taskId, "decline", reason ? { reason } : {}),
  arriveTask: (taskId, lat, lng) =>
    taskAction(taskId, "arrive", {
      ...(lat !== undefined ? { lat } : {}),
      ...(lng !== undefined ? { lng } : {}),
    }),
  startTask: (taskId) => taskAction(taskId, "start", {}),
  deliverTask: (taskId, deliveryNote, attachmentUrls) =>
    taskAction(taskId, "deliver", {
      deliveryNote: deliveryNote || undefined,
      attachmentUrls: attachmentUrls || [],
    }),
  releaseTask: (taskId, reason) =>
    taskAction(taskId, "release", reason ? { reason } : {}),
  listStages,
  confirmStage,
  rejectStage,
  submitStage,
  listMaterials,
  submitMaterial,
  reviewMaterial,
  listHall,
  listMyOffers,
  myWorker,
  applyWorker,
  setWorkerOnline,
  updateLocation,
  listCredentials,
  createCredential,
  listEarnings,
  earningSummary,
};
