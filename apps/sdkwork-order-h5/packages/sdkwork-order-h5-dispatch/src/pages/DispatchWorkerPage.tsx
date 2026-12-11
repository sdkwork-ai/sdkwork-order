import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { HardHat, MapPin, RefreshCw } from "lucide-react";
import { PageLayout } from "@sdkwork/ui-mobile-react";
import {
  createDispatchService,
  type DispatchCredential,
  type DispatchEarning,
  type DispatchEarningSummary,
  type DispatchHallItem,
  type DispatchMaterial,
  type DispatchOffer,
  type DispatchPort,
  type DispatchStage,
  type DispatchTask,
  type DispatchWorker,
} from "../services/DispatchService";

export interface DispatchWorkerPageProps {
  service?: DispatchPort;
}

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
 * Worker console: registration, online/location, credential submission,
 * grab hall, accepted-task milestones (arrival → delivery), professional
 * stage submissions and material reviews, and earnings. The service is
 * injected by the H5 bootstrap.
 */
export function DispatchWorkerPage({ service: serviceProp }: DispatchWorkerPageProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const service = serviceProp ?? createDispatchService();
  const [worker, setWorker] = useState<DispatchWorker | null>(null);
  const [applyTypes, setApplyTypes] = useState("errand");
  const [credentials, setCredentials] = useState<DispatchCredential[]>([]);
  const [credForm, setCredForm] = useState({ type: "", certNo: "", authority: "", url: "" });
  const [hall, setHall] = useState<DispatchHallItem[]>([]);
  const [offers, setOffers] = useState<DispatchOffer[]>([]);
  const [tasks, setTasks] = useState<DispatchTask[]>([]);
  const [earningsSummary, setEarningsSummary] = useState<DispatchEarningSummary | null>(null);
  const [earningItems, setEarningItems] = useState<DispatchEarning[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [stages, setStages] = useState<DispatchStage[]>([]);
  const [materials, setMaterials] = useState<DispatchMaterial[]>([]);
  const [offerTaskId, setOfferTaskId] = useState("");
  const [deliverNote, setDeliverNote] = useState("");
  const [deliverUrl, setDeliverUrl] = useState("");
  const [stageNotes, setStageNotes] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<"accept" | "grab">("accept");
  const [busy, setBusy] = useState(false);
  const [coords, setCoords] = useState<{ lat: number; lng: number } | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const loadAll = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const me = await service.myWorker().catch(() => null);
      setWorker(me);
      const [hallResult, taskResult, offerList] = await Promise.all([
        service.listHall({ page: 1, pageSize: 50, lat: coords?.lat, lng: coords?.lng }).catch(() => ({ items: [] as DispatchHallItem[] })),
        service.listMyTasks({ role: "worker", page: 1, pageSize: 50 }).catch(() => ({ items: [] as DispatchTask[] })),
        service.listMyOffers().catch(() => [] as DispatchOffer[]),
      ]);
      setHall(hallResult.items);
      setOffers(offerList);
      setTasks(taskResult.items);
      setSelectedId((current) => current || taskResult.items[0]?.id || "");
      if (me) {
        const [creds, summary, earningPage] = await Promise.all([
          service.listCredentials().catch(() => [] as DispatchCredential[]),
          service.earningSummary().catch(() => null),
          service.listEarnings({ page: 1, pageSize: 20 }).catch(() => ({ items: [] as DispatchEarning[] })),
        ]);
        setCredentials(creds);
        setEarningsSummary(summary);
        setEarningItems(earningPage.items);
      } else {
        setCredentials([]);
        setEarningsSummary(null);
        setEarningItems([]);
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : t("dispatch.load_failed", "加载失败"));
    } finally {
      setLoading(false);
    }
  }, [service, t, coords]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  // Countdown ticking always runs (offer expiries render in both tabs);
  // the 5s silent hall refresh only runs while the grab tab is open.
  useEffect(() => {
    const countdown = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(countdown);
  }, []);

  useEffect(() => {
    if (tab !== "grab") {
      return;
    }
    const refresh = setInterval(() => {
      void service
        .listHall({ page: 1, pageSize: 50, lat: coords?.lat, lng: coords?.lng })
        .then((result) => setHall(result.items))
        .catch(() => undefined);
    }, 5000);
    return () => clearInterval(refresh);
  }, [service, tab, coords]);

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

  useEffect(() => {
    if (!selectedId) {
      setStages([]);
      setMaterials([]);
      return;
    }
    let cancelled = false;
    (async () => {
      const [stageList, materialList] = await Promise.all([
        service.listStages(selectedId).catch(() => [] as DispatchStage[]),
        service.listMaterials(selectedId).catch(() => [] as DispatchMaterial[]),
      ]);
      if (!cancelled) {
        setStages(stageList);
        setMaterials(materialList);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [service, selectedId]);

  const act = async (run: () => Promise<unknown>) => {
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      setError(null);
      await run();
      await loadAll();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : t("dispatch.action_failed", "操作失败"));
    } finally {
      setBusy(false);
    }
  };

  const shareLocation = () => {
    if (!navigator.geolocation) {
      setError(t("dispatch.location_unavailable", "当前设备不支持定位"));
      return;
    }
    navigator.geolocation.getCurrentPosition(
      (position) => {
        setCoords({ lat: position.coords.latitude, lng: position.coords.longitude });
        void act(() =>
          service.updateLocation({
            lat: position.coords.latitude,
            lng: position.coords.longitude,
          }),
        );
      },
      () => setError(t("dispatch.location_denied", "定位被拒绝，可继续在无位置模式下接单")),
      { timeout: 8000 },
    );
  };

  const selected = tasks.find((task) => task.id === selectedId);

  return (
    <PageLayout title={t("dispatch.worker_title", "服务者工作台")} bgClass="bg-bg-color">
      <div className="flex-1 overflow-y-auto p-4 pb-32">
        <div className="flex items-center justify-between mb-4">
          <div className="flex items-center gap-2">
            <HardHat className="w-5 h-5 text-text-sub" strokeWidth={1.5} />
            <span className="text-[15px] font-bold">{t("dispatch.worker_console", "接单工作台")}</span>
          </div>
          <div className="flex items-center gap-3">
            <button type="button" className="text-[12px] text-primary-blue" onClick={() => navigate("/dispatch")}>
              {t("dispatch.my_orders_link", "我的派单")}
            </button>
            <button type="button" aria-label={t("dispatch.refresh", "刷新")} className="text-text-sub" onClick={() => void loadAll()}>
              <RefreshCw className="w-5 h-5" />
            </button>
          </div>
        </div>

        <div className="flex gap-2 mb-4" role="tablist" aria-label={t("dispatch.centers", "派单中心")}>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "accept"}
            className={`flex-1 rounded-xl py-2.5 text-[13px] font-bold ${tab === "accept" ? "bg-primary-blue text-white" : "border border-border-color text-text-sub"}`}
            onClick={() => setTab("accept")}
          >
            {t("dispatch.accept_center", "接单中心")}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "grab"}
            className={`flex-1 rounded-xl py-2.5 text-[13px] font-bold ${tab === "grab" ? "bg-primary-blue text-white" : "border border-border-color text-text-sub"}`}
            onClick={() => setTab("grab")}
          >
            {t("dispatch.grab_center", "抢单中心")}
          </button>
        </div>

        {error ? (
          <div role="alert" className="mb-4 rounded-xl bg-red-50 p-3 text-[13px] text-red-600">
            {error}
          </div>
        ) : null}
        {loading ? <p className="text-text-sub text-[13px]">{t("dispatch.loading", "加载中…")}</p> : null}

        {tab === "accept" ? (!worker ? (
          <section className="bg-chat-other-bg rounded-2xl p-4 border border-border-color mb-4" aria-labelledby="dispatch-apply-title">
            <h2 id="dispatch-apply-title" className="text-[14px] font-bold mb-2">
              {t("dispatch.apply_title", "注册为服务者")}
            </h2>
            <label className="text-[13px] text-text-sub" htmlFor="dispatch-apply-types">
              {t("dispatch.service_types", "可承接的服务类型（逗号分隔）")}
            </label>
            <input
              id="dispatch-apply-types"
              className="mt-1 w-full h-[40px] px-3 rounded-xl border border-border-color bg-chat-other-bg text-[14px]"
              value={applyTypes}
              onChange={(event) => setApplyTypes(event.target.value)}
              placeholder="errand, delivery"
            />
            <button
              type="button"
              className="mt-3 rounded-xl bg-primary-blue px-4 py-2 text-white text-[13px]"
              onClick={() =>
                void act(() =>
                  service.applyWorker({
                    serviceTypes: applyTypes.split(",").map((part) => part.trim()).filter(Boolean),
                    serviceAreaCodes: [],
                  }),
                )
              }
            >
              {t("dispatch.apply", "提交注册（待审核）")}
            </button>
          </section>
        ) : (
          <section className="bg-chat-other-bg rounded-2xl p-4 border border-border-color mb-4" aria-label={t("dispatch.my_profile", "我的服务者资料")}>
            <div className="text-[14px] font-bold text-text-main">
              {text(worker.workerNo)} · {text(worker.status)} · {text(worker.onlineStatus)}
            </div>
            <div className="mt-1 text-[12px] text-text-sub">
              {t("dispatch.rating", "评分")} {text(worker.rating)} · {t("dispatch.completed_count", "完成")} {text(worker.completedCount)}
              {earningsSummary
                ? ` · ${t("dispatch.available_earnings", "可提现收益")} ¥${text(earningsSummary.availableAmount)}`
                : ""}
            </div>
            <div className="mt-3 flex gap-2 flex-wrap">
              <button type="button" className="rounded-xl bg-primary-blue px-3 py-2 text-white text-[12px]" onClick={() => void act(() => service.onlineWorker())}>
                {t("dispatch.online", "上线")}
              </button>
              <button type="button" className="rounded-xl border border-border-color px-3 py-2 text-[12px]" onClick={() => void act(() => service.offlineWorker())}>
                {t("dispatch.offline", "下线")}
              </button>
              <button type="button" className="rounded-xl border border-border-color px-3 py-2 text-[12px]" onClick={shareLocation}>
                <MapPin className="inline w-4 h-4 mr-1" aria-hidden />
                {t("dispatch.share_location", "共享位置")}
              </button>
            </div>
            <div className="mt-4">
              <h3 className="text-[13px] font-bold mb-2">{t("dispatch.credentials", "专业资质证件")}</h3>
              <ul className="text-[12px] text-text-sub space-y-1">
                {credentials.map((credential) => (
                  <li key={credential.id}>
                    {text(credential.credentialType)} · {text(credential.certNo)} · {text(credential.status)}
                  </li>
                ))}
              </ul>
              <div className="mt-2 grid grid-cols-2 gap-2">
                <input aria-label={t("dispatch.credential_type", "证件类型")} placeholder="如 trademark_agent" className="h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={credForm.type} onChange={(e) => setCredForm({ ...credForm, type: e.target.value })} />
                <input aria-label={t("dispatch.credential_no", "证件编号")} placeholder={t("dispatch.credential_no", "证件编号")} className="h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={credForm.certNo} onChange={(e) => setCredForm({ ...credForm, certNo: e.target.value })} />
                <input aria-label={t("dispatch.credential_authority", "发证机关")} placeholder={t("dispatch.credential_authority", "发证机关")} className="h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={credForm.authority} onChange={(e) => setCredForm({ ...credForm, authority: e.target.value })} />
                <input aria-label={t("dispatch.credential_url", "证件附件链接")} placeholder="https://…" className="h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={credForm.url} onChange={(e) => setCredForm({ ...credForm, url: e.target.value })} />
              </div>
              <button
                type="button"
                className="mt-2 rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]"
                onClick={() =>
                  void act(() =>
                    service.createCredential({
                      credentialType: credForm.type,
                      certNo: credForm.certNo,
                      issuingAuthority: credForm.authority || undefined,
                      attachmentUrls: credForm.url ? [credForm.url] : [],
                    }),
                  )
                }
              >
                {t("dispatch.submit_credential", "提交证件（待审核）")}
              </button>
            </div>
            <div className="mt-4">
              <h3 className="text-[13px] font-bold mb-2">{t("dispatch.earnings_detail", "收益明细")}</h3>
              {earningItems.length === 0 ? (
                <p className="text-text-sub text-[12px]">{t("dispatch.earnings_empty", "暂无收益记录。")}</p>
              ) : (
                <ul className="text-[12px] text-text-sub space-y-1">
                  {earningItems.map((earning) => (
                    <li key={earning.id}>
                      ¥{text(earning.netAmount)} · {text(earning.status)} · {text(earning.createdAt)}
                      {earning.stageId ? ` · ${t("dispatch.earning_stage", "阶段收益")}` : ` · ${t("dispatch.earning_task", "任务收益")}`}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </section>
        )) : null}

        {tab === "grab" ? (
        <section aria-labelledby="dispatch-hall-title" className="mb-4">
          <h2 id="dispatch-hall-title" className="text-[14px] font-bold mb-2">
            {t("dispatch.hall", "抢单大厅")}
          </h2>
          {hall.length === 0 && !loading ? (
            <p className="text-text-sub text-[13px]">{t("dispatch.hall_empty", "暂无可抢任务。")}</p>
          ) : null}
          <div className="space-y-3">
            {hall.map((item) => (
              <div key={item.id} className="bg-chat-other-bg rounded-2xl p-4 border border-border-color">
                <div className="flex justify-between">
                  <span className="text-[14px] font-bold">{text(item.serviceType)}</span>
                  <span className="text-[12px] text-text-sub">{text(item.pickupArea)}</span>
                </div>
                <div className="mt-1 text-[12px] text-text-sub">
                  ¥{text(item.amount)} · {t("dispatch.your_earning", "预计收益")} ¥{text(item.workerEarning)}
                  {item.distanceMeters !== undefined && item.distanceMeters !== null
                    ? ` · ${Math.round(Number(item.distanceMeters) / 100) / 10}km`
                    : ""}
                  {item.offerExpiresAt ? ` · ${formatCountdown(item.offerExpiresAt, nowMs)}` : ""}
                </div>
                <button
                  type="button"
                  disabled={busy}
                  className="mt-2 rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px] disabled:opacity-50"
                  onClick={() =>
                    void act(async () => {
                      const grabbed = await service.grabTask(item.id ?? "");
                      setSelectedId(grabbed.id ?? "");
                      setTab("accept");
                    })
                  }
                >
                  {t("dispatch.grab", "抢单")}
                </button>
              </div>
            ))}
          </div>
        </section>
        ) : null}

        {tab === "accept" ? (
          <>
          {offers.length > 0 ? (
            <section aria-labelledby="dispatch-offers-title" className="mb-4">
              <h2 id="dispatch-offers-title" className="text-[14px] font-bold mb-2">
                {t("dispatch.my_offers", "我的邀约")}
              </h2>
              <div className="space-y-2">
                {offers.map((offer) => (
                  <div key={offer.id} className="flex items-center justify-between gap-2 rounded-xl border border-border-color bg-chat-other-bg px-3 py-2">
                    <span className="text-[12px] text-text-main">
                      {text(offer.serviceType)} · ¥{text(offer.amount)}
                      {offer.expiresAt ? ` · ${formatCountdown(offer.expiresAt, nowMs)}` : ""}
                    </span>
                    <span className="flex gap-2">
                      <button type="button" disabled={busy} className="rounded-lg bg-primary-blue px-3 py-1.5 text-white text-[12px] disabled:opacity-50" onClick={() => void act(() => service.acceptTask(offer.taskId ?? ""))}>
                        {t("dispatch.accept_offer", "接受邀约")}
                      </button>
                      <button type="button" disabled={busy} className="rounded-lg border border-border-color px-3 py-1.5 text-[12px] disabled:opacity-50" onClick={() => void act(() => service.declineTask(offer.taskId ?? ""))}>
                        {t("dispatch.decline_offer", "拒绝")}
                      </button>
                    </span>
                  </div>
                ))}
              </div>
            </section>
          ) : null}
          <div className="mt-3 flex gap-2 items-center mb-4">
            <input
              aria-label={t("dispatch.offer_task_id", "邀约任务 ID")}
              className="flex-1 h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]"
              placeholder={t("dispatch.offer_task_id", "邀约任务 ID")}
              value={offerTaskId}
              onChange={(event) => setOfferTaskId(event.target.value)}
            />
            <button type="button" className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]" onClick={() => void act(() => service.acceptTask(offerTaskId))}>
              {t("dispatch.accept_offer", "接受邀约")}
            </button>
            <button type="button" className="rounded-lg border border-border-color px-3 py-2 text-[12px]" onClick={() => void act(() => service.declineTask(offerTaskId))}>
              {t("dispatch.decline_offer", "拒绝")}
            </button>
          </div>

        <section aria-labelledby="dispatch-my-tasks-title">
          <h2 id="dispatch-my-tasks-title" className="text-[14px] font-bold mb-2">
            {t("dispatch.my_tasks", "我的任务")}
          </h2>
          <div className="space-y-3">
            {tasks.map((task) => (
              <button
                key={task.id}
                type="button"
                aria-current={task.id === selectedId ? "true" : undefined}
                onClick={() => setSelectedId(task.id ?? "")}
                className="block w-full text-left bg-chat-other-bg rounded-2xl p-4 border border-border-color"
              >
                <div className="flex justify-between">
                  <span className="text-[14px] font-bold">{text(task.dispatchNo)}</span>
                  <span className="text-[12px] text-primary-blue">{text(task.status)}</span>
                </div>
                <div className="mt-1 text-[12px] text-text-sub">
                  {text(task.serviceType)} · ¥{text(task.amount)} · {text(task.pickupAddress)}
                </div>
              </button>
            ))}
          </div>
          {tasks.length === 0 && !loading ? (
            <p className="text-text-sub text-[13px]">{t("dispatch.no_my_tasks", "暂无进行中的任务。")}</p>
          ) : null}

          {selected ? (
            <div className="mt-4 bg-chat-other-bg rounded-2xl p-4 border border-border-color">
              <div className="flex gap-2 flex-wrap">
                {selected.status === "assigned" && selected.profile === "instant" ? (
                  <button type="button" className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]" onClick={() => void act(() => service.arriveTask(selected.id ?? ""))}>
                    {t("dispatch.arrive", "我已到达")}
                  </button>
                ) : null}
                {(selected.status === "assigned" || selected.status === "arrived") ? (
                  <>
                    <button type="button" className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]" onClick={() => void act(() => service.startTask(selected.id ?? ""))}>
                      {t("dispatch.start", "开始服务")}
                    </button>
                    <button type="button" className="rounded-lg border border-border-color px-3 py-2 text-[12px]" onClick={() => void act(() => service.releaseTask(selected.id ?? "", { reason: t("dispatch.release_reason", "无法继续履约") }))}>
                      {t("dispatch.release", "放弃任务")}
                    </button>
                  </>
                ) : null}
              </div>
              {selected.status === "in_service" && selected.profile === "instant" ? (
                <div className="mt-3 space-y-2">
                  <input aria-label={t("dispatch.delivery_note", "交付说明")} className="w-full h-[38px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={deliverNote} onChange={(e) => setDeliverNote(e.target.value)} placeholder={t("dispatch.delivery_note", "交付说明")} />
                  <input aria-label={t("dispatch.delivery_url", "交付凭证链接")} className="w-full h-[38px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={deliverUrl} onChange={(e) => setDeliverUrl(e.target.value)} placeholder="https://…" />
                  <button type="button" className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]" onClick={() => void act(() => service.deliverTask(selected.id ?? "", { deliveryNote: deliverNote, attachmentUrls: deliverUrl ? [deliverUrl] : [] }))}>
                    {t("dispatch.deliver", "提交交付")}
                  </button>
                </div>
              ) : null}

              {stages.length > 0 ? (
                <div className="mt-4">
                  <h3 className="text-[13px] font-bold mb-2">{t("dispatch.stages", "办理阶段")}</h3>
                  <ol className="space-y-3">
                    {stages.map((stage) => (
                      <li key={stage.id} className="text-[13px]">
                        <div className="flex justify-between">
                          <span>{text(stage.seq)}. {text(stage.name)}</span>
                          <span className="text-text-sub">{text(stage.status)}</span>
                        </div>
                        {(stage.status === "active" || stage.status === "blocked") ? (
                          <div className="mt-1 flex gap-2 items-center">
                            <input aria-label={`${t("dispatch.stage_note", "阶段交付说明")} ${text(stage.name)}`} className="flex-1 h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]" value={stageNotes[stage.id ?? ""] ?? ""} onChange={(e) => setStageNotes((prev) => ({ ...prev, [stage.id ?? ""]: e.target.value }))} placeholder={t("dispatch.stage_note", "阶段交付说明（含链接请分行填写）")} />
                            <button type="button" className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]" onClick={() => void act(() => service.submitStage(selected.id ?? "", stage.id ?? "", { deliverableNote: stageNotes[stage.id ?? ""], attachmentUrls: [] }))}>
                              {t("dispatch.submit_stage", "提交阶段")}
                            </button>
                          </div>
                        ) : null}
                      </li>
                    ))}
                  </ol>
                </div>
              ) : null}

              {materials.length > 0 ? (
                <div className="mt-4">
                  <h3 className="text-[13px] font-bold mb-2">{t("dispatch.materials", "办理材料")}</h3>
                  <ul className="space-y-2 text-[13px]">
                    {materials.map((material) => (
                      <li key={material.id} className="flex items-center justify-between gap-2">
                        <span>{text(material.name)} <span className="text-text-sub">({text(material.status)})</span></span>
                        {material.source === "requester" && material.status === "submitted" ? (
                          <span className="flex gap-2">
                            <button type="button" className="rounded-lg bg-primary-blue px-2 py-1.5 text-white text-[12px]" onClick={() => void act(() => service.reviewMaterial(selected.id ?? "", material.id ?? "", { action: "accept" }))}>
                              {t("dispatch.material_accept", "材料通过")}
                            </button>
                            <button type="button" className="rounded-lg border border-border-color px-2 py-1.5 text-[12px]" onClick={() => void act(() => service.reviewMaterial(selected.id ?? "", material.id ?? "", { action: "reject", reviewNote: t("dispatch.material_reject_default", "材料不完整，请补充") }))}>
                              {t("dispatch.material_reject", "驳回补正")}
                            </button>
                          </span>
                        ) : null}
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </div>
          ) : null}
        </section>
          </>
        ) : null}
      </div>
    </PageLayout>
  );
}

export default DispatchWorkerPage;
