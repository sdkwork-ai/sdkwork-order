import type { SdkworkAppClient } from "@sdkwork/order-app-sdk";
import { microToDecimalString } from "@sdkwork/utils";
import { formatMoney } from "@sdkwork/utils/money";
import {
  createOrderAppTransportClient,
  type BootstrapSdkworkOrderAppServiceInput,
} from "./transport.ts";
import { createSdkworkIdempotencyParams } from "./idempotency.ts";
/**
 * Format a Token Bank micro-point integer as a points decimal string for
 * display. Points are carried as micro-units (1 point = 1e6 micro) through the
 * account ledger and recharge granting; any value surfaced to the UI must be
 * divided by 1e6 so fractional points (up to 6 places) render exactly. This
 * delegates to the shared `@sdkwork/utils` implementation so the order surface
 * and the Cloud Router console/admin surfaces render the identical value.
 */
export function sdkworkTokenBankPointsMicroToDecimal(value: number): string {
  return microToDecimalString(BigInt(Math.round(value)));
}

/**
 * String-preserving variant for int64 wire values: Token Bank micro-point
 * amounts are serialized as decimal strings and may exceed 2^53, so parse the
 * digits with `BigInt` instead of routing them through `Number`.
 */
export function sdkworkTokenBankPointsMicroStringToDecimal(value: string | number): string {
  const raw = typeof value === "number" ? Math.round(value).toString() : value.trim();
  if (!/^\d+$/u.test(raw)) {
    return "0";
  }
  return microToDecimalString(BigInt(raw));
}


type PublicSdkPort<T> = {
  readonly [TKey in keyof T]: T[TKey] extends (...args: infer TArgs) => infer TResult
    ? (...args: TArgs) => TResult
    : T[TKey] extends object
      ? PublicSdkPort<T[TKey]>
      : T[TKey];
};

export type SdkworkOrderOrdersService = PublicSdkPort<SdkworkAppClient["orders"]>;
export type SdkworkOrderCheckoutService = PublicSdkPort<SdkworkAppClient["checkout"]>;
export type SdkworkOrderRechargesService = PublicSdkPort<SdkworkAppClient["recharges"]>;
export type SdkworkOrderMembershipsService = PublicSdkPort<SdkworkAppClient["memberships"]>;
export type SdkworkOrderWithdrawalsService = PublicSdkPort<SdkworkAppClient["withdrawals"]>;
export type SdkworkOrderShipmentsService = PublicSdkPort<SdkworkAppClient["shipments"]>;
export type SdkworkOrderDispatchTasksService = PublicSdkPort<SdkworkAppClient["orderDispatchTasks"]>;
export type SdkworkOrderDispatchHallService = PublicSdkPort<SdkworkAppClient["orderDispatchHall"]>;
export type SdkworkOrderDispatchWorkersService = PublicSdkPort<SdkworkAppClient["orderDispatchWorkers"]>;
export type SdkworkOrderDispatchEarningsService = PublicSdkPort<SdkworkAppClient["orderDispatchEarnings"]>;

export type SdkworkOrderAppService = {
  checkout: SdkworkOrderCheckoutService;
  memberships: SdkworkOrderMembershipsService;
  orders: SdkworkOrderOrdersService;
  orderDispatchEarnings: SdkworkOrderDispatchEarningsService;
  orderDispatchHall: SdkworkOrderDispatchHallService;
  orderDispatchTasks: SdkworkOrderDispatchTasksService;
  orderDispatchWorkers: SdkworkOrderDispatchWorkersService;
  recharges: SdkworkOrderRechargesService;
  shipments: SdkworkOrderShipmentsService;
  withdrawals: SdkworkOrderWithdrawalsService;
};

export interface SdkworkPhysicalPurchaseItem {
  quantity: number;
  skuId: string;
}

export interface SdkworkPhysicalShippingAddress {
  city: string;
  countryCode: string;
  detailAddress: string;
  district?: string;
  postalCode?: string;
  province: string;
  receiverName: string;
  receiverPhone: string;
}

export interface SdkworkPhysicalCheckoutInput {
  /** Stable within one checkout attempt so retried sessions dedupe. */
  idempotencyKey?: string;
  currencyCode?: string;
  items: SdkworkPhysicalPurchaseItem[];
  shippingAddress: SdkworkPhysicalShippingAddress;
}

export interface SdkworkPhysicalCheckout {
  checkoutSessionId: string;
  currencyCode: string;
  discountAmount: string;
  originalAmount: string;
  payableAmount: string;
  quoteId: string;
  status: string;
}

export interface SdkworkPhysicalOrder {
  orderId: string;
  orderNo: string;
  orderSn: string;
  status: string;
  totalAmount: string;
}

export interface SdkworkPhysicalPurchaseService {
  placeOrder(checkoutSessionId: string, idempotencyKey?: string): Promise<SdkworkPhysicalOrder>;
  prepareCheckout(input: SdkworkPhysicalCheckoutInput): Promise<SdkworkPhysicalCheckout>;
}

export interface CreateSdkworkPhysicalPurchaseServiceOptions {
  appService?: SdkworkOrderAppService;
}

/**
 * Membership lifecycle actions accepted by
 * `POST /app/v3/api/memberships/orders`.
 *
 * `add_seats` (席位扩容) grows the buyer organization's existing active team
 * subscription by `quantity` seats. It never extends the subscription period:
 * `renew` remains the period-extension action.
 */
export type SdkworkMembershipCheckoutAction =
  | "purchase"
  | "renew"
  | "upgrade"
  | "recharge"
  | "add_seats";

/** Checkout actions priced from a catalog package, which must name one. */
export type SdkworkMembershipCatalogCheckoutAction = Exclude<
  SdkworkMembershipCheckoutAction,
  "recharge"
>;

export interface SdkworkMembershipCheckoutBaseInput {
  /** Stable within one purchase attempt so retried orders dedupe. */
  idempotencyKey?: string;
  paymentMethod?: string;
  paymentProduct?: "alipay_native" | "mobile_cashier_h5" | "wechat_native";
  /**
   * Seat quantity for organization (team) packages; 1 for personal packages.
   *
   * `action = "add_seats"` sends the number of seats to ADD, never the new
   * total.
   */
  quantity?: number;
  /** 订阅期额度充值数量（仅 action=recharge）。 */
  grantQuantity?: number;
  /** 订阅期额度充值金额（仅 action=recharge，货币金额字符串）。 */
  amountCny?: string;
}

/**
 * Checkout input for `POST /app/v3/api/memberships/orders`.
 *
 * Mirrors the membership `SdkworkMembershipCheckoutPort` contract: `packageId`
 * is required for every catalog action and optional only for `recharge`, which
 * is priced from `grantQuantity` + `amountCny`. The order service sends the
 * synthetic recharge package id when a recharge omits one.
 */
