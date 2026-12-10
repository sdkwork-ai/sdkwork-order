export { createClient as createOrderAppSdkClient } from '@sdkwork/order-app-sdk';
export type {
  SdkworkAppClient as SdkworkOrderAppClient,
  SdkworkAppConfig as SdkworkOrderAppSdkConfig,
} from '@sdkwork/order-app-sdk';
// Dispatch DTO types re-exported for feature packages, which must not
// import the generated SDK module directly (app-composition rule).
export type {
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
} from '@sdkwork/order-app-sdk';
