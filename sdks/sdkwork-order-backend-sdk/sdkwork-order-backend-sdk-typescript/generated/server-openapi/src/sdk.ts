import { HttpClient, createHttpClient } from './http/client';
import type { SdkworkBackendConfig } from './types/common';
import type { AuthTokenManager } from '@sdkwork/sdk-common';

import { OrderAdminOrdersApi, createOrderAdminOrdersApi } from './api/order-admin-orders';
import { OrderAdminAfterSalesApi, createOrderAdminAfterSalesApi } from './api/order-admin-after-sales';
import { OrderAdminShipmentsApi, createOrderAdminShipmentsApi } from './api/order-admin-shipments';
import { OrderAdminBackendApi, createOrderAdminBackendApi } from './api/order-admin-backend';
import { OrderDispatchTasksApi, createOrderDispatchTasksApi } from './api/order-dispatch-tasks';
import { OrderDispatchWorkersApi, createOrderDispatchWorkersApi } from './api/order-dispatch-workers';
import { OrderDispatchCredentialsApi, createOrderDispatchCredentialsApi } from './api/order-dispatch-credentials';
import { OrderDispatchPoliciesApi, createOrderDispatchPoliciesApi } from './api/order-dispatch-policies';
import { OrderDispatchStageTemplatesApi, createOrderDispatchStageTemplatesApi } from './api/order-dispatch-stage-templates';
import { OrderDispatchEarningsApi, createOrderDispatchEarningsApi } from './api/order-dispatch-earnings';

export class SdkworkOrderBackendClient {
  private httpClient: HttpClient;

  public readonly orderAdminOrders: OrderAdminOrdersApi;
  public readonly orderAdminAfterSales: OrderAdminAfterSalesApi;
  public readonly orderAdminShipments: OrderAdminShipmentsApi;
  public readonly orderAdminBackend: OrderAdminBackendApi;
  public readonly orderDispatchTasks: OrderDispatchTasksApi;
  public readonly orderDispatchWorkers: OrderDispatchWorkersApi;
  public readonly orderDispatchCredentials: OrderDispatchCredentialsApi;
  public readonly orderDispatchPolicies: OrderDispatchPoliciesApi;
  public readonly orderDispatchStageTemplates: OrderDispatchStageTemplatesApi;
  public readonly orderDispatchEarnings: OrderDispatchEarningsApi;

  constructor(config: SdkworkBackendConfig) {
    this.httpClient = createHttpClient(config);
    this.orderAdminOrders = createOrderAdminOrdersApi(this.httpClient);

    this.orderAdminAfterSales = createOrderAdminAfterSalesApi(this.httpClient);

    this.orderAdminShipments = createOrderAdminShipmentsApi(this.httpClient);

    this.orderAdminBackend = createOrderAdminBackendApi(this.httpClient);

    this.orderDispatchTasks = createOrderDispatchTasksApi(this.httpClient);

    this.orderDispatchWorkers = createOrderDispatchWorkersApi(this.httpClient);

    this.orderDispatchCredentials = createOrderDispatchCredentialsApi(this.httpClient);

    this.orderDispatchPolicies = createOrderDispatchPoliciesApi(this.httpClient);

    this.orderDispatchStageTemplates = createOrderDispatchStageTemplatesApi(this.httpClient);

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

export function createClient(config: SdkworkBackendConfig): SdkworkOrderBackendClient {
  return new SdkworkOrderBackendClient(config);
}

export default SdkworkOrderBackendClient;
