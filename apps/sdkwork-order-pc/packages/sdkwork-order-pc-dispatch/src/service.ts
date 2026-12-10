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
} from "@sdkwork/order-pc-core/sdk";
import {
  createSdkworkIdempotencyParams,
  getSdkworkOrderService,
  unwrapSdkworkOrderListPage,
  unwrapSdkworkOrderResource,
  type SdkworkOrderAppService,
} from "@sdkwork/order-service";

export interface DispatchAppPageResult<T> {
  items: T[];
  pageInfo?: unknown;
}

export interface DispatchAppService {
  listMyTasks(input: {
    role?: "requester" | "worker";
    status?: string;
    profile?: "instant" | "professional";
    page?: number;
    pageSize?: number;
  }): Promise<DispatchAppPageResult<DispatchTask>>;
  taskStatistics(role?: "requester" | "worker"): Promise<DispatchTaskStatistics>;
  grabTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  acceptTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  declineTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  arriveTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  startTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  deliverTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  releaseTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  completeTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  reworkTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  cancelTask(taskId: string, body?: DispatchTaskActionCommand): Promise<DispatchTask>;
  listStages(taskId: string): Promise<DispatchStage[]>;
  submitStage(taskId: string, stageId: string, body: DispatchStageSubmitCommand): Promise<DispatchStage[]>;
  confirmStage(taskId: string, stageId: string): Promise<DispatchStage[]>;
  rejectStage(taskId: string, stageId: string, body: DispatchStageRejectCommand): Promise<DispatchStage[]>;
  submitMaterial(taskId: string, materialId: string, attachmentUrls: string[]): Promise<DispatchMaterial[]>;
  listMaterials(taskId: string): Promise<DispatchMaterial[]>;
  reviewMaterial(taskId: string, materialId: string, body: DispatchMaterialReviewCommand): Promise<DispatchMaterial[]>;
  listHall(input: {
    serviceType?: string;
    profile?: "instant" | "professional";
    lat?: number;
    lng?: number;
    page?: number;
    pageSize?: number;
  }): Promise<DispatchAppPageResult<DispatchHallItem>>;
  hallStatistics(): Promise<DispatchHallStatistics>;
  listMyOffers(): Promise<DispatchOffer[]>;
  myWorker(): Promise<DispatchWorker>;
  applyWorker(body: DispatchWorkerApplyCommand): Promise<DispatchWorker>;
  updateWorker(body: DispatchWorkerUpdateCommand): Promise<DispatchWorker>;
  onlineWorker(): Promise<DispatchWorker>;
  offlineWorker(): Promise<DispatchWorker>;
  updateLocation(body: DispatchWorkerLocationCommand): Promise<DispatchWorker>;
  listCredentials(): Promise<DispatchCredential[]>;
  createCredential(body: DispatchCredentialCreateCommand): Promise<DispatchCredential>;
  listEarnings(input?: { page?: number; pageSize?: number }): Promise<DispatchAppPageResult<DispatchEarning>>;
  earningSummary(): Promise<DispatchEarningSummary>;
}

export interface CreateDispatchAppServiceOptions {
  appService?: SdkworkOrderAppService;
}

function idem() {
  return createSdkworkIdempotencyParams();
}

/**
 * PC app-surface dispatch service over the bootstrap-configured Order App
 * SDK facade (`@sdkwork/order-service`). The client is resolved lazily per
 * call so the page observes the bootstrap-initialized instance.
 */
