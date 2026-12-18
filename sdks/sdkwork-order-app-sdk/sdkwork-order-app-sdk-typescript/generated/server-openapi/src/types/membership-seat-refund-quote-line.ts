export interface MembershipSeatRefundQuoteLine {
  /** Frozen membership period covered by this paid order line. */
  periodId: string;
  periodKind: 'current' | 'future';
  periodStartsAt: string;
  periodEndsAt: string;
  /** Paid membership order that contributed this captured amount. */
  sourceOrderId: string;
  sourceOrderItemId: string | null;
  sourceAction: 'purchase' | 'renew' | 'add_seats';
  /** Seat denominator for this line: licensed seats before shrink for the current period, or the period's own paid seat basis for a future period. */
  seatsBasis: string;
  /** Actual captured paid amount for this paid order, in minor currency units. */
  paidAmountMinor: string;
  /** Nonfailed prior refunds and allocations counted once for this paid order. */
  priorRefundsMinor: string;
  /** paidAmountMinor minus priorRefundsMinor; never negative. */
  refundableBeforeMinor: string;
  /** Removed seats applied to this line (capped by the line's seat basis). */
  removedSeatsApplied: string;
  /** Start of the coverage window this paid amount bought (period start, or the frozen add_seats quote request time). */
  coverageStartsAt: string;
  coverageEndsAt: string;
  /** Coverage window length in integer microseconds. */
  coverageMicros: string;
  /** Unexpired coverage at the frozen request time in integer microseconds; a full future period equals coverageMicros. */
  remainingMicros: string;
  /** Frozen refund for this line. */
  quotedRefundMinor: string;
  currencyCode: string;
  paymentAttemptId: string;
  paymentMethod: string;
  providerCode: string;
  /** Frozen captured amount of the single succeeded payment attempt for this order. */
  capturedAmountMinor: string;
  capturedCurrencyCode: string;
  policyVersion: string;
}
