import type { DispatchEarning } from './dispatch-earning';
import type { PageInfo } from './page-info';

export interface DispatchEarningListResponse {
  code: 0;
  data: unknown & { items: DispatchEarning[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