export type SdkworkMembershipCheckoutInput =
  | (SdkworkMembershipCheckoutBaseInput & {
      action: SdkworkMembershipCatalogCheckoutAction;
      packageId: number;
    })
  | (SdkworkMembershipCheckoutBaseInput & {
      action: "recharge";
      packageId?: number;
    });

export interface SdkworkMembershipCheckoutPayment {
  action?: SdkworkMembershipCheckoutAction;
  amountCny: number | null;
  cashierUrl?: string;
  durationDays: number | null;
  expiresAt?: string;
  orderId?: string;
  packageId: number | null;
  packageName?: string;
  qrCode?: string;
  reused?: boolean;
  status: "completed" | "failed" | "pending";
  targetLevelName?: string;
}

export interface SdkworkMembershipCheckoutService {
  createCheckout(input: SdkworkMembershipCheckoutInput): Promise<SdkworkMembershipCheckoutPayment>;
  getCheckoutStatus(orderId: string): Promise<SdkworkMembershipCheckoutPayment>;
}

export interface CreateSdkworkMembershipCheckoutServiceOptions {
  appService?: SdkworkOrderAppService;
}

export interface SdkworkPointsRechargePackage {
  id: string;
  /**
   * Package price in **major** currency units (for example `50` for `¥50.00`),
   * because `GET /app/v3/api/recharges/packages` serializes the stored minor
   * units through the major-amount formatter. Render it with `formatMoney`;
   * `formatMoneyMinorUnits` would divide by 100 a second time and turn a
   * `¥50.00` package into `¥0.50`.
   */
  priceAmount: number;
  currencyCode: string;
  bonusPoints: number;
  grantAmount: number;
  /**
   * Credited points in micro-points (1 point = 1e6), matching the Token Bank
   * balance scale; convert for display instead of showing the raw value.
   */
  points: number;
}

export interface SdkworkPointsRechargePayment {
  amountCny: number | null;
  cashierUrl?: string;
  expiresAt?: string;
  orderId?: string;
  orderNo?: string;
  points: number;
  qrCode?: string;
  status: "completed" | "failed" | "pending";
}

export interface SdkworkPointsRechargeOrderInput {
  /** Package to buy. Omit it to buy a custom `amount` instead. */
  packageId?: number | string;
  /**
   * Custom top-up amount in **major** currency units (for example `"88.50"`),
   * used when no package is selected. The server owns the resulting grant.
   */
  amount?: string | number;
  /**
   * Stable within one purchase attempt so retried submissions dedupe
   * server-side instead of placing twin recharge orders.
   */
  idempotencyKey?: string;
  paymentMethod?: string;
  paymentProduct?: "alipay_native" | "mobile_cashier_h5" | "wechat_native";
  source?: string;
}

/** Smallest custom top-up the recharge surfaces offer, in major units. */
export const SDKWORK_POINTS_RECHARGE_MIN_AMOUNT = 1;

/**
 * Largest custom top-up, in major units. Mirrors the app API's
 * `MAX_RECHARGE_CENTS` cap (1,000,000 minor units) so a client-side rejection
 * never hides a server rule the gateway would enforce anyway.
 */
export const SDKWORK_POINTS_RECHARGE_MAX_AMOUNT = 10_000;

/** Exchange-rule facts the recharge surfaces price a custom top-up with. */
export interface SdkworkPointsRechargeSettings {
  /** Currency the exchange rule is quoted in (for example `CNY`). */
  baseCurrencyCode: string;
  /** Compute points credited per one major unit of `baseCurrencyCode`. */
  basePointsPerCny: number;
  /** Multipliers from each currency into the base currency. */
  currencyToCnyRates: Record<string, string>;
}

export interface SdkworkPointsRechargeService {
  listPackages(): Promise<SdkworkPointsRechargePackage[]>;
  createOrder(input: SdkworkPointsRechargeOrderInput): Promise<SdkworkPointsRechargePayment>;
  getOrderStatus(orderId: string): Promise<SdkworkPointsRechargePayment>;
  /**
   * Read the points-per-currency-unit rule, or null when the gateway omits it.
   * Optional so a host-injected service built before the custom-amount flow
   * still satisfies the contract; the custom preview then stays blank while the
   * server keeps pricing the order.
   */
  readSettings?(): Promise<SdkworkPointsRechargeSettings | null>;
}

export interface CreateSdkworkPointsRechargeServiceOptions {
  appService?: SdkworkOrderAppService;
}

export interface SdkworkCouponTokenBankRedemptionResult {
  benefitKind: "token_bank_credit";
  /**
   * Credited Compute Credits in **whole points** for display. The order API
   * carries the account ledger's minor unit (integer micro-points, 1 point =
   * 1e6); the service converts it exactly once here so every client renders a
   * 110-point coupon as `110`, never `0.00011` or `110000000`.
   */
  grantAmount: number;
  orderId: string;
  orderNo?: string;
  replayed: boolean;
  status: "completed" | "pending";
  targetAsset: "token_bank";
}

export interface SdkworkCouponPointsRedemptionResult {
  benefitKind: "points_credit";
  grantPoints: number;
  orderId: string;
  orderNo?: string;
  replayed: boolean;
  status: "completed" | "pending";
}

export interface SdkworkCouponCashRedemptionResult {
  benefitKind: "cash_credit";
  /** Cash amount in the currency's minor unit (for example 1250 = 12.50). */
  grantAmount: number;
  /** ISO currency of the cash wallet that was credited (from the coupon rule). */
  currencyCode: string;
  orderId: string;
  orderNo?: string;
  replayed: boolean;
  status: "completed" | "pending";
}

export type SdkworkCouponSubscriptionPeriod = "day" | "week" | "month" | "year";

export interface SdkworkCouponSubscriptionRedemptionResult {
  benefitKind: "subscription";
  dailyQuota: number;
  durationDays: number;
  expiresAt: string;
  orderId: string;
  orderNo?: string;
  packageId: string;
  period: SdkworkCouponSubscriptionPeriod;
  productId: string;
  replayed: boolean;
  skuId: string;
  startsAt: string;
  status: "completed" | "pending";
  subscriptionId: string;
  totalQuota: number;
}

export type SdkworkCouponRedemptionResult =
  | SdkworkCouponTokenBankRedemptionResult
  | SdkworkCouponPointsRedemptionResult
  | SdkworkCouponCashRedemptionResult
  | SdkworkCouponSubscriptionRedemptionResult;

export type SdkworkCouponRechargeResult = SdkworkCouponRedemptionResult;

export interface SdkworkCouponRedemptionService {
  redeem(
    code: string,
    idempotencyKey?: string,
    cityCode?: string,
  ): Promise<SdkworkCouponRedemptionResult>;
}

export type SdkworkCouponRechargeService = SdkworkCouponRedemptionService;

export interface CreateSdkworkCouponRechargeServiceOptions {
  appService?: SdkworkOrderAppService;
}

export type SdkworkOrderAppServiceProvider = () => SdkworkOrderAppService;

let sdkworkOrderAppServiceProvider: SdkworkOrderAppServiceProvider | null = null;

