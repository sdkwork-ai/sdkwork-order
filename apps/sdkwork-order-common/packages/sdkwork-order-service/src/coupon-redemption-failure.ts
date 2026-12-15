/**
 * Typed classification for `POST /app/v3/api/orders/coupon_redemptions`
 * failures.
 *
 * The server publishes a stable numeric `ProblemDetail.code` from the
 * `611xx` coupon-redemption domain block. Clients MUST branch on that code
 * (and its returned `i18nKey`) rather than on HTTP status alone: a 409 can
 * mean an unknown code, an organization-scope mismatch, a disabled campaign,
 * an already-used coupon, or an idempotency conflict.
 *
 * Older servers only returned `40901` with a human-readable `detail`; the
 * legacy message table below keeps those deployments classifiable while the
 * numeric codes roll out. The legacy `50302` benefit-delivery code is
 * recognized alongside its replacement `61117`.
 */

/** Public coupon-redemption error codes shared with the Rust contract. */
export const SDKWORK_COUPON_REDEMPTION_ERROR_CODES = {
  codeUnavailable: 61101,
  organizationMismatch: 61102,
  notStarted: 61103,
  expired: 61104,
  disabled: 61105,
  issueLimitReached: 61106,
  alreadyRedeemed: 61107,
  alreadyRedeemedBySubject: 61108,
  subjectLimitReached: 61109,
  idempotencyConflict: 61110,
  redemptionInProgress: 61111,
  benefitInvalid: 61112,
  rateLimited: 61113,
  claimedCouponNotRedeemable: 61114,
  claimedCouponExpired: 61115,
  audienceNotEligible: 61116,
  benefitDeliveryFailed: 61117,
  benefitChanged: 61118,
  cityRequired: 61119,
  cityNotEligible: 61120,
} as const;

export type SdkworkCouponRedemptionErrorCode =
  (typeof SDKWORK_COUPON_REDEMPTION_ERROR_CODES)[keyof typeof SDKWORK_COUPON_REDEMPTION_ERROR_CODES];

export type CouponRedemptionFailureKind =
  | "code_unavailable"
  | "organization_mismatch"
  | "not_started"
  | "expired"
  | "disabled"
  | "issue_limit_reached"
  | "already_redeemed"
  | "already_redeemed_by_subject"
  | "per_user_limit_reached"
  | "idempotency_conflict"
  | "redemption_in_progress"
  | "benefit_invalid"
  | "rate_limited"
  | "coupon_not_redeemable"
  | "coupon_expired"
  | "audience_not_eligible"
  | "benefit_delivery_failed"
  | "benefit_changed"
  | "city_required"
  | "city_not_eligible"
  | "request_failed";

export interface CouponRedemptionFailure {
  kind: CouponRedemptionFailureKind;
  retryable: boolean;
  /** Server business code (`ProblemDetail.code`), when one was returned. */
  code?: number | string;
  /** HTTP status, when the failure came from the server. */
  status?: number;
  traceId?: string;
  i18nKey?: string;
  /** Client-safe server explanation, when present. */
  detail?: string;
  title?: string;
}

/** Existing server i18n key retained for the post-consumption retry state. */
export const COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY =
  "orders.coupon_redemptions.benefit_delivery_failed";

interface FailureMeta {
  kind: CouponRedemptionFailureKind;
  retryable: boolean;
}

const CODE_TO_FAILURE: Readonly<Record<number, FailureMeta>> = {
  61101: { kind: "code_unavailable", retryable: false },
  61102: { kind: "organization_mismatch", retryable: false },
  61103: { kind: "not_started", retryable: true },
  61104: { kind: "expired", retryable: false },
  61105: { kind: "disabled", retryable: false },
  61106: { kind: "issue_limit_reached", retryable: false },
  61107: { kind: "already_redeemed", retryable: false },
  61108: { kind: "already_redeemed_by_subject", retryable: false },
  61109: { kind: "per_user_limit_reached", retryable: false },
  61110: { kind: "idempotency_conflict", retryable: false },
  61111: { kind: "redemption_in_progress", retryable: true },
  61112: { kind: "benefit_invalid", retryable: false },
  61113: { kind: "rate_limited", retryable: true },
  61114: { kind: "coupon_not_redeemable", retryable: false },
  61115: { kind: "coupon_expired", retryable: false },
  61116: { kind: "audience_not_eligible", retryable: false },
  61117: { kind: "benefit_delivery_failed", retryable: true },
  61118: { kind: "benefit_changed", retryable: false },
  61119: { kind: "city_required", retryable: true },
  61120: { kind: "city_not_eligible", retryable: false },
};

