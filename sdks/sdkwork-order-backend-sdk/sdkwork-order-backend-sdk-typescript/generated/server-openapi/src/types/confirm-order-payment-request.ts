export interface ConfirmOrderPaymentRequest {
  requestNo: string;
  /** Required when the order has multiple payment attempts; selection remains scoped to the authenticated tenant, organization, owner and order. */
  paymentAttemptId?: string;
}
