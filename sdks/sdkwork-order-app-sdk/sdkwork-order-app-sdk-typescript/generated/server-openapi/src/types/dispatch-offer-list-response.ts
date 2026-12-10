import type { DispatchOffer } from './dispatch-offer';
import type { PageInfo } from './page-info';

export interface DispatchOfferListResponse {
  code: 0;
  data: unknown & { items: DispatchOffer[]; pageInfo: PageInfo; };
  /** Server-owned request correlation id. */
  traceId: string;
}
