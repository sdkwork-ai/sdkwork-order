import { appApiPath } from './paths';
import type { ApiRequestOptions, HttpClient } from '../http/client';

import type { DispatchEvent, DispatchMaterial, DispatchMaterialReviewCommand, DispatchMaterialSubmitCommand, DispatchStage, DispatchStageRejectCommand, DispatchStageSubmitCommand, DispatchTask, DispatchTaskActionCommand, DispatchTaskStatistics, PageInfo } from '../types';


export interface OrderDispatchTasksDispatchTasksMaterialsSubmitParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksMaterialsReviewParams {
  idempotencyKey: string;
}

export class OrderDispatchTasksDispatchTasksMaterialsApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** List task materials */
  async list(taskId: string, requestOptions?: ApiRequestOptions): Promise<{ items: DispatchMaterial[]; pageInfo: PageInfo; }> {
    return this.client.request<{ items: DispatchMaterial[]; pageInfo: PageInfo; }>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/materials`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }

/** Submit task material attachments */
  async submit(taskId: string, materialId: string, body: DispatchMaterialSubmitCommand, params: OrderDispatchTasksDispatchTasksMaterialsSubmitParams, requestOptions?: ApiRequestOptions): Promise<DispatchMaterial[]> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchMaterial[]>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/materials/${serializePathParameter(materialId, { name: 'materialId', style: 'simple', explode: false })}/submit`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Review a submitted material */
  async review(taskId: string, materialId: string, body: DispatchMaterialReviewCommand, params: OrderDispatchTasksDispatchTasksMaterialsReviewParams, requestOptions?: ApiRequestOptions): Promise<DispatchMaterial[]> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchMaterial[]>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/materials/${serializePathParameter(materialId, { name: 'materialId', style: 'simple', explode: false })}/review`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export interface OrderDispatchTasksDispatchTasksStagesSubmitParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksStagesConfirmParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksStagesRejectParams {
  idempotencyKey: string;
}

export class OrderDispatchTasksDispatchTasksStagesApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** List professional task stages */
  async list(taskId: string, requestOptions?: ApiRequestOptions): Promise<{ items: DispatchStage[]; pageInfo: PageInfo; }> {
    return this.client.request<{ items: DispatchStage[]; pageInfo: PageInfo; }>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/stages`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }

/** Submit a stage deliverable */
  async submit(taskId: string, stageId: string, body: DispatchStageSubmitCommand, params: OrderDispatchTasksDispatchTasksStagesSubmitParams, requestOptions?: ApiRequestOptions): Promise<DispatchStage[]> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchStage[]>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/stages/${serializePathParameter(stageId, { name: 'stageId', style: 'simple', explode: false })}/submit`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Confirm a stage deliverable */
  async confirm(taskId: string, stageId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksStagesConfirmParams, requestOptions?: ApiRequestOptions): Promise<DispatchStage[]> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchStage[]>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/stages/${serializePathParameter(stageId, { name: 'stageId', style: 'simple', explode: false })}/confirm`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Reject a stage deliverable for rework */
  async reject(taskId: string, stageId: string, body: DispatchStageRejectCommand, params: OrderDispatchTasksDispatchTasksStagesRejectParams, requestOptions?: ApiRequestOptions): Promise<DispatchStage[]> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchStage[]>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/stages/${serializePathParameter(stageId, { name: 'stageId', style: 'simple', explode: false })}/reject`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export class OrderDispatchTasksDispatchTasksEventsApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** List dispatch task events */
  async list(taskId: string, requestOptions?: ApiRequestOptions): Promise<{ items: DispatchEvent[]; pageInfo: PageInfo; }> {
    return this.client.request<{ items: DispatchEvent[]; pageInfo: PageInfo; }>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/events`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }
}

export interface OrderDispatchTasksDispatchTasksStatisticsRetrieveParams {
  role?: 'requester' | 'worker';
}

export class OrderDispatchTasksDispatchTasksStatisticsApi {
  private client: HttpClient;

  constructor(client: HttpClient) {
    this.client = client;
  }


/** Dispatch task tab counts */
  async retrieve(params?: OrderDispatchTasksDispatchTasksStatisticsRetrieveParams, requestOptions?: ApiRequestOptions): Promise<DispatchTaskStatistics> {
    const query = buildQueryString([
      { name: 'role', value: params?.role, style: 'form', explode: true, allowReserved: false },
    ]);
    return this.client.request<DispatchTaskStatistics>(appendQueryString(appApiPath(`/orders/dispatch_tasks/statistics`), query), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'item' });
  }
}

