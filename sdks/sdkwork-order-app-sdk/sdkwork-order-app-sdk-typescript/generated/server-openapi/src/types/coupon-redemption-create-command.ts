export interface CouponRedemptionCreateCommand {
  couponCode: string;
  /** Current city code supplied by the caller. Required only when the coupon has a city allow-list. */
  cityCode?: string;
}
