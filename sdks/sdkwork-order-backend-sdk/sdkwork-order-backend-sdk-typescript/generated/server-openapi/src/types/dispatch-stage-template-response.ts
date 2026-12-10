import type { DispatchStageTemplate } from './dispatch-stage-template';

export interface DispatchStageTemplateResponse {
  code: 0;
  data: unknown & { item: DispatchStageTemplate; };
  /** Server-owned request correlation id. */
  traceId: string;
}
