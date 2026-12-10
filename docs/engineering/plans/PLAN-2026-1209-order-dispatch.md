# 订单派单 / 抢单能力完整设计方案（评审稿）

Status: draft v2（待审核，未实施）
Owner: SDKWork order capability
Application: order
Domain: commerce
Updated: 2026-12-10
Specs: REQUIREMENTS_SPEC.md、DOCUMENTATION_SPEC.md、API_SPEC.md、PAGINATION_SPEC.md、DATABASE_SPEC.md、FRONTEND_SPEC.md

> 阅读说明
>
> 1. 本文只是方案设计，**没有修改任何代码、OpenAPI、迁移或客户端**；文中"新增/改为/将"都是审核通过后的实施动作。
> 2. 方案以滴滴、Uber 的"支付后把订单分配给服务者"为参照，但落地对象是 **sdkwork-order 现有的 commerce_order 订单体系**，优先覆盖同城跑腿、即时配送、上门服务等固定价服务；网约车计价、人车证合规、动态调价不在本期。
> 3. 第 14 节列出 12 个必须由你拍板的问题；第 4、8 节是最需要重点审核的表结构与路由命名。
>
> **v2 修订记录（2026-12-10，对照当前代码核验后修正）**
>
> 1. §5.5 结算接法写实：`LocalServiceNotifyHandler` 捕获 `DispatchTaskStore`、在 service-host 组装 composed registry；审计全部 `default_payment_notify_handler_registry()` 生产调用点（见 §5.5），不改 `OwnerOrderSettlementPorts` 结构体。
> 2. §3.4 写明 `delivered/completed` 时由 dispatch 事务回写 `commerce_order.status/fulfillment_status`。
> 3. §5.6 容量改为"锁 worker 行 + 计数活跃任务"的可执行并发规则，不依赖易漂移的计数器列。
> 4. §7.3 收益结算写实：争议期后经 `AccountValueLedgerPort` 以 `Credit + cash asset` 入账服务者账户，再走既有 `cash_withdrawal`；打款执行器仍 fail-closed。
> 5. §8.2 补服务者入驻入口 `POST dispatch_workers/me/apply`；验收可带评分（Q12）。
> 6. §2.6 补预约单发布时间规则（MVP 只做即时单，预约单到窗前保持 `pending`）。
> 7. §3.6 补 `demand_claim` 交接守卫：订单已被 awarded claim 关联（`order_id`）时拒绝建 task。
> 8. §5.5 补证据：库存预留只认 `physical/physical_shipment`（`physical_inventory_lines_postgres`），`local_service` 天然不预留库存、不建 shipment。

## 0. 一页结论

| 编号 | 决策点 | 结论 | 理由 |
| --- | --- | --- | --- |
| D1 | 能力落点 | 在 `sdkwork-order` 内新增 **dispatch 子域**，不新建独立 capability | 派单只决定"谁履约"，订单才是商业与资金锚点；独立 capability 会反向依赖订单履约与退款，造成依赖倒置 |
| D2 | 订单状态 | **不改** `commerce_order.status` 的语义；新增 `commerce_order.dispatch_status` 对外只读投影列（由 dispatch 事务写入），权威状态在 `commerce_dispatch_task` | `status` 是资金/商业语义，混入"待派单/待接单"会让对账和过期清扫出现不可查询的中间态 |
| D3 | 模式建模 | 指派（assign）、抢单（grab）、自动派单（auto）统一为 **task + offer** 模型；MVP 实现 assign + grab，auto 留到二期 | 三种模式的差异只在"谁收到邀约、按什么顺序"，赢家仲裁与状态机可以完全共用 |
| D4 | 业务前提 | MVP 采用 **固定价、先支付后派单**；距离计价、预授权后付、动态调价二期 | 现有链路是"支付确认驱动履约"，固定价可复用 checkout / 支付 / 退款，不触碰支付核心 |
| D5 | 单赢家 | 仲裁点是 **task 单行的条件 UPDATE + 部分唯一索引**，不在 offer 行上仲裁 | 用 offer 仲裁时，两个服务者各接一条不同 offer 会双成功；task 行锁天然是唯一仲裁器 |
| D6 | 超时重派 | 复用 `expiration.rs` 的内嵌 scheduler 模式：`FOR UPDATE SKIP LOCKED` + `round_no` 乐观并发 + 最多 `max_rounds` 轮 | 仓库已有成熟的过期扫描与幂等事件模式，无需引入新中间件 |
| D7 | 取消退款 | 复用现有 `refund_request` 能力；**接单前**取消自动全额退，**接单后**走运营/仲裁，禁止静默退款 | 资金动作必须留在订单/退款域，派单子域不直接调用支付 |
| D8 | 结算 | 订单支付即完成收款；服务者收益单独记账，争议期后经 `AccountValueLedgerPort`（`Credit` + `cash` 资产）入账服务者账户，再走既有 `cash_withdrawal`；真实打款仍受 `PaymentPayoutExecutorPort` 当前 **fail-closed** 限制 | 仓库明确 payout 没有具体执行器，方案不能假设"平台能自动打款给骑手"；但账户入账不需要新执行器 |
| D9 | 供给数据 | 用 `DispatchSupplyPort` 抽象候选与在线状态；MVP 内置 `commerce_dispatch_worker` 注册表，规模化后迁独立供给域 / Redis / PostGIS | 服务者资质、位置、评分不在 order 域内；先用端口隔离，避免派单强耦合供给系统 |
| D10 | 与 demand_claim 关系 | 两者是**不同语义**：`demand_claim` 是支付前企业需求投标，dispatch 是支付后履约承接；本期不改 demand_claim，按订单 subject 做 one-of 隔离 | 两套"赢家"索引若同时生效会产生双赢家；先隔离，再评估收敛 |

**一句话方案**：支付成功后为服务类订单创建一张 `commerce_dispatch_task`；任务以"指派单条邀约 / 抢单大厅 / 自动逐轮邀约"三种方式寻找服务者；任何人接单都通过一条带 `WHERE status='offering'` 的条件 UPDATE 完成任务行仲裁，赢家写接单记录与事件；接单后走 `arrived → in_service → delivered → completed` 履约，完成时生成服务者收益并推进订单；超时由内嵌 scheduler 自动重派，轮次耗尽转人工或退款。

## 1. 现状与差距

### 1.1 现有订单链路

```text
checkout session / recharge / membership
  -> commerce_order (pending_payment)
  -> 支付成功 webhook / payment_confirmations
  -> mark_owner_order_payment_succeeded (paid)
  -> PaymentNotifyHandlerRegistry 按 subject 分流履约
  -> fulfillment_status：由 subject handler 返回并落库（fulfilled / processing / ...）
  -> 发货、收货、售后、退款
```

已具备、可直接复用的能力：

| 能力 | 现状 | 对派单的价值 |
| --- | --- | --- |
| 订单创建 | checkout、recharge、membership 多入口 | 服务订单可复用固定价 SKU 的 checkout |
| 支付确认 | webhook + 补偿 worker + 手工重放 | 支付成功是创建派单任务的唯一可靠触发点 |
| 条件更新 + 事件表 | `demand_claim` 已用 `WHERE status = expected` + 追加事件 | 抢单仲裁、状态机、审计直接沿用 |
| 过期 scheduler | `sdkwork-order-service-host/src/expiration.rs` | 超时重派的调度骨架 |
| 退款 | `commerce_order_refund_request` + backend 审核执行 | 取消/无人接单的资金出口 |
| 分页/信封/幂等 | `SdkWorkApiResponse`、`SdkWorkListQuery`、`Idempotency-Key` | 新 API 必须遵守的硬约束 |
| 表/迁移规范 | `commerce_` 前缀、TIMESTAMPTZ、NUMERIC(20,0)、`database/contract/*` | 新表必须对齐 |

### 1.2 已有 `demand_claim` 是什么

`commerce_demand_claim` 是 **支付前** 的企业需求投标：

- 需求由 company 域发布，服务者提交报价与方案，publisher 评标授予；
- 授予后才把 claim 交接为 `commerce_order`（当前阶段 `order_id/order_no` 预留）；
- 一套需求只能有一个 awarded claim，靠 `uq_commerce_demand_claim_awarded_demand` 保证。

它解决的是"**谁中标**"，不是"**已付款的订单派给谁**"。本方案的 dispatch 是支付后的履约分配，二者不能共用一张表，也不能同时对一个业务对象开放。

### 1.3 能力差距

| 能力 | 现状 | 缺口 |
| --- | --- | --- |
| 服务者/骑手身份 | 无 | 需要 worker 注册、审核、在线状态、接单容量 |
| 派单任务 | 无 | 需要 task、offer、event、policy |
| 抢单大厅 | 无 | 需要按租户/区域/品类/距离筛选的可抢列表 |
| 单赢家并发 | 无 | 需要条件 UPDATE + 唯一索引 + 冲突语义 |
| 超时重派 | 无 | 需要轮次、TTL、扩半径、转人工 |
| 履约里程碑 | 只有发货/收货 | 需要到达、开始服务、交付凭证、验收、返工 |
| 服务者收益 | 无 | 需要佣金快照、收益记账、争议冻结 |
| 位置能力 | 无 | 需要经纬度、geohash、距离排序 |

## 2. 产品方案

### 2.1 角色