export interface SdkworkOrderSessionTokens {
  accessToken?: string;
  authToken?: string;
  refreshToken?: string;
}

export type SdkworkOrderSessionTokenProvider = () => SdkworkOrderSessionTokens;

let sdkworkOrderSessionTokenProvider: SdkworkOrderSessionTokenProvider = () => ({});

export interface CreateSdkworkOrderAppServiceInput {
  appClient: PublicSdkPort<SdkworkAppClient>;
}

export interface SdkworkOrderResponseEnvelope<T> {
  code?: number | string;
  data?: T;
  message?: string;
  msg?: string;
}

export type SdkworkMediaKind =
  | "archive"
  | "audio"
  | "document"
  | "image"
  | "model"
  | "other"
  | "video";

export type SdkworkMediaSource =
  | "data_url"
  | "external_url"
  | "generated"
  | "object_storage"
  | "provider_asset";

export interface SdkworkMediaResource {
  kind: SdkworkMediaKind;
  publicUrl?: string;
  source: SdkworkMediaSource;
  url?: string;
  [key: string]: unknown;
}

export function configureSdkworkOrderAppServiceProvider(provider: SdkworkOrderAppServiceProvider | null): void {
  sdkworkOrderAppServiceProvider = provider;
}

export function configureSdkworkOrderSessionTokenProvider(provider: SdkworkOrderSessionTokenProvider | null): void {
  sdkworkOrderSessionTokenProvider = provider ?? (() => ({}));
}

export function getSdkworkOrderService(): SdkworkOrderAppService {
  if (!sdkworkOrderAppServiceProvider) {
    throw new Error(
      "SDKWork order service provider is not configured. Call configureSdkworkOrderAppServiceProvider() from order PC bootstrap.",
    );
  }
  return sdkworkOrderAppServiceProvider();
}

export interface SdkworkOrderDiscountInput {
  orderId: string;
  userCouponId: string;
  idempotencyKey?: string;
}

export interface SdkworkOrderDiscountResult {
  orderId: string;
  /** Integer minor units, matching the order amount breakdown. */
  originalAmount: string;
  discountAmount: string;
  payableAmount: string;
  currencyCode: string;
}

/**
 * Applies a promotion-owned discount to a payable order through the order API.
 * The promotion service validates the coupon and reserves budget; the order
 * service reprices the amount breakdown, and reverses the reservation if the
 * repricing fails.
 */
export async function applySdkworkOrderDiscount(
  input: SdkworkOrderDiscountInput,
): Promise<SdkworkOrderDiscountResult> {
  const orderId = input.orderId.trim();
  const userCouponId = input.userCouponId.trim();
  if (!orderId || !userCouponId) {
    throw new Error("Order id and user coupon id are required.");
  }
  requireSdkworkOrderSession();
  const response = await getSdkworkOrderService().orders.discount.create(
    orderId,
    { userCouponId },
    createSdkworkIdempotencyParams(input.idempotencyKey),
  );
  const item = unwrapSdkworkOrderResource<Record<string, unknown>>(
    response,
    "Unable to apply the order discount.",
  );
  return {
    orderId: requiredOrderDiscountText(item["orderId"], "orderId"),
    originalAmount: requiredOrderDiscountText(item["originalAmount"], "originalAmount"),
    discountAmount: requiredOrderDiscountText(item["discountAmount"], "discountAmount"),
    payableAmount: requiredOrderDiscountText(item["payableAmount"], "payableAmount"),
    currencyCode: requiredOrderDiscountText(item["currencyCode"], "currencyCode"),
  };
}

function requiredOrderDiscountText(value: unknown, field: string): string {
  const text = typeof value === "string" ? value.trim() : "";
  if (!text) {
    throw new Error(`Order discount response is missing ${field}.`);
  }
  return text;
}

export function getSdkworkOrderSessionTokens(): SdkworkOrderSessionTokens {
  const tokens = sdkworkOrderSessionTokenProvider();
  return {
    accessToken: normalizeSessionToken(tokens.accessToken),
    authToken: normalizeSessionToken(tokens.authToken),
    refreshToken: normalizeSessionToken(tokens.refreshToken),
  };
}

export function hasSdkworkOrderSession(): boolean {
  const tokens = getSdkworkOrderSessionTokens();
  return Boolean(normalizeSessionToken(tokens.authToken) || normalizeSessionToken(tokens.accessToken));
}

export function requireSdkworkOrderSession(message = "Authentication required"): void {
  if (!hasSdkworkOrderSession()) {
    throw new Error(message);
  }
}

export function createSdkworkOrderAppService(input: CreateSdkworkOrderAppServiceInput): SdkworkOrderAppService {
  return {
    checkout: input.appClient.checkout,
    memberships: input.appClient.memberships,
    orders: input.appClient.orders,
    orderDispatchEarnings: input.appClient.orderDispatchEarnings,
    orderDispatchHall: input.appClient.orderDispatchHall,
    orderDispatchTasks: input.appClient.orderDispatchTasks,
    orderDispatchWorkers: input.appClient.orderDispatchWorkers,
    recharges: input.appClient.recharges,
    shipments: input.appClient.shipments,
    withdrawals: input.appClient.withdrawals,
  };
}

export function createSdkworkPhysicalPurchaseService(
  options: CreateSdkworkPhysicalPurchaseServiceOptions = {},
): SdkworkPhysicalPurchaseService {
  const resolveAppService = () => options.appService ?? getSdkworkOrderService();

  return {
    async prepareCheckout(input) {
      requireSdkworkOrderSession();
      const items = input.items.map((item) => ({
        quantity: normalizePhysicalQuantity(item.quantity),
        skuId: requirePhysicalText("SKU", item.skuId),
      }));
      if (items.length === 0) {
        throw new Error("At least one physical SKU is required.");
      }
      if (new Set(items.map((item) => item.skuId)).size !== items.length) {
        throw new Error("Duplicate physical SKU lines are not allowed.");
      }
      const shippingAddress = normalizePhysicalShippingAddress(input.shippingAddress);
      const session = await resolveAppService().checkout.sessions.create(
        {
          currencyCode: (input.currencyCode ?? "CNY").trim().toUpperCase(),
          items: items.map((item) => ({
            quantity: String(item.quantity),
            skuId: item.skuId,
          })),
          shippingAddress,
        },
        createSdkworkIdempotencyParams(input.idempotencyKey),
      );
      const checkoutSessionId = requirePhysicalText(
        "checkout session id",
        session.checkoutSessionId,
      );
      const quote = await resolveAppService().checkout.sessions.quotes.create(
        checkoutSessionId,
        createSdkworkIdempotencyParams(
          input.idempotencyKey ? input.idempotencyKey + ':quote' : undefined,
        ),
      );
      return {
        checkoutSessionId,
        currencyCode: quote.currencyCode,
        discountAmount: quote.discountAmount,
        originalAmount: quote.originalAmount,
        payableAmount: quote.payableAmount,
        quoteId: quote.quoteId,
        status: session.status,
      };
    },

    async placeOrder(checkoutSessionId, idempotencyKey) {
      requireSdkworkOrderSession();
      const normalizedSessionId = requirePhysicalText(
        "checkout session id",
        checkoutSessionId,
      );
      return resolveAppService().checkout.sessions.orders.create(
        normalizedSessionId,
        createSdkworkIdempotencyParams(
          idempotencyKey ? idempotencyKey + ':place' : undefined,
        ),
      );
    },
  };
}

