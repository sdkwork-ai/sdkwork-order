import { describe, expect, it, vi } from "vitest";
import {
  createSdkworkPointsRechargeService,
  createSdkworkTokenBankRechargeService,
  createSdkworkCouponRechargeService,
  configureSdkworkOrderSessionTokenProvider,
  SDKWORK_POINTS_RECHARGE_MAX_AMOUNT,
  SDKWORK_POINTS_RECHARGE_MIN_AMOUNT,
  type SdkworkOrderAppService,
} from "../src/index.ts";

function createAppService(overrides: {
  packages?: unknown;
  create?: unknown;
  retrieve?: unknown;
  settings?: unknown;
} = {}): { appService: SdkworkOrderAppService; create: ReturnType<typeof vi.fn> } {
  const create = vi.fn().mockResolvedValue(overrides.create ?? {
    item: {
      amount: "90",
      cashierUrl: "http://127.0.0.1:3901/cashier/recharge-order-900",
      expiresAt: "2026-07-27T04:30:00Z",
      orderId: "order-900",
      paymentProduct: "mobile_cashier_h5",
      points: 900,
      qrCodePayload: "weixin://pay/order-900",
      status: "pending",
    },
  });
  return {
    appService: {
      checkout: {} as SdkworkOrderAppService["checkout"],
      memberships: {} as SdkworkOrderAppService["memberships"],
      orders: {
        couponRedemptions: { create },
      } as unknown as SdkworkOrderAppService["orders"],
      shipments: {} as SdkworkOrderAppService["shipments"],
      recharges: {
        plans: { list: vi.fn() },
        packages: {
          list: vi.fn().mockResolvedValue(overrides.packages ?? {
            items: [
              { id: "recharge-500", priceAmount: "50", currencyCode: "CNY", points: 500 },
              { id: "recharge-900", priceAmount: "90", currencyCode: "CNY", points: 900 },
            ],
          }),
        },
        orders: {
          create,
          retrieve: vi.fn().mockResolvedValue(overrides.retrieve ?? {
            item: { orderId: "order-1", points: 500, status: "paid" },
          }),
          list: vi.fn(),
          cancel: vi.fn(),
        },
        settings: {
          retrieve: vi.fn().mockResolvedValue(overrides.settings ?? {
            item: {
              baseCurrencyCode: "CNY",
              basePointsPerCny: "10",
              currencyToCnyRates: { CNY: "1", USD: "7" },
            },
          }),
        },
      },
      withdrawals: {} as SdkworkOrderAppService["withdrawals"],
      orderDispatchEarnings: {} as SdkworkOrderAppService["orderDispatchEarnings"],
      orderDispatchHall: {} as SdkworkOrderAppService["orderDispatchHall"],
      orderDispatchTasks: {} as SdkworkOrderAppService["orderDispatchTasks"],
      orderDispatchWorkers: {} as SdkworkOrderAppService["orderDispatchWorkers"],
    },
    create,
  };
}