| 角色 | 身份来源 | 能做什么 |
| --- | --- | --- |
| 下单人（requester） | 订单 `owner_user_id` 的登录主体 | 查看派单进度、取消（受状态限制）、验收/返工、评价 |
| 服务者（worker） | `commerce_dispatch_worker.user_id`，状态 `active` | 上线/下线、上报位置、看大厅、抢单、接受指派、到达、开始、交付、放弃 |
| 服务商组织（provider org） | `commerce_dispatch_worker.organization_id` | 二期：组织接单池、成员派单、分账 |
| 平台运营（operator） | backend API + 权限 | 监控积压、人工指派/改派、取消、审核服务者、处理争议、配置策略 |

> 命名提示：仓库里 `provider` 已大量表示"支付渠道"。本文服务者统一用 **worker**，接口路径用 `dispatch_workers`，避免与 payment provider 混淆。

### 2.2 范围与非目标

**本期范围（MVP）**

- 固定价服务订单支付成功后自动创建派单任务；
- 定向指派（指定某个服务者/熟客）与开放抢单（大厅先到先得）；
- 一单一服务者（不允许拼单/多段）；
- 超时未接单自动重派、轮次耗尽转人工；
- 接单前取消全额退款；接单后取消只允许运营介入；
- 服务者接单、到达、开始、交付、下单人验收/返工；
- 运营后台：任务列表、人工指派/改派、取消、服务者审核、策略配置；
- 服务者收益记账（平台代收、争议期 T+7 后可结算），提现走既有提现入口。

**非目标（本期不做）**

- 距离/时长动态计价、峰时加价、预授权后付；
- 网约车的人车证、计价器、行程轨迹合规；
- 多段履约（取件+送件分离）、拼单、顺路单；
- 服务者自动打款（payout executor 未就绪）；
- 保险、保证金、信用付；
- 跨租户共享运力池；
- 改造 `demand_claim` 的状态机。

### 2.3 三种派单模式

| 模式 | 创建时的动作 | offer 记录 | 谁可以接 | 适用 | MVP |
| --- | --- | --- | --- | --- | --- |
| `assign` 定向指派 | 指定唯一 worker，生成 1 条 `offered` | 1 条 push offer | 仅被指派者 | 熟客复购、VIP、企业固定供应商 | 是 |
| `grab` 开放抢单 | 不指定，任务进入大厅 | 抢中后补 1 条 `accepted` 记录 | 大厅内符合条件者 | 跑腿、即时配送、标准上门服务 | 是 |
| `auto` 自动派单 | 按策略排序候选，逐轮生成 push offer | 每轮 1..N 条 `offered` | 收到邀约者 | 高峰调度、SLA 单、抢单兜底 | 二期 |

**降级链**（策略可配，默认按此执行）：

```text
assign（TTL 内未接） -> grab（开放大厅） -> auto（抢单轮次耗尽后，二期） -> 人工指派 -> 退款/改约
```

一单同一时刻只有一种模式；模式切换写 `task.mode` 与事件，不删除历史 offer。

下单时可在服务快照里指定 `preferredWorkerId`（熟客、VIP、企业固定供应商）：有值时任务以 `assign` 创建，只邀约该服务者；无值时按 policy 的 `default_mode` 创建（默认 `grab`）。服务者不能是下单人本人。

### 2.4 主流程

```mermaid
sequenceDiagram
    participant U as 下单人
    participant O as Order
    participant P as Payment
    participant D as Dispatch
    participant W as 服务者
    U->>O: checkout + 支付
    O->>P: 创建支付
    P-->>O: 支付成功 webhook
    O->>D: 创建 dispatch_task（同事务/补偿）
    D->>D: status=offering，发布大厅或指定邀约
    W->>D: 抢单 / 接受指派（Idempotency-Key）
    D->>D: WHERE status='offering' 条件 UPDATE 仲裁
    D-->>W: 200 接单成功
    D-->>U: 派单状态推送/轮询
    W->>D: arrive -> start -> deliver（凭证）
    U->>D: complete（24h 未操作自动验收）
    D->>O: 订单 fulfilled/completed
    D->>D: 生成 earning（争议期内冻结）
```

### 2.5 页面清单

| 端 | 页面 | 要点 |
| --- | --- | --- |
| H5 / 小程序（下单人） | 等待接单页 | 倒计时、当前轮次/模式、取消按钮（受状态限制）、转人工入口 |
| H5 / 小程序（下单人） | 订单详情-派单卡 | 服务者昵称/评分/脱敏电话、实时状态、到达倒计时、改派/取消 |
| H5 / 小程序（下单人） | 交付验收页 | 凭证图片、验收/返工、评价 |
| Flutter（服务者） | 抢单大厅 | 地图+列表、距离/价格/品类、倒计时、刷新 |
| Flutter（服务者） | 我的任务 | 待接单/待上门/服务中/待交付/已完成 |
| Flutter（服务者） | 任务详情 | 导航、联系下单人（脱敏/虚拟号二期）、到达打卡、交付凭证、收益 |
| Flutter（服务者） | 收益 | 待结算/可提现/冻结、明细 |
| PC 运营 | 派单监控 | 积压、超时、轮次分布、区域热力、人工指派/改派/取消 |
| PC 运营 | 服务者管理 | 审核、停用、容量、评分、违规记录 |
| PC 运营 | 策略配置 | 模式、半径、TTL、轮次、佣金、取消规则 |

### 2.6 边界规则

| 场景 | 规则（MVP 默认值，均可按租户/品类配置） |
| --- | --- |
| 抢单无人接 | 每轮 TTL 300s，最多 5 轮；每轮扩半径 3km → 5km → 全城；耗尽置 `expired`，转人工/退款 |
| 指派未响应 | TTL 120s；超时后按降级链转抢单，原 offer 置 `expired` |
| 服务者拒单 | 定向可拒 1 次并立即转抢单，必须填原因；计入拒单率；当日在租户内连拒 3 次暂停派单 2h |
| 下单人取消 | `pending/offering` 免费全额退；`assigned` 后仅运营可取消，按规则收空驶费；`in_service` 后不可自助取消 |
| 服务者接单后放弃 | 允许 `release`，任务回 `reassigning` 并重新开放；记违规，影响信用分与派单权重 |
| 无人接单退款 | 任务 `expired` 后创建退款请求（复用 `refund_request`），通知下单人；是否自动审批见 Q7 |
| 服务中取消 | 双方不可自助取消，转客服/运营仲裁；按完成进度比例结算（二期规则引擎，MVP 人工） |
| 爽约 | 服务者未到达且无报备：全额退 + 扣信用；下单人爽约：收空驶费（二期） |
| 重复抢单 | 同一 worker 对同一 task 同一轮只允许一条 offer（跨轮可再邀约）；抢输返回 409，客户端刷新大厅，不回滚本地订单状态 |
| 预约单 | MVP 只做即时单（`scheduled_at` 为空或已到窗）：支付成功即发布。预约单（`scheduled_at` 在未来）保持 `pending`，scheduler 在 `scheduled_at - lead_seconds`（policy 配置，默认 30min）进入 `offering`；MVP 不支持"提前数天挂大厅" |
| 跨区 | 超出服务半径不可见；下单人显式允许跨区时加价（二期） |
| 交付争议 | 完成后 7 天争议期，收益 `frozen`；运营 48h 内仲裁，超时自动解冻 |
| 支付后迟到 | 沿用现有"终态订单迟到支付"策略，不重新打开派单 |

### 2.7 指标

| 指标 | 目标（MVP） |
| --- | --- |
| 派单成功率（支付后 15 分钟内被接单） | ≥ 95% |
| 接单时长 P50 / P90 | P50 ≤ 60s，P90 ≤ 5min |
| 准时到达率 | ≥ 92% |
| 取消率（含无人接单退款） | ≤ 5% |
| 履约争议率 | ≤ 1% |
| 抢单冲突率（409 / 抢单请求） | 观测项，突增告警 |
| 支付成功到任务创建成功的补偿时延 | ≤ 5min |

## 3. 领域设计

### 3.1 聚合边界

```text
commerce_order（商业与资金事实）
  └── commerce_dispatch_task（1 单 1 个任务；派单聚合根）
        ├── commerce_dispatch_offer（邀约/接单记录）
        ├── commerce_dispatch_event（只追加时间线）
        └── commerce_dispatch_earning（完成后收益，1 任务 1 条）

commerce_dispatch_worker（服务者注册与在线状态，MVP 内置；对外由 SupplyPort 抽象）
commerce_dispatch_policy（按租户/组织/品类的派单策略）
```

**归属**：task、offer、event、earning、policy 全部由 order 拥有；服务者的资质、实时位置、评分、黑名单属于供给域，order 只保存**候选快照与决策结果**。

### 3.2 task 状态机

```mermaid
stateDiagram-v2
    [*] --> pending: 支付成功/运营建单
    pending --> offering: 发布邀约或进入大厅
    offering --> assigned: 服务者接单（条件 UPDATE 成功）
    assigned --> arrived: 到达打卡
    assigned --> reassigning: 服务者 release / 超时未到
    arrived --> in_service: 开始服务/取件
    arrived --> reassigning: 异常无法服务
    in_service --> delivered: 提交交付凭证
    delivered --> completed: 下单人验收 / 24h 自动验收
    delivered --> in_service: 返工
    completed --> settled: 收益可结算
    offering --> expired: 轮次耗尽无人接单
    reassigning --> offering: 重新开放
    pending --> cancelled: 取消
    offering --> cancelled: 取消
    assigned --> cancelled: 运营取消
    expired --> offering: 运营重新派单
    cancelled --> [*]
    settled --> [*]
```