export type CreateSdkworkCouponRedemptionServiceOptions = CreateSdkworkCouponRechargeServiceOptions;

/**
 * Which account asset a recharge service sells.
 *
 * `points_recharge` credits the membership-points asset; `token_bank_recharge`
 * credits Token Bank compute credits. They are different accounts, different
 * ledger business types, and must never be swapped
 * (`sdkwork-order/specs/ACCOUNT_VALUE_ORDER_SPEC.md` §2.1).
 */
interface SdkworkRechargeAssetVariant {
  subject: "points_recharge" | "token_bank_recharge";
  targetAsset: "points" | "token_bank";
  defaultSource: string;
  failure: string;
}

const POINTS_RECHARGE_VARIANT: SdkworkRechargeAssetVariant = {
  failure: "points recharge",
  subject: "points_recharge",
  targetAsset: "points",
  defaultSource: "membership-token-plan",
};

const TOKEN_BANK_RECHARGE_VARIANT: SdkworkRechargeAssetVariant = {
  failure: "Token Bank recharge",
  subject: "token_bank_recharge",
  targetAsset: "token_bank",
  defaultSource: "token-bank-recharge",
};

function createSdkworkRechargeService(
  options: CreateSdkworkPointsRechargeServiceOptions,
  variant: SdkworkRechargeAssetVariant,
): SdkworkPointsRechargeService {
  const resolveAppService = () => options.appService ?? getSdkworkOrderService();
  const inFlightOrders = new Map<string, Promise<SdkworkPointsRechargePayment>>();
  const retryIdempotencyKeys = new Map<string, string>();
  let retryKeySessionScope = "";

  async function listPackages(): Promise<SdkworkPointsRechargePackage[]> {
    const response = await resolveAppService().recharges.packages.list({ page: 1, pageSize: 200 });
    const page = unwrapSdkworkOrderListPage<unknown>(response, "Unable to load recharge packages.");
    return page.items.map(normalizePointsRechargePackage).filter((item): item is SdkworkPointsRechargePackage => item !== null);
  }

  return {
    listPackages,

    async createOrder(input) {
      const packageId = String(input.packageId ?? "").trim();
      const paymentProduct = input.paymentProduct ?? "mobile_cashier_h5";
      const paymentMethod = input.paymentMethod
        ?? (paymentProduct === "alipay_native" ? "alipay" : "wechat_pay");
      const source = input.source ?? variant.defaultSource;
      const customAmount = packageId ? undefined : normalizeCustomRechargeAmount(input.amount);
      const explicitIdempotencyKey = input.idempotencyKey?.trim() || undefined;
      const sessionTokens = getSdkworkOrderSessionTokens();
      const sessionScope = `${sessionTokens.accessToken ?? ""}\u0000${sessionTokens.authToken ?? ""}`;
      if (retryKeySessionScope !== sessionScope) {
        retryIdempotencyKeys.clear();
        retryKeySessionScope = sessionScope;
      }
      const intentScope = [
        variant.subject,
        packageId ? `package:${packageId}` : `amount:${customAmount}`,
        paymentMethod,
        paymentProduct,
        source,
      ].join("\u0000");
      const singleFlightKey = `${sessionScope}\u0000${explicitIdempotencyKey ?? ""}\u0000${intentScope}`;
      const existing = inFlightOrders.get(singleFlightKey);
      if (existing) {
        return existing;
      }
      const retryKeyScope = `${sessionScope}\u0000${intentScope}`;
      let idempotencyKey = explicitIdempotencyKey;
      if (!idempotencyKey) {
        idempotencyKey = retryIdempotencyKeys.get(retryKeyScope);
        if (!idempotencyKey) {
          idempotencyKey = createSdkworkIdempotencyParams().idempotencyKey;
          retryIdempotencyKeys.set(retryKeyScope, idempotencyKey);
        }
      }
      const params = createSdkworkIdempotencyParams(idempotencyKey);
      const order = (async (): Promise<SdkworkPointsRechargePayment> => {
        if (customAmount !== undefined) {
          // No package: buy a custom amount. The server prices it from the
          // currency exchange rule, so the client only validates the shape.
          const response = await resolveAppService().recharges.orders.create({
            amount: customAmount,
            currencyCode: "CNY",
            paymentMethod,
            paymentProduct,
            source,
            subject: variant.subject,
            targetAsset: variant.targetAsset,
          }, params);
          const payment = normalizePointsRechargePayment(
            unwrapSdkworkOrderResource<unknown>(response, `Unable to create ${variant.failure} order.`),
          );
          if (!explicitIdempotencyKey) {
            retryIdempotencyKeys.delete(retryKeyScope);
          }
          return payment;
        }

        const packages = await listPackages();
        const selectedPackage = packages.find((item) => item.id === packageId);
        if (!selectedPackage) {
          throw new Error("The selected recharge package is unavailable.");
        }

        const body = {
          amount: selectedPackage.priceAmount,
          currencyCode: selectedPackage.currencyCode,
          packageId: selectedPackage.id,
          paymentMethod,
          paymentProduct,
          source,
          subject: variant.subject,
          targetAsset: variant.targetAsset,
        };
        const response = await resolveAppService().recharges.orders.create(body, params);
        const payment = normalizePointsRechargePayment(
          unwrapSdkworkOrderResource<unknown>(response, `Unable to create ${variant.failure} order.`),
        );
        if (!explicitIdempotencyKey) {
          retryIdempotencyKeys.delete(retryKeyScope);
        }
        return payment;
      })();
      inFlightOrders.set(singleFlightKey, order);
      void order.then(
        () => inFlightOrders.delete(singleFlightKey),
        () => inFlightOrders.delete(singleFlightKey),
      );
      return order;
    },

    async readSettings() {
      const response = await resolveAppService().recharges.settings.retrieve();
      const record = unwrapSdkworkOrderResource<Record<string, unknown>>(
        response,
        "Unable to load recharge settings.",
      );
      const basePointsPerCny = toNullableSdkworkOrderNumber(
        record.basePointsPerCny ?? record.base_points_per_cny,
      );
      if (basePointsPerCny === null || basePointsPerCny <= 0) return null;
      const rates: Record<string, string> = {};
      const rawRates = record.currencyToCnyRates ?? record.currency_to_cny_rates;
      if (rawRates && typeof rawRates === "object") {
        for (const [code, value] of Object.entries(rawRates as Record<string, unknown>)) {
          rates[code] = String(value);
        }
      }
      return {
        baseCurrencyCode: toSdkworkOrderOptionalString(
          record.baseCurrencyCode ?? record.base_currency_code,
        ) ?? "CNY",
        basePointsPerCny,
        currencyToCnyRates: rates,
      };
    },

    async getOrderStatus(orderId) {
      const normalizedOrderId = orderId.trim();
      if (!normalizedOrderId) {
        throw new Error("A recharge order id is required.");
      }
      const response = await resolveAppService().recharges.orders.retrieve(normalizedOrderId);
      return normalizePointsRechargePayment(
        unwrapSdkworkOrderResource<unknown>(response, `Unable to retrieve ${variant.failure} order.`),
      );
    },
  };
}

