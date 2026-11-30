export interface AdminCreateRefundRequest {
  /** Refund amount (partial or full). Must equal the captured amount of the original order and must not exceed the remaining refundable amount; it must be positive except for a subscription-target refund of an order that captured no money (coupon-granted subscription), where 0 is the exact captured amount. */
  amount: string;
  /** Currency of the refund amount; defaults to the order currency. */
  currencyCode?: string;
  /** Asset/reversal target of the refund; required because it selects the order's reversal path. token_bank for Token Bank orders, points for points orders, cash for cash orders, subscription for membership or coupon-granted subscription orders (the only target whose refund may be 0 when the order captured no money). */
  targetAsset: 'token_bank' | 'points' | 'cash' | 'subscription';
  reasonCode?: string;
  reasonMessage?: string;
}
