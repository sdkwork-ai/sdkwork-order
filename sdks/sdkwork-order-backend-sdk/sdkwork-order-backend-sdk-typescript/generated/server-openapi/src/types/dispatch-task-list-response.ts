import type { DispatchTask } from './dispatch-task';
import type { PageInfo } from './page-info';

export interface DispatchTaskListResponse {
  code: 0;
  data: unknown & { items: DispatchTask[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
