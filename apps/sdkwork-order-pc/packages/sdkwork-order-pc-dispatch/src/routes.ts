import type { SdkworkOrderPcRouteContribution } from "@sdkwork/order-pc-core";

export const sdkworkOrderPcDispatchRoutes = [
  {
    auth: "required",
    capability: "dispatch",
    domain: "commerce",
    id: "app.commerce.orders.dispatch.accept",
    packageName: "@sdkwork/order-pc-dispatch",
    path: "/app/dispatch",
    screen: "dispatch-accept",
    surface: "app",
    title: "接单中心",
    titleKey: "dispatch.routes.accept.title",
  },
  {
    auth: "required",
    capability: "dispatch",
    domain: "commerce",
    id: "app.commerce.orders.dispatch.grab",
    packageName: "@sdkwork/order-pc-dispatch",
    path: "/app/dispatch/grab",
    screen: "dispatch-grab",
    surface: "app",
    title: "抢单中心",
    titleKey: "dispatch.routes.grab.title",
  },
] as const satisfies readonly SdkworkOrderPcRouteContribution[];
