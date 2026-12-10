import type { SdkworkOrderPcRouteContribution } from "@sdkwork/order-pc-core";

export const sdkworkOrderPcAdminDispatchRoutes = [
  {
    auth: "required",
    capability: "admin-dispatch",
    domain: "commerce",
    id: "admin.commerce.dispatch",
    packageName: "@sdkwork/order-pc-admin-dispatch",
    path: "/admin/dispatch",
    permissionHint: "commerce.dispatch.tasks.read",
    screen: "dispatch",
    surface: "backend-admin",
    title: "派单运营台",
    titleKey: "adminDispatch.routes.dispatch.title",
  },
] as const satisfies readonly SdkworkOrderPcRouteContribution[];