| 状态 | 含义 | 允许进入方式 |
| --- | --- | --- |
| `pending` | 任务已建，尚未发布 | 支付成功 handler / 运营建单 |
| `offering` | 正在邀约或大厅可抢 | 发布、重派、release 后重开 |
| `assigned` | 已接单，服务者未到达 | 条件 UPDATE 成功 |
| `arrived` | 已到达 | 服务者到达打卡（可做围栏校验） |
| `in_service` | 服务中 | 服务者开始 |
| `delivered` | 已交付，待验收 | 服务者提交凭证 |
| `completed` | 验收通过 | 下单人验收 / 24h 自动 |
| `settled` | 收益结算完成 | 结算任务/定时器 |
| `reassigning` | 改派中（短暂中间态） | release、超时、运营改派 |
| `cancelled` | 已取消 | 下单人/运营 |
| `expired` | 轮次耗尽/无人接单 | scheduler；运营可重新打开 |

终态：`cancelled`、`settled`。`expired` 可被运营重新打开（同一任务，重新计数轮次；已进入退款流程的除外）。`completed` 不可回退，返工只允许在 `delivered`。

### 3.3 offer 状态机

| 状态 | 含义 |
| --- | --- |
| `offered` | 已发出，等待响应 |
| `accepted` | 已接受（task 进入 assigned） |
| `declined` | 服务者拒绝 |
| `expired` | TTL 到期未响应 |
| `revoked` | 运营/系统撤回 |

约束：`UNIQUE (tenant_id, task_id, worker_id, round_no)`；`UNIQUE (tenant_id, task_id) WHERE status='accepted'`（兜底单赢家）。

### 3.4 订单状态投影

新增 `commerce_order.dispatch_status TEXT`，与 task 状态在同一事务内更新；**`commerce_order.status` 不动**：

| 时点 | order.status | order.fulfillment_status | order.dispatch_status |
| --- | --- | --- | --- |
| 支付成功 | `paid` | 不写新值（保持原值/`unfulfilled`） | `pending` |
| 派发中 | `paid` | 不变 | `offering` |
| 已接单 | `paid` | 不变 | `assigned` |
| 服务中 | `paid` | 不变 | `in_service` |
| 已交付 | `fulfilled` | `fulfilled` | `delivered` |
| 验收完成 | `completed` | `fulfilled` | `completed` |

回写责任（v2 写实）：`delivered` 由服务者 `deliver` 动作在 task 事务内同写 `commerce_order.status/fulfillment_status`；`completed` 由下单人 `complete`（或 24h 自动验收 scheduler）同写。`order.status` 的合法值域由 0034 的 CHECK 约束保证（`paid/fulfilled/completed` 均已在白名单内）；`dispatch_status` 投影失败即整事务回滚，不允许出现 task 与订单状态漂移。
| 取消/无人接单 | 保持 `paid`（退款成功后由退款链路推进） | 不变 | `cancelled` / `expired` |

> 注意：`0034_order_status_enum_constraints.up.sql` 对 `commerce_order.fulfillment_status` 有 CHECK 白名单。本方案不新增该列的枚举值，只在新列 `dispatch_status` 上新增 CHECK 约束，避免改动既有约束。

### 3.5 不变量

1. 一个订单生命周期内只有一个 dispatch task；过期可由运营重开同一任务，取消则订单终止，不新建任务。
2. 一个 task 同一时刻最多一个 `accepted` offer / 一个 `assigned_worker_id`。
3. 只有 `status='offering'` 且 `offer_expires_at > now` 的 task 可以被接单。
4. 每次状态迁移必须追加一条 `commerce_dispatch_event`，且事件幂等键唯一。
5. 金额快照不可变：`amount_minor`、`platform_fee_minor`、`worker_earning_minor`、`commission_rate_bp` 在任务创建时冻结。
6. 服务者不能接自己下的单；同一 worker 不能同时超过 `capacity` 个活跃任务。
7. 订单 `owner_user_id` 只能查看/操作自己的任务；worker 只能操作分配给自己的任务；运营按权限操作。
8. 所有时间以 UTC 存储，wire 用 RFC 3339；所有金额以 minor unit 存储，wire 用十进制字符串。

### 3.6 与 `demand_claim` 的 one-of 规则

- 订单 `subject='local_service'` 走 dispatch。当前代码中 awarded claim 的交接以 `commerce_demand_claim.order_id` 预留字段表示、尚无 claim→order 的写入路径（已核查：service 层无对应代码），因此本期以"守卫查询"隔离：建 task 前若存在 `order_id = 本单 AND status IN ('accepted','in_delivery','delivered','completed')` 的 awarded claim，拒绝建 task 并告警（fail-closed）。若未来交接路径落地，同样适用此守卫。
- 一个 company demand 不允许同时存在 `accepted` claim 和开放中的 dispatch task；近期先靠 subject + 上述守卫隔离，长期在 company 域加互斥校验。
- 若未来把 claim 收敛为 dispatch 的 `mode='bid'`，必须单独出 ADR 与数据迁移，不在本期。

## 4. 数据模型

### 4.1 表清单

| 表 | 用途 | 量级预估 |
| --- | --- | --- |
| `commerce_dispatch_task` | 派单聚合根，1 订单 1 任务（生命周期内唯一） | 与订单同量级 |
| `commerce_dispatch_offer` | 邀约与接单记录 | 每任务 1~N 条 |
| `commerce_dispatch_event` | 只追加时间线 | 每任务 5~20 条 |
| `commerce_dispatch_worker` | 服务者注册、在线、位置、容量 | 万级 |
| `commerce_dispatch_policy` | 租户/组织/品类策略 | 百级 |
| `commerce_dispatch_earning` | 服务者收益与结算状态 | 每完成任务 1 条 |

### 4.2 `commerce_dispatch_task`

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `id` | TEXT PK | 应用生成 id |
| `tenant_id` / `organization_id` | TEXT | 租户/组织；`organization_id` 默认 `'0'` |
| `dispatch_no` | TEXT | `DP` + 时间戳 + 短 id |
| `order_id` / `order_no` | TEXT | 关联订单（快照单号） |
| `source` | TEXT | `order` / `demand_claim` / `manual` |
| `service_type` | TEXT | `errand` / `delivery` / `home_service` / `installation` / `repair` / `cleaning`，可扩展 token |
| `mode` | TEXT | `assign` / `grab` / `auto` |
| `status` | TEXT | 见 3.2 |
| `priority` | INT | 越大越优先 |
| `requester_user_id` / `requester_org_id` | TEXT | 下单人/组织 |
| `pickup_address` / `pickup_contact_name` / `pickup_contact_phone` | TEXT | 取件/上门信息；电话接口层脱敏 |
| `pickup_lat` / `pickup_lng` | NUMERIC(9,6) | 取件坐标 |
| `pickup_geohash` | TEXT | geohash 前缀，用于大厅粗筛 |
| `dropoff_address` / `dropoff_lat` / `dropoff_lng` / `dropoff_geohash` | TEXT/NUMERIC | 送达信息，可空 |
| `distance_meters` / `estimated_duration_minutes` | INT | 快照 |
| `scheduled_at` / `service_deadline_at` | TIMESTAMPTZ | 预约时间/最晚完成 |
| `goods_note` | TEXT | 物品/服务说明 |
| `amount_minor` | NUMERIC(20,0) | 订单实付金额（minor） |
| `currency` | TEXT | 默认 `CNY` |
| `platform_fee_minor` | NUMERIC(20,0) | 平台佣金 |
| `worker_earning_minor` | NUMERIC(20,0) | 服务者收益 |
| `commission_rate_bp` | INT | 佣金比例（basis point） |
| `policy_snapshot_json` | TEXT | 创建时冻结的策略快照 |
| `round_no` / `max_rounds` | INT | 当前轮次/最大轮次 |
| `offer_ttl_seconds` | INT | 当前轮 TTL（秒） |
| `offer_expires_at` | TIMESTAMPTZ | 当前轮到期时间 |
| `assigned_worker_id` / `assigned_worker_org_id` / `assigned_offer_id` | TEXT | 赢家 |
| `accepted_at` / `arrived_at` / `started_at` / `delivered_at` / `completed_at` / `settled_at` / `cancelled_at` | TIMESTAMPTZ | 里程碑 |
| `cancel_reason` / `cancel_actor` | TEXT | 取消审计 |
| `delivery_note` / `delivery_attachment_urls` | TEXT | 交付凭证（JSON 数组） |
| `version` | BIGINT | 乐观并发 |
| `request_no` / `idempotency_key` | TEXT | 创建幂等 |
| `created_at` / `updated_at` | TIMESTAMPTZ | 审计 |

### 4.3 `commerce_dispatch_offer` / `commerce_dispatch_event`