/**
 * Membership-points recharge service (`points_recharge` → `points` asset).
 * Used by the console wallet's membership-points top-up.
 */
export function createSdkworkPointsRechargeService(
  options: CreateSdkworkPointsRechargeServiceOptions = {},
): SdkworkPointsRechargeService {
  return createSdkworkRechargeService(options, POINTS_RECHARGE_VARIANT);
}

/**
 * Token Bank recharge service (`token_bank_recharge` → `token_bank` asset).
 *
 * Use this for compute-credit purchases. It never sends `grantAmount`: the
 * server prices the grant from the exchange rule/packages and ignores client
 * grants (`sdkwork-order/specs/ACCOUNT_VALUE_ORDER_SPEC.md` D7).
 */
export function createSdkworkTokenBankRechargeService(
  options: CreateSdkworkPointsRechargeServiceOptions = {},
): SdkworkPointsRechargeService {
  return createSdkworkRechargeService(options, TOKEN_BANK_RECHARGE_VARIANT);
}

export function createSdkworkCouponRechargeService(
  options: CreateSdkworkCouponRechargeServiceOptions = {},
): SdkworkCouponRechargeService {
  const resolveAppService = () => options.appService ?? getSdkworkOrderService();

  return {
    async redeem(code, idempotencyKey, cityCode) {
      requireSdkworkOrderSession();
      const couponCode = code.trim();
      if (!couponCode) {
        throw new Error("A coupon code is required.");
      }
      const params = createSdkworkIdempotencyParams(idempotencyKey);
      const normalizedCityCode = cityCode?.trim();
      const response = await resolveAppService().orders.couponRedemptions.create(
        normalizedCityCode ? { couponCode, cityCode: normalizedCityCode } : { couponCode },
        params,
      );
      return normalizeCouponRechargeResult(
        unwrapSdkworkOrderResource<unknown>(response, "Unable to redeem this coupon."),
      );
    },
  };
}

/**
 * Synthetic package id the order service assigns to subscription-quota recharge
 * orders. Recharge is priced from its grant quantity and amount, so the catalog
 * is never consulted, but the wire contract still requires a package id.
 */
const MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_ID = "membership-quota-recharge";
const MAX_MEMBERSHIP_CHECKOUT_QUANTITY = 10_000;

function normalizeMembershipCheckoutPackageId(value: number | undefined): string {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value <= 0) {
    throw new Error("A valid membership package is required.");
  }
  return String(value);
}

export function createSdkworkMembershipCheckoutService(
  options: CreateSdkworkMembershipCheckoutServiceOptions = {},
): SdkworkMembershipCheckoutService {
  const resolveAppService = () => options.appService ?? getSdkworkOrderService();
  const inFlightCheckouts = new Map<string, Promise<SdkworkMembershipCheckoutPayment>>();
  // A sequential retry after a lost/failed response must reuse the generated
  // Idempotency-Key so the backend can replay the original purchase intent.
  // Once a response is received, the key is retired: a later purchase (for
  // example after the previous order expired) is a new logical attempt.
  const retryIdempotencyKeys = new Map<string, string>();
  let retryKeySessionScope = "";

  return {
    createCheckout(input) {
      requireSdkworkOrderSession();
      const isRecharge = input.action === "recharge";
      // 订阅期额度充值：数量与金额必填，不依赖目录套餐
      if (isRecharge) {
        const grantQuantity = input.grantQuantity ?? 0;
        const amount = input.amountCny?.trim() ?? "";
        if (
          !Number.isSafeInteger(grantQuantity)
          || grantQuantity <= 0
          || !/^\d+(\.\d{1,2})?$/u.test(amount)
          || Number(amount) <= 0
        ) {
          throw new Error("Membership quota recharge requires a positive grantQuantity and amount.");
        }
        if (input.quantity !== undefined) {
          throw new Error("Seat quantity is not valid for membership quota recharge.");
        }
      }
      // Recharge is priced from grantQuantity + amountCny, so a caller may omit
      // `packageId`; the wire contract still carries the synthetic id the server
      // assigns to quota recharge orders.
      const packageId = input.action === "recharge"
        ? (input.packageId === undefined
          ? MEMBERSHIP_QUOTA_RECHARGE_PACKAGE_ID
          : normalizeMembershipCheckoutPackageId(input.packageId))
        : normalizeMembershipCheckoutPackageId(input.packageId);

      const paymentProduct = input.paymentProduct ?? "mobile_cashier_h5";
      const paymentMethod = normalizeMembershipPaymentMethod(input.paymentMethod, paymentProduct);
      // Seat quantity for organization (team) packages is validated here so an
      // invalid value never degrades into the backend's default of one seat.
      // It is folded into the single-flight key so two different seat counts
      // never share one in-flight checkout promise.
      const requestedQuantity = input.quantity;
      const quantity = requestedQuantity === undefined
        ? undefined
        : (() => {
          if (
            !Number.isSafeInteger(requestedQuantity)
            || requestedQuantity < 1
            || requestedQuantity > MAX_MEMBERSHIP_CHECKOUT_QUANTITY
          ) {
            throw new Error(
              `Membership seat quantity must be an integer between 1 and ${MAX_MEMBERSHIP_CHECKOUT_QUANTITY}.`,
            );
          }
          return String(requestedQuantity);
        })();
      const explicitIdempotencyKey = input.idempotencyKey?.trim() || undefined;
      // A single-flight promise belongs to one signed-in session and one
      // explicit purchase attempt. Sharing it across users or across distinct
      // caller keys could hand one buyer another buyer's order.
      const sessionTokens = getSdkworkOrderSessionTokens();
      const sessionScope = `${sessionTokens.accessToken ?? ""}\u0000${sessionTokens.authToken ?? ""}`;
      const intentScope = [
        input.action,
        packageId,
        paymentMethod,
        paymentProduct,
        quantity ?? "",
        input.grantQuantity ?? "",
        input.amountCny ?? "",
      ].join("\u0000");
      if (retryKeySessionScope !== sessionScope) {
        retryIdempotencyKeys.clear();
        retryKeySessionScope = sessionScope;
      }
      const retryKeyScope = `${sessionScope}\u0000${intentScope}`;
      const singleFlightKey = `${sessionScope}\u0000${explicitIdempotencyKey ?? ""}\u0000${intentScope}`;
      const existing = inFlightCheckouts.get(singleFlightKey);
      if (existing) {
        return existing;
      }
      let idempotencyKey = explicitIdempotencyKey;
      if (!idempotencyKey) {
        idempotencyKey = retryIdempotencyKeys.get(retryKeyScope);
        if (!idempotencyKey) {
          idempotencyKey = createSdkworkIdempotencyParams().idempotencyKey;
          retryIdempotencyKeys.set(retryKeyScope, idempotencyKey);
        }
      }
      const body = {
        action: input.action,
        packageId,
        paymentMethod,
        paymentProduct,
        // Seat quantity applies to purchase/renew/upgrade/add_seats only;
        // recharge rejects it.
        ...(quantity !== undefined && !isRecharge ? { quantity } : {}),
        ...(isRecharge
          ? { grantQuantity: String(input.grantQuantity), amount: input.amountCny?.trim() }
          : {}),
      };
      const checkout = (async () => {
        const params = createSdkworkIdempotencyParams(idempotencyKey);
        const response = await resolveAppService().memberships.orders.create(body, params);
        return normalizeMembershipCheckoutPayment(
          unwrapSdkworkOrderResource<unknown>(response, "Unable to create membership order."),
          input.packageId,
          paymentProduct,
        );
      })();
      inFlightCheckouts.set(singleFlightKey, checkout);
      void checkout.then(
        () => {
          inFlightCheckouts.delete(singleFlightKey);
          if (!explicitIdempotencyKey) {
            retryIdempotencyKeys.delete(retryKeyScope);
          }
        },
        () => inFlightCheckouts.delete(singleFlightKey),
      );
      return checkout;
    },

    async getCheckoutStatus(orderId) {
      requireSdkworkOrderSession();
      const normalizedOrderId = orderId.trim();
      if (!normalizedOrderId) {
        throw new Error("A membership order id is required.");
      }
      const response = await resolveAppService().orders.paymentSuccess.retrieve(normalizedOrderId);
      const record = unwrapSdkworkOrderResource<Record<string, unknown>>(
        response,
        "Unable to retrieve membership order status.",
      );
      return {
        amountCny: null,
        durationDays: null,
        orderId: normalizedOrderId,
        packageId: null,
        status: record?.paid === true ? "completed" : normalizePointsRechargeStatus(record?.status),
      };
    },
  };
}