describe("createSdkworkTokenBankRechargeService", () => {
  it("books a package purchase against the Token Bank asset", async () => {
    const { appService, create } = createAppService();
    const service = createSdkworkTokenBankRechargeService({ appService });

    await service.createOrder({ packageId: "recharge-900" });

    expect(create).toHaveBeenCalledWith(
      expect.objectContaining({
        packageId: "recharge-900",
        source: "token-bank-recharge",
        subject: "token_bank_recharge",
        targetAsset: "token_bank",
      }),
      expect.objectContaining({
        idempotencyKey: expect.any(String),
      }),
    );
    // The server prices the grant; the client must never send one.
    expect(create.mock.calls[0][0]).not.toHaveProperty("grantAmount");
  });

  it("books a custom top-up against the Token Bank asset without a client grant", async () => {
    const { appService, create } = createAppService();
    const service = createSdkworkTokenBankRechargeService({ appService });

    await service.createOrder({ amount: "88.5" });

    expect(create).toHaveBeenCalledWith(
      expect.objectContaining({
        subject: "token_bank_recharge",
        targetAsset: "token_bank",
      }),
      expect.any(Object),
    );
    expect(create.mock.calls[0][0]).not.toHaveProperty("grantAmount");
    expect(create.mock.calls[0][0]).not.toHaveProperty("packageId");
  });

  it("reads the Token Bank credited amount from grantAmount when the legacy points field is zero", async () => {
    const { appService } = createAppService({
      create: {
        item: {
          amount: "90",
          cashierUrl: "http://127.0.0.1:3901/cashier/recharge-order-900",
          grantAmount: "125000000",
          orderId: "order-token-bank-900",
          points: 0,
          status: "pending",
          targetAsset: "token_bank",
        },
      },
    });
    const service = createSdkworkTokenBankRechargeService({ appService });

    await expect(service.createOrder({ packageId: "recharge-900" })).resolves.toMatchObject({
      orderId: "order-token-bank-900",
      points: 125_000_000,
      status: "pending",
    });
  });

  it("keeps package grant amounts in micro-credits and bonus points in whole Compute Credits", async () => {
    const { appService } = createAppService({
      packages: {
        items: [
          {
            id: "recharge-900",
            priceAmount: "90",
            currencyCode: "CNY",
            bonusPoints: 20,
            grantAmount: "125000000",
            points: 0,
          },
        ],
      },
    });
    const service = createSdkworkTokenBankRechargeService({ appService });

    await expect(service.listPackages()).resolves.toEqual([
      expect.objectContaining({
        bonusPoints: 20,
        grantAmount: 125_000_000,
        points: 125_000_000,
      }),
    ]);
  });

  it("reuses the generated idempotency key after a lost response and retires it after success", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "token-bank-session" }));
    const { appService, create } = createAppService();
    create
      .mockRejectedValueOnce(new Error("network response was lost"))
      .mockResolvedValue({
        item: {
          amount: "90",
          cashierUrl: "http://127.0.0.1:3901/cashier/recharge-order-900",
          orderId: "order-900",
          points: 900,
          status: "pending",
        },
      });
    const service = createSdkworkTokenBankRechargeService({ appService });
    const input = { packageId: "recharge-900" } as const;

    await expect(service.createOrder(input)).rejects.toThrow("network response was lost");
    await expect(service.createOrder(input)).resolves.toMatchObject({
      orderId: "order-900",
      status: "pending",
    });
    await expect(service.createOrder(input)).resolves.toMatchObject({
      orderId: "order-900",
      status: "pending",
    });

    const keys = create.mock.calls.map((call) => call[1]?.idempotencyKey);
    expect(keys[0]).toBe(keys[1]);
    expect(keys[2]).not.toBe(keys[1]);
    configureSdkworkOrderSessionTokenProvider(null);
  });

  it("coalesces concurrent identical recharge intents but keeps explicit keys separate", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "token-bank-session" }));
    const pending: Array<(value: unknown) => void> = [];
    const create = vi.fn(
      (_body: unknown, _params?: { idempotencyKey?: string }) =>
        new Promise<unknown>((resolve) => {
          pending.push(resolve);
        }),
    );
    const { appService } = createAppService();
    (appService.recharges.orders as unknown as { create: typeof create }).create = create;
    const service = createSdkworkTokenBankRechargeService({ appService });

    const first = service.createOrder({ packageId: "recharge-900" });
    const duplicate = service.createOrder({ packageId: "recharge-900" });
    const explicitA = service.createOrder({ packageId: "recharge-900", idempotencyKey: "key-a" });
    const explicitA2 = service.createOrder({ packageId: "recharge-900", idempotencyKey: " key-a " });
    const explicitB = service.createOrder({ packageId: "recharge-900", idempotencyKey: "key-b" });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(create).toHaveBeenCalledTimes(3);
    expect(create.mock.calls.map((call) => call[1]?.idempotencyKey)).toEqual([
      expect.any(String),
      "key-a",
      "key-b",
    ]);

    pending.forEach((resolve, index) => resolve({
      item: {
        amount: "90",
        cashierUrl: `https://cashier.test/recharge-${index}`,
        orderId: `order-${index}`,
        points: 900,
        status: "pending",
      },
    }));
    await Promise.all([first, duplicate, explicitA, explicitA2, explicitB]);
    configureSdkworkOrderSessionTokenProvider(null);
  });

  it("keeps createOrder independent of the caller's this binding", async () => {
    const { appService } = createAppService();
    const service = createSdkworkTokenBankRechargeService({ appService });
    const createOrder = service.createOrder;

    await expect(createOrder({ packageId: "recharge-900" })).resolves.toMatchObject({
      orderId: "order-900",
      status: "pending",
    });
  });
});

