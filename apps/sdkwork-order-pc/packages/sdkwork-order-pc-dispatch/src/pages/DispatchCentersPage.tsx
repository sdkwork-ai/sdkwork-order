import { useCallback, useEffect, useState } from "react";
import { MapPin, RefreshCw } from "lucide-react";
import type {
  DispatchCredential,
  DispatchEarning,
  DispatchEarningSummary,
  DispatchHallItem,
  DispatchMaterial,
  DispatchOffer,
  DispatchStage,
  DispatchTask,
  DispatchWorker,
} from "@sdkwork/order-pc-core/sdk";

import {
  createDispatchAppService,
  type DispatchAppService,
} from "../service";

export interface SdkworkOrderPcDispatchPageProps {
  /** Injected service override (tests / composition hosts). */
  service?: DispatchAppService;
  /** Deep-link initial tab: "grab" opens the grab center first. */
  initialTab?: "accept" | "grab";
  /** Task preselected in the acceptance center (e.g. after a successful grab). */
  focusTaskId?: string;
}

type CenterTab = "accept" | "grab";

function text(value: unknown): string {
  return value === null || value === undefined ? "" : String(value);
}

function formatCountdown(expiresAt: string | undefined, nowMs: number): string {
  if (!expiresAt) {
    return "";
  }
  const remaining = Date.parse(expiresAt) - nowMs;
  if (Number.isNaN(remaining)) {
    return "";
  }
  if (remaining <= 0) {
    return "已过期";
  }
  const seconds = Math.floor(remaining / 1000);
  const minutes = Math.floor(seconds / 60);
  return minutes > 0 ? `剩余 ${minutes} 分 ${seconds % 60} 秒` : `剩余 ${seconds} 秒`;
}

/**
 * PC user-surface dispatch centers.
 *
 * - 接单中心 (acceptance): worker profile + online/location, offer inbox,
 *   my tasks with contextual milestone actions, professional stage
 *   submission and material review, earnings summary.
 * - 抢单中心 (grab): hall list ordered by distance with live countdowns,
 *   one-click grab (409 conflict refreshes the hall), shared location.
 *
 * The page never constructs SDK clients: the service is injected by the
 * host (or resolved lazily from the bootstrap-configured facade).
 */
