import type { MembershipSeatShrinkResult } from './membership-seat-shrink-result';

export interface MembershipSeatShrinkResponse {
  code: 0;
  data: unknown & { item: MembershipSeatShrinkResult; };
  /** Server-owned request correlation id. */
  traceId: string;
}
