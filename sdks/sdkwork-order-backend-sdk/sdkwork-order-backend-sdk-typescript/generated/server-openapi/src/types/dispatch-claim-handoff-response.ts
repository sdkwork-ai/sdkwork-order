import type { DispatchClaimHandoff } from './dispatch-claim-handoff';

export interface DispatchClaimHandoffResponse {
  code: 0;
  data: unknown & { item: DispatchClaimHandoff; };
  /** Server-owned request correlation id. */
  traceId: string;
}