export function unwrapSdkworkOrderResource<T>(
  value: unknown,
  fallbackMessage = "Request failed.",
): T {
  const data = unwrapSdkworkOrderResponse<{ item?: T } | T>(value, fallbackMessage);
  if (data && typeof data === "object" && "item" in (data as Record<string, unknown>)) {
    return (data as { item?: T }).item as T;
  }
  return data as T;
}

export interface SdkworkOffsetPageInfo {
  hasMore?: boolean;
  mode?: string;
  page?: number;
  pageSize?: number;
  totalItems?: number;
  totalPages?: number;
}

export interface SdkworkOffsetListPage<T> {
  items: T[];
  pageInfo?: SdkworkOffsetPageInfo;
}

export function unwrapSdkworkOrderPage<T>(
  value: unknown,
  fallbackMessage = "Request failed.",
): T[] {
  return unwrapSdkworkOrderListPage<T>(value, fallbackMessage).items;
}

export function unwrapSdkworkOrderListPage<T>(
  value: unknown,
  fallbackMessage = "Request failed.",
): SdkworkOffsetListPage<T> {
  const data = unwrapSdkworkOrderResponse<SdkworkOffsetListPage<T> | T[]>(value, fallbackMessage);
  if (Array.isArray(data)) {
    return { items: data };
  }
  return {
    items: Array.isArray(data?.items) ? data.items : [],
    pageInfo: data?.pageInfo,
  };
}

export function resolveSdkworkOffsetPagination(
  pageInfo: SdkworkOffsetPageInfo | null | undefined,
  fallbackPage: number,
  fallbackPageSize: number,
): {
  hasMore: boolean;
  page: number;
  pageSize: number;
  total: number;
  totalPages: number;
} {
  const pageSize = toSdkworkOrderNumber(pageInfo?.pageSize, fallbackPageSize) || fallbackPageSize;
  const page = toSdkworkOrderNumber(pageInfo?.page, fallbackPage) || fallbackPage;
  const total = toSdkworkOrderNumber(pageInfo?.totalItems);
  const totalPages = pageInfo?.totalPages === undefined
    ? (pageSize > 0 ? Math.ceil(total / pageSize) : 0)
    : toSdkworkOrderNumber(pageInfo?.totalPages);
  return {
    page,
    pageSize,
    total,
    hasMore: Boolean(pageInfo?.hasMore ?? page * pageSize < total),
    totalPages,
  };
}

/** Maps UI kebab-case order status filters to API snake_case wire values. */
export function toApiOrderStatusWire(status: string): string {
  const normalized = status.trim();
  if (!normalized || normalized === "all") {
    return normalized;
  }
  return normalized.replace(/-/g, "_").toLowerCase();
}

export function unwrapSdkworkOrderResponse<T>(value: unknown, fallbackMessage = "Request failed."): T {
  if (!value || typeof value !== "object") {
    return value as T;
  }
  if (!("data" in value) && !("code" in value)) {
    return value as T;
  }
  const envelope = value as SdkworkOrderResponseEnvelope<T>;
  if (!isSuccessCode(envelope.code)) {
    throw new Error(String(envelope.message || envelope.msg || fallbackMessage).trim());
  }
  return (envelope.data ?? null) as T;
}

export function toSdkworkOrderOptionalString(value: unknown): string | undefined {
  const normalized = typeof value === "string" ? value.trim() : String(value ?? "").trim();
  return normalized || undefined;
}

