import type { DispatchStage } from './dispatch-stage';
import type { PageInfo } from './page-info';

export interface DispatchStageListResponse {
  code: 0;
  data: unknown & { items: DispatchStage[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
