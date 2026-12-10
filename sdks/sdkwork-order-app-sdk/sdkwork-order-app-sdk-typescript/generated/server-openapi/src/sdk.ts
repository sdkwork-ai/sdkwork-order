import { HttpClient, createHttpClient } from './http/client';
import type { SdkworkAppConfig } from './types/common';
import type { AuthTokenManager } from '@sdkwork/sdk-common';

import { OrderCheckoutApi, createOrderCheckoutApi } from './api/order-checkout';
import { OrderOrdersApi, createOrderOrdersApi } from './api/order-orders';
import { OrderPaymentsApi, createOrderPaymentsApi } from './api/order-payments';
import { OrderAfterSalesApi, createOrderAfterSalesApi } from './api/order-after-sales';
import { OrderFulfillmentsApi, createOrderFulfillmentsApi } from './api/order-fulfillments';
import { OrderShipmentsApi, createOrderShipmentsApi } from './api/order-shipments';
import { OrderRechargesApi, createOrderRechargesApi } from './api/order-recharges';
import { OrderMembershipsApi, createOrderMembershipsApi } from './api/order-memberships';
import { OrderWithdrawalsApi, createOrderWithdrawalsApi } from './api/order-withdrawals';
import { OrderAppTemplatesApi, createOrderAppTemplatesApi } from './api/order-app-templates';
import { OrderDemandClaimsApi, createOrderDemandClaimsApi } from './api/order-demand-claims';
import { OrderCashierApi, createOrderCashierApi } from './api/order-cashier';
import { OrderCartApi, createOrderCartApi } from './api/order-cart';
import { OrderDispatchTasksApi, createOrderDispatchTasksApi } from './api/order-dispatch-tasks';
import { OrderDispatchHallApi, createOrderDispatchHallApi } from './api/order-dispatch-hall';
import { OrderDispatchWorkersApi, createOrderDispatchWorkersApi } from './api/order-dispatch-workers';
import { OrderDispatchEarningsApi, createOrderDispatchEarningsApi } from './api/order-dispatch-earnings';

export class SdkworkAppClient {
  private httpClient: HttpClient;

  public readonly orderCheckout: OrderCheckoutApi;
  public readonly orderOrders: OrderOrdersApi;
  public readonly orderPayments: OrderPaymentsApi;
  public readonly orderAfterSales: OrderAfterSalesApi;
  public readonly orderFulfillments: OrderFulfillmentsApi;
  public readonly orderShipments: OrderShipmentsApi;
  public readonly orderRecharges: OrderRechargesApi;
  public readonly orderMemberships: OrderMembershipsApi;
  public readonly orderWithdrawals: OrderWithdrawalsApi;
  public readonly orderAppTemplates: OrderAppTemplatesApi;
  public readonly orderDemandClaims: OrderDemandClaimsApi;
  public readonly orderCashier: OrderCashierApi;
  public readonly orderCart: OrderCartApi;
  public readonly orderDispatchTasks: OrderDispatchTasksApi;
  public readonly orderDispatchHall: OrderDispatchHallApi;
  public readonly orderDispatchWorkers: OrderDispatchWorkersApi;
  public readonly orderDispatchEarnings: OrderDispatchEarningsApi;

  constructor(config: SdkworkAppConfig) {
    this.httpClient = createHttpClient(config);
    this.orderCheckout = createOrderCheckoutApi(this.httpClient);

    this.orderOrders = createOrderOrdersApi(this.httpClient);

    this.orderPayments = createOrderPaymentsApi(this.httpClient);

    this.orderAfterSales = createOrderAfterSalesApi(this.httpClient);

    this.orderFulfillments = createOrderFulfillmentsApi(this.httpClient);

    this.orderShipments = createOrderShipmentsApi(this.httpClient);

    this.orderRecharges = createOrderRechargesApi(this.httpClient);

    this.orderMemberships = createOrderMembershipsApi(this.httpClient);

    this.orderWithdrawals = createOrderWithdrawalsApi(this.httpClient);

    this.orderAppTemplates = createOrderAppTemplatesApi(this.httpClient);

    this.orderDemandClaims = createOrderDemandClaimsApi(this.httpClient);

    this.orderCashier = createOrderCashierApi(this.httpClient);

    this.orderCart = createOrderCartApi(this.httpClient);

    this.orderDispatchTasks = createOrderDispatchTasksApi(this.httpClient);

    this.orderDispatchHall = createOrderDispatchHallApi(this.httpClient);

    this.orderDispatchWorkers = createOrderDispatchWorkersApi(this.httpClient);

    this.orderDispatchEarnings = createOrderDispatchEarningsApi(this.httpClient);
  }
  setAuthToken(token: string): this {
    this.httpClient.setAuthToken(token);
    return this;
  }

  setAccessToken(token: string): this {
    this.httpClient.setAccessToken(token);
    return this;
  }

  setTokenManager(manager: AuthTokenManager): this {
    this.httpClient.setTokenManager(manager);
    return this;
  }

  get http(): HttpClient {
    return this.httpClient;
  }
}

export function createClient(config: SdkworkAppConfig): SdkworkAppClient {
  return new SdkworkAppClient(config);
}

export default SdkworkAppClient;
