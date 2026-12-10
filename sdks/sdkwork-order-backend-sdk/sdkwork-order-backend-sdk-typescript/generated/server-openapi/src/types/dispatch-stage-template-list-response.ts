import type { DispatchStageTemplate } from './dispatch-stage-template';
import type { PageInfo } from './page-info';

export interface DispatchStageTemplateListResponse {
  code: 0;
  data: unknown & { items: DispatchStageTemplate[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
