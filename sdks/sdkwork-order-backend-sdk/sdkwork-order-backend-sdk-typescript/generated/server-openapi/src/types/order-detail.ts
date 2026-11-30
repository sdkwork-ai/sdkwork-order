import type { OrderItem } from './order-item';

export interface OrderDetail {
  orderId: string;
  orderSn: string;
  status: string;
  statusName: string;
  subject: string;
  totalAmount: string;
  /** ISO-4217 currency code for all order amounts, which are integer minor units. */
  currencyCode: string;
  paidAmount?: string;
  discountAmount?: string;
  quantity: string;
  createdAt: string;
  payTime?: string;
  expireTime?: string;
  paymentMethod?: string;
  /** Partner bound to the order's customer at creation time. */
  partnerId?: string;
  /** Partner display name snapshot at order creation. */
  partnerName?: string;
  /** Partner level number snapshot at order creation. */
  partnerLevelNo?: string;
  /** Partner status snapshot at order creation. */
  partnerStatus?: string;
  /** Commerce scene the order was placed in. */
  scene: 'web' | 'h5' | 'app' | 'mini_program' | 'cashier' | 'membership' | 'recharge' | 'platform' | 'default';
  /** Canonical operator/attribution tags. Empty when untagged. */
  tags: string[];
  /** Operator note recorded beside the classification. */
  remark?: string;
  items: OrderItem[];
  /** Order-side refund settlement state. reconciliation_required means the provider refund succeeded but order entitlement reversal or settlement is unavailable; it is not a successful order refund. */
  refundStatus?: 'refunding' | 'refunded' | 'refund_failed' | 'reconciliation_required';
  outTradeNo?: string;
  transactionId?: string;
}
