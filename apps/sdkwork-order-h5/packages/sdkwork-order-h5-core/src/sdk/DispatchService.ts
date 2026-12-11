import {
  createClient as createOrderAppClient,
  type SdkworkAppConfig,
} from "@sdkwork/order-app-sdk";
import type {
  DispatchCredential,
  DispatchCredentialCreateCommand,
  DispatchEarning,
  DispatchEarningSummary,
  DispatchHallItem,
  DispatchHallStatistics,
  DispatchMaterial,
  DispatchMaterialReviewCommand,
  DispatchOffer,
  DispatchStage,
  DispatchStageRejectCommand,
  DispatchStageSubmitCommand,
  DispatchTask,
  DispatchTaskActionCommand,
  DispatchTaskStatistics,
  DispatchWorker,
  DispatchWorkerApplyCommand,
  DispatchWorkerLocationCommand,
  DispatchWorkerUpdateCommand,
} from "@sdkwork/order-app-sdk";
import type { SdkworkAppClient as SdkworkOrderAppClient } from "@sdkwork/order-app-sdk";

// DTO types re-exported for feature pages, which must not import the
// generated SDK module directly (app-composition rule).
export type {
  DispatchCredential,
  DispatchEarning,
  DispatchEarningSummary,
  DispatchHallItem,
  DispatchMaterial,
  DispatchOffer,
  DispatchStage,
  DispatchTask,
  DispatchWorker,
} from "@sdkwork/order-app-sdk";
import {
  createSdkworkIdempotencyParams,
  unwrapSdkworkOrderListPage,
  unwrapSdkworkOrderResource,
} from "@sdkwork/order-service";

export interface DispatchTaskListInput {
  role?: "requester" | "worker";
  status?: string;
  statusGroup?: string;
  profile?: "instant" | "professional";
  serviceType?: string;
  page?: number;
  pageSize?: number;
}

export interface DispatchPageResult<T> {
  items: T[];
  pageInfo?: unknown;
}

export interface DispatchHallInput {
  serviceType?: string;
  profile?: "instant" | "professional";
  lat?: number;
  lng?: number;
  page?: number;
  pageSize?: number;
}

/**
 * App-facing dispatch port (dual-track: instant local tasks and enterprise
 * professional services). Implementations call the generated Order App SDK
 * client injected by bootstrap; screens consume this port only.
 */
export interface DispatchPort {
  listMyTasks(input: DispatchTaskListInput): Promise<DispatchPageResult<DispatchTask>>;
  taskStatistics(role?: "requester" | "worker"): Promise<DispatchTaskStatistics>;
  retrieveTask(taskId: string): Promise<DispatchTask>;
  grabTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  acceptTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  declineTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  arriveTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  startTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  deliverTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  completeTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  reworkTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  releaseTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  cancelTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  listStages(taskId: string): Promise<DispatchStage[]>;
  submitStage(taskId: string, stageId: string, body: DispatchStageSubmitCommand): Promise<DispatchStage[]>;
  confirmStage(taskId: string, stageId: string): Promise<DispatchStage[]>;
  rejectStage(taskId: string, stageId: string, body: DispatchStageRejectCommand): Promise<DispatchStage[]>;
  listMaterials(taskId: string): Promise<DispatchMaterial[]>;
  submitMaterial(taskId: string, materialId: string, attachmentUrls: string[]): Promise<DispatchMaterial[]>;
  reviewMaterial(taskId: string, materialId: string, body: DispatchMaterialReviewCommand): Promise<DispatchMaterial[]>;
  listHall(input: DispatchHallInput): Promise<DispatchPageResult<DispatchHallItem>>;
  hallStatistics(): Promise<DispatchHallStatistics>;
  applyWorker(body: DispatchWorkerApplyCommand): Promise<DispatchWorker>;
  myWorker(): Promise<DispatchWorker>;
  updateWorker(body: DispatchWorkerUpdateCommand): Promise<DispatchWorker>;
  onlineWorker(): Promise<DispatchWorker>;
  offlineWorker(): Promise<DispatchWorker>;
  updateLocation(body: DispatchWorkerLocationCommand): Promise<DispatchWorker>;
  listCredentials(): Promise<DispatchCredential[]>;
  createCredential(body: DispatchCredentialCreateCommand): Promise<DispatchCredential>;
  listMyOffers(): Promise<DispatchOffer[]>;
  listEarnings(input?: { page?: number; pageSize?: number }): Promise<DispatchPageResult<DispatchEarning>>;
  earningSummary(): Promise<DispatchEarningSummary>;
}