const LEGACY_MESSAGE_TO_FAILURE: Readonly<Record<string, FailureMeta>> = {
  "promotion code is invalid or unavailable": {
    kind: "code_unavailable",
    retryable: false,
  },
  "promotion code belongs to a different organization": {
    kind: "organization_mismatch",
    retryable: false,
  },
  "promotion code is not active yet": { kind: "not_started", retryable: true },
  "promotion code has expired": { kind: "expired", retryable: false },
  "promotion code is disabled": { kind: "disabled", retryable: false },
  "promotion code has reached its issue limit": {
    kind: "issue_limit_reached",
    retryable: false,
  },
  "promotion code has already been redeemed": {
    kind: "already_redeemed",
    retryable: false,
  },
  "promotion code was already redeemed by this account": {
    kind: "already_redeemed_by_subject",
    retryable: false,
  },
  "promotion code subject receive limit has been reached": {
    kind: "per_user_limit_reached",
    retryable: false,
  },
  "idempotency key was used with a different promotion code redemption request": {
    kind: "idempotency_conflict",
    retryable: false,
  },
  "coupon redemption request was replayed with a different code": {
    kind: "idempotency_conflict",
    retryable: false,
  },
  "idempotency key was replayed with a different coupon code": {
    kind: "idempotency_conflict",
    retryable: false,
  },
  "another promotion code redemption request is in progress for this idempotency key": {
    kind: "redemption_in_progress",
    retryable: true,
  },
  "too many coupon redemption attempts; try again later": {
    kind: "rate_limited",
    retryable: true,
  },
  "claimed user coupon is no longer redeemable": {
    kind: "coupon_not_redeemable",
    retryable: false,
  },
  "claimed user coupon has expired": {
    kind: "coupon_expired",
    retryable: false,
  },
  "promotion coupon audience is not eligible": {
    kind: "audience_not_eligible",
    retryable: false,
  },
  "coupon benefit changed before fulfillment": {
    kind: "benefit_changed",
    retryable: false,
  },
  "coupon benefit changed before asset fulfillment": {
    kind: "benefit_changed",
    retryable: false,
  },
  "coupon order asset snapshot does not match its benefit": {
    kind: "benefit_changed",
    retryable: false,
  },
  "coupon order subscription snapshot has an invalid target": {
    kind: "benefit_changed",
    retryable: false,
  },
  "coupon redemption preview was rejected": {
    kind: "benefit_invalid",
    retryable: false,
  },
  "coupon does not grant a supported asset benefit": {
    kind: "benefit_invalid",
    retryable: false,
  },
  "promotion code requires a cityCode to redeem": {
    kind: "city_required",
    retryable: true,
  },
  "promotion code is not available in this city": {
    kind: "city_not_eligible",
    retryable: false,
  },
};

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return undefined;
  }
  return value as Record<string, unknown>;
}

function asFiniteNumber(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function asNonEmptyString(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value.trim() : undefined;
}

function firstString(...values: unknown[]): string | undefined {
  for (const value of values) {
    const string = asNonEmptyString(value);
    if (string) {
      return string;
    }
  }
  return undefined;
}

function numericCode(code: number | string | undefined): number | undefined {
  if (typeof code === "number") {
    return code;
  }
  if (typeof code === "string" && /^\d{3,6}$/u.test(code)) {
    const parsed = Number(code);
    return Number.isFinite(parsed) ? parsed : undefined;
  }
  return undefined;
}

function readBusinessCode(value: unknown): number | string | undefined {
  if (typeof value === "number" && Number.isFinite(value)) {
    return value;
  }
  if (typeof value === "string" && /^\d{3,6}$/u.test(value)) {
    return value;
  }
  return undefined;
}

/**
 * Classifies a thrown coupon-redemption failure.
 *
 * `50302` and any `503xx` value remain recognized as the legacy
 * post-consumption delivery failure. A plain `409` or `40901` is NOT treated
 * as "already used"; without a known numeric code the server `detail`/legacy
 * message decides the cause.
 */
export function classifyCouponRedemptionFailure(cause: unknown): CouponRedemptionFailure {
  const record = asRecord(cause);
  const problem = asRecord(record?.["problem"]);
  const i18nKey = firstString(problem?.["i18nKey"], record?.["i18nKey"]);
  const code = readBusinessCode(problem?.["code"]) ?? readBusinessCode(record?.["businessCode"]);
  const numeric = numericCode(code);
  const status =
    asFiniteNumber(problem?.["status"]) ??
    asFiniteNumber(record?.["httpStatus"]) ??
    asFiniteNumber(record?.["status"]);
  const traceId = firstString(record?.["traceId"], problem?.["traceId"]);
  const detail = firstString(problem?.["detail"], record?.["detail"], record?.["message"]);
  const title = firstString(problem?.["title"], record?.["title"]);

  const failure = (meta: FailureMeta): CouponRedemptionFailure => {
    const classified: CouponRedemptionFailure = {
      kind: meta.kind,
      retryable: meta.retryable,
    };
    if (code !== undefined) {
      classified.code = code;
    }
    if (status !== undefined) {
      classified.status = status;
    }
    if (traceId) {
      classified.traceId = traceId;
    }
    if (i18nKey) {
      classified.i18nKey = i18nKey;
    }
    if (detail) {
      classified.detail = detail;
    }
    if (title) {
      classified.title = title;
    }
    return classified;
  };

  // The stable server marker always wins for the post-consumption state.
  if (i18nKey === COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY) {
    return failure({ kind: "benefit_delivery_failed", retryable: true });
  }
  if (numeric !== undefined && numeric >= 50300 && numeric <= 50399) {
    return failure({ kind: "benefit_delivery_failed", retryable: true });
  }
  if (numeric !== undefined) {
    const mapped = CODE_TO_FAILURE[numeric];
    if (mapped) {
      return failure(mapped);
    }
  }
  if (detail) {
    const mapped = LEGACY_MESSAGE_TO_FAILURE[detail];
    if (mapped) {
      return failure(mapped);
    }
  }
  if (status === 429) {
    return failure({ kind: "rate_limited", retryable: true });
  }
  // Unknown failures preserve the server explanation and trace id. Only
  // transport timeouts or server-side failures are safe to retry blindly;
  // a 4xx remains actionable without guessing which coupon reason it was.
  const retryable =
    status === undefined || status === 408 || status === 429 || status >= 500;
  return failure({ kind: "request_failed", retryable });
}