describe("createSdkworkPointsRechargeService", () => {
  it("resolves the selected package and creates the canonical points recharge order", async () => {
    const { appService, create } = createAppService();
    const service = createSdkworkPointsRechargeService({ appService });

    await expect(service.createOrder({ packageId: "recharge-900" })).resolves.toEqual({
      amountCny: 90,
      cashierUrl: "http://127.0.0.1:3901/cashier/recharge-order-900",
      expiresAt: "2026-07-27T04:30:00Z",
      orderId: "order-900",
      orderNo: undefined,
      points: 900,
      qrCode: "http://127.0.0.1:3901/cashier/recharge-order-900",
      status: "pending",
    });
    expect(create).toHaveBeenCalledWith(
      {
        amount: 90,
        currencyCode: "CNY",
        packageId: "recharge-900",
        paymentMethod: "wechat_pay",
        paymentProduct: "mobile_cashier_h5",
        source: "membership-token-plan",
        subject: "points_recharge",
        targetAsset: "points",
      },
      expect.objectContaining({
        idempotencyKey: expect.any(String),
      }),
    );
  });

  it("rejects an unavailable package before creating an order", async () => {
    const { appService, create } = createAppService();
    const service = createSdkworkPointsRechargeService({ appService });

    await expect(service.createOrder({ packageId: "missing" })).rejects.toThrow(
      "selected recharge package is unavailable",
    );
    expect(create).not.toHaveBeenCalled();
  });

  it("creates a custom-amount order without reading the package catalog", async () => {
    const { appService, create } = createAppService();
    const service = createSdkworkPointsRechargeService({ appService });

    await expect(service.createOrder({ amount: "88.5" })).resolves.toEqual(
      expect.objectContaining({ orderId: "order-900", status: "pending" }),
    );
    expect(appService.recharges.packages.list).not.toHaveBeenCalled();
    expect(create).toHaveBeenCalledWith(
      {
        amount: "88.50",
        currencyCode: "CNY",
        paymentMethod: "wechat_pay",
        paymentProduct: "mobile_cashier_h5",
        source: "membership-token-plan",
        subject: "points_recharge",
        targetAsset: "points",
      },
      expect.objectContaining({ idempotencyKey: expect.any(String) }),
    );
    // A custom top-up must not claim a package the server cannot verify.
    expect(create.mock.calls[0]?.[0]).not.toHaveProperty("packageId");
  });

  it("accepts the advertised custom-amount bounds and rejects everything else", async () => {
    const { appService, create } = createAppService();
    const service = createSdkworkPointsRechargeService({ appService });

    await expect(service.createOrder({ amount: SDKWORK_POINTS_RECHARGE_MIN_AMOUNT })).resolves.toBeDefined();
    await expect(service.createOrder({ amount: SDKWORK_POINTS_RECHARGE_MAX_AMOUNT })).resolves.toBeDefined();
    await expect(service.createOrder({ amount: "0.99" })).rejects.toThrow("between 1.00 and 10000.00");
    await expect(service.createOrder({ amount: "10000.01" })).rejects.toThrow("between 1.00 and 10000.00");
    await expect(service.createOrder({ amount: "12.345" })).rejects.toThrow("at most two decimals");
    await expect(service.createOrder({ amount: "-5" })).rejects.toThrow("at most two decimals");
    await expect(service.createOrder({})).rejects.toThrow("package or amount is required");
    expect(create).toHaveBeenCalledTimes(2);
  });

  it("reads the exchange rule a custom top-up is priced with", async () => {
    const { appService } = createAppService();
    const service = createSdkworkPointsRechargeService({ appService });
    if (service.readSettings === undefined) throw new Error("readSettings is unavailable");

    await expect(service.readSettings()).resolves.toEqual({
      baseCurrencyCode: "CNY",
      basePointsPerCny: 10,
      currencyToCnyRates: { CNY: "1", USD: "7" },
    });
  });

  it("reports no settings when the gateway omits the exchange rule", async () => {
    const { appService } = createAppService({ settings: { item: {} } });
    const service = createSdkworkPointsRechargeService({ appService });
    if (service.readSettings === undefined) throw new Error("readSettings is unavailable");

    await expect(service.readSettings()).resolves.toBeNull();
  });

  it("maps paid checkout status to completed", async () => {
    const { appService } = createAppService();
    const service = createSdkworkPointsRechargeService({ appService });

    await expect(service.getOrderStatus("order-1")).resolves.toEqual(
      expect.objectContaining({ orderId: "order-1", status: "completed" }),
    );
  });
});

