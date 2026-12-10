import type { DispatchWorker } from './dispatch-worker';

export interface DispatchWorkerResponse {
  code: 0;
  data: unknown & { item: DispatchWorker; };
  /** Server-owned request correlation id. */
  traceId: string;
}
