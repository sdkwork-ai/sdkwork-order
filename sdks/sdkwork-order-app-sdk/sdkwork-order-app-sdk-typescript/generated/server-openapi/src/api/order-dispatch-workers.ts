import { appApiPath } from './paths';
import type { ApiRequestOptions, HttpClient } from '../http/client';

import type { DispatchCredential, DispatchCredentialCreateCommand, DispatchOffer, DispatchTaskActionCommand, DispatchWorker, DispatchWorkerApplyCommand, DispatchWorkerLocationCommand, DispatchWorkerUpdateCommand, PageInfo } from '../types';


export class OrderDispatchWorkersDispatchWorkersOffersApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** List my outstanding dispatch offers */
  async list(requestOptions?: ApiRequestOptions): Promise<{ items: DispatchOffer[]; pageInfo: PageInfo; }> {
    return this.client.request<{ items: DispatchOffer[]; pageInfo: PageInfo; }>(appApiPath(`/orders/dispatch_workers/me/offers`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }
}

export interface OrderDispatchWorkersDispatchWorkersCredentialsCreateParams {
  idempotencyKey: string;
}

export class OrderDispatchWorkersDispatchWorkersCredentialsApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** List my credentials */
  async list(requestOptions?: ApiRequestOptions): Promise<{ items: DispatchCredential[]; pageInfo: PageInfo; }> {
    return this.client.request<{ items: DispatchCredential[]; pageInfo: PageInfo; }>(appApiPath(`/orders/dispatch_workers/me/credentials`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }

/** Submit a professional credential */
  async create(body: DispatchCredentialCreateCommand, params: OrderDispatchWorkersDispatchWorkersCredentialsCreateParams, requestOptions?: ApiRequestOptions): Promise<DispatchCredential> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchCredential>(appApiPath(`/orders/dispatch_workers/me/credentials`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export interface OrderDispatchWorkersDispatchWorkersMeLocationUpdateParams {
  idempotencyKey: string;
}

export class OrderDispatchWorkersDispatchWorkersMeLocationApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** Update worker location */
  async update(body: DispatchWorkerLocationCommand, params: OrderDispatchWorkersDispatchWorkersMeLocationUpdateParams, requestOptions?: ApiRequestOptions): Promise<DispatchWorker> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchWorker>(appApiPath(`/orders/dispatch_workers/me/location`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'PUT' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export interface OrderDispatchWorkersDispatchWorkersMeUpdateParams {
  idempotencyKey: string;
}

export interface OrderDispatchWorkersDispatchWorkersMeOnlineParams {
  idempotencyKey: string;
}

export interface OrderDispatchWorkersDispatchWorkersMeOfflineParams {
  idempotencyKey: string;
}

export class OrderDispatchWorkersDispatchWorkersMeApi {
  private client: HttpClient;
  public readonly location: OrderDispatchWorkersDispatchWorkersMeLocationApi;

  constructor(client: HttpClient) {
    this.client = client;
    this.location = new OrderDispatchWorkersDispatchWorkersMeLocationApi(client);
  }


/** Retrieve my worker profile */
  async retrieve(requestOptions?: ApiRequestOptions): Promise<DispatchWorker> {
    return this.client.request<DispatchWorker>(appApiPath(`/orders/dispatch_workers/me`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'item' });
  }

/** Update my worker profile */
  async update(body: DispatchWorkerUpdateCommand, params: OrderDispatchWorkersDispatchWorkersMeUpdateParams, requestOptions?: ApiRequestOptions): Promise<DispatchWorker> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchWorker>(appApiPath(`/orders/dispatch_workers/me`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'PUT' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Go online as a worker */
  async online(body: DispatchTaskActionCommand, params: OrderDispatchWorkersDispatchWorkersMeOnlineParams, requestOptions?: ApiRequestOptions): Promise<DispatchWorker> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchWorker>(appApiPath(`/orders/dispatch_workers/me/online`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Go offline as a worker */
  async offline(body: DispatchTaskActionCommand, params: OrderDispatchWorkersDispatchWorkersMeOfflineParams, requestOptions?: ApiRequestOptions): Promise<DispatchWorker> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchWorker>(appApiPath(`/orders/dispatch_workers/me/offline`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export interface OrderDispatchWorkersDispatchWorkersApplyParams {
  idempotencyKey: string;
}

export class OrderDispatchWorkersDispatchWorkersApi {
  private client: HttpClient;
  public readonly me: OrderDispatchWorkersDispatchWorkersMeApi;
  public readonly credentials: OrderDispatchWorkersDispatchWorkersCredentialsApi;
  public readonly offers: OrderDispatchWorkersDispatchWorkersOffersApi;

  constructor(client: HttpClient) {
    this.client = client;
    this.me = new OrderDispatchWorkersDispatchWorkersMeApi(client);
    this.credentials = new OrderDispatchWorkersDispatchWorkersCredentialsApi(client);
    this.offers = new OrderDispatchWorkersDispatchWorkersOffersApi(client);
  }


/** Apply to become a dispatch worker */
  async apply(body: DispatchWorkerApplyCommand, params: OrderDispatchWorkersDispatchWorkersApplyParams, requestOptions?: ApiRequestOptions): Promise<DispatchWorker> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchWorker>(appApiPath(`/orders/dispatch_workers/me/apply`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export class OrderDispatchWorkersApi {
  public readonly dispatchWorkers: OrderDispatchWorkersDispatchWorkersApi;

  constructor(client: HttpClient) {
    this.dispatchWorkers = new OrderDispatchWorkersDispatchWorkersApi(client);
  }

}

export function createOrderDispatchWorkersApi(client: HttpClient): OrderDispatchWorkersApi {
  return new OrderDispatchWorkersApi(client);
}





function buildRequestHeaders(
  headers: Record<string, HeaderParameterSpec | undefined>,
  cookies: Record<string, HeaderParameterSpec | undefined> = {},
): Record<string, string> | undefined {
  const requestHeaders: Record<string, string> = {};

  for (const [name, parameter] of Object.entries(headers)) {
    const serialized = serializeParameterValue(parameter);
    if (serialized !== undefined) {
      requestHeaders[name] = serialized;
    }
  }

  const cookieHeader = buildCookieHeader(cookies);
  if (cookieHeader) {
    requestHeaders.Cookie = requestHeaders.Cookie
      ? `${requestHeaders.Cookie}; ${cookieHeader}`
      : cookieHeader;
  }

  return Object.keys(requestHeaders).length > 0 ? requestHeaders : undefined;
}

interface HeaderParameterSpec {
  value: unknown;
  style: string;
  explode: boolean;
  contentType?: string;
}

function buildCookieHeader(cookies: Record<string, HeaderParameterSpec | undefined>): string | undefined {
  const pairs: string[] = [];
  for (const [name, parameter] of Object.entries(cookies)) {
    const serialized = serializeParameterValue(parameter);
    if (serialized !== undefined) {
      pairs.push(`${encodeURIComponent(name)}=${encodeURIComponent(serialized)}`);
    }
  }
  return pairs.length > 0 ? pairs.join('; ') : undefined;
}

function serializeParameterValue(parameter: HeaderParameterSpec | undefined): string | undefined {
  const value = parameter?.value;
  if (value === undefined || value === null) {
    return undefined;
  }
  if (parameter?.contentType) {
    return JSON.stringify(value);
  }
  if (value instanceof Date) {
    return value.toISOString();
  }
  if (Array.isArray(value)) {
    return value.map((item) => serializeHeaderPrimitive(item)).join(',');
  }
  if (typeof value === 'object' && value !== null) {
    return serializeHeaderObject(value as Record<string, unknown>, parameter?.explode === true);
  }
  return serializeHeaderPrimitive(value);
}

function serializeHeaderObject(value: Record<string, unknown>, explode: boolean): string {
  const entries = Object.entries(value).filter(([, entryValue]) => entryValue !== undefined && entryValue !== null);
  if (explode) {
    return entries.map(([key, entryValue]) => `${key}=${serializeHeaderPrimitive(entryValue)}`).join(',');
  }
  return entries.flatMap(([key, entryValue]) => [key, serializeHeaderPrimitive(entryValue)]).join(',');
}

function serializeHeaderPrimitive(value: unknown): string {
  if (value instanceof Date) {
    return value.toISOString();
  }
  return String(value);
}
