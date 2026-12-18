import type { MembershipSeatRefundQuoteLine } from './membership-seat-refund-quote-line';

export interface MembershipSeatRefundQuote {
  currencyCode: string;
  /** Sum of actual captured paid amounts across every paid order line, in minor currency units. */
  paidAmountMinor: string;
  /** Sum of nonfailed prior refunds/allocations across every paid order line. */
  priorRefundsMinor: string;
  /** Sum of each line's paid minus prior refunds; never negative. */
  refundableBeforeMinor: string;
  /** Licensed seats before shrink. */
  previousSeats: string;
  /** Licensed seats after shrink. */
  targetSeats: string;
  /** previousSeats minus targetSeats. */
  removedSeats: string;
  /** Start of the current incomplete paid period. */
  periodStartsAt: string;
  /** End of the current incomplete paid period. */
  periodEndsAt: string;
  /** Current paid period length in integer microseconds. */
  periodMicros: string;
  /** Remaining current period length from frozen requestedAt in integer microseconds. */
  remainingMicros: string;
  policyVersion: string;
  /** Frozen total partial refund, exactly the sum of lines[].quotedRefundMinor. */
  quotedRefundMinor: string;
  /** Every paid order/period allocation behind the aggregate quote; the sum of line refunds equals quotedRefundMinor. */
  lines: MembershipSeatRefundQuoteLine[];
}