**offer**

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `id` / `tenant_id` / `task_id` | TEXT | 主键与归属 |
| `offer_no` | TEXT | 人类可读编号 |
| `round_no` | INT | 轮次 |
| `worker_id` / `worker_org_id` | TEXT | 服务者/组织 |
| `channel` | TEXT | `push` / `hall` |
| `status` | TEXT | 3.3 |
| `score` | NUMERIC(6,2) | 排序分（审计用） |
| `score_breakdown_json` | TEXT | 分项明细 |
| `expires_at` / `responded_at` | TIMESTAMPTZ | TTL/响应 |
| `idempotency_key` | TEXT | 接单幂等 |
| `created_at` / `updated_at` | TIMESTAMPTZ | 审计 |

**event**（对齐 `commerce_demand_claim_event`）

`id, tenant_id, task_id, event_no, event_type, from_status, to_status, actor_type, actor_id, message, payload_json, request_id, idempotency_key, created_at`

`actor_type`：`requester` / `worker` / `operator` / `system`。

### 4.4 `commerce_dispatch_worker` / `_policy` / `_earning`

**worker**（MVP 内置；后续由供给域替换）

| 列 | 说明 |
| --- | --- |
| `id, tenant_id, user_id, organization_id, worker_no` | 身份 |
| `status` | `pending` / `active` / `suspended` |
| `service_types TEXT[]` / `service_area_codes TEXT[]` | 资质与区域 |
| `rating NUMERIC(3,2)` / `completed_count` / `cancel_count` / `acceptance_rate` / `on_time_rate` | 质量 |
| `credit_score INT` / `capacity INT` / `active_task_count INT` | 风控与容量 |
| `online_status` / `last_lat` / `last_lng` / `last_geohash` / `last_heartbeat_at` | 在线与位置 |
| `verified_at` / `created_at` / `updated_at` | 审核与审计 |

唯一键：`(tenant_id, user_id)`。

**policy**

`id, tenant_id, organization_id, service_type, default_mode, radius_meters, max_rounds, offer_ttl_seconds, assign_ttl_seconds, auto_assign_enabled, commission_rate_bp, min_credit_score, max_concurrent_tasks, cancellation_rule_json, status, version, created_at, updated_at`

唯一键：`(tenant_id, COALESCE(organization_id,'0'), service_type)`。

**earning**

`id, tenant_id, task_id, order_id, worker_id, worker_org_id, gross_amount_minor, platform_fee_minor, net_amount_minor, currency, status(pending|available|frozen|settled|reversed), available_at, dispute_deadline_at, settled_at, account_entry_id, created_at, updated_at`

唯一键：`(tenant_id, task_id, worker_id)`。

### 4.5 关键索引与约束

```sql
-- 一订单一任务（生命周期内唯一；重开用同一任务）
CREATE UNIQUE INDEX uk_dispatch_task_order
    ON commerce_dispatch_task(tenant_id, order_id);

CREATE UNIQUE INDEX uk_dispatch_task_no
    ON commerce_dispatch_task(tenant_id, dispatch_no);

CREATE UNIQUE INDEX uk_dispatch_task_create_idem
    ON commerce_dispatch_task(tenant_id, idempotency_key);

-- 大厅：按租户/状态/品类/区域粗筛
CREATE INDEX idx_dispatch_task_hall
    ON commerce_dispatch_task(tenant_id, service_type, pickup_geohash, offer_expires_at, id)
    WHERE status = 'offering';

CREATE INDEX idx_dispatch_task_worker
    ON commerce_dispatch_task(tenant_id, assigned_worker_id, status, updated_at DESC);

CREATE INDEX idx_dispatch_task_requester
    ON commerce_dispatch_task(tenant_id, requester_user_id, status, updated_at DESC);

CREATE INDEX idx_dispatch_task_expiry
    ON commerce_dispatch_task(tenant_id, offer_expires_at)
    WHERE status = 'offering';

-- 单赢家兜底
CREATE UNIQUE INDEX uk_dispatch_offer_accepted_task
    ON commerce_dispatch_offer(tenant_id, task_id)
    WHERE status = 'accepted';

CREATE UNIQUE INDEX uk_dispatch_offer_task_worker_round
    ON commerce_dispatch_offer(tenant_id, task_id, worker_id, round_no);

CREATE UNIQUE INDEX uk_dispatch_event_idem
    ON commerce_dispatch_event(tenant_id, idempotency_key);
```

### 4.6 迁移与契约

- 新增 `database/migrations/postgres/0035_dispatch_tasks.up.sql`（当前最新为 `0034`），按仓库基线折叠流程同步 `database/ddl/baseline/postgres/0001_order_baseline.sql`。
- 同步 `database/contract/table-registry.json` 与 `database/contract/schema.yaml`。
- 同步 `database/migrations/postgres/metadata.json`（按实际 `reversible`/`transactional`/lock/backfill/recovery 填写）。
- 新增投影列与约束：

```sql
ALTER TABLE commerce_order ADD COLUMN IF NOT EXISTS dispatch_status TEXT;
ALTER TABLE commerce_order ADD CONSTRAINT ck_commerce_order_dispatch_status
    CHECK (dispatch_status IS NULL OR dispatch_status IN (
        'pending','offering','assigned','arrived','in_service','delivered',
        'completed','settled','reassigning','cancelled','expired'
    )) NOT VALID;
ALTER TABLE commerce_order VALIDATE CONSTRAINT ck_commerce_order_dispatch_status;
CREATE INDEX IF NOT EXISTS idx_order_dispatch_status
    ON commerce_order(tenant_id, dispatch_status, updated_at DESC);
```

- 迁移必须可重复执行（`IF NOT EXISTS`），失败前滚不破坏历史行。

### 4.7 规范对齐（硬约束）

| 规范 | 要求 |
| --- | --- |
| 表前缀 | 全部 `commerce_` |
| 时间 | 存储 `TIMESTAMPTZ`；写入 `CAST($n AS TIMESTAMPTZ)`；读取 `TO_CHAR(... AT TIME ZONE 'UTC', ...)` |
| 金额 | `NUMERIC(20,0)` 存 minor unit；wire 用十进制字符串，禁止 float |
| id | wire 上 `int64` 一律字符串（`type: string, format: int64` + `x-sdkwork-int64-string`） |
| 分页 | `SdkWorkListQuery` / `page`+`page_size`，默认 20，最大 200，SQL 级 LIMIT/OFFSET |
| 响应 | 成功 `{code:0,data,traceId}`；错误 `ProblemDetail` + 数字 code + traceId |
| 幂等 | 写命令收 `Idempotency-Key`，服务端计算指纹；重复键不同命令返回 409 |

## 5. 并发与一致性

### 5.1 抢单：单赢家仲裁

```sql
UPDATE commerce_dispatch_task
SET status = 'assigned',
    assigned_worker_id = $3,
    assigned_at = $4::timestamptz,
    offer_expires_at = NULL,
    version = version + 1,
    updated_at = $4::timestamptz
WHERE tenant_id = $1
  AND id = $2
  AND status = 'offering'
  AND assigned_worker_id IS NULL
  AND offer_expires_at > $4::timestamptz
RETURNING id, order_id, round_no, mode;
```

- `rows_affected = 1`：赢家。同一事务内插入 `channel='hall'`、`status='accepted'` 的 offer、写 `dispatch.assigned` 事件、更新 `commerce_order.dispatch_status='assigned'`。
- `rows_affected = 0`：重新读取 task，区分"已被接单 / 已过期 / 已取消"，统一返回 HTTP 409 + `ProblemDetail`，客户端刷新大厅。
- 不在大厅上建"共享 offer 行"：所有抢单者只竞争 task 这一行，行锁就是仲裁器，避免额外热点。
- 服务者资格（active、品类、区域、容量、信用分）在同一事务前半段校验；资格不满足直接 403/409，不参与行锁竞争。

### 5.2 指派接受：两行锁序

```text
BEGIN
  SELECT id, status FROM commerce_dispatch_task
   WHERE tenant_id=$1 AND id=$2
   FOR UPDATE;                        -- 0 行或 status<>'offering' -> 409
  UPDATE commerce_dispatch_offer
     SET status='accepted', responded_at=now
   WHERE tenant_id=$1 AND task_id=$2 AND worker_id=$3
     AND status='offered' AND expires_at > now
   RETURNING id;                     -- 0 行 -> ROLLBACK + 409
  UPDATE commerce_dispatch_task
     SET status='assigned', assigned_worker_id=$3, assigned_offer_id=$4, ...
   WHERE tenant_id=$1 AND id=$2 AND status='offering'
     AND assigned_worker_id IS NULL;
  INSERT event; UPDATE order projection;
COMMIT
```

固定锁序 **task → offer**（抢单只锁 task，scheduler 也是先锁 task 再处理 offer）。这样 auto 模式同一轮多条 offer 被不同服务者接受时，大家先排队拿 task 行锁，第一个提交后其余 `SELECT ... FOR UPDATE` 重新读到 `status='assigned'` 并失败，不会出现"offer 已接受但任务已被别人接走"的半状态，也不会与超时重派互相死锁。

### 5.3 幂等

| 动作 | 幂等键 | 重复请求行为 |
| --- | --- | --- |
| 创建任务（支付成功） | `dispatch:create:{order_id}` | 返回已有任务，`reused=true` |
| 抢单/接受 | `Idempotency-Key` + `(task, worker)` | 同一 worker 重放返回已有 assigned 任务 |
| 到达/开始/交付 | `task:{id}:{action}` | 状态相同则返回当前任务，不重复写事件 |
| 取消/改派 | `task:{id}:{action}:{expectedStatus}` | 已终态返回 409，不重复退款 |