export interface OrderDispatchTasksDispatchTasksListParams {
  status?: 'pending' | 'offering' | 'assigned' | 'arrived' | 'in_service' | 'delivered' | 'completed' | 'settled' | 'reassigning' | 'cancelled' | 'expired';
  statusGroup?: 'offering' | 'in_progress' | 'awaiting_acceptance' | 'completed' | 'closed';
  profile?: 'instant' | 'professional';
  serviceType?: string;
  orderId?: string;
  role?: 'requester' | 'worker';
  page?: number;
  pageSize?: number;
}

export interface OrderDispatchTasksDispatchTasksGrabParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksAcceptParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksDeclineParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksArriveParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksStartParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksDeliverParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksCompleteParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksReworkParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksReleaseParams {
  idempotencyKey: string;
}

export interface OrderDispatchTasksDispatchTasksCancelParams {
  idempotencyKey: string;
}

export class OrderDispatchTasksDispatchTasksApi {
  private client: HttpClient;
  public readonly statistics: OrderDispatchTasksDispatchTasksStatisticsApi;
  public readonly events: OrderDispatchTasksDispatchTasksEventsApi;
  public readonly stages: OrderDispatchTasksDispatchTasksStagesApi;
  public readonly materials: OrderDispatchTasksDispatchTasksMaterialsApi;

  constructor(client: HttpClient) {
    this.client = client;
    this.statistics = new OrderDispatchTasksDispatchTasksStatisticsApi(client);
    this.events = new OrderDispatchTasksDispatchTasksEventsApi(client);
    this.stages = new OrderDispatchTasksDispatchTasksStagesApi(client);
    this.materials = new OrderDispatchTasksDispatchTasksMaterialsApi(client);
  }


/** List my dispatch tasks */
  async list(params?: OrderDispatchTasksDispatchTasksListParams, requestOptions?: ApiRequestOptions): Promise<{ items: DispatchTask[]; pageInfo: PageInfo; }> {
    const query = buildQueryString([
      { name: 'status', value: params?.status, style: 'form', explode: true, allowReserved: false },
      { name: 'status_group', value: params?.statusGroup, style: 'form', explode: true, allowReserved: false },
      { name: 'profile', value: params?.profile, style: 'form', explode: true, allowReserved: false },
      { name: 'service_type', value: params?.serviceType, style: 'form', explode: true, allowReserved: false },
      { name: 'order_id', value: params?.orderId, style: 'form', explode: true, allowReserved: false },
      { name: 'role', value: params?.role, style: 'form', explode: true, allowReserved: false },
      { name: 'page', value: params?.page, style: 'form', explode: true, allowReserved: false },
      { name: 'page_size', value: params?.pageSize, style: 'form', explode: true, allowReserved: false },
    ]);
    return this.client.request<{ items: DispatchTask[]; pageInfo: PageInfo; }>(appendQueryString(appApiPath(`/orders/dispatch_tasks`), query), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'page' });
  }

/** Retrieve a dispatch task */
  async retrieve(taskId: string, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'GET' as any, sdkworkUnwrapKind: 'item' });
  }