export function toNullableSdkworkOrderNumber(value: unknown): number | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    return value;
  }
  if (typeof value === "string" && value.trim()) {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

export function toSdkworkOrderNumber(value: unknown, fallback = 0): number {
  return toNullableSdkworkOrderNumber(value) ?? fallback;
}

export function formatSdkworkOrderCurrencyCny(value: number | null | undefined, language = "en-US"): string {
  return formatMoney(value, { currency: "CNY", locale: language, mode: "symbol" }) ?? "--";
}

export function readSdkworkMediaResource(value: unknown): SdkworkMediaResource | undefined {
  if (!value || typeof value !== "object") {
    return undefined;
  }
  const record = value as Record<string, unknown>;
  const kind = typeof record.kind === "string" ? record.kind : undefined;
  const source = typeof record.source === "string" ? record.source : undefined;
  if (!kind || !source) {
    return undefined;
  }
  return { ...record, kind, source } as SdkworkMediaResource;
}

/**
 * Validate and normalize a custom top-up amount.
 *
 * The app API prices a package-less recharge from its currency exchange rule,
 * so the client only enforces the amount's shape and the advertised bounds.
 * @param value - caller-supplied major-unit amount.
 * @returns the amount as a two-decimal major-unit string.
 */
function normalizeCustomRechargeAmount(value: string | number | undefined): string {
  if (value === undefined || (typeof value === "string" && value.trim() === "")) {
    throw new Error("A recharge package or amount is required.");
  }
  const raw = typeof value === "number" ? value.toString() : value.trim();
  if (!/^\d+(\.\d{1,2})?$/.test(raw)) {
    throw new Error("A recharge amount must be a positive number with at most two decimals.");
  }
  const amount = Number(raw);
  if (amount < SDKWORK_POINTS_RECHARGE_MIN_AMOUNT || amount > SDKWORK_POINTS_RECHARGE_MAX_AMOUNT) {
    throw new Error(
      `A recharge amount must be between ${SDKWORK_POINTS_RECHARGE_MIN_AMOUNT.toFixed(2)} and ${SDKWORK_POINTS_RECHARGE_MAX_AMOUNT.toFixed(2)}.`,
    );
  }
  return amount.toFixed(2);
}

function normalizePointsRechargePackage(value: unknown): SdkworkPointsRechargePackage | null {
  if (!value || typeof value !== "object") {
    return null;
  }
  const record = value as Record<string, unknown>;
  const id = toSdkworkOrderOptionalString(record.id ?? record.packageId);
  if (!id) {
    return null;
  }
  const grantAmount = toSdkworkOrderNumber(record.grantAmount);
  const points = grantAmount > 0
    ? grantAmount
    : toSdkworkOrderNumber(record.points ?? record.bonusPoints);
  return {
    id,
    priceAmount: toSdkworkOrderNumber(record.priceAmount ?? record.price),
    currencyCode: toSdkworkOrderOptionalString(record.currencyCode) ?? "CNY",
    bonusPoints: toSdkworkOrderNumber(record.bonusPoints),
    grantAmount,
    points,
  };
}

function normalizePointsRechargePayment(value: unknown): SdkworkPointsRechargePayment {
  const record = value && typeof value === "object" ? value as Record<string, unknown> : {};
  const status = normalizePointsRechargeStatus(
    record.status ?? record.rechargeStatus ?? record.paymentStatus ?? record.orderStatus,
  );
  const cashierUrl = toSdkworkOrderOptionalString(record.cashierUrl);
  const paymentProduct = toSdkworkOrderOptionalString(record.paymentProduct);
  const providerQrCode = toSdkworkOrderOptionalString(
    record.qrCode ?? record.qrCodePayload ?? record.providerQrCode,
  );
  // Account-value Token Bank orders serialize the real credited micro-credits in
  // `grantAmount` and also emit `points: 0` (that legacy field only carries a
  // value for the membership-points asset). Prefer a positive grant amount so a
  // Token Bank purchase is never reported as zero credits.
  const grantAmount = toSdkworkOrderNumber(record.grantAmount);
  const points = grantAmount > 0
    ? grantAmount
    : toSdkworkOrderNumber(record.points ?? record.bonusPoints);
  return {
    amountCny: toNullableSdkworkOrderNumber(record.amountCny ?? record.amount),
    cashierUrl,
    expiresAt: toSdkworkOrderOptionalString(record.expiresAt),
    orderId: toSdkworkOrderOptionalString(record.orderId ?? record.id),
    orderNo: toSdkworkOrderOptionalString(record.orderNo ?? record.outTradeNo),
    points,
    qrCode: paymentProduct === "mobile_cashier_h5" ? cashierUrl : providerQrCode ?? cashierUrl,
    status,
  };
}

export const createSdkworkCouponRedemptionService = createSdkworkCouponRechargeService;

function normalizeCouponRechargeResult(value: unknown): SdkworkCouponRedemptionResult {
  const record = value && typeof value === "object" ? value as Record<string, unknown> : {};
  const orderId = toSdkworkOrderOptionalString(record.orderId ?? record.id);
  if (!orderId) {
    throw new Error("Coupon redemption did not return an order id.");
  }
  const status = normalizePointsRechargeStatus(
    record.status ?? record.fulfillmentStatus ?? record.orderStatus,
  );
  const common = {
    orderId,
    orderNo: toSdkworkOrderOptionalString(record.orderNo ?? record.outTradeNo),
    replayed: record.replayed === true,
    status: status === "completed" ? "completed" as const : "pending" as const,
  };
  const benefit = record.benefit && typeof record.benefit === "object"
    ? record.benefit as Record<string, unknown>
    : {};
  if (benefit.kind === "token_bank_credit") {
    const grantMicroPoints = String(benefit.grantAmount ?? "");
    if (!/^\d+$/u.test(grantMicroPoints) || grantMicroPoints === "0") {
      throw new Error("Coupon redemption did not return a Token Bank grant.");
    }
    return {
      ...common,
      benefitKind: "token_bank_credit",
      grantAmount: Number(sdkworkTokenBankPointsMicroStringToDecimal(grantMicroPoints)),
      targetAsset: "token_bank",
    };
  }
  if (benefit.kind === "points_credit") {
    const grantPoints = toSdkworkOrderNumber(benefit.grantPoints);
    if (grantPoints <= 0) {
      throw new Error("Coupon redemption did not return a points grant.");
    }
    return {
      ...common,
      benefitKind: "points_credit",
      grantPoints,
    };
  }
  if (benefit.kind === "cash_credit") {
    const grantAmount = toSdkworkOrderNumber(benefit.grantAmount);
    if (grantAmount <= 0) {
      throw new Error("Coupon redemption did not return a cash grant.");
    }
    return {
      ...common,
      benefitKind: "cash_credit",
      grantAmount,
      currencyCode: toSdkworkOrderOptionalString(benefit.currencyCode)?.toUpperCase() ?? "CNY",
    };
  }
  if (benefit.kind === "subscription") {
    const productId = toSdkworkOrderOptionalString(benefit.productId);
    const skuId = toSdkworkOrderOptionalString(benefit.skuId);
    const packageId = toSdkworkOrderOptionalString(benefit.packageId);
    const subscriptionId = toSdkworkOrderOptionalString(benefit.subscriptionId);
    const startsAt = toSdkworkOrderOptionalString(benefit.startsAt);
    const expiresAt = toSdkworkOrderOptionalString(benefit.expiresAt);
    const period = toSdkworkOrderOptionalString(benefit.period) as SdkworkCouponSubscriptionPeriod | undefined;
    const durationDays = toSdkworkOrderNumber(benefit.durationDays);
    const dailyQuota = toSdkworkOrderNumber(benefit.dailyQuota);
    const totalQuota = toSdkworkOrderNumber(benefit.totalQuota);
    if (!productId || !skuId || !packageId || !subscriptionId || !startsAt || !expiresAt
      || !period || !["day", "week", "month", "year"].includes(period)
      || durationDays <= 0 || dailyQuota <= 0 || totalQuota < dailyQuota) {
      throw new Error("Coupon redemption returned an invalid subscription benefit.");
    }
    return {
      ...common,
      benefitKind: "subscription",
      dailyQuota,
      durationDays,
      expiresAt,
      packageId,
      period,
      productId,
      skuId,
      startsAt,
      subscriptionId,
      totalQuota,
    };
  }
  throw new Error("Coupon redemption returned an unsupported benefit.");
}

function normalizeMembershipCheckoutPayment(
  value: unknown,
  fallbackPackageId: number | undefined,
  paymentProduct: SdkworkMembershipCheckoutInput["paymentProduct"],
): SdkworkMembershipCheckoutPayment {
  const record = value && typeof value === "object" ? value as Record<string, unknown> : {};
  const paymentParams = record.paymentParams && typeof record.paymentParams === "object"
    ? record.paymentParams as Record<string, unknown>
    : {};
  const cashierUrl = toSdkworkOrderOptionalString(record.cashierUrl ?? paymentParams.cashierUrl);
  const providerQrCode = toSdkworkOrderOptionalString(
    paymentParams.qrCodeUrl
      ?? paymentParams.qrCode
      ?? paymentParams.qrCodePayload
      ?? paymentParams.codeUrl
      ?? record.qrCode
      ?? record.qrCodePayload
      ?? record.codeUrl,
  );
  return {
    action: toSdkworkOrderOptionalString(record.action) as SdkworkMembershipCheckoutAction | undefined,
    amountCny: toNullableSdkworkOrderNumber(record.amountCny ?? record.amount),
    cashierUrl,
    durationDays: toNullableSdkworkOrderNumber(record.durationDays),
    expiresAt: toSdkworkOrderOptionalString(record.expiresAt),
    orderId: toSdkworkOrderOptionalString(record.orderId ?? record.id),
    packageId: toNullableSdkworkOrderNumber(record.packageId) ?? fallbackPackageId ?? null,
    packageName: toSdkworkOrderOptionalString(record.packageName),
    qrCode: paymentProduct === "mobile_cashier_h5" ? cashierUrl : providerQrCode ?? cashierUrl,
    reused: record.reused === true,
    status: normalizePointsRechargeStatus(record.status ?? record.paymentStatus ?? record.orderStatus),
    targetLevelName: toSdkworkOrderOptionalString(record.targetLevelName ?? record.targetPlanName),
  };
}

function normalizeMembershipPaymentMethod(
  value: string | undefined,
  paymentProduct: NonNullable<SdkworkMembershipCheckoutInput["paymentProduct"]>,
): string {
  const normalized = value?.trim().toLowerCase().replace(/-/gu, "_");
  if (normalized) {
    return normalized === "wechat" ? "wechat_pay" : normalized;
  }
  return paymentProduct === "alipay_native" ? "alipay" : "wechat_pay";
}

function normalizePhysicalQuantity(value: number): number {
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new Error("Physical SKU quantity must be a positive integer.");
  }
  return value;
}