重复请求不允许产生第二条 offer、第二个事件、第二次退款。

### 5.4 超时重派 scheduler

内嵌 `sdkwork-order-service-host`，复用 `expiration.rs` 的启停、批量、租户过滤模式：

```sql
SELECT id, round_no, max_rounds
FROM commerce_dispatch_task
WHERE tenant_id = $1
  AND status = 'offering'
  AND offer_expires_at <= $2::timestamptz
ORDER BY offer_expires_at, id
LIMIT $3
FOR UPDATE SKIP LOCKED;
```

每个任务：

1. 当前轮 `offered` offer 全部置 `expired` 并写事件；
2. `round_no < max_rounds`：`round_no = round_no + 1`（`WHERE round_no = $expected` 乐观锁），按策略扩大半径/切换模式，重新发布；
3. 否则置 `expired`，写事件，通知下单人，按 Q7 决定退款；已创建退款的任务不可重开；
4. 任何一步失败只记录并留给下一 tick，任务不会卡死。

配置（新增环境变量，沿用现有命名风格）：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `SDKWORK_ORDER_DISPATCH_SCHEDULER_ENABLED` | `1` | 总开关 |
| `SDKWORK_ORDER_DISPATCH_SCHEDULER_INTERVAL_SECONDS` | `10` | tick 间隔，clamp 5..300 |
| `SDKWORK_ORDER_DISPATCH_SCHEDULER_BATCH_SIZE` | `200` | 每 tick 处理上限 |
| `SDKWORK_ORDER_DISPATCH_TENANT_ID` | 空 | 扫描租户过滤 |

### 5.5 支付成功 → 建派单任务

1. 新增 `OrderSubjectKind::LocalService`（`subject='local_service'`），同步改三处：`parse`、`business_type`（映射 `local_service`）、`is_fulfillment_implemented`（纳入，表示 order 拥有该履约流）。
2. 新增 `LocalServiceNotifyHandler`：**构造时捕获 `Arc<dyn DispatchTaskStore>`**（不给 `OwnerOrderSettlementPorts` 加字段——该结构体有十余个构造点，加字段会大面积改测试与 host）。支付成功时读取订单与 SKU/服务快照（`serviceType`、取送地址、联系人、预约时间必须齐全，缺失则 fail-closed 并告警），创建 task（`pending → offering`），写订单投影；handler outcome 的 `status='dispatch_pending'` 只是结算返回值，**不写入** `commerce_order.fulfillment_status` 列（0034 白名单无此值，写入即被 CHECK 拒绝）。
3. 注册方式（v2 写实）：新增 service-host 工厂 `order_payment_notify_registry(dispatch_store) = default_payment_notify_handler_registry().with(LocalServiceNotifyHandler)`，并审计全部生产调用点逐一替换——已核查的调用点：`sdkwork-order-service-host/src/compensation.rs`（补偿 worker）、`sdkwork-order-integration-payment/src/payment_compensation.rs`、app-api webhook router 与 backend `payment_confirmations` 的注入注册表（由 gateway 装配传入 composed registry）。仅测试代码可继续用 default registry。注意：若某部署路径漏注册，结算走 unknown-subject 兜底（`awaiting_external_fulfillment`）静默不建单——启动时必须断言 registry 可 resolve `local_service`，且补偿扫描（第 5 点）兜底发现未派单的 `local_service` paid 订单。
4. 任务创建与订单投影在同一 PostgreSQL 事务内完成；支付 webhook 重放由 `(tenant_id, order_id)` 唯一索引与幂等键吸收。
5. 补偿：扫描 `subject='local_service' AND status='paid'` 且（`dispatch_status IS NULL`，或 `dispatch_status='pending'` 已超过 2 分钟）的订单，5 分钟窗口补建/推进；幂等创建。
6. checkout 侧：服务 SKU 的 `fulfillment_type` 使用 `local_service`，订单 subject 由 `stable_checkout_order_subject` 解析为 `local_service`（已核查：`normalized_machine_subject` 接受该机器值）；**不预留库存、不创建 shipment** 的依据是 `physical_inventory_lines_postgres` 只认 `physical/physical_shipment`，`local_service` 天然不在预留集合内。服务字段（取送地址、联系人、预约时间）写入 SKU/服务快照，此扩展点需 Phase 0 spike 确认 merchandise 域快照字段（见 §12.1）。

### 5.6 防刷与容量

- 每 worker 抢单请求 10 次/分钟（网关/服务层限流），同一 worker 对同一 task 只允许 1 次抢单尝试；
- 每 worker 活跃任务数 ≤ `capacity`（默认 1，服务商成员可配 3~5）。执行方式（v2 写实）：抢单/接受事务内先 `SELECT ... FOR UPDATE` 锁 `commerce_dispatch_worker` 行，再 `COUNT` 该 worker 在 `assigned/arrived/in_service` 的任务数，超限拒绝。不维护易漂移的 `active_task_count` 计数器列（该列仅作冗余展示，由对账任务修复）；
- 连续拒单/接单后取消进入冷却与信用扣分；
- 黑名单、暂停状态、跨区、资质不符在资格校验阶段直接拒绝；
- 下单人不能抢自己的单；同一设备/同一用户多账号刷单由风控二期处理。

### 5.7 故障补偿

| 故障 | 后果 | 补偿 |
| --- | --- | --- |
| 支付成功但任务未建 | 订单已付款无人履约 | 5 分钟补偿扫描 + 运营告警 |
| 任务卡在 `reassigning` | 无服务者 | scheduler 超时后回 `offering` 或 `expired` |
| 事件写入失败 | 状态与时间线不一致 | 同一事务写事件；失败整体回滚 |
| 订单投影更新失败 | 订单列表状态旧 | 同一事务；另有修复任务按 task 重放投影 |
| 退款创建失败 | 用户未收到钱 | 退款请求保留 `failed`，运营重试；任务状态不回退 |

## 6. 策略与供给侧

### 6.1 候选过滤（硬条件）

1. `worker.status='active'` 且审核通过；
2. `service_type` 在资质列表；
3. 在线且心跳在 120s 内；
4. 位置在任务半径内（按 geohash 前缀粗筛 + Haversine 精算）；
5. `active_task_count < capacity`；
6. `credit_score >= policy.min_credit_score`；
7. 未被该下单人/该品类拉黑；
8. 与已有任务时间不冲突（预约单）。

### 6.2 排序权重（auto 模式，二期启用）

| 因子 | 权重 | 说明 |
| --- | --- | --- |
| 距离 | 40% | 越近越高 |
| 历史接单率 | 20% | 避免"派了不接" |
| 准时率 | 20% | 履约质量 |
| 评分 | 10% | 用户评价 |
| 当前负载 | 10% | 均衡分配 |

MVP 抢单模式不排序，只按大厅列表的距离/价格/时间排序；定向指派不计算分数。

### 6.3 抢单轮次的半径与 TTL

| 轮次 | 半径 | TTL | 动作 |
| --- | --- | --- | --- |
| 1 | 3km | 300s | 大厅可见 / 指派邀约 |
| 2 | 5km | 300s | 扩半径 |
| 3 | 全城 | 300s | 加急标红 |
| 4~5 | 全城 | 300s | 运营介入提醒 |
| 耗尽 | — | — | `expired` + 退款/改约 |

### 6.4 地理方案

- 存储 `NUMERIC(9,6)` 经纬度 + geohash 前缀（6~7 位）；
- 大厅查询用 geohash 邻域前缀集合（`= ANY($prefixes)`）走索引，再对候选集做 Haversine 精算与距离排序；
- MVP 不引入 PostGIS；若单城市任务量或轨迹查询成为瓶颈，三期评估 `geography(Point,4326)` + GiST（需 DATABASE_SPEC 批准扩展）；
- 位置心跳写库频率：MVP 单 worker 30s 一次；在线 worker 超过 1 万时迁移 Redis GEO，DB 只保留最后位置快照。

### 6.5 供给端口

```rust
#[async_trait]
pub trait DispatchSupplyPort: Send + Sync {
    async fn resolve_candidates(&self, request: CandidateRequest) -> Result<Vec<Candidate>, CommerceServiceError>;
    async fn load_worker(&self, tenant_id: &str, user_id: &str) -> Result<Option<WorkerSnapshot>, CommerceServiceError>;
    async fn reserve_capacity(&self, worker_id: &str, task_id: &str) -> Result<bool, CommerceServiceError>;
}
```

- MVP 由 `PostgresDispatchWorkerStore` 实现（读 `commerce_dispatch_worker`）；
- 规模化后替换为独立供给域 HTTP 适配器，order 只依赖端口与快照；
- 端口失败时 fail-closed：无法确认资格就不派单，不把订单交给不确定的人。

## 7. 资金与结算

### 7.1 金额快照

- 订单实付 `amount_minor` 在任务创建时冻结；
- `platform_fee_minor = round(amount_minor * commission_rate_bp / 10000)`，最低 0；
- `worker_earning_minor = amount_minor - platform_fee_minor`；
- 佣金比例来自 policy 快照，后续改策略不影响已创建任务；
- 退款按订单金额而不是收益金额执行，收益侧单独冲正。

### 7.2 取消/退款矩阵