/** Grab an open dispatch task */
  async grab(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksGrabParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/grab`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Accept a dispatch offer */
  async accept(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksAcceptParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/accept`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Decline a dispatch offer */
  async decline(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksDeclineParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/decline`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Record worker arrival */
  async arrive(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksArriveParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/arrive`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Start dispatch service */
  async start(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksStartParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/start`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Submit delivery evidence */
  async deliver(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksDeliverParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/deliver`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Accept completed dispatch work */
  async complete(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksCompleteParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/complete`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Request rework of a delivery */
  async rework(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksReworkParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/rework`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Release an accepted task for redispatch */
  async release(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksReleaseParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/release`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }

/** Cancel a dispatch task before acceptance */
  async cancel(taskId: string, body: DispatchTaskActionCommand, params: OrderDispatchTasksDispatchTasksCancelParams, requestOptions?: ApiRequestOptions): Promise<DispatchTask> {
    const requestHeaders = buildRequestHeaders(
      {
        'Idempotency-Key': { value: params.idempotencyKey, style: 'simple', explode: false },
      },
      {}
    );
    return this.client.request<DispatchTask>(appApiPath(`/orders/dispatch_tasks/${serializePathParameter(taskId, { name: 'taskId', style: 'simple', explode: false })}/cancel`), { ...(requestOptions?.signal !== undefined ? { signal: requestOptions.signal } : {}), ...(requestOptions?.timeout !== undefined ? { timeout: requestOptions.timeout } : {}), method: 'POST' as any, body, contentType: 'application/json', ...(requestHeaders !== undefined ? { headers: requestHeaders } : {}), sdkworkUnwrapKind: 'item' });
  }
}

export class OrderDispatchTasksApi {
  public readonly dispatchTasks: OrderDispatchTasksDispatchTasksApi;

  constructor(client: HttpClient) {
    this.dispatchTasks = new OrderDispatchTasksDispatchTasksApi(client);
  }

}

export function createOrderDispatchTasksApi(client: HttpClient): OrderDispatchTasksApi {
  return new OrderDispatchTasksApi(client);
}

function appendQueryString(path: string, rawQueryString: string): string {
  const query = rawQueryString.replace(/^\?+/, '');
  if (!query) {
    return path;
  }
  return path.includes('?') ? `${path}&${query}` : `${path}?${query}`;
}

interface PathParameterSpec {
  name: string;
  style: string;
  explode: boolean;
}

function serializePathParameter(value: unknown, spec: PathParameterSpec): string {
  if (value === undefined || value === null) {
    return '';
  }

  const style = spec.style || 'simple';
  if (Array.isArray(value)) {
    return serializePathArray(spec.name, value, style, spec.explode);
  }
  if (typeof value === 'object') {
    return serializePathObject(spec.name, value as Record<string, unknown>, style, spec.explode);
  }
  return pathPrefix(spec.name, style, false) + encodePathValue(serializePathPrimitive(value));
}

function serializePathArray(name: string, values: unknown[], style: string, explode: boolean): string {
  const serialized = values
    .filter((item) => item !== undefined && item !== null)
    .map((item) => encodePathValue(serializePathPrimitive(item)));
  if (serialized.length === 0) {
    return pathPrefix(name, style, false);
  }
  if (style === 'matrix') {
    return explode
      ? serialized.map((item) => `;${name}=${item}`).join('')
      : `;${name}=${serialized.join(',')}`;
  }
  return pathPrefix(name, style, false) + serialized.join(explode ? '.' : ',');
}

function serializePathObject(name: string, value: Record<string, unknown>, style: string, explode: boolean): string {
  const entries = Object.entries(value).filter(([, entryValue]) => entryValue !== undefined && entryValue !== null);
  if (entries.length === 0) {
    return pathPrefix(name, style, true);
  }
  if (style === 'matrix') {
    return explode
      ? entries.map(([key, entryValue]) => `;${encodePathValue(key)}=${encodePathValue(serializePathPrimitive(entryValue))}`).join('')
      : `;${name}=${entries.flatMap(([key, entryValue]) => [encodePathValue(key), encodePathValue(serializePathPrimitive(entryValue))]).join(',')}`;
  }
  const serialized = explode
    ? entries.map(([key, entryValue]) => `${encodePathValue(key)}=${encodePathValue(serializePathPrimitive(entryValue))}`).join(style === 'label' ? '.' : ',')
    : entries.flatMap(([key, entryValue]) => [encodePathValue(key), encodePathValue(serializePathPrimitive(entryValue))]).join(',');
  return pathPrefix(name, style, true) + serialized;
}

function pathPrefix(name: string, style: string, _objectValue: boolean): string {
  if (style === 'label') return '.';
  if (style === 'matrix') return `;${name}`;
  return '';
}

function encodePathValue(value: string): string {
  return encodeURIComponent(value);
}

function serializePathPrimitive(value: unknown): string {
  if (value instanceof Date) {
    return value.toISOString();
  }
  if (typeof value === 'object') {
    return JSON.stringify(value);
  }
  return String(value);
}
interface QueryParameterSpec {
  name: string;
  value: unknown;
  style: string;
  explode: boolean;
  allowReserved: boolean;
  contentType?: string;
}

function buildQueryString(parameters: QueryParameterSpec[]): string {
  const pairs: string[] = [];
  for (const parameter of parameters) {
    appendSerializedParameter(pairs, parameter);
  }
  return pairs.join('&');
}

function appendSerializedParameter(pairs: string[], parameter: QueryParameterSpec): void {
  if (parameter.value === undefined || parameter.value === null) {
    return;
  }

  if (parameter.contentType) {
    pairs.push(`${encodeQueryComponent(parameter.name)}=${encodeQueryValue(JSON.stringify(parameter.value), parameter.allowReserved)}`);
    return;
  }

  const style = parameter.style || 'form';
  if (style === 'deepObject') {
    appendDeepObjectParameter(pairs, parameter.name, parameter.value, parameter.allowReserved);
    return;
  }

  if (Array.isArray(parameter.value)) {
    appendArrayParameter(pairs, parameter.name, parameter.value, style, parameter.explode, parameter.allowReserved);
    return;
  }

  if (typeof parameter.value === 'object') {
    appendObjectParameter(pairs, parameter.name, parameter.value as Record<string, unknown>, style, parameter.explode, parameter.allowReserved);
    return;
  }

  pairs.push(`${encodeQueryComponent(parameter.name)}=${encodeQueryValue(serializePrimitive(parameter.value), parameter.allowReserved)}`);
}

function appendArrayParameter(
  pairs: string[],
  name: string,
  value: unknown[],
  style: string,
  explode: boolean,
  allowReserved: boolean,
): void {
  const values = value
    .filter((item) => item !== undefined && item !== null)
    .map((item) => serializePrimitive(item));
  if (values.length === 0) {
    return;
  }

  if (style === 'form' && explode) {
    for (const item of values) {
      pairs.push(`${encodeQueryComponent(name)}=${encodeQueryValue(item, allowReserved)}`);
    }
    return;
  }

  pairs.push(`${encodeQueryComponent(name)}=${encodeQueryValue(values.join(','), allowReserved)}`);
}

function appendObjectParameter(
  pairs: string[],
  name: string,
  value: Record<string, unknown>,
  style: string,
  explode: boolean,
  allowReserved: boolean,
): void {
  const entries = Object.entries(value).filter(([, entryValue]) => entryValue !== undefined && entryValue !== null);
  if (entries.length === 0) {
    return;
  }

  if (style === 'form' && explode) {
    for (const [key, entryValue] of entries) {
      pairs.push(`${encodeQueryComponent(key)}=${encodeQueryValue(serializePrimitive(entryValue), allowReserved)}`);
    }
    return;
  }

  const serialized = entries.flatMap(([key, entryValue]) => [key, serializePrimitive(entryValue)]).join(',');
  pairs.push(`${encodeQueryComponent(name)}=${encodeQueryValue(serialized, allowReserved)}`);
}

function appendDeepObjectParameter(
  pairs: string[],
  name: string,
  value: unknown,
  allowReserved: boolean,
): void {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    pairs.push(`${encodeQueryComponent(name)}=${encodeQueryValue(serializePrimitive(value), allowReserved)}`);
    return;
  }

  for (const [key, entryValue] of Object.entries(value as Record<string, unknown>)) {
    if (entryValue === undefined || entryValue === null) {
      continue;
    }
    pairs.push(`${encodeQueryComponent(`${name}[${key}]`)}=${encodeQueryValue(serializePrimitive(entryValue), allowReserved)}`);
  }
}

function serializePrimitive(value: unknown): string {
  if (value instanceof Date) {
    return value.toISOString();
  }
  if (typeof value === 'object') {
    return JSON.stringify(value);
  }
  return String(value);
}

function encodeQueryComponent(value: string): string {
  return encodeURIComponent(value);
}

function encodeQueryValue(value: string, allowReserved: boolean): string {
  const encoded = encodeURIComponent(value);
  if (!allowReserved) {
    return encoded;
  }
  return encoded.replace(/%3A/gi, ':')
    .replace(/%2F/gi, '/')
    .replace(/%3F/gi, '?')
    .replace(/%23/gi, '#')
    .replace(/%5B/gi, '[')
    .replace(/%5D/gi, ']')
    .replace(/%40/gi, '@')
    .replace(/%21/gi, '!')
    .replace(/%24/gi, '$')
    .replace(/%26/gi, '&')
    .replace(/%27/gi, "'")
    .replace(/%28/gi, '(')
    .replace(/%29/gi, ')')
    .replace(/%2A/gi, '*')
    .replace(/%2B/gi, '+')
    .replace(/%2C/gi, ',')
    .replace(/%3B/gi, ';')
    .replace(/%3D/gi, '=');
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