function normalizePhysicalShippingAddress(
  address: SdkworkPhysicalShippingAddress,
): SdkworkPhysicalShippingAddress {
  return {
    city: requirePhysicalText("shipping city", address.city),
    countryCode: requirePhysicalText("shipping country code", address.countryCode).toUpperCase(),
    detailAddress: requirePhysicalText("shipping detail address", address.detailAddress),
    district: toSdkworkOrderOptionalString(address.district),
    postalCode: toSdkworkOrderOptionalString(address.postalCode),
    province: requirePhysicalText("shipping province", address.province),
    receiverName: requirePhysicalText("shipping receiver name", address.receiverName),
    receiverPhone: requirePhysicalText("shipping receiver phone", address.receiverPhone),
  };
}

function requirePhysicalText(field: string, value: string): string {
  const normalized = value.trim();
  if (!normalized) {
    throw new Error(`A valid ${field} is required.`);
  }
  return normalized;
}

function normalizePointsRechargeStatus(value: unknown): SdkworkPointsRechargePayment["status"] {
  const status = String(value ?? "").trim().toLowerCase();
  if (["completed", "complete", "paid", "success", "succeeded", "fulfilled"].includes(status)) {
    return "completed";
  }
  if (["failed", "cancelled", "canceled", "closed", "expired", "rejected"].includes(status)) {
    return "failed";
  }
  return "pending";
}

function normalizeSessionToken(value: unknown): string | undefined {
  const normalized = typeof value === "string" ? value.trim() : "";
  return normalized || undefined;
}

function isSuccessCode(code: number | string | undefined): boolean {
  if (code === undefined || code === null || code === "") {
    return true;
  }
  if (typeof code === "number") {
    return code === 0;
  }
  return String(code).trim() === "0";
}

export function bootstrapSdkworkOrderAppService(
  input: BootstrapSdkworkOrderAppServiceInput,
): SdkworkOrderAppService {
  const transport = createOrderAppTransportClient(input);
  const service = createSdkworkOrderAppService({
    appClient: transport,
  });
  configureSdkworkOrderAppServiceProvider(() => service);
  configureSdkworkOrderSessionTokenProvider(() => {
    if (input.tokenManager) {
      return input.tokenManager.getTokens();
    }
    return {
      accessToken: input.accessToken,
      authToken: input.authToken,
    };
  });
  return service;
}

export {
  createOrderAppTransportClient,
  resolveOrderAppApiOrigin,
  type BootstrapSdkworkOrderAppServiceInput,
} from "./transport.ts";

export {
  bootstrapSdkworkOrderBackendSdk,
  createOrderBackendTransportClient,
  getSdkworkOrderBackendSdkClient,
  resetSdkworkOrderBackendSdkClient,
  resolveOrderBackendApiOrigin,
  type BootstrapSdkworkOrderBackendSdkInput,
} from "./backend-transport.ts";

export {
  createSdkworkIdempotencyParams,
  type SdkworkIdempotencyParams,
} from "./idempotency.ts";

export {
  COUPON_BENEFIT_DELIVERY_FAILED_I18N_KEY,
  SDKWORK_COUPON_REDEMPTION_ERROR_CODES,
  classifyCouponRedemptionFailure,
  type CouponRedemptionFailure,
  type CouponRedemptionFailureKind,
  type SdkworkCouponRedemptionErrorCode,
} from "./coupon-redemption-failure.ts";

export {
  countSdkworkOrderActiveFacets,
  isSdkworkOrderScene,
  normalizeSdkworkOrderScene,
  normalizeSdkworkOrderTag,
  normalizeSdkworkOrderTags,
  SDKWORK_ORDER_SCENES,
  SDKWORK_ORDER_TAG_FILTER_MAX_COUNT,
  SDKWORK_ORDER_TAG_MAX_COUNT,
  SDKWORK_ORDER_TAG_MAX_LENGTH,
  toSdkworkOrderFacetParams,
  type SdkworkOrderListFacets,
  type SdkworkOrderScene,
  type SdkworkOrderTagMatchMode,
} from "./order-facets.ts";
