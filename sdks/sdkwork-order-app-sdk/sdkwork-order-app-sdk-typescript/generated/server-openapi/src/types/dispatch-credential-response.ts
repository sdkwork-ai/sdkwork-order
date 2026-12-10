import type { DispatchCredential } from './dispatch-credential';

export interface DispatchCredentialResponse {
  code: 0;
  data: unknown & { item: DispatchCredential; };
  /** Server-owned request correlation id. */
  traceId: string;
}
