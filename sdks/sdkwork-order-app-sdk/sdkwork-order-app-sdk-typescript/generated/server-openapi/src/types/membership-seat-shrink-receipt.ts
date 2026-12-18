import type { MembershipSeatShrinkFuturePeriod } from './membership-seat-shrink-future-period';

export interface MembershipSeatShrinkReceipt {
  subscriptionId: string;
  /** Licensed seats before the shrink. */
  previousSeats: string;
  /** Allocated active+suspended seats at the shrink. */
  occupiedSeats: string;
  /** Term minimum or occupied seats, whichever is higher. */
  floorSeats: string;
  /** Licensed seats after the shrink. */
  targetSeats: string;
  /** Subscription version after the shrink. */
  version: string;
  acceptedAt: string;
  replayed: boolean;
  noOp: boolean;
  /** Pending membership-owned credit-cap obligation. */
  creditCapPostingId: string | null;
  /** Membership-owned immutable shrink receipt id. */
  shrinkId: string | null;
  /** Order-owned frozen handling reference echoed by membership when future paid periods were handled. */
  handlingRef: string | null;
  /** Every future paid period and target seats confirmed in the same immutable receipt. */
  futurePeriods: MembershipSeatShrinkFuturePeriod[];
}
