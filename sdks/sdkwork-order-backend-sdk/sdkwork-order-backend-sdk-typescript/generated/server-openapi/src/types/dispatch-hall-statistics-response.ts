import type { DispatchHallStatistics } from './dispatch-hall-statistics';

export interface DispatchHallStatisticsResponse {
  code: 0;
  data: unknown & { item: DispatchHallStatistics; };
  /** Server-owned request correlation id. */
  traceId: string;
}
