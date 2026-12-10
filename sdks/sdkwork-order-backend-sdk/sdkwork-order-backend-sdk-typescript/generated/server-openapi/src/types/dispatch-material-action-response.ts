import type { DispatchMaterial } from './dispatch-material';

export interface DispatchMaterialActionResponse {
  code: 0;
  data: unknown & { item: DispatchMaterial[]; };
  /** Server-owned request correlation id. */
  traceId: string;
}
