import type {
  BackendDispatchAssignCommand,
  BackendDispatchCancelCommand,
  BackendDispatchClaimHandoffCommand,
  BackendDispatchRejectCommand,
  DispatchClaimHandoff,
  DispatchCredential,
  DispatchEarning,
  DispatchPolicy,
  DispatchPolicyUpsertCommand,
  DispatchStageTemplate,
  DispatchStageTemplateCreateCommand,
  DispatchTask,
  DispatchWorker,
  SdkworkOrderBackendClient,
} from "@sdkwork/order-pc-admin-core";
import {
  createSdkworkIdempotencyParams,
  resolveSdkworkOffsetPagination,
  unwrapSdkworkOrderListPage,
  unwrapSdkworkOrderResource,
} from "@sdkwork/order-service";

export interface DispatchAdminPageResult<T> {
  items: T[];
  page: number;
  pageSize: number;
  totalItems: number;
  totalPages: number;
}

export interface DispatchAdminTaskQuery {
  page?: number;
  pageSize?: number;
  status?: string;
  profile?: string;
  serviceType?: string;
  orderId?: string;
}

export interface DispatchAdminService {
  listTasks(query: DispatchAdminTaskQuery): Promise<DispatchAdminPageResult<DispatchTask>>;
  assignTask(taskId: string, workerUserId: string, idempotencyKey: string): Promise<DispatchTask>;
  reassignTask(taskId: string, workerUserId: string, idempotencyKey: string): Promise<DispatchTask>;
  reopenTask(taskId: string, idempotencyKey: string): Promise<DispatchTask>;
  cancelTask(taskId: string, reason: string | undefined, idempotencyKey: string): Promise<DispatchTask>;
  createTaskForOrder(orderId: string, idempotencyKey: string): Promise<DispatchTask>;
  createClaimHandoff(claimId: string, idempotencyKey: string): Promise<DispatchClaimHandoff>;
  listWorkers(query: { page?: number; pageSize?: number; status?: string }): Promise<DispatchAdminPageResult<DispatchWorker>>;
  approveWorker(workerId: string, idempotencyKey: string): Promise<DispatchWorker>;
  suspendWorker(workerId: string, idempotencyKey: string): Promise<DispatchWorker>;
  listCredentialReviews(query: { page?: number; pageSize?: number }): Promise<DispatchAdminPageResult<DispatchCredential>>;
  verifyCredential(workerId: string, credentialId: string, idempotencyKey: string): Promise<DispatchCredential>;
  rejectCredential(workerId: string, credentialId: string, reason: string, idempotencyKey: string): Promise<DispatchCredential>;
  listPolicies(): Promise<DispatchPolicy[]>;
  upsertPolicy(command: DispatchPolicyUpsertCommand, idempotencyKey: string): Promise<DispatchPolicy>;
  listTemplates(): Promise<DispatchStageTemplate[]>;
  activateTemplate(templateId: string, idempotencyKey: string): Promise<DispatchStageTemplate>;
  listEarnings(query: { page?: number; pageSize?: number; status?: string }): Promise<DispatchAdminPageResult<DispatchEarning>>;
  settleEarning(earningId: string, idempotencyKey: string): Promise<DispatchEarning>;
  freezeEarning(earningId: string, idempotencyKey: string): Promise<DispatchEarning>;
  // Re-exported payload shapes for page forms.
  createTemplate(command: DispatchStageTemplateCreateCommand, idempotencyKey: string): Promise<DispatchStageTemplate>;
}

