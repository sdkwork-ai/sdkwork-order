/**
 * Coupon-redemption failure classification is shared by every order client.
 * The implementation lives in `@sdkwork/order-service` so H5, PC, and mobile
 * classify the same numeric `611xx` codes and legacy `503xx` compatibility
 * shapes identically.
 */
export {
  COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY,
  SDKWORK_COUPON_REDEMPTION_ERROR_CODES,
  classifyCouponRedemptionFailure,
  type CouponRedemptionFailure,
  type CouponRedemptionFailureKind,
  type SdkworkCouponRedemptionErrorCode,
} from "@sdkwork/order-service";
