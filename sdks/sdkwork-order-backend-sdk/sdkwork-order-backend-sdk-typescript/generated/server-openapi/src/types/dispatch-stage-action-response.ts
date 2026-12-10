import type { DispatchStage } from './dispatch-stage';

export interface DispatchStageActionResponse {
  code: 0;
  data: unknown & { item: DispatchStage[]; };
  /** Server-owned request correlation id. */
  traceId: string;
}
