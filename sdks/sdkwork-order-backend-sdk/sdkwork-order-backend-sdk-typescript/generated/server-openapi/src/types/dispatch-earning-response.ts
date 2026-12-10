import type { DispatchEarning } from './dispatch-earning';

export interface DispatchEarningResponse {
  code: 0;
  data: unknown & { item: DispatchEarning; };
  /** Server-owned request correlation id. */
  traceId: string;
}
