import type { DispatchWorker } from './dispatch-worker';
import type { PageInfo } from './page-info';

export interface DispatchWorkerListResponse {
  code: 0;
  data: unknown & { items: DispatchWorker[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
