import type { DispatchPolicy } from './dispatch-policy';
import type { PageInfo } from './page-info';

export interface DispatchPolicyListResponse {
  code: 0;
  data: unknown & { items: DispatchPolicy[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
