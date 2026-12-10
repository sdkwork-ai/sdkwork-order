import type { DispatchTask } from './dispatch-task';

export interface BackendDispatchTaskResponse {
  code: 0;
  data: unknown & { item: DispatchTask; };
  /** Server-owned request correlation id. */
  traceId: string;
}
