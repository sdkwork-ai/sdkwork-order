import { describe, expect, it, vi } from "vitest";

import {
  configureSdkworkOrderSessionTokenProvider,
  createSdkworkMembershipCheckoutService,
  type SdkworkOrderAppService,
} from "../src/index.ts";

function createAppService() {
  const create = vi.fn().mockResolvedValue({
    item: {
      amount: "58",
      cashierUrl: "http://127.0.0.1:3901/cashier/membership-order-58",
      orderId: "membership-order-58",
      packageId: "58",
      paymentParams: { qrCodeUrl: "weixin://pay/membership-order-58" },
      status: "pending",
    },
  });
  const retrieve = vi.fn().mockResolvedValue({ item: { paid: true, status: "paid" } });
  const appService = {
    memberships: { orders: { create } },
    orders: { paymentSuccess: { retrieve } },
    recharges: {},
  } as unknown as SdkworkOrderAppService;
  return { appService, create, retrieve };
}

describe("createSdkworkMembershipCheckoutService", () => {
  it("defaults to the provider-independent H5 cashier", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, create } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    await expect(service.createCheckout({
      action: "purchase",
      packageId: 58,
    })).resolves.toMatchObject({
      amountCny: 58,
      orderId: "membership-order-58",
      packageId: 58,
      qrCode: "http://127.0.0.1:3901/cashier/membership-order-58",
      status: "pending",
    });
    expect(create).toHaveBeenCalledWith(
      {
        action: "purchase",
        packageId: "58",
        paymentMethod: "wechat_pay",
        paymentProduct: "mobile_cashier_h5",
      },
      expect.objectContaining({
        idempotencyKey: expect.any(String),
      }),
    );
  });

  it("creates membership-subject orders through the order app service", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, create } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    await expect(service.createCheckout({
      action: "purchase",
      packageId: 58,
      paymentProduct: "wechat_native",
    })).resolves.toMatchObject({
      amountCny: 58,
      orderId: "membership-order-58",
      packageId: 58,
      qrCode: "weixin://pay/membership-order-58",
      status: "pending",
    });
    expect(create).toHaveBeenCalledWith(
      {
        action: "purchase",
        packageId: "58",
        paymentMethod: "wechat_pay",
        paymentProduct: "wechat_native",
      },
      expect.objectContaining({
        idempotencyKey: expect.any(String),
      }),
    );
  });

  it("reads membership payment completion through the order app service", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, retrieve } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    await expect(service.getCheckoutStatus("membership-order-58")).resolves.toEqual({
      amountCny: null,
      durationDays: null,
      orderId: "membership-order-58",
      packageId: null,
      status: "completed",
    });
    expect(retrieve).toHaveBeenCalledWith("membership-order-58");
  });

  it("coalesces concurrent checkout creation for the same purchase intent", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    let resolveCreate: ((value: unknown) => void) | undefined;
    const create = vi.fn(() => new Promise((resolve) => {
      resolveCreate = resolve;
    }));
    const appService = {
      memberships: { orders: { create } },
      orders: { paymentSuccess: { retrieve: vi.fn() } },
      recharges: {},
    } as unknown as SdkworkOrderAppService;
    const service = createSdkworkMembershipCheckoutService({ appService });
    const input = { action: "purchase", packageId: 58 } as const;

    const first = service.createCheckout(input);
    const second = service.createCheckout(input);
    expect(create).toHaveBeenCalledTimes(1);

    resolveCreate?.({
      item: {
        action: "purchase",
        amount: "58",
        cashierUrl: "https://cashier.test/order-58",
        expiresAt: "2026-07-26T12:30:00Z",
        orderId: "order-58",
        packageId: "58",
        reused: true,
        status: "pending",
      },
    });
    await expect(Promise.all([first, second])).resolves.toEqual([
      expect.objectContaining({ orderId: "order-58", reused: true }),
      expect.objectContaining({ orderId: "order-58", reused: true }),
    ]);
  });

  it("rejects malformed package ids and seat quantities before calling the order API", () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, create } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    for (const packageId of [undefined, 0, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(() =>
        service.createCheckout({
          action: "purchase",
          packageId: packageId as never,
        }),
      ).toThrow("A valid membership package is required.");
    }
    for (const quantity of [0, -1, 1.5, Number.NaN, 10_001]) {
      expect(() =>
        service.createCheckout({
          action: "add_seats",
          packageId: 58,
          quantity,
        }),
      ).toThrow("between 1 and 10000");
    }
    expect(create).not.toHaveBeenCalled();
  });

  it("sends a valid seat quantity as a decimal string and omits it for personal purchases", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, create } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    await service.createCheckout({ action: "purchase", packageId: 58, quantity: 5 });
    await service.createCheckout({ action: "add_seats", packageId: 58, quantity: 10_000 });
    await service.createCheckout({ action: "purchase", packageId: 58 });

    expect(create.mock.calls[0]?.[0]).toMatchObject({ quantity: "5" });
    expect(create.mock.calls[1]?.[0]).toMatchObject({ quantity: "10000" });
    expect(create.mock.calls[2]?.[0]).not.toHaveProperty("quantity");
  });

  it("validates quota recharge inputs and sends the synthetic package id when none is selected", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, create } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    await service.createCheckout({
      action: "recharge",
      grantQuantity: 5,
      amountCny: " 12.50 ",
    });
    expect(create).toHaveBeenCalledWith(
      {
        action: "recharge",
        packageId: "membership-quota-recharge",
        paymentMethod: "wechat_pay",
        paymentProduct: "mobile_cashier_h5",
        grantQuantity: "5",
        amount: "12.50",
      },
      expect.objectContaining({ idempotencyKey: expect.any(String) }),
    );

    for (const invalid of [
      { grantQuantity: 0, amountCny: "1.00" },
      { grantQuantity: 1.5, amountCny: "1.00" },
      { grantQuantity: 1, amountCny: "0" },
      { grantQuantity: 1, amountCny: "-1.00" },
      { grantQuantity: 1, amountCny: "1e3" },
      { grantQuantity: 1, amountCny: "1.234" },
      { grantQuantity: 1, amountCny: "Infinity" },
      { grantQuantity: 1, amountCny: "1.00", quantity: 1 },
    ]) {
      expect(() =>
        service.createCheckout({
          action: "recharge",
          ...invalid,
        } as never),
      ).toThrow();
    }
    expect(create).toHaveBeenCalledTimes(1);
  });

  it("isolates single-flight checkout promises by session and explicit idempotency key", async () => {
    let session = "token-a";
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: session }));
    const pending: Array<(value: unknown) => void> = [];
    const create = vi.fn(
      (_body: unknown, _params?: { idempotencyKey?: string }) =>
        new Promise<unknown>((resolve) => {
          pending.push(resolve);
        }),
    );
    const appService = {
      memberships: { orders: { create } },
      orders: { paymentSuccess: { retrieve: vi.fn() } },
      recharges: {},
    } as unknown as SdkworkOrderAppService;
    const service = createSdkworkMembershipCheckoutService({ appService });

    const first = service.createCheckout({ action: "purchase", packageId: 58 });
    const sameSession = service.createCheckout({ action: "purchase", packageId: 58 });
    expect(create).toHaveBeenCalledTimes(1);

    session = "token-b";
    const otherSession = service.createCheckout({ action: "purchase", packageId: 58 });
    const explicitA1 = service.createCheckout({
      action: "purchase",
      packageId: 58,
      idempotencyKey: "  key-a  ",
    });
    const explicitA2 = service.createCheckout({
      action: "purchase",
      packageId: 58,
      idempotencyKey: "key-a",
    });
    const explicitB = service.createCheckout({
      action: "purchase",
      packageId: 58,
      idempotencyKey: "key-b",
    });
    expect(create).toHaveBeenCalledTimes(4);
    expect(create.mock.calls.map((call) => call[1]?.idempotencyKey)).toEqual([
      expect.any(String),
      expect.any(String),
      "key-a",
      "key-b",
    ]);

    pending.forEach((resolve, index) => resolve({
      item: {
        amount: "58",
        cashierUrl: `https://cashier.test/order-${index}`,
        orderId: `order-${index}`,
        packageId: "58",
        status: "pending",
      },
    }));
    await Promise.all([first, sameSession, otherSession, explicitA1, explicitA2, explicitB]);
  });

  it("generates an idempotency key when the caller only supplies whitespace", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const { appService, create } = createAppService();
    const service = createSdkworkMembershipCheckoutService({ appService });

    await service.createCheckout({
      action: "purchase",
      packageId: 58,
      idempotencyKey: "   ",
    });

    const key = create.mock.calls[0]?.[1]?.idempotencyKey;
    expect(typeof key).toBe("string");
    expect(key.trim().length).toBeGreaterThan(0);
  });

  it("reuses the generated idempotency key after a failed response and retires it once the order is created", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const create = vi.fn()
      .mockRejectedValueOnce(new Error("network response was lost"))
      .mockResolvedValue({
        item: {
          amount: "58",
          cashierUrl: "https://cashier.test/order-58",
          orderId: "order-58",
          packageId: "58",
          status: "pending",
        },
      });
    const appService = {
      memberships: { orders: { create } },
      orders: { paymentSuccess: { retrieve: vi.fn() } },
      recharges: {},
    } as unknown as SdkworkOrderAppService;
    const service = createSdkworkMembershipCheckoutService({ appService });
    const input = { action: "purchase", packageId: 58 } as const;

    await expect(service.createCheckout(input)).rejects.toThrow("network response was lost");
    await expect(service.createCheckout(input)).resolves.toMatchObject({
      orderId: "order-58",
      status: "pending",
    });
    await expect(service.createCheckout(input)).resolves.toMatchObject({
      orderId: "order-58",
      status: "pending",
    });

    const keys = create.mock.calls.map((call) => call[1]?.idempotencyKey);
    expect(keys[0]).toBe(keys[1]);
    expect(keys[2]).not.toBe(keys[1]);
    expect(create).toHaveBeenCalledTimes(3);
  });

  it("maps failed and pending order statuses from the payment-success probe", async () => {
    configureSdkworkOrderSessionTokenProvider(() => ({ accessToken: "access-token" }));
    const cases = [
      [{ status: "pending_payment" }, "pending"],
      [{ status: "cancelled" }, "failed"],
      [{ status: "expired" }, "failed"],
      [{ status: "paid" }, "completed"],
    ] as const;

    for (const [record, expected] of cases) {
      const retrieve = vi.fn().mockResolvedValue({ item: record });
      const appService = {
        memberships: { orders: { create: vi.fn() } },
        orders: { paymentSuccess: { retrieve } },
        recharges: {},
      } as unknown as SdkworkOrderAppService;
      const service = createSdkworkMembershipCheckoutService({ appService });

      await expect(service.getCheckoutStatus("order-58")).resolves.toMatchObject({
        orderId: "order-58",
        status: expected,
      });
    }
  });
});
