import type { DispatchTaskStatistics } from './dispatch-task-statistics';

export interface DispatchTaskStatisticsResponse {
  code: 0;
  data: unknown & { item: DispatchTaskStatistics; };
  /** Server-owned request correlation id. */
  traceId: string;
}
