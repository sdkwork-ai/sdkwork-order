/**
 * Dispatch service (thin re-export).
 *
 * The implementation lives in `@sdkwork/order-h5-core` (capability packages
 * must not import generated SDK modules directly; SDK wiring belongs in the
 * core public exports). This module keeps the package's public export
 * surface stable for consumers.
 */
export { createDispatchService } from "@sdkwork/order-h5-core/sdk";
export type {
  CreateDispatchServiceOptions,
  DispatchCredential,
  DispatchEarning,
  DispatchEarningSummary,
  DispatchHallInput,
  DispatchHallItem,
  DispatchMaterial,
  DispatchOffer,
  DispatchPageResult,
  DispatchPort,
  DispatchStage,
  DispatchTask,
  DispatchTaskListInput,
  DispatchWorker,
} from "@sdkwork/order-h5-core/sdk";