| 阶段 | 下单人取消 | 服务者放弃 | 资金动作 |
| --- | --- | --- | --- |
| `pending` / `offering` | 允许，免费 | 不适用 | 全额退款（复用 refund_request） |
| `assigned`（未到达） | 仅运营/客服 | 允许，任务重派 | 按规则收空驶费；MVP 人工 |
| `arrived` | 仅运营/客服 | 需举证 | 按规则 |
| `in_service` | 不允许 | 不允许 | 走售后/仲裁 |
| `delivered` | 仅验收/返工 | 不适用 | 争议期内收益冻结 |
| `completed` | 走售后 | 不适用 | 按售后结论退款/冲正 |

> 明确不做"派单子域直接调支付退款"。所有退款必须创建 `commerce_order_refund_request` 并走现有审核/执行链路；系统自动退款是否允许，取决于退款中心能否由系统审批（Q7）。

### 7.3 收益与提现

| 状态 | 触发 | 说明 |
| --- | --- | --- |
| `pending` | 任务 `completed` | 争议期开始（默认 7 天） |
| `frozen` | 争议/售后发起 | 不可提现 |
| `available` | 争议期结束 | 可提现 |
| `settled` | 经 `AccountValueLedgerPort` 入账成功 | 记录 `account_entry_id`（ledger entry id） |
| `reversed` | 退款/仲裁冲正 | 负向流水（`Reversal` operation，幂等键关联原入账） |

**入账路径（v2 写实）**：争议期结束的 scheduler 结算任务对每条 `available` earning 发起 `AccountValueLedgerCommand{ operation: Credit, asset: Cash, owner_user_id: worker.user_id, amount: net_amount_minor, business_type: "dispatch_earning", resource_id: earning_id, idempotency_key: "dispatch-earning:{earning_id}" }`，成功后回写 earning `settled` 与 `account_entry_id`；失败保持 `available` 下一 tick 重试（幂等保证不重复入账）。对象是服务者**自己的现金账户**，与下单人无关。入账后服务者走既有 `cash_withdrawal`（`/app/v3/api/...` 提现申请 → backend 审核 → account hold）。

**关键约束**：仓库现有 `PaymentPayoutExecutorPort` 默认 fail-closed，`cash_withdrawal` 也没有真实打款执行器。因此 MVP 能做到"收益入账到账户 + 提现申请"，真实打款必须等支付能力提供 payout executor；方案不假设骑手能即时到账。UI 文案必须明确"到账时间以提现审核为准"，禁止承诺即时提现。

### 7.4 对账

- 每日对账：订单支付额 = 平台佣金 + 服务者收益 + 退款；
- `commerce_dispatch_earning` 与退款/冲正流水按 `task_id` 关联；
- 差异进入 `reconciliation_required` 人工处理，不自动改账。

## 8. API 设计

### 8.1 约定

- App 前缀 `/app/v3/api/orders`，Backend 前缀 `/backend/v3/api/orders`；
- 全部 `SdkWorkApiResponse`；列表 `data.items + data.pageInfo`；
- 写命令 `Idempotency-Key`；单资源 `data.item`；创建 `201`；删除 `204`；
- 租户/组织从凭证解析，客户端**不得**传 `tenantId`/`organizationId` 作为自身作用域；
- 所有 `int64` 字段 wire 为字符串；
- 金额 wire 用十进制字符串（如 `"12.00"`），内部 minor unit。

### 8.2 App API

