export interface MembershipSeatShrinkFuturePeriod {
  periodId: string;
  /** Paid source order frozen for the future period. */
  sourceOrderId: string;
  /** Licensed seats after the shrink, confirmed for this future period. */
  targetSeats: string;
}
