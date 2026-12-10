import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { ClipboardList, RefreshCw } from "lucide-react";
import { PageLayout } from "@sdkwork/ui-mobile-react";
import type {
  DispatchMaterial,
  DispatchStage,
  DispatchTask,
} from "@sdkwork/order-app-sdk";

import {
  createDispatchService,
  type DispatchPort,
} from "../services/DispatchService";

export interface DispatchRequesterPageProps {
  service?: DispatchPort;
}

function text(value: unknown): string {
  return value === null || value === undefined ? "" : String(value);
}

/**
 * Requester-side dispatch tracking: tasks created from the signed-in user's
 * paid service orders, professional stage confirmations, material uploads,
 * and final acceptance. The service is injected by the H5 bootstrap.
 */
export function DispatchRequesterPage({ service: serviceProp }: DispatchRequesterPageProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const service = serviceProp ?? createDispatchService();
  const [tasks, setTasks] = useState<DispatchTask[]>([]);
  const [selectedId, setSelectedId] = useState<string>("");
  const [stages, setStages] = useState<DispatchStage[]>([]);
  const [materials, setMaterials] = useState<DispatchMaterial[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [materialUrls, setMaterialUrls] = useState<Record<string, string>>({});
  const [rejectReasons, setRejectReasons] = useState<Record<string, string>>({});

  const [busy, setBusy] = useState(false);

  const loadTasks = useCallback(
    async (quiet = false) => {
      if (!quiet) {
        setLoading(true);
        setError(null);
      }
      try {
        const result = await service.listMyTasks({ role: "requester", page: 1, pageSize: 50 });
        setTasks(result.items);
        setSelectedId((current) => current || result.items[0]?.id || "");
      } catch (cause) {
        if (!quiet) {
          setError(cause instanceof Error ? cause.message : t("dispatch.load_failed", "加载失败"));
        }
      } finally {
        if (!quiet) {
          setLoading(false);
        }
      }
    },
    [service, t],
  );

  useEffect(() => {
    void loadTasks();
  }, [loadTasks]);

  // Waiting-room polling: while any task is still pending/offering, quietly
  // refresh every 3s so assignment lands without a manual reload.
  useEffect(() => {
    const waiting = tasks.some((task) => task.status === "pending" || task.status === "offering");
    if (!waiting) {
      return;
    }
    const timer = setInterval(() => {
      void loadTasks(true);
    }, 3000);
    return () => clearInterval(timer);
  }, [tasks, loadTasks]);

  useEffect(() => {
    if (!selectedId) {
      setStages([]);
      setMaterials([]);
      return;
    }
    let cancelled = false;
    (async () => {
      try {
        const [stageList, materialList] = await Promise.all([
          service.listStages(selectedId).catch(() => [] as DispatchStage[]),
          service.listMaterials(selectedId).catch(() => [] as DispatchMaterial[]),
        ]);
        if (!cancelled) {
          setStages(stageList);
          setMaterials(materialList);
        }
      } catch {
        if (!cancelled) {
          setStages([]);
          setMaterials([]);
        }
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
      await loadTasks();
      if (selectedId) {
        const [stageList, materialList] = await Promise.all([
          service.listStages(selectedId).catch(() => [] as DispatchStage[]),
          service.listMaterials(selectedId).catch(() => [] as DispatchMaterial[]),
        ]);
        setStages(stageList);
        setMaterials(materialList);
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : t("dispatch.action_failed", "操作失败"));
    } finally {
      setBusy(false);
    }
  };

  const selected = tasks.find((task) => task.id === selectedId);

  return (
    <PageLayout title={t("dispatch.requester_title", "我的派单")} bgClass="bg-bg-color">
      <div className="flex-1 overflow-y-auto p-4 pb-32">
        <div className="flex items-center justify-between mb-4">
          <div className="flex items-center gap-2">
            <ClipboardList className="w-5 h-5 text-text-sub" strokeWidth={1.5} />
            <span className="text-[15px] font-bold">{t("dispatch.my_tasks", "我的服务订单")}</span>
          </div>
          <div className="flex items-center gap-3">
            <button type="button" className="text-[12px] text-primary-blue" onClick={() => navigate("/dispatch/worker")}>
              {t("dispatch.worker_center_link", "接单/抢单中心")}
            </button>
            <button
              type="button"
              aria-label={t("dispatch.refresh", "刷新")}
              className="text-text-sub"
              onClick={() => void loadTasks()}
            >
              <RefreshCw className="w-5 h-5" />
            </button>
          </div>
        </div>

        {error ? (
          <div role="alert" className="mb-4 rounded-xl bg-red-50 p-3 text-[13px] text-red-600">
            {error}
          </div>
        ) : null}
        {loading ? <p className="text-text-sub text-[13px]">{t("dispatch.loading", "加载中…")}</p> : null}
        {!loading && tasks.length === 0 ? (
          <p className="text-text-sub text-[13px]">{t("dispatch.no_tasks", "暂无派单中的服务订单。")}</p>
        ) : null}

        <div className="space-y-3">
          {tasks.map((task) => (
            <button
              key={task.id}
              type="button"
              aria-current={task.id === selectedId ? "true" : undefined}
              onClick={() => setSelectedId(task.id ?? "")}
              className="block w-full text-left bg-chat-other-bg rounded-2xl p-4 shadow-sm border border-border-color"
            >
              <div className="flex items-center justify-between">
                <span className="text-[14px] font-bold text-text-main">{text(task.dispatchNo)}</span>
                <span className="text-[12px] text-primary-blue">{text(task.status)}</span>
              </div>
              <div className="mt-1 text-[12px] text-text-sub">
                {text(task.profile)} · {text(task.serviceType)} · ¥{text(task.amount)}
              </div>
              {task.assignedWorkerId ? (
                <div className="mt-1 text-[12px] text-text-sub">
                  {t("dispatch.assigned_worker", "服务者")}：{text(task.workerNickname) || text(task.assignedWorkerId)}
                  {task.workerRating ? ` · ${text(task.workerRating)}★` : ""}
                </div>
              ) : (
                <div className="mt-1 text-[12px] text-text-sub">{t("dispatch.waiting_worker", "等待服务者接单…")}</div>
              )}
            </button>
          ))}
        </div>

        {selected ? (
          <div className="mt-4 space-y-4">
            <div className="flex gap-2">
              {(selected.status === "pending" || selected.status === "offering") && (
                <button
                  type="button"
                  className="rounded-xl bg-red-500 px-4 py-2 text-white text-[13px]"
                  onClick={() => void act(() => service.cancelTask(selected.id ?? ""))}
                >
                  {t("dispatch.cancel", "取消并退款")}
                </button>
              )}
              {selected.status === "delivered" && (
                <>
                  <button
                    type="button"
                    className="rounded-xl bg-primary-blue px-4 py-2 text-white text-[13px]"
                    onClick={() => void act(() => service.completeTask(selected.id ?? ""))}
                  >
                    {t("dispatch.complete", "确认完成")}
                  </button>
                  <button
                    type="button"
                    className="rounded-xl border border-border-color px-4 py-2 text-[13px]"
                    onClick={() =>
                      void act(() =>
                        service.reworkTask(selected.id ?? "", {
                          reason: t("dispatch.rework_default", "交付不符合要求，请返工"),
                        }),
                      )
                    }
                  >
                    {t("dispatch.rework", "返工")}
                  </button>
                </>
              )}
            </div>

            {stages.length > 0 ? (
              <section aria-labelledby="dispatch-stages-title" className="bg-chat-other-bg rounded-2xl p-4 border border-border-color">
                <h2 id="dispatch-stages-title" className="text-[14px] font-bold mb-3">
                  {t("dispatch.stages", "办理阶段")}
                </h2>
                <ol className="space-y-3">
                  {stages.map((stage) => (
                    <li key={stage.id} className="text-[13px]">
                      <div className="flex justify-between">
                        <span className="font-medium text-text-main">
                          {text(stage.seq)}. {text(stage.name)}
                        </span>
                        <span className="text-text-sub">{text(stage.status)}</span>
                      </div>
                      {stage.dueAt ? (
                        <div className="text-[12px] text-text-sub">
                          {t("dispatch.due_at", "期限")}：{text(stage.dueAt)}
                        </div>
                      ) : null}
                      {stage.status === "submitted" ? (
                        <div className="mt-2 flex gap-2 items-center">
                          <input
                            aria-label={`${t("dispatch.reject_reason", "驳回理由")} ${text(stage.name)}`}
                            className="flex-1 h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]"
                            value={rejectReasons[stage.id ?? ""] ?? ""}
                            onChange={(event) =>
                              setRejectReasons((prev) => ({ ...prev, [stage.id ?? ""]: event.target.value }))
                            }
                            placeholder={t("dispatch.reject_reason", "驳回理由")}
                          />
                          <button
                            type="button"
                            className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]"
                            onClick={() =>
                              void act(() => service.confirmStage(selected.id ?? "", stage.id ?? ""))
                            }
                          >
                            {t("dispatch.confirm_stage", "确认")}
                          </button>
                          <button
                            type="button"
                            className="rounded-lg border border-border-color px-3 py-2 text-[12px]"
                            onClick={() =>
                              void act(() =>
                                service.rejectStage(selected.id ?? "", stage.id ?? "", {
                                  reason: rejectReasons[stage.id ?? ""] ?? "",
                                }),
                              )
                            }
                          >
                            {t("dispatch.reject_stage", "驳回")}
                          </button>
                        </div>
                      ) : null}
                    </li>
                  ))}
                </ol>
              </section>
            ) : null}

            {materials.length > 0 ? (
              <section aria-labelledby="dispatch-materials-title" className="bg-chat-other-bg rounded-2xl p-4 border border-border-color">
                <h2 id="dispatch-materials-title" className="text-[14px] font-bold mb-3">
                  {t("dispatch.materials", "办理材料")}
                </h2>
                <ul className="space-y-3">
                  {materials.map((material) => (
                    <li key={material.id} className="text-[13px]">
                      <div className="flex justify-between">
                        <span className="text-text-main">
                          {text(material.name)}
                          {material.required ? " *" : ""}
                        </span>
                        <span className="text-text-sub">{text(material.status)}</span>
                      </div>
                      {material.source === "requester" &&
                      (material.status === "pending" || material.status === "rejected") ? (
                        <div className="mt-2 flex gap-2 items-center">
                          <input
                            aria-label={`${t("dispatch.material_url", "材料链接")} ${text(material.name)}`}
                            className="flex-1 h-[36px] px-3 rounded-lg border border-border-color bg-chat-other-bg text-[13px]"
                            value={materialUrls[material.id ?? ""] ?? ""}
                            onChange={(event) =>
                              setMaterialUrls((prev) => ({ ...prev, [material.id ?? ""]: event.target.value }))
                            }
                            placeholder="https://…"
                          />
                          <button
                            type="button"
                            className="rounded-lg bg-primary-blue px-3 py-2 text-white text-[12px]"
                            onClick={() =>
                              void act(() =>
                                service.submitMaterial(selected.id ?? "", material.id ?? "", [
                                  materialUrls[material.id ?? ""] ?? "",
                                ]),
                              )
                            }
                          >
                            {t("dispatch.submit_material", "提交")}
                          </button>
                        </div>
                      ) : null}
                      {material.reviewNote ? (
                        <div className="mt-1 text-[12px] text-red-500">{text(material.reviewNote)}</div>
                      ) : null}
                    </li>
                  ))}
                </ul>
              </section>
            ) : null}
          </div>
        ) : null}
      </div>
    </PageLayout>
  );
}

export default DispatchRequesterPage;
