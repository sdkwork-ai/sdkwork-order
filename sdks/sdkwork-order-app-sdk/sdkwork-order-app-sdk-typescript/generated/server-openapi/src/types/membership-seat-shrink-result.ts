import type { MembershipSeatRefundQuote } from './membership-seat-refund-quote';
import type { MembershipSeatShrinkReceipt } from './membership-seat-shrink-receipt';

export interface MembershipSeatShrinkResult {
  status: 'no_op' | 'no_refund' | 'refund_obligation_pending' | 'refunded';
  subscriptionId: string;
  /** Licensed seats before shrink. */
  previousSeats: string;
  /** Authoritative occupied seats from the membership receipt. */
  occupiedSeats: string;
  /** Minimum allowed seats from the membership receipt. */
  floorSeats: string;
  /** New licensed seats. */
  targetSeats: string;
  /** Subscription version after the receipt. */
  subscriptionVersionAfter: string;
  /** Membership-owned committed shrink receipt id. */
  membershipShrinkId: string | null;
  membershipReceipt: MembershipSeatShrinkReceipt | null;
  refundQuote: MembershipSeatRefundQuote | null;
  /** Dedicated partial-refund obligation id, separate from a purchase refund request. */
  refundObligationId: string | null;
  /** Aggregate dedicated partial-refund obligation status across all paid order lines: completed when all lines completed, failed when any line failed, submitted when any provider processing, otherwise pending_psp. Completed lines are no-ops on replay; failed lines retry the same refund request identity. */
  refundStatus: string | null;
  replayed: boolean;
  noOp: boolean;
  /** Dedicated obligation ids for every paid order line, in quote line order (line 0 is refundObligationId). */
  refundObligationIds: string[];
}