describe("createSdkworkCouponRechargeService", () => {
  it("sends only the coupon code to the dedicated redemption API", async () => {
    const { appService, create } = createAppService({
      create: {
        item: {
          benefit: {
            kind: "token_bank_credit",
            targetAsset: "token_bank",
            // The order API reports the Token Bank ledger's minor unit:
            // 110 points travel as 110_000_000 micro-points.
            grantAmount: "110000000",
          },
          orderId: "order-coupon-1",
          orderNo: "CP1001",
          status: "fulfilled",
          targetAsset: "token_bank",
        },
      },
    });
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "session-token" }));
    const service = createSdkworkCouponRechargeService({ appService });

    await expect(service.redeem("  WELCOME  ")).resolves.toEqual({
      benefitKind: "token_bank_credit",
      grantAmount: 110,
      orderId: "order-coupon-1",
      orderNo: "CP1001",
      replayed: false,
      status: "completed",
      targetAsset: "token_bank",
    });
    expect(create).toHaveBeenCalledWith(
      {
        couponCode: "WELCOME",
      },
      expect.objectContaining({
        idempotencyKey: expect.any(String),
      }),
    );
    expect(Object.keys(create.mock.calls[0]?.[0] as object)).toEqual(["couponCode"]);
    configureSdkworkOrderSessionTokenProvider(null);
  });

  it("maps a points credit redemption", async () => {
    const { appService } = createAppService({
      create: {
        item: {
          benefit: {
            kind: "points_credit",
            grantPoints: "1000",
          },
          orderId: "order-coupon-3",
          orderNo: "CP1003",
          status: "fulfilled",
          replayed: false,
        },
      },
    });
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "session-token" }));
    const service = createSdkworkCouponRechargeService({ appService });

    await expect(service.redeem("POINTS-1000")).resolves.toEqual({
      benefitKind: "points_credit",
      grantPoints: 1000,
      orderId: "order-coupon-3",
      orderNo: "CP1003",
      replayed: false,
      status: "completed",
    });
    configureSdkworkOrderSessionTokenProvider(null);
  });

  it("maps a cash credit redemption with its own currency", async () => {
    const { appService } = createAppService({
      create: {
        item: {
          benefit: {
            kind: "cash_credit",
            grantAmount: "10050",
            currencyCode: "USD",
          },
          orderId: "order-coupon-4",
          orderNo: "CP1004",
          status: "fulfilled",
          replayed: true,
        },
      },
    });
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "session-token" }));
    const service = createSdkworkCouponRechargeService({ appService });

    await expect(service.redeem("CASH-100")).resolves.toEqual({
      benefitKind: "cash_credit",
      currencyCode: "USD",
      grantAmount: 10050,
      orderId: "order-coupon-4",
      orderNo: "CP1004",
      replayed: true,
      status: "completed",
    });
    configureSdkworkOrderSessionTokenProvider(null);
  });

  it("maps a quota-limited subscription redemption", async () => {
    const { appService } = createAppService({
      create: {
        item: {
          benefit: {
            kind: "subscription",
            productId: "seed-product-membership",
            skuId: "sku-standard-monthly",
            packageId: "1002",
            period: "month",
            durationDays: "30",
            dailyQuota: "1000",
            totalQuota: "30000",
            subscriptionId: "subscription-coupon-1",
            startsAt: "2026-07-26 00:00:00",
            expiresAt: "2026-08-25 00:00:00",
          },
          orderId: "order-coupon-2",
          orderNo: "CP1002",
          status: "active",
          replayed: false,
        },
      },
    });
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "session-token" }));
    const service = createSdkworkCouponRechargeService({ appService });

    await expect(service.redeem("SUB-MONTH")).resolves.toEqual({
      benefitKind: "subscription",
      dailyQuota: 1000,
      durationDays: 30,
      expiresAt: "2026-08-25 00:00:00",
      orderId: "order-coupon-2",
      orderNo: "CP1002",
      packageId: "1002",
      period: "month",
      productId: "seed-product-membership",
      replayed: false,
      skuId: "sku-standard-monthly",
      startsAt: "2026-07-26 00:00:00",
      status: "pending",
      subscriptionId: "subscription-coupon-1",
      totalQuota: 30000,
    });
    configureSdkworkOrderSessionTokenProvider(null);
  });
});
