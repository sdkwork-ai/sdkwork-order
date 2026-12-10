import { appApiPath } from './paths';
import type { ApiRequestOptions, HttpClient } from '../http/client';

import type { DispatchEarning, DispatchEarningSummary, PageInfo } from '../types';


export class OrderDispatchEarningsDispatchEarningsSummaryApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** Dispatch earning summary */
  async retrieve(requestOptions?: ApiRequestOptions): Promise<DispatchEarningSummary> {
    return this.client.request<DispatchEarningSummary>(appApiPath(`/orders/dispatch_earnings/summary`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'item' });
  }
}

export class OrderDispatchEarningsDispatchEarningsApi {
  private client: HttpClient;
  public readonly summary: OrderDispatchEarningsDispatchEarningsSummaryApi;

  constructor(client: HttpClient) {
    this.client = client;
    this.summary = new OrderDispatchEarningsDispatchEarningsSummaryApi(client);
  }


/** List my dispatch earnings */
  async list(requestOptions?: ApiRequestOptions): Promise<{ items: DispatchEarning[]; pageInfo: PageInfo; }> {
    return this.client.request<{ items: DispatchEarning[]; pageInfo: PageInfo; }>(appApiPath(`/orders/dispatch_earnings`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }
}

export class OrderDispatchEarningsApi {
  public readonly dispatchEarnings: OrderDispatchEarningsDispatchEarningsApi;

  constructor(client: HttpClient) {
    this.dispatchEarnings = new OrderDispatchEarningsDispatchEarningsApi(client);
  }

}

export function createOrderDispatchEarningsApi(client: HttpClient): OrderDispatchEarningsApi {
  return new OrderDispatchEarningsApi(client);
}
