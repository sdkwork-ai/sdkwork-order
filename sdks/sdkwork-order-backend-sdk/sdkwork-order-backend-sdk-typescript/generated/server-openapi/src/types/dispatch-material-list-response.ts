import type { DispatchMaterial } from './dispatch-material';
import type { PageInfo } from './page-info';

export interface DispatchMaterialListResponse {
  code: 0;
  data: unknown & { items: DispatchMaterial[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
