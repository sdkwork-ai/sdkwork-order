import type { DispatchEarningSummary } from './dispatch-earning-summary';

export interface DispatchEarningSummaryResponse {
  code: 0;
  data: unknown & { item: DispatchEarningSummary; };
  /** Server-owned request correlation id. */
  traceId: string;
}