export function createDispatchAppService(
  options: CreateDispatchAppServiceOptions = {},
): DispatchAppService {
  const resolve = () => options.appService ?? getSdkworkOrderService();
  const tasks = () => resolve().orderDispatchTasks.dispatchTasks;
  const action = async (run: () => Promise<unknown>): Promise<DispatchTask> =>
    unwrapSdkworkOrderResource<DispatchTask>(await run());
  const arrayOf = async <T,>(run: () => Promise<unknown>): Promise<T[]> => {
    const value = unwrapSdkworkOrderResource<unknown>(await run());
    return Array.isArray(value) ? (value as T[]) : [];
  };
  const listOf = async <T,>(run: () => Promise<unknown>): Promise<DispatchAppPageResult<T>> => {
    const page = unwrapSdkworkOrderListPage<T>(await run());
    return { items: page.items, pageInfo: page.pageInfo };
  };

  return {
    listMyTasks: (input) =>
      listOf<DispatchTask>(() =>
        tasks().list({
          role: input.role,
          status: input.status as never,
          profile: input.profile,
          page: input.page,
          pageSize: input.pageSize,
        }),
      ),
    taskStatistics: async (role) =>
      unwrapSdkworkOrderResource<DispatchTaskStatistics>(await tasks().statistics.retrieve({ role })),
    grabTask: (taskId, body) => action(() => tasks().grab(taskId, body ?? {}, idem())),
    acceptTask: (taskId, body) => action(() => tasks().accept(taskId, body ?? {}, idem())),
    declineTask: (taskId, body) => action(() => tasks().decline(taskId, body ?? {}, idem())),
    arriveTask: (taskId, body) => action(() => tasks().arrive(taskId, body ?? {}, idem())),
    startTask: (taskId, body) => action(() => tasks().start(taskId, body ?? {}, idem())),
    deliverTask: (taskId, body) => action(() => tasks().deliver(taskId, body ?? {}, idem())),
    releaseTask: (taskId, body) => action(() => tasks().release(taskId, body ?? {}, idem())),
    completeTask: (taskId, body) => action(() => tasks().complete(taskId, body ?? {}, idem())),
    reworkTask: (taskId, body) => action(() => tasks().rework(taskId, body ?? {}, idem())),
    cancelTask: (taskId, body) => action(() => tasks().cancel(taskId, body ?? {}, idem())),
    listStages: (taskId) => arrayOf<DispatchStage>(() => tasks().stages.list(taskId)),
    submitStage: (taskId, stageId, body) =>
      arrayOf<DispatchStage>(() => tasks().stages.submit(taskId, stageId, body, idem())),
    confirmStage: (taskId, stageId) =>
      arrayOf<DispatchStage>(() => tasks().stages.confirm(taskId, stageId, {}, idem())),
    rejectStage: (taskId, stageId, body) =>
      arrayOf<DispatchStage>(() => tasks().stages.reject(taskId, stageId, body, idem())),
    submitMaterial: (taskId, materialId, attachmentUrls) =>
      arrayOf<DispatchMaterial>(() =>
        tasks().materials.submit(taskId, materialId, { attachmentUrls }, idem()),
      ),
    listMaterials: (taskId) => arrayOf<DispatchMaterial>(() => tasks().materials.list(taskId)),
    reviewMaterial: (taskId, materialId, body) =>
      arrayOf<DispatchMaterial>(() => tasks().materials.review(taskId, materialId, body, idem())),
    listHall: (input) =>
      listOf<DispatchHallItem>(() =>
        resolve().orderDispatchHall.dispatchHall.list({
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
        await resolve().orderDispatchHall.dispatchHall.statistics.retrieve(),
      ),
    listMyOffers: async () => {
      const page = unwrapSdkworkOrderListPage<DispatchOffer>(
        await resolve().orderDispatchWorkers.dispatchWorkers.offers.list(),
      );
      return page.items;
    },
    myWorker: async () =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await resolve().orderDispatchWorkers.dispatchWorkers.me.retrieve(),
      ),
    applyWorker: async (body) =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await resolve().orderDispatchWorkers.dispatchWorkers.apply(body, idem()),
      ),
    updateWorker: async (body) =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await resolve().orderDispatchWorkers.dispatchWorkers.me.update(body, idem()),
      ),
    onlineWorker: async () =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await resolve().orderDispatchWorkers.dispatchWorkers.me.online({}, idem()),
      ),
    offlineWorker: async () =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await resolve().orderDispatchWorkers.dispatchWorkers.me.offline({}, idem()),
      ),
    updateLocation: async (body) =>
      unwrapSdkworkOrderResource<DispatchWorker>(
        await resolve().orderDispatchWorkers.dispatchWorkers.me.location.update(body, idem()),
      ),
    listCredentials: async () => {
      const page = unwrapSdkworkOrderListPage<DispatchCredential>(
        await resolve().orderDispatchWorkers.dispatchWorkers.credentials.list(),
      );
      return page.items;
    },
    createCredential: async (body) =>
      unwrapSdkworkOrderResource<DispatchCredential>(
        await resolve().orderDispatchWorkers.dispatchWorkers.credentials.create(body, idem()),
      ),
    listEarnings: async (input) => {
      const page = unwrapSdkworkOrderListPage<DispatchEarning>(
        await resolve().orderDispatchEarnings.dispatchEarnings.list({
          page: input?.page,
          pageSize: input?.pageSize,
        }),
      );
      return { items: page.items, pageInfo: page.pageInfo };
    },
    earningSummary: async () =>
      unwrapSdkworkOrderResource<DispatchEarningSummary>(
        await resolve().orderDispatchEarnings.dispatchEarnings.summary.retrieve(),
      ),
  };
}