export function createDispatchAdminService(
  client: SdkworkOrderBackendClient,
): DispatchAdminService {
  const pageOf = <T,>(raw: unknown, page: number, pageSize: number): DispatchAdminPageResult<T> => {
    const listPage = unwrapSdkworkOrderListPage<T>(raw);
    const pagination = resolveSdkworkOffsetPagination(listPage.pageInfo, page, pageSize);
    return {
      items: listPage.items,
      page: pagination.page,
      pageSize: pagination.pageSize,
      totalItems: pagination.total,
      totalPages: pagination.totalPages,
    };
  };
  return {
    async listTasks(query) {
      const page = query.page ?? 1;
      const pageSize = query.pageSize ?? 20;
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.list({
        page,
        pageSize,
        status: query.status as never,
        profile: query.profile as never,
        serviceType: query.serviceType,
        orderId: query.orderId,
      });
      return pageOf<DispatchTask>(raw, page, pageSize);
    },
    async assignTask(taskId, workerUserId, idempotencyKey) {
      const body: BackendDispatchAssignCommand = { workerUserId };
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.assign(
        taskId,
        body,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchTask>(raw);
    },
    async reassignTask(taskId, workerUserId, idempotencyKey) {
      const body: BackendDispatchAssignCommand = { workerUserId };
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.reassign(
        taskId,
        body,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchTask>(raw);
    },
    async reopenTask(taskId, idempotencyKey) {
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.reopen(
        taskId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchTask>(raw);
    },
    async cancelTask(taskId, reason, idempotencyKey) {
      const body: BackendDispatchCancelCommand = reason ? { reason } : {};
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.cancel(
        taskId,
        body,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchTask>(raw);
    },
    async createTaskForOrder(orderId, idempotencyKey) {
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.create(
        orderId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchTask>(raw);
    },
    async createClaimHandoff(claimId, idempotencyKey) {
      const body: BackendDispatchClaimHandoffCommand = { claimId };
      const raw = await client.orderDispatchTasks.backend.dispatchTasks.claimHandoffs.create(
        body,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchClaimHandoff>(raw);
    },
    async listWorkers(query) {
      const page = query.page ?? 1;
      const pageSize = query.pageSize ?? 20;
      const raw = await client.orderDispatchWorkers.backend.dispatchWorkers.list({
        page,
        pageSize,
        status: query.status as never,
      });
      return pageOf<DispatchWorker>(raw, page, pageSize);
    },
    async approveWorker(workerId, idempotencyKey) {
      const raw = await client.orderDispatchWorkers.backend.dispatchWorkers.approve(
        workerId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchWorker>(raw);
    },
    async suspendWorker(workerId, idempotencyKey) {
      const raw = await client.orderDispatchWorkers.backend.dispatchWorkers.suspend(
        workerId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchWorker>(raw);
    },
    async listCredentialReviews(query) {
      const page = query.page ?? 1;
      const pageSize = query.pageSize ?? 20;
      const raw = await client.orderDispatchCredentials.backend.dispatchCredentials.list({ page, pageSize });
      return pageOf<DispatchCredential>(raw, page, pageSize);
    },
    async verifyCredential(workerId, credentialId, idempotencyKey) {
      const raw = await client.orderDispatchCredentials.backend.dispatchCredentials.verify(
        workerId,
        credentialId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchCredential>(raw);
    },
    async rejectCredential(workerId, credentialId, reason, idempotencyKey) {
      const body: BackendDispatchRejectCommand = { reason };
      const raw = await client.orderDispatchCredentials.backend.dispatchCredentials.reject(
        workerId,
        credentialId,
        body,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchCredential>(raw);
    },
    async listPolicies() {
      const raw = await client.orderDispatchPolicies.backend.dispatchPolicies.list({});
      return unwrapSdkworkOrderListPage<DispatchPolicy>(raw).items;
    },
    async upsertPolicy(command, idempotencyKey) {
      const raw = await client.orderDispatchPolicies.backend.dispatchPolicies.create(
        command,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchPolicy>(raw);
    },
    async listTemplates() {
      const raw = await client.orderDispatchStageTemplates.backend.dispatchStageTemplates.list({});
      return unwrapSdkworkOrderListPage<DispatchStageTemplate>(raw).items;
    },
    async activateTemplate(templateId, idempotencyKey) {
      const raw = await client.orderDispatchStageTemplates.backend.dispatchStageTemplates.activate(
        templateId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchStageTemplate>(raw);
    },
    async createTemplate(command, idempotencyKey) {
      const raw = await client.orderDispatchStageTemplates.backend.dispatchStageTemplates.create(
        command,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchStageTemplate>(raw);
    },
    async listEarnings(query) {
      const page = query.page ?? 1;
      const pageSize = query.pageSize ?? 20;
      const raw = await client.orderDispatchEarnings.backend.dispatchEarnings.list({
        page,
        pageSize,
        status: query.status as never,
      });
      return pageOf<DispatchEarning>(raw, page, pageSize);
    },
    async settleEarning(earningId, idempotencyKey) {
      const raw = await client.orderDispatchEarnings.backend.dispatchEarnings.settle(
        earningId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchEarning>(raw);
    },
    async freezeEarning(earningId, idempotencyKey) {
      const raw = await client.orderDispatchEarnings.backend.dispatchEarnings.freeze(
        earningId,
        createSdkworkIdempotencyParams(idempotencyKey),
      );
      return unwrapSdkworkOrderResource<DispatchEarning>(raw);
    },
  };
}