export interface CreateDispatchServiceOptions {
  /** Bootstrap-injected client (preferred); falls back to a default client. */
  orderAppSdkClient?: SdkworkOrderAppClient;
  appConfig?: Partial<SdkworkAppConfig>;
}

function resolveOrderAppClient(
  options: CreateDispatchServiceOptions,
): SdkworkOrderAppClient {
  if (options.orderAppSdkClient) {
    return options.orderAppSdkClient;
  }
  return createOrderAppClient({
    baseUrl: options.appConfig?.baseUrl ?? "/",
    tokenManager: options.appConfig?.tokenManager,
    accessToken: options.appConfig?.accessToken,
    authToken: options.appConfig?.authToken,
    tenantId: options.appConfig?.tenantId,
    organizationId: options.appConfig?.organizationId,
    platform: "h5",
    authMode: options.appConfig?.authMode ?? "dual-token",
  } as SdkworkAppConfig);
}

function idem() {
  return createSdkworkIdempotencyParams();
}

export function createDispatchService(
  options: CreateDispatchServiceOptions = {},
): DispatchPort {
  const client = resolveOrderAppClient(options);
  const tasks = client.orderDispatchTasks.dispatchTasks;
  const action = async (
    run: () => Promise<unknown>,
  ): Promise<DispatchTask> => unwrapSdkworkOrderResource<DispatchTask>(await run());
  const listOf = async <T,>(run: () => Promise<unknown>): Promise<DispatchPageResult<T>> => {
    const page = unwrapSdkworkOrderListPage<T>(await run());
    return { items: page.items, pageInfo: page.pageInfo };
  };
  const arrayOf = async <T,>(run: () => Promise<unknown>): Promise<T[]> => {
    const value = await run();
    const unwrapped = unwrapSdkworkOrderResource<unknown>(value);
    return Array.isArray(unwrapped) ? (unwrapped as T[]) : [];
  };

  return {
    listMyTasks: (input) =>
      listOf<DispatchTask>(() =>
        tasks.list({
          role: input.role,
          status: input.status as never,
          statusGroup: input.statusGroup as never,
          profile: input.profile,
          serviceType: input.serviceType,
          page: input.page,
          pageSize: input.pageSize,
        }),
      ),
    taskStatistics: async (role) =>
      unwrapSdkworkOrderResource<DispatchTaskStatistics>(
        await tasks.statistics.retrieve({ role }),
      ),
    retrieveTask: async (taskId) =>
      unwrapSdkworkOrderResource<DispatchTask>(await tasks.retrieve(taskId)),
    grabTask: (taskId, body) => action(() => tasks.grab(taskId, body ?? {}, idem())),
    acceptTask: (taskId, body) => action(() => tasks.accept(taskId, body ?? {}, idem())),
    declineTask: (taskId, body) => action(() => tasks.decline(taskId, body ?? {}, idem())),
    arriveTask: (taskId, body) => action(() => tasks.arrive(taskId, body ?? {}, idem())),
    startTask: (taskId, body) => action(() => tasks.start(taskId, body ?? {}, idem())),
    deliverTask: (taskId, body) => action(() => tasks.deliver(taskId, body ?? {}, idem())),
    completeTask: (taskId, body) => action(() => tasks.complete(taskId, body ?? {}, idem())),
    reworkTask: (taskId, body) => action(() => tasks.rework(taskId, body ?? {}, idem())),
    releaseTask: (taskId, body) => action(() => tasks.release(taskId, body ?? {}, idem())),
    cancelTask: (taskId, body) => action(() => tasks.cancel(taskId, body ?? {}, idem())),
    listStages: (taskId) => arrayOf<DispatchStage>(() => tasks.stages.list(taskId)),
    submitStage: (taskId, stageId, body) =>
      arrayOf<DispatchStage>(() => tasks.stages.submit(taskId, stageId, body, idem())),
    confirmStage: (taskId, stageId) =>
      arrayOf<DispatchStage>(() => tasks.stages.confirm(taskId, stageId, {}, idem())),
    rejectStage: (taskId, stageId, body) =>
      arrayOf<DispatchStage>(() => tasks.stages.reject(taskId, stageId, body, idem())),
    listMaterials: (taskId) => arrayOf<DispatchMaterial>(() => tasks.materials.list(taskId)),
    submitMaterial: (taskId, materialId, attachmentUrls) =>
      arrayOf<DispatchMaterial>(() =>
        tasks.materials.submit(taskId, materialId, { attachmentUrls }, idem()),
      ),
    reviewMaterial: (taskId, materialId, body) =>
      arrayOf<DispatchMaterial>(() => tasks.materials.review(taskId, materialId, body, idem())),
    listHall: (input) =>
      listOf<DispatchHallItem>(() =>
        client.orderDispatchHall.dispatchHall.list({
          serviceType: input.serviceType,
          profile: input.profile,
          lat: input.lat,
          lng: input.lng,
          page: input.page,
          pageSize: input.pageSize,
        }),
      ),
    hallStatistics: async () =>
      unwrapSdkworkOrderResource<DispatchHallStatistics>(
        await client.orderDispatchHall.dispatchHall.statistics.retrieve(),
      ),
    applyWorker: async (body) =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await client.orderDispatchWorkers.dispatchWorkers.apply(body, idem()),
      ),
    myWorker: async () =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await client.orderDispatchWorkers.dispatchWorkers.me.retrieve(),
      ),
    updateWorker: async (body) =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await client.orderDispatchWorkers.dispatchWorkers.me.update(body, idem()),
      ),
    onlineWorker: async () =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await client.orderDispatchWorkers.dispatchWorkers.me.online({}, idem()),
      ),
    offlineWorker: async () =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await client.orderDispatchWorkers.dispatchWorkers.me.offline({}, idem()),
      ),
    updateLocation: async (body) =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await client.orderDispatchWorkers.dispatchWorkers.me.location.update(body, idem()),
      ),
    listCredentials: async () => {
      const page = unwrapSdkworkOrderListPage<DispatchCredential>(
        await client.orderDispatchWorkers.dispatchWorkers.credentials.list(),
      );
      return page.items;
    },
    createCredential: async (body) =>
      unwrapSdkworkOrderResource<DispatchCredential>(
        await client.orderDispatchWorkers.dispatchWorkers.credentials.create(body, idem()),
      ),
    listMyOffers: async () => {
      const page = unwrapSdkworkOrderListPage<DispatchOffer>(
        await client.orderDispatchWorkers.dispatchWorkers.offers.list(),
      );
      return page.items;
    },
    listEarnings: async (input) => {
      const page = unwrapSdkworkOrderListPage<DispatchEarning>(
        await client.orderDispatchEarnings.dispatchEarnings.list({
          page: input?.page,
          pageSize: input?.pageSize,
        }),
      );
      return { items: page.items, pageInfo: page.pageInfo };
    },
    earningSummary: async () =>
      unwrapSdkworkOrderResource<DispatchEarningSummary>(
        await client.orderDispatchEarnings.dispatchEarnings.summary.retrieve(),
      ),
  };
}
