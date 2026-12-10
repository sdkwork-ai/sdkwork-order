import type { DispatchEvent } from './dispatch-event';
import type { PageInfo } from './page-info';

export interface DispatchEventListResponse {
  code: 0;
  data: unknown & { items: DispatchEvent[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
