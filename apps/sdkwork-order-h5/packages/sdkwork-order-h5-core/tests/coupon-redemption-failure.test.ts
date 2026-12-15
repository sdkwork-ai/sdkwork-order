import { describe, expect, it } from "vitest";

import {
  COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY,
  classifyCouponRedemptionFailure,
} from "../src/sdk/couponRedemptionFailure";

function generatedSdkError(overrides: Record<string, unknown> = {}) {
  return {
    name: "ServiceUnavailableError",
    message: "HTTP 503: Service Unavailable",
    code: "SERVICE_UNAVAILABLE",
    httpStatus: 503,
    traceId: "trace-503",
    problem: {
      status: 503,
      code: 50301,
      traceId: "trace-503",
      i18nKey: COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY,
      detail: "An internal error occurred",
    },
    ...overrides,
  };
}

describe("classifyCouponRedemptionFailure", () => {
  it("classifies the 503 benefit-delivery failure as retryable", () => {
    const failure = classifyCouponRedemptionFailure(generatedSdkError());

    expect(failure.kind).toBe("benefit_delivery_failed");
    expect(failure.retryable).toBe(true);
    expect(failure.traceId).toBe("trace-503");
    expect(failure.code).toBe(50301);
    expect(failure.i18nKey).toBe(COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY);
    expect(failure.status).toBe(503);
  });

  it("classifies the new 61117 benefit-delivery failure as retryable", () => {
    const failure = classifyCouponRedemptionFailure({
      httpStatus: 503,
      problem: {
        status: 503,
        code: 61117,
        traceId: "trace-61117",
        i18nKey: COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY,
      },
    });

    expect(failure.kind).toBe("benefit_delivery_failed");
    expect(failure.retryable).toBe(true);
    expect(failure.code).toBe(61117);
    expect(failure.traceId).toBe("trace-61117");
  });

  it("does not claim a generic 500 fulfillment failure consumed the coupon", () => {
    const failure = classifyCouponRedemptionFailure({
      httpStatus: 500,
      traceId: "trace-legacy",
      problem: { status: 500, code: 50001, traceId: "trace-legacy" },
    });

    expect(failure.kind).toBe("request_failed");
    expect(failure.retryable).toBe(true);
    expect(failure.traceId).toBe("trace-legacy");
  });

  it("keeps a 503 without the coupon marker as an unknown retryable failure", () => {
    const failure = classifyCouponRedemptionFailure({ httpStatus: 503 });
    expect(failure.kind).toBe("request_failed");
    expect(failure.retryable).toBe(true);
  });

  it("does not claim the coupon was consumed for a gateway 5xx", () => {
    const failure = classifyCouponRedemptionFailure({ httpStatus: 504 });

    expect(failure.kind).toBe("request_failed");
    expect(failure.retryable).toBe(true);
  });

  it("classifies the numeric coupon codes without relying on HTTP status", () => {
    const cases = [
      [61101, "code_unavailable"],
      [61102, "organization_mismatch"],
      [61103, "not_started"],
      [61104, "expired"],
      [61105, "disabled"],
      [61106, "issue_limit_reached"],
      [61107, "already_redeemed"],
      [61108, "already_redeemed_by_subject"],
      [61109, "per_user_limit_reached"],
      [61110, "idempotency_conflict"],
      [61111, "redemption_in_progress"],
      [61112, "benefit_invalid"],
      [61113, "rate_limited"],
      [61114, "coupon_not_redeemable"],
      [61115, "coupon_expired"],
      [61116, "audience_not_eligible"],
      [61117, "benefit_delivery_failed"],
      [61118, "benefit_changed"],
      [61119, "city_required"],
      [61120, "city_not_eligible"],
    ] as const;
    for (const [code, kind] of cases) {
      const failure = classifyCouponRedemptionFailure({
        httpStatus: 409,
        problem: { status: 409, code },
      });
      expect(failure.kind).toBe(kind);
      expect(failure.code).toBe(code);
    }
  });

  it("does not classify a plain 409 or 40901 as already used", () => {
    const failure = classifyCouponRedemptionFailure({
      httpStatus: 409,
      problem: { status: 409, code: 40901, detail: "unexpected coupon conflict" },
    });

    expect(failure.kind).toBe("request_failed");
    expect(failure.retryable).toBe(false);
    expect(failure.code).toBe(40901);
  });

  it("recognizes the organization-scope mismatch code and its legacy message", () => {
    const numeric = classifyCouponRedemptionFailure({
      httpStatus: 409,
      problem: { status: 409, code: 61102 },
    });
    expect(numeric.kind).toBe("organization_mismatch");
    expect(numeric.retryable).toBe(false);

    const legacy = classifyCouponRedemptionFailure({
      httpStatus: 409,
      problem: {
        status: 409,
        code: 40901,
        detail: "promotion code belongs to a different organization",
      },
    });
    expect(legacy.kind).toBe("organization_mismatch");
  });

  it("falls back to a retryable request failure without a problem document", () => {
    for (const cause of [new TypeError("Failed to fetch"), { code: "TIMEOUT" }, undefined]) {
      const failure = classifyCouponRedemptionFailure(cause);
      expect(failure.kind).toBe("request_failed");
      expect(failure.retryable).toBe(true);
    }
  });

  it("never mistypes the SDK error-name code as a platform code", () => {
    const failure = classifyCouponRedemptionFailure(
      generatedSdkError({ problem: { status: 503 } }),
    );

    expect(failure.code).toBeUndefined();
  });
});
