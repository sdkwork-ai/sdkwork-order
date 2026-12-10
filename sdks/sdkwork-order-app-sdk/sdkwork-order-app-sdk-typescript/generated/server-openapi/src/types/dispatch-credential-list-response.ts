import type { DispatchCredential } from './dispatch-credential';
import type { PageInfo } from './page-info';

export interface DispatchCredentialListResponse {
  code: 0;
  data: unknown & { items: DispatchCredential[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