export function SdkworkOrderPcDispatchPage({
  service: serviceProp,
  initialTab = "accept",
  focusTaskId,
}: SdkworkOrderPcDispatchPageProps) {
  const [service] = useState<DispatchAppService>(
    () => serviceProp ?? createDispatchAppService(),
  );
  const [tab, setTab] = useState<CenterTab>(initialTab);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [loading, setLoading] = useState(true);
  const [worker, setWorker] = useState<DispatchWorker | null>(null);
  const [offers, setOffers] = useState<DispatchOffer[]>([]);
  const [hall, setHall] = useState<DispatchHallItem[]>([]);
  const [tasks, setTasks] = useState<DispatchTask[]>([]);
  const [earnings, setEarnings] = useState<DispatchEarningSummary | null>(null);
  const [earningItems, setEarningItems] = useState<DispatchEarning[]>([]);
  const [credentials, setCredentials] = useState<DispatchCredential[]>([]);
  const [selectedId, setSelectedId] = useState(focusTaskId ?? "");
  const [stages, setStages] = useState<DispatchStage[]>([]);
  const [materials, setMaterials] = useState<DispatchMaterial[]>([]);
  const [applyTypes, setApplyTypes] = useState("errand");
  const [deliverNote, setDeliverNote] = useState("");
  const [deliverUrl, setDeliverUrl] = useState("");
  const [stageNotes, setStageNotes] = useState<Record<string, string>>({});
  const [credForm, setCredForm] = useState({ type: "", certNo: "", authority: "", url: "" });
  const [coords, setCoords] = useState<{ lat: number; lng: number } | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const loadDetail = useCallback(
    async (taskId: string) => {
      if (!taskId) {
        setStages([]);
        setMaterials([]);
        return;
      }
      const [stageList, materialList] = await Promise.all([
        service.listStages(taskId).catch(() => [] as DispatchStage[]),
        service.listMaterials(taskId).catch(() => [] as DispatchMaterial[]),
      ]);
      setStages(stageList);
      setMaterials(materialList);
    },
    [service],
  );

  const reload = useCallback(async () => {
    setError("");
    try {
      const me = await service.myWorker().catch(() => null);
      setWorker(me);
      const [hallResult, taskResult, offerList] = await Promise.all([
        service
          .listHall({ page: 1, pageSize: 50, lat: coords?.lat, lng: coords?.lng })
          .catch(() => ({ items: [] as DispatchHallItem[] })),
        service.listMyTasks({ role: "worker", page: 1, pageSize: 50 }),
        me ? service.listMyOffers().catch(() => [] as DispatchOffer[]) : Promise.resolve([] as DispatchOffer[]),
      ]);
      setHall(hallResult.items);
      setTasks(taskResult.items);
      setOffers(offerList);
      setSelectedId((current) => current || focusTaskId || taskResult.items[0]?.id || "");
      if (me) {
        const [creds, summary, earningPage] = await Promise.all([
          service.listCredentials().catch(() => [] as DispatchCredential[]),
          service.earningSummary().catch(() => null),
          service
            .listEarnings({ page: 1, pageSize: 20 })
            .catch(() => ({ items: [] as DispatchEarning[] })),
        ]);
        setCredentials(creds);
        setEarnings(summary);
        setEarningItems(earningPage.items);
      } else {
        setCredentials([]);
        setEarnings(null);
        setEarningItems([]);
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "加载失败，请稍后重试。");
    } finally {
      setLoading(false);
    }
  }, [service, coords, focusTaskId]);

  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    void loadDetail(selectedId);
  }, [loadDetail, selectedId]);

  // Hall freshness + countdown ticking (5s refresh, 1s countdown render).
  useEffect(() => {
    if (tab !== "grab") {
      return;
    }
    const countdown = setInterval(() => setNowMs(Date.now()), 1000);
    const refresh = setInterval(() => {
      void service
        .listHall({ page: 1, pageSize: 50, lat: coords?.lat, lng: coords?.lng })
        .then((result) => setHall(result.items))
        .catch(() => undefined);
    }, 5000);
    return () => {
      clearInterval(countdown);
      clearInterval(refresh);
    };
  }, [service, tab, coords]);

  const [busy, setBusy] = useState(false);

  const act = async (run: () => Promise<unknown>, successMessage?: string) => {
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      setError("");
      setNotice("");
      await run();
      if (successMessage) {
        setNotice(successMessage);
      }
      await reload();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "操作失败，请稍后重试。");
      await reload();
    } finally {
      setBusy(false);
    }
  };

  // Heartbeat: while online with a shared location, refresh the server-side
  // position every minute so auto-dispatch freshness filters keep matching.
  useEffect(() => {
    if (worker?.onlineStatus !== "online" || !coords) {
      return;
    }
    const heartbeat = setInterval(() => {
      void service.updateLocation(coords).catch(() => undefined);
    }, 60_000);
    return () => clearInterval(heartbeat);
  }, [service, worker?.onlineStatus, coords]);

  const shareLocation = () => {
    if (!navigator.geolocation) {
      setError("当前浏览器不支持定位，可继续在无位置模式下接单。");
      return;
    }
    navigator.geolocation.getCurrentPosition(
      (position) => {
        const next = { lat: position.coords.latitude, lng: position.coords.longitude };
        setCoords(next);
        void act(() => service.updateLocation(next));
      },
      () => setError("定位被拒绝，可继续在无位置模式下接单。"),
      { timeout: 8000 },
    );
  };

  const grab = (item: DispatchHallItem) =>
    act(
      async () => {
        const grabbed = await service.grabTask(item.id ?? "");
        setSelectedId(grabbed.id ?? "");
        setTab("accept");
      },
      "抢单成功，已进入接单中心。",
    );

  const selected = tasks.find((task) => task.id === selectedId);

  return (
    <div className="dispatch-centers">
      <header>
        <h1>派单中心</h1>
        <p>接单中心处理邀约与履约，抢单中心面向开放任务先到先得。</p>
        <div role="tablist" aria-label="派单中心切换">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "accept"}
            onClick={() => setTab("accept")}
          >
            接单中心
          </button>{" "}
          <button
            type="button"
            role="tab"
            aria-selected={tab === "grab"}
            onClick={() => setTab("grab")}
          >
            抢单中心
          </button>{" "}
          <button type="button" onClick={() => void reload()} aria-label="刷新">
            <RefreshCw aria-hidden size={16} /> 刷新
          </button>{" "}
          <a href="/app/dispatch/requester">我的派单</a>
        </div>
      </header>
      {error ? (
        <p role="alert" className="dispatch-centers-error">
          {error}
        </p>
      ) : null}
      {notice ? (
        <p role="status" className="dispatch-centers-notice">
          {notice}
        </p>
      ) : null}
      {loading ? <p aria-live="polite">加载中…</p> : null}

      {tab === "accept" ? (
        <div>
          {!worker ? (
            <section aria-labelledby="pc-dispatch-apply-title">
              <h2 id="pc-dispatch-apply-title">注册为服务者</h2>
              <label htmlFor="pc-dispatch-apply-types">可承接的服务类型（逗号分隔）</label>
              <input
                id="pc-dispatch-apply-types"
                value={applyTypes}
                onChange={(event) => setApplyTypes(event.target.value)}
                placeholder="errand, delivery"
              />{" "}
              <button
                type="button"
                onClick={() =>
                  void act(
                    () =>
                      service.applyWorker({
                        serviceTypes: applyTypes.split(",").map((part) => part.trim()).filter(Boolean),
                        serviceAreaCodes: [],
                      }),
                    "注册申请已提交，等待运营审核。",
                  )
                }
              >
                提交注册
              </button>
            </section>
          ) : (
            <section aria-label="我的服务者资料">
              <p>
                {text(worker.workerNo)} · {text(worker.status)} · {text(worker.onlineStatus)} · 评分{" "}
                {text(worker.rating)} · 完成 {text(worker.completedCount)}
                {earnings ? ` · 可提现 ¥${text(earnings.availableAmount)}（待结算 ¥${text(earnings.pendingAmount)}）` : ""}
              </p>
              <button type="button" onClick={() => void act(() => service.onlineWorker())}>
                上线
              </button>{" "}
              <button type="button" onClick={() => void act(() => service.offlineWorker())}>
                下线
              </button>{" "}
              <button type="button" onClick={shareLocation}>
                <MapPin aria-hidden size={16} /> 共享位置
              </button>
              <h3>专业资质证件</h3>
              <ul>
                {credentials.map((credential) => (
                  <li key={credential.id}>
                    {text(credential.credentialType)} · {text(credential.certNo)} · {text(credential.status)}
                  </li>
                ))}
              </ul>
              <div>
                <input aria-label="证件类型" placeholder="如 trademark_agent" value={credForm.type} onChange={(e) => setCredForm({ ...credForm, type: e.target.value })} />{" "}
                <input aria-label="证件编号" placeholder="证件编号" value={credForm.certNo} onChange={(e) => setCredForm({ ...credForm, certNo: e.target.value })} />{" "}
                <input aria-label="发证机关" placeholder="发证机关" value={credForm.authority} onChange={(e) => setCredForm({ ...credForm, authority: e.target.value })} />{" "}
                <input aria-label="证件附件链接" placeholder="https://…" value={credForm.url} onChange={(e) => setCredForm({ ...credForm, url: e.target.value })} />{" "}
                <button
                  type="button"
                  onClick={() =>
                    void act(
                      () =>
                        service.createCredential({
                          credentialType: credForm.type,
                          certNo: credForm.certNo,
                          issuingAuthority: credForm.authority || undefined,
                          attachmentUrls: credForm.url ? [credForm.url] : [],
                        }),
                      "证件已提交，等待审核。",
                    )
                  }
                >
                  提交证件
                </button>
              </div>
            </section>
          )}

          {worker ? (
            <section aria-labelledby="pc-dispatch-earnings-title">
              <h2 id="pc-dispatch-earnings-title">收益明细</h2>
              {earningItems.length === 0 ? <p>暂无收益记录。</p> : null}
              <ul>
                {earningItems.map((earning) => (
                  <li key={earning.id}>
                    ¥{text(earning.netAmount)} · {text(earning.status)} · {text(earning.createdAt)}
                    {earning.stageId ? " · 阶段收益" : " · 任务收益"}
                  </li>
                ))}
              </ul>
            </section>
          ) : null}

          <section aria-labelledby="pc-dispatch-offers-title">
            <h2 id="pc-dispatch-offers-title">待接邀约</h2>
            {offers.length === 0 ? <p>暂无待接邀约。</p> : null}
            <ul>
              {offers.map((offer) => (
                <li key={offer.id}>
                  <span>
                    {text(offer.serviceType)} · ¥{text(offer.amount)}（预计收益 ¥{text(offer.workerEarning)}）
                    {offer.expiresAt ? ` · ${formatCountdown(offer.expiresAt, nowMs)}` : ""}
                  </span>{" "}
                  <button type="button" disabled={busy} onClick={() => void act(() => service.acceptTask(offer.taskId ?? ""), "已接单。")}>
                    接受
                  </button>{" "}
                  <button type="button" onClick={() => void act(() => service.declineTask(offer.taskId ?? ""))}>
                    拒绝
                  </button>
                </li>
              ))}
            </ul>
          </section>

          <section aria-labelledby="pc-dispatch-mytasks-title">
            <h2 id="pc-dispatch-mytasks-title">我的任务</h2>
            {tasks.length === 0 ? <p>暂无进行中的任务，去抢单中心看看。</p> : null}
            <ul>
              {tasks.map((task) => (
                <li key={task.id}>
                  <button type="button" aria-current={task.id === selectedId ? "true" : undefined} onClick={() => setSelectedId(task.id ?? "")}>
                    {text(task.dispatchNo)} · {text(task.serviceType)} · ¥{text(task.amount)} · {text(task.status)}
                  </button>
                </li>
              ))}
            </ul>
            {selected ? (
              <div>
                <p>
                  {text(selected.pickupAddress)}
                  {selected.serviceRegionCode ? ` · 区域 ${text(selected.serviceRegionCode)}` : ""}
                </p>
                <div>
                  {selected.status === "assigned" && selected.profile === "instant" ? (
                    <button type="button" onClick={() => void act(() => service.arriveTask(selected.id ?? ""))}>
                      我已到达
                    </button>
                  ) : null}{" "}
                  {(selected.status === "assigned" || selected.status === "arrived") ? (
                    <>
                      <button type="button" onClick={() => void act(() => service.startTask(selected.id ?? ""))}>
                        开始服务
                      </button>{" "}
                      <button type="button" onClick={() => void act(() => service.releaseTask(selected.id ?? "", { reason: "无法继续履约" }))}>
                        放弃任务
                      </button>
                    </>
                  ) : null}
                </div>
                {selected.status === "in_service" && selected.profile === "instant" ? (
                  <div>
                    <input aria-label="交付说明" placeholder="交付说明" value={deliverNote} onChange={(e) => setDeliverNote(e.target.value)} />{" "}
                    <input aria-label="交付凭证链接" placeholder="https://…" value={deliverUrl} onChange={(e) => setDeliverUrl(e.target.value)} />{" "}
                    <button
                      type="button"
                      onClick={() =>
                        void act(
                          () =>
                            service.deliverTask(selected.id ?? "", {
                              deliveryNote: deliverNote,
                              attachmentUrls: deliverUrl ? [deliverUrl] : [],
                            }),
                          "交付已提交，等待下单方验收。",
                        )
                      }
                    >
                      提交交付
                    </button>
                  </div>
                ) : null}
                {stages.length > 0 ? (
                  <div>
                    <h3>办理阶段</h3>
                    <ol>
                      {stages.map((stage) => (
                        <li key={stage.id}>
                          {text(stage.seq)}. {text(stage.name)} · {text(stage.status)}
                          {(stage.status === "active" || stage.status === "blocked") ? (
                            <>
                              {" "}
                              <input
                                aria-label={`阶段交付说明 ${text(stage.name)}`}
                                placeholder="阶段交付说明"
                                value={stageNotes[stage.id ?? ""] ?? ""}
                                onChange={(e) => setStageNotes((prev) => ({ ...prev, [stage.id ?? ""]: e.target.value }))}
                              />{" "}
                              <button
                                type="button"
                                onClick={() =>
                                  void act(() =>
                                    service.submitStage(selected.id ?? "", stage.id ?? "", {
                                      deliverableNote: stageNotes[stage.id ?? ""],
                                      attachmentUrls: [],
                                    }),
                                  )
                                }
                              >
                                提交阶段
                              </button>
                            </>
                          ) : null}
                        </li>
                      ))}
                    </ol>
                  </div>
                ) : null}
                {materials.length > 0 ? (
                  <div>
                    <h3>办理材料</h3>
                    <ul>
                      {materials.map((material) => (
                        <li key={material.id}>
                          {text(material.name)} · {text(material.status)}
                          {material.source === "requester" && material.status === "submitted" ? (
                            <>
                              {" "}
                              <button type="button" onClick={() => void act(() => service.reviewMaterial(selected.id ?? "", material.id ?? "", { action: "accept" }))}>
                                材料通过
                              </button>{" "}
                              <button type="button" onClick={() => void act(() => service.reviewMaterial(selected.id ?? "", material.id ?? "", { action: "reject", reviewNote: "材料不完整，请补充" }))}>
                                驳回补正
                              </button>
                            </>
                          ) : null}
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
              </div>
            ) : null}
          </section>
        </div>
      ) : (
        <section aria-labelledby="pc-dispatch-grab-title">
          <h2 id="pc-dispatch-grab-title">抢单中心</h2>
          <p>
            {!worker
              ? "先注册为服务者并完成审核后即可抢单。"
              : worker.status !== "active"
                ? "服务者账号待审核或已停用，暂不可抢单。"
                : worker.onlineStatus !== "online"
                  ? "当前离线，上线后可抢单。"
                  : "按距离优先展示开放任务，抢单成功后自动进入接单中心。"}
          </p>
          <button type="button" onClick={shareLocation}>
            <MapPin aria-hidden size={16} /> 共享位置以获取距离排序
          </button>
          {hall.length === 0 ? <p>暂无可抢任务。</p> : null}
          <table>
            <thead>
              <tr>
                <th scope="col">品类</th>
                <th scope="col">区域</th>
                <th scope="col">距离</th>
                <th scope="col">金额 / 预计收益</th>
                <th scope="col">倒计时</th>
                <th scope="col">操作</th>
              </tr>
            </thead>
            <tbody>
              {hall.map((item) => (
                <tr key={item.id}>
                  <td>
                    {text(item.profile)} · {text(item.serviceType)}
                  </td>
                  <td>{text(item.pickupArea)}</td>
                  <td>{item.distanceMeters != null ? `${Math.round(Number(item.distanceMeters) / 100) / 10}km` : "—"}</td>
                  <td>
                    ¥{text(item.amount)} / ¥{text(item.workerEarning)}
                  </td>
                  <td>{formatCountdown(item.offerExpiresAt, nowMs)}</td>
                  <td>
                    <button type="button" disabled={busy} onClick={() => void grab(item)}>
                      抢单
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      )}
    </div>
  );
}

export default SdkworkOrderPcDispatchPage;
