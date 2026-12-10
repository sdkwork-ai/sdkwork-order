import { createSdkworkOrderPcRouteRegistry } from "@sdkwork/order-pc-core";
import { sdkworkOrderPcAdminOrdersRoutes } from "@sdkwork/order-pc-admin-orders";
import { sdkworkOrderPcAdminTradeRoutes } from "@sdkwork/order-pc-admin-trade";
import { sdkworkOrderPcOrderRoutes } from "@sdkwork/order-pc-order";
import { sdkworkOrderPcDispatchRoutes } from "@sdkwork/order-pc-dispatch";

export const sdkworkOrderPcRoutes = createSdkworkOrderPcRouteRegistry(
  sdkworkOrderPcOrderRoutes,
  sdkworkOrderPcDispatchRoutes,
  sdkworkOrderPcAdminOrdersRoutes,
  sdkworkOrderPcAdminTradeRoutes,
);
