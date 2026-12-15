export interface OrdersDiscountCreateRequest {
  userCouponId: string;
  /** Current city code for city-restricted wallet coupons. */
  cityCode?: string;
}