| Method | Path | Operation | 角色 | 说明 |
| --- | --- | --- | --- | --- |
| GET | `/app/v3/api/orders/dispatch_tasks` | `dispatchTasks.list` | 下单人/服务者 | `role=requester` 或 `worker`、`status`、`status_group`、`order_id`、`page`、`page_size` |
| GET | `/app/v3/api/orders/dispatch_tasks/statistics` | `dispatchTasks.statistics.retrieve` | 下单人/服务者 | Tab 计数 |
| GET | `/app/v3/api/orders/dispatch_tasks/{taskId}` | `dispatchTasks.retrieve` | 相关方 | 详情（按角色裁剪字段） |
| GET | `/app/v3/api/orders/dispatch_tasks/{taskId}/events` | `dispatchTasks.events.list` | 相关方 | 时间线 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/grab` | `dispatchTasks.grab` | 服务者 | 大厅抢单 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/accept` | `dispatchTasks.accept` | 服务者 | 接受定向/自动邀约 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/decline` | `dispatchTasks.decline` | 服务者 | 拒绝邀约 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/arrive` | `dispatchTasks.arrive` | 服务者 | 到达打卡 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/start` | `dispatchTasks.start` | 服务者 | 开始服务/取件 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/deliver` | `dispatchTasks.deliver` | 服务者 | 提交交付凭证 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/complete` | `dispatchTasks.complete` | 下单人 | 验收；可带可选 `rating`（1~5）与评语，回写 worker 评分均值（Q12） |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/rework` | `dispatchTasks.rework` | 下单人 | 返工 |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/release` | `dispatchTasks.release` | 服务者 | 接单后放弃（重派） |
| POST | `/app/v3/api/orders/dispatch_tasks/{taskId}/cancel` | `dispatchTasks.cancel` | 下单人 | 受状态限制 |
| GET | `/app/v3/api/orders/dispatch_hall` | `dispatchHall.list` | 服务者 | 大厅列表（距离/品类/价格/时间） |
| GET | `/app/v3/api/orders/dispatch_hall/statistics` | `dispatchHall.statistics.retrieve` | 服务者 | 可抢数量/区域 |
| POST | `/app/v3/api/orders/dispatch_workers/me/apply` | `dispatchWorkers.apply` | 登录用户 | 入驻申请（`201`，创建 `pending` worker 记录，`(tenant_id,user_id)` 唯一；重复申请返回已有记录） |
| GET | `/app/v3/api/orders/dispatch_workers/me` | `dispatchWorkers.me.retrieve` | 服务者 | 我的资质/状态/容量 |
| PUT | `/app/v3/api/orders/dispatch_workers/me` | `dispatchWorkers.me.update` | 服务者 | 修改品类/区域 |
| POST | `/app/v3/api/orders/dispatch_workers/me/online` | `dispatchWorkers.me.online` | 服务者 | 上线 |
| POST | `/app/v3/api/orders/dispatch_workers/me/offline` | `dispatchWorkers.me.offline` | 服务者 | 下线 |
| PUT | `/app/v3/api/orders/dispatch_workers/me/location` | `dispatchWorkers.me.location.update` | 服务者 | 上报位置（限频） |
| GET | `/app/v3/api/orders/dispatch_earnings` | `dispatchEarnings.list` | 服务者 | 收益明细 |
| GET | `/app/v3/api/orders/dispatch_earnings/summary` | `dispatchEarnings.summary.retrieve` | 服务者 | 待结算/可提现/冻结 |

字段裁剪：

- 大厅列表**不返回**完整地址、联系人、电话；只给 `pickupArea`（约 500m 网格）、距离、价格、品类、截止时间；
- 接单成功后才返回完整地址与联系方式；电话默认脱敏，虚拟号二期；
- 下单人详情只返回服务者昵称、评分、完成单数、脱敏电话。

### 8.3 Backend API

| Method | Path | Operation | 权限 |
| --- | --- | --- | --- |
| GET | `/backend/v3/api/orders/dispatch_tasks` | `backend.dispatchTasks.list` | `commerce.dispatch.tasks.read` |
| GET | `/backend/v3/api/orders/dispatch_tasks/{taskId}` | `backend.dispatchTasks.retrieve` | 同上 |
| POST | `/backend/v3/api/orders/{orderId}/dispatch_tasks` | `backend.dispatchTasks.create` | `commerce.dispatch.tasks.manage`（支付成功未建单时补建） |
| POST | `/backend/v3/api/orders/dispatch_tasks/{taskId}/assign` | `backend.dispatchTasks.assign` | `commerce.dispatch.tasks.assign` |
| POST | `/backend/v3/api/orders/dispatch_tasks/{taskId}/reassign` | `backend.dispatchTasks.reassign` | 同上 |
| POST | `/backend/v3/api/orders/dispatch_tasks/{taskId}/reopen` | `backend.dispatchTasks.reopen` | `commerce.dispatch.tasks.manage`（仅 `expired` 重新派单） |
| POST | `/backend/v3/api/orders/dispatch_tasks/{taskId}/cancel` | `backend.dispatchTasks.cancel` | `commerce.dispatch.tasks.manage` |
| GET | `/backend/v3/api/orders/dispatch_workers` | `backend.dispatchWorkers.list` | `commerce.dispatch.workers.read` |
| POST | `/backend/v3/api/orders/dispatch_workers/{workerId}/approve` | `backend.dispatchWorkers.approve` | `commerce.dispatch.workers.manage` |
| POST | `/backend/v3/api/orders/dispatch_workers/{workerId}/suspend` | `backend.dispatchWorkers.suspend` | 同上 |
| GET | `/backend/v3/api/orders/dispatch_policies` | `backend.dispatchPolicies.list` | `commerce.dispatch.policies.read` |
| PUT | `/backend/v3/api/orders/dispatch_policies/{policyId}` | `backend.dispatchPolicies.update` | `commerce.dispatch.policies.manage` |
| GET | `/backend/v3/api/orders/dispatch_earnings` | `backend.dispatchEarnings.list` | `commerce.dispatch.earnings.read` |
| POST | `/backend/v3/api/orders/dispatch_earnings/{earningId}/settle` | `backend.dispatchEarnings.settle` | `commerce.dispatch.earnings.manage` |
| POST | `/backend/v3/api/orders/dispatch_earnings/{earningId}/freeze` | `backend.dispatchEarnings.freeze` | 同上 |

`backend.dispatchTasks.create` 对同一订单已存在任务时返回现有任务（幂等，不新建）；支付成功未建单的补建与运营重新派单分别走 `create` 与 `reopen`。

路径嵌套说明（与既有风格对齐）：创建走订单子资源 `POST /backend/v3/api/orders/{orderId}/dispatch_tasks`（与 `{orderId}/payment_confirmations`、app-api `demand_claims` 同风格）；任务级动作走 `/backend/v3/api/orders/dispatch_tasks/{taskId}/...` 静态段——与既有 `/app/v3/api/orders/demand_claims` 对 `/app/v3/api/orders/{orderId}` 的先例一致，静态段优先于参数段，路由与 manifest 须按此实现并加契约测试防冲突。

### 8.4 请求/响应示例

抢单成功（200）：

```json
{
  "code": 0,
  "data": {
    "item": {
      "id": "1790000000000000001",
      "dispatchNo": "DP20261209215111000001",
      "orderId": "1790000000000000000",
      "serviceType": "errand",
      "mode": "grab",
      "status": "assigned",
      "amount": "12.00",
      "currency": "CNY",
      "workerEarning": "10.80",
      "assignedWorkerId": "10086",
      "acceptedAt": "2026-12-09T13:51:11.000Z",
      "offerExpiresAt": null
    }
  },
  "traceId": "5f0c0f1e-..."
}
```

抢单失败（409）：

```json
{
  "type": "https://errors.sdkwork.com/conflict",
  "title": "Conflict",
  "status": 409,
  "code": 40901,
  "detail": "the dispatch task has already been accepted",
  "traceId": "5f0c0f1e-..."
}
```

> 数字错误码按 `API_SPEC.md` §15.3 的平台码段分配；上例 `40901` 仅为占位，实施时以平台错误码表为准。

### 8.5 错误与状态映射

| HTTP | 场景 | 客户端行为 |
| --- | --- | --- |
| 400 | 参数/分页非法 | 提示并修正 |
| 401 | 未登录 | 登录 |
| 403 | 非服务者/审核未通过/容量已满 | 引导认证或提示稍后再试 |
| 404 | 任务不存在或无权查看 | 返回列表 |
| 409 | 已被接单/状态已变/超出容量/重复接单 | 刷新大厅或详情，提示"已被接单" |
| 422 | 交付凭证缺失、地址缺失 | 表单提示 |
| 500 | 存储/事件失败 | 重试/客服 |

### 8.6 SDK 与契约生成

1. 更新 `apis/app-api/order/order-app-api.openapi.json` 与 `apis/backend-api/order/order-backend-api.openapi.json`；
2. 在 `crates/sdkwork-routes-order-app-api/src/http_route_manifest.rs`、`crates/sdkwork-routes-order-backend-api/src/http_route_manifest.rs` 注册路由；
3. 在 `crates/sdkwork-order-service/src/service/mod.rs` 的 contract 操作列表加入 `dispatchTasks.*` / `dispatchHall.*` / `dispatchWorkers.*` / `dispatchEarnings.*` / `backend.dispatch*`；
4. 通过 `sdkwork-sdk-generator` 重新生成 `sdks/sdkwork-order-app-sdk` 与 `sdks/sdkwork-order-backend-sdk`，**不手改 generated**；
5. 运行 `check-api-operation-patterns`、`check-api-response-envelope`、`check-pagination`、`check-app-sdk-consumer-imports`。

### 8.7 实时通道

| 阶段 | 方案 | 说明 |
| --- | --- | --- |
| MVP | 轮询 | 下单人等待页 2s，服务者大厅 5s，任务详情 3s；带 `updatedAt` 做增量 |
| 二期 | SSE / WebSocket | 新增 `GET .../dispatch_tasks/{taskId}/stream`，由网关或平台实时网关承载；仓库当前无 WS 基础设施，需单独立项 |
| 通知 | 订阅消息/短信/推送 | 接单、到达、取消、退款走现有通知能力；派单事件是通知的消费源，不在事务内发送 |

## 9. 客户端改造

| 端 | 新增/修改 | 说明 |
| --- | --- | --- |
| H5 `apps/sdkwork-order-h5` | 新增 `packages/sdkwork-order-h5-dispatch` | 下单人等待页、派单卡、验收页；复用 `@sdkwork/order-app-sdk`，组件不直接构造 SDK 客户端 |
| Flutter `apps/sdkwork-order-flutter-mobile` | 新增 `packages/sdkwork_order_flutter_mobile_dispatch` | 服务者大厅、任务详情、到达/交付、收益；Dart SDK/服务层按现有结构生成 |
| PC `apps/sdkwork-order-pc` | 新增 `packages/sdkwork-order-pc-admin-dispatch` | 运营监控、人工指派/改派、服务者审核、策略配置 |
| 小程序 `apps/sdkwork-order-mini-program` | 新增 `pages/dispatch/*` | 下单人状态页、验收；订阅消息提醒 |

前端约束：

- 业务组件 → service 层 → 注入的 SDK；禁止组件内拼 HTTP/鉴权头；
- 所有列表分页请求服务端页，不做客户端全量 `slice`；
- 倒计时使用服务端 `expiresAt`（UTC），不把服务端时间当本地墙钟；
- 抢单失败必须清空本地"可接"状态并刷新，不做乐观保留；
- 所有面向用户的文案走 i18n。

## 10. 安全、隐私与风控

| 项 | 措施 |
| --- | --- |
| 租户隔离 | 所有查询强制 `tenant_id` 来自凭证；禁止客户端传自身租户 |
| 身份 | 服务者必须 `active`；下单人必须是订单 owner；运营走 backend 权限 |
| 权限 | `commerce.dispatch.tasks.read/manage/assign`、`commerce.dispatch.workers.read/manage`、`commerce.dispatch.policies.read/manage`、`commerce.dispatch.earnings.read/manage` |
| PII | 接单前隐藏完整地址/电话；接单后按需展示；日志不打印手机号/坐标原文 |
| 位置 | 仅任务进行中采集；任务结束停止；保留期默认 90 天 |
| 防刷 | 抢单限频、容量上限、拒单冷却、信用分、黑名单 |
| 审计 | 每次状态迁移写事件；运营操作记录 actor、原因、before/after |
| 越权 | 统一 404 而不是 403，避免探测他人任务 |

## 11. 可观测性与运维

**指标**

- `dispatch_task_created_total{service_type,mode}`
- `dispatch_grab_success_total` / `dispatch_grab_conflict_total`
- `dispatch_time_to_accept_seconds`（histogram）
- `dispatch_unassigned_gauge{service_type}`
- `dispatch_redispatch_round_total{round}`
- `dispatch_expired_total{reason}`
- `dispatch_cancel_total{reason,actor}`
- `dispatch_earning_frozen_total`
- `dispatch_scheduler_lag_seconds`

**日志/tracing**：target `order.dispatch`，字段 `tenant_id`、`task_id`、`order_id`、`from_status`、`to_status`、`round_no`、`trace_id`。

**告警**

- 待接单任务 P90 > 5min 且数量 > 阈值；
- scheduler 超过 60s 未推进；
- 抢单冲突率 > 30%（热点任务/脚本刷单）；
- 支付成功 5min 内未建任务；
- 事件写入失败/退款创建失败。

**Runbook**：新增 `docs/runbooks/dispatch.md`，覆盖积压、卡单、错误指派、退款失败、scheduler 停摆。

## 12. 实施计划

### 12.1 阶段

| 阶段 | 周期 | 交付 |
| --- | --- | --- |
| Phase 0 决策与 spike | 3~5 天 | 确认 Q1~Q5；验证 geohash 大厅查询、固定价 SKU 携带服务快照、退款自动审批可行性 |
| Phase 1 MVP | 6~8 周 | 表/迁移、状态机、抢单+指派、大厅、任务流转、超时重派、接单前退款、运营后台、H5+Flutter 页面、SDK 重生成、测试 |
| Phase 2 增强 | 4~6 周 | auto 派单与权重、推送、改派、服务商组织与成员、收益结算、取消计费规则、争议冻结 |
| Phase 3 规模化 | 按需 | 距离计价/预授权、PostGIS、实时通道、多段履约、demand_claim 收敛、风控模型 |

### 12.2 代码落点

| 层 | 文件 |
| --- | --- |
| 领域 | `crates/sdkwork-order-service/src/domain/dispatch/`（task、offer、policy、strategy、validation） |
| 端口 | `crates/sdkwork-order-service/src/ports/dispatch_supply.rs`、`dispatch_task_store.rs`、`dispatch_earning.rs` |
| 仓储 | `crates/sdkwork-order-repository-sqlx/src/postgres_dispatch_task.rs`、`postgres_dispatch_offer.rs`、`postgres_dispatch_worker.rs`、`postgres_dispatch_policy.rs`、`postgres_dispatch_earning.rs` |
| App 路由 | `crates/sdkwork-routes-order-app-api/src/dispatch_task_router.rs`、`dispatch_hall_router.rs`、`dispatch_worker_router.rs` |
| Backend 路由 | `crates/sdkwork-routes-order-backend-api/src/backend_dispatch_router.rs` |
| 调度 | `crates/sdkwork-order-service-host/src/dispatch_timeout.rs` |
| 支付接入 | `order_payment_settlement.rs`（`OrderSubjectKind::LocalService` 三处）、`payment_notify.rs`（`LocalServiceNotifyHandler` 捕获 store）、`sdkwork-order-service-host` 新增 composed registry 工厂并替换全部生产调用点（`compensation.rs`、integration-payment 补偿、gateway 装配、backend payment_confirmations 注入） |
| 装配 | `crates/sdkwork-routes-order-app-api/src/routes.rs`、`crates/sdkwork-api-order-assembly/`、`http_route_manifest.rs` |
| 迁移 | `database/migrations/postgres/0035_dispatch_tasks.up.sql` |
| 契约 | `database/contract/table-registry.json`、`schema.yaml`、`apis/**`、`sdks/**` |
| 客户端 | 第 9 节四个包/页面 |

### 12.3 测试矩阵

| 类型 | 用例 |
| --- | --- |
| 单元 | 状态机全部合法/非法迁移；金额换算；策略解析；大厅可见性过滤 |
| PostgreSQL 并发 | 1000 并发抢同一 task 仅 1 成功；409 无脏数据；指派两 offer 竞争仅 1 成功 |
| 幂等 | 重复创建/抢单/到达/取消不产生第二条记录或事件 |
| 调度 | 多实例 scheduler 不重复重派；轮次正确；耗尽转 expired |
| 支付 | webhook 重放、补偿 worker 补建任务、终态订单迟到支付 |
| 退款 | 接单前取消全额退；退款失败可重试；收益冲正 |
| 契约 | OpenAPI 路由挂载、manifest、信封、分页、int64、SDK 导入 |
| 端到端 | 下单→支付→抢单→到达→交付→验收→收益；5 个边界场景 |
| 压测 | 大厅 1 万 QPS 查询；单任务 1000 并发抢单；scheduler 10 万积压 |

### 12.4 验收标准

1. 抢单并发测试：1000 并发仅 1 个 200，其余 409，数据库无重复 assign。
2. 支付成功后 5 分钟内任务创建率 100%（含补偿）。
3. 超时重派轮次、半径、模式符合策略，最多 `max_rounds`。
4. 接单前取消 100% 触发退款请求，无重复退款。
5. 所有列表 API 走 SQL 分页，`page_size` 上限 200。
6. `cargo test --workspace`、`pnpm verify`、`pnpm test:postgres:required` 通过。
7. 四个治理脚本通过：operation patterns、response envelope、pagination、SDK consumer imports。
8. 安全评审通过：越权、PII、限频、审计。

### 12.5 文档产出（审核通过后）

- `specs/DISPATCH_SPEC.md`（对齐 `DEMAND_CLAIM_SPEC.md` 的格式）；
- `docs/architecture/decisions/ADR-00xx-order-dispatch.md`；
- 更新 `docs/product/prd/PRD.md`、`docs/architecture/tech/TECH_ARCHITECTURE.md`、`docs/INDEX.yaml`；
- `docs/runbooks/dispatch.md`。

## 13. 风险与对策

| 风险 | 影响 | 对策 |
| --- | --- | --- |
| 双赢家/双履约 | 两个服务者同时上门 | task 行条件 UPDATE + `uk_dispatch_offer_accepted_task` 双保险；集成测试覆盖 |
| 支付与建单非原子 | 已付款无人履约 | 同事务 + 5 分钟补偿扫描 + 告警 |
| 重派惊群 | 多副本重复派单 | `SKIP LOCKED` + `round_no` 乐观锁 + 事件幂等键 |
| 取消/退款与违约耦合 | 资金漏损/错赔 | 退款只走 refund_request；违约金独立记账；人工兜底 |
| `demand_claim` 与 dispatch 语义分裂 | 双赢家、UI 混乱、无法对账 | 本期 one-of 隔离；收敛单独立项 |
| 供给冷启动 | 大厅无单/无人 | 定向指派兜底、运营人工指派、区域试点 |
| 位置/电话泄露 | 隐私合规 | 接单前脱敏、最小化返回、保留期 |
| payout 未就绪 | 服务者无法真实提现 | MVP 只做记账与可提现余额；上线前明确沟通 |
| 大厅查询热点 | 高并发下 DB 压力 | geohash 索引 + 只查摘要字段 + 分页；规模化迁 Redis GEO |

## 14. 待你审核拍板的问题

| 编号 | 问题 | 选项 | 推荐 |
| --- | --- | --- | --- |
| Q1 | 业务形态是什么？ | A 同城跑腿/即时配送；B 上门服务（维修/安装/保洁）；C 网约车 | A+B 先做，C 单独立项（计价/合规差异大） |
| Q2 | 定价方式？ | A 固定价 SKU；B 距离/时长计价；C 服务者报价 | A（复用 checkout，最快落地）；B 二期 |
| Q3 | 支付时点？ | A 先支付后派单；B 预授权后结算；C 服务后付 | A（与现有链路一致）；B/C 需支付改造 |
| Q4 | 供给主体？ | A 个人服务者；B 服务商组织；C 两者 | A 先做，B 字段预留、二期开放 |
| Q5 | 服务者数据归属？ | A order 内置 worker 表；B 独立供给域 | A 做 MVP，同时以 `DispatchSupplyPort` 隔离，B 作为演进 |
| Q6 | 派单范围？ | A 同租户；B 跨租户共享运力 | A（租户隔离是硬约束） |
| Q7 | 无人接单退款？ | A 系统自动创建并审批退款；B 系统建单、运营审批 | 取决于退款中心能力；若可自动审批选 A，否则 B 并 SLA 兜底 |
| Q8 | 接单后取消收费？ | A 固定空驶费；B 按距离/时间比例；C 不收 | MVP 选 A（规则简单、易解释） |
| Q9 | 实时通道？ | A 轮询；B SSE/WS；C 仅推送 | MVP 选 A；B 需平台实时网关立项 |
| Q10 | `demand_claim` 是否收敛？ | A 保持两套；B 合并为 `mode='bid'` | 本期 A；B 单独立项，避免影响存量 |
| Q11 | 预约单何时挂大厅？ | A 支付后立即挂（提前数天）；B 到窗前 `lead_seconds` 才发布（默认 30min） | 推荐 B（§2.6）：大厅堆满远期单会稀释即时单；A 需任务列表按预约时间过滤，改动面更大 |
| Q12 | 下单人评价是否进 MVP？ | A 不做，评分仅运营维护；B 验收时可带 1~5 星 + 评语，回写 worker 评分 | 推荐 B 的最小版（仅星级）：成本低、无 UGC 审核压力；评语文本二期 |

## 附录 A：事件类型

| event_type | 触发 |
| --- | --- |
| `dispatch.created` | 任务创建 |
| `dispatch.published` | 进入 offering / 大厅 |
| `dispatch.offer.pushed` | 定向/自动邀约发出 |
| `dispatch.offer.declined` | 服务者拒绝 |
| `dispatch.assigned` | 接单成功 |
| `dispatch.released` | 服务者放弃 |
| `dispatch.arrived` | 到达 |
| `dispatch.started` | 开始服务 |
| `dispatch.delivered` | 提交凭证 |
| `dispatch.completed` | 验收通过 |
| `dispatch.rework_requested` | 返工 |
| `dispatch.redispatch` | 超时重派/升轮 |
| `dispatch.expired` | 轮次耗尽 |
| `dispatch.cancelled` | 取消 |
| `dispatch.settled` | 收益结算 |
| `dispatch.earning.frozen` | 争议冻结 |

## 附录 B：关键实现顺序

1. 迁移 + 表契约 + 领域状态机（可单测，不接 HTTP）；
2. 仓储：创建任务、接单仲裁、事件、列表、统计；
3. 支付 handler + 补偿扫描；
4. App 抢单/指派/大厅路由 + 契约；
5. scheduler 超时重派；
6. Backend 运营路由；
7. SDK 重生成 + H5/Flutter 页面；
8. 并发/压测/安全评审；
9. 灰度：单租户、单品类、小区域。

## 附录 C：与现有实现的差异清单

| 现有 | 本方案 |
| --- | --- |
| `commerce_order` 只有资金/履约状态 | 增加 `dispatch_status` 投影，不改 `status` |
| `commerce_demand_claim` 支付前投标 | 新增支付后 `commerce_dispatch_*`，两者 one-of |
| `permission` 列表无派单域 | 新增 `commerce.dispatch.*` 权限 |
| `expiration.rs` 只处理订单过期 | 新增同构 `dispatch_timeout.rs` |
| 无位置/服务者表 | 新增 worker 注册表 + geohash |
| 无服务者收益 | 新增 earning 记账，提现复用现有入口 |
| 前端只有订单中心/钱包 | 新增下单人派单页、服务者端、运营派单台 |

---

**审核建议**：先确认 Q1~Q5（决定数据模型是否要改），再确认第 4 节表结构和第 8 节路由命名；这两块冻结后，Phase 1 的迁移、领域和契约可以并行开工。Q6~Q10 可以在 Phase 1 实施期间再定，不阻塞建表和抢单主链路。
