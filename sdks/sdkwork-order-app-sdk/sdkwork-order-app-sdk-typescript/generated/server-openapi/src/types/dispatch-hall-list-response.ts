import type { DispatchHallItem } from './dispatch-hall-item';
import type { PageInfo } from './page-info';

export interface DispatchHallListResponse {
  code: 0;
  data: unknown & { items: DispatchHallItem[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
