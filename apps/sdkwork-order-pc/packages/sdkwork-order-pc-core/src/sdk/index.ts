export const SDKWORK_ORDER_PC_SDK_PACKAGES = {
  app: "@sdkwork/order-app-sdk",
  backend: "@sdkwork/order-backend-sdk",
} as const;

export type SdkworkOrderPcSdkPackageRole = keyof typeof SDKWORK_ORDER_PC_SDK_PACKAGES;

export {
  createOrderAppSdkClient,
  type DispatchCredential,
  type DispatchCredentialCreateCommand,
  type DispatchEarning,
  type DispatchEarningSummary,
  type DispatchHallItem,
  type DispatchHallStatistics,
  type DispatchMaterial,
  type DispatchMaterialReviewCommand,
  type DispatchOffer,
  type DispatchStage,
  type DispatchStageRejectCommand,
  type DispatchStageSubmitCommand,
  type DispatchTask,
  type DispatchTaskActionCommand,
  type DispatchTaskStatistics,
  type DispatchWorker,
  type DispatchWorkerApplyCommand,
  type DispatchWorkerLocationCommand,
  type DispatchWorkerUpdateCommand,
  type SdkworkOrderAppClient,
  type SdkworkOrderAppSdkConfig,
} from "./order-app-sdk.ts";
export {
  createMembershipAppSdkClient,
  type SdkworkMembershipAppClient,
} from "./membership-app-sdk.ts";
