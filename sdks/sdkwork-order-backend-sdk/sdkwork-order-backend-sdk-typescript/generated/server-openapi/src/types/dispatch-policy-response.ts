import type { DispatchPolicy } from './dispatch-policy';

export interface DispatchPolicyResponse {
  code: 0;
  data: unknown & { item: DispatchPolicy; };
  /** Server-owned request correlation id. */
  traceId: string;
}
