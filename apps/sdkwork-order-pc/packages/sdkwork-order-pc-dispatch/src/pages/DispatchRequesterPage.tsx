import { useCallback, useEffect, useRef, useState } from "react";
import { RefreshCw } from "lucide-react";
import type {
  DispatchMaterial,
  DispatchStage,
  DispatchTask,
} from "@sdkwork/order-pc-core/sdk";

import {
  createDispatchAppService,
  type DispatchAppService,
} from "../service";

export interface SdkworkOrderPcDispatchRequesterPageProps {
  /** Injected service override (tests / composition hosts). */
  service?: DispatchAppService;
}

function text(value: unknown): string {
  return value === null || value === undefined ? "" : String(value);
}

/**
 * PC requester dispatch tracking (我的派单): task list, contextual actions
 * (cancel while waiting, confirm/rework after delivery), professional
 * stage confirmation/rejection, and requester material submission.
 * While any task is pending/offering the list quietly refreshes every
 * 3s so assignment lands without a manual reload (same waiting-room
 * polling as H5). The page never constructs SDK clients.
 */
export function SdkworkOrderPcDispatchRequesterPage({
  service: serviceProp,
}: SdkworkOrderPcDispatchRequesterPageProps) {
  const [service] = useState<DispatchAppService>(
    () => serviceProp ?? createDispatchAppService(),
  );
  const [tasks, setTasks] = useState<DispatchTask[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [stages, setStages] = useState<DispatchStage[]>([]);
  const [materials, setMaterials] = useState<DispatchMaterial[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [materialUrls, setMaterialUrls] = useState<Record<string, string>>({});
  const [rejectReasons, setRejectReasons] = useState<Record<string, string>>({});
  const selectedIdRef = useRef("");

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

  const loadTasks = useCallback(
    async (quiet = false) => {
      if (!quiet) {
        setLoading(true);
        setError("");
      }
      try {
        const result = await service.listMyTasks({
          role: "requester",
          page: 1,
          pageSize: 50,
        });
        setTasks(result.items);
        const next = selectedIdRef.current || result.items[0]?.id || "";
        selectedIdRef.current = next;
        setSelectedId(next);
        void loadDetail(next);
      } catch (cause) {
        if (!quiet) {
          setError(cause instanceof Error ? cause.message : "加载失败，请稍后重试。");
        }
      } finally {
        if (!quiet) {
          setLoading(false);
        }
      }
    },
    [service, loadDetail],
  );

  useEffect(() => {
    void loadTasks();
  }, [loadTasks]);

  // Waiting-room polling: while any task is still pending/offering, quietly
  // refresh every 3s so assignment lands without a manual reload.
  useEffect(() => {
    const waiting = tasks.some(
      (task) => task.status === "pending" || task.status === "offering",
    );
    if (!waiting) {
      return;
    }
    const timer = setInterval(() => {
      void loadTasks(true);
    }, 3000);
    return () => clearInterval(timer);
  }, [tasks, loadTasks]);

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
      await loadTasks();
      if (selectedId) {
        await loadDetail(selectedId);
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "操作失败，请稍后重试。");
    } finally {
      setBusy(false);
    }
  };

  const selected = tasks.find((task) => task.id === selectedId);

  return (
    <div className="dispatch-requester">
      <header>
        <h1>我的派单</h1>
        <p>跟踪服务进度、确认阶段交付、补充材料并完成验收。</p>
        <div>
          <a href="/app/dispatch">接单中心</a>{" "}
          <a href="/app/dispatch/grab">抢单中心</a>{" "}
          <button type="button" onClick={() => void loadTasks()} aria-label="刷新">
            <RefreshCw aria-hidden size={16} /> 刷新
          </button>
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

      {!loading && tasks.length === 0 ? <p>暂无派单中的服务订单。</p> : null}

      <section aria-label="我的服务订单">
        <ul>
          {tasks.map((task) => (
            <li key={task.id}>
              <button
                type="button"
                aria-current={task.id === selectedId ? "true" : undefined}
                onClick={() => {
                  selectedIdRef.current = task.id ?? "";
                  setSelectedId(task.id ?? "");
                  void loadDetail(task.id ?? "");
                }}
              >
                {text(task.dispatchNo)} · {text(task.profile)} · {text(task.serviceType)} · ¥
                {text(task.amount)} · {text(task.status)}
              </button>
            </li>
          ))}
        </ul>
      </section>

      {selected ? (
        <section aria-label="任务详情">
          <p>
            {text(selected.dispatchNo)} · {text(selected.status)} · {text(selected.mode)}
            {selected.assignedWorkerId
              ? ` · 服务者 ${text(selected.workerNickname) || text(selected.assignedWorkerId)}`
              : " · 等待服务者接单"}
            {selected.pickupAddress ? ` · ${text(selected.pickupAddress)}` : ""}
            {selected.serviceDeadlineAt ? ` · 期限 ${text(selected.serviceDeadlineAt)}` : ""}
          </p>
          <div>
            {(selected.status === "pending" || selected.status === "offering") ? (
              <>
                <span>等待服务者接单，可取消并按规则退款。</span>{" "}
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void act(
                      () => service.cancelTask(selected.id ?? "", { reason: "PC 取消" }),
                      "已取消，退款将按未履约规则处理。",
                    )
                  }
                >
                  取消并退款
                </button>
              </>
            ) : null}
            {selected.status === "delivered" ? (
              <>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void act(() => service.completeTask(selected.id ?? ""), "已确认完成，收益将进入结算。")
                  }
                >
                  确认完成
                </button>{" "}
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void act(
                      () =>
                        service.reworkTask(selected.id ?? "", {
                          reason: "交付不符合要求，请返工",
                        }),
                      "已发起返工，服务者将重新交付。",
                    )
                  }
                >
                  返工
                </button>
              </>
            ) : null}
          </div>

          {stages.length > 0 ? (
            <div>
              <h3>办理阶段</h3>
              <ol>
                {stages.map((stage) => (
                  <li key={stage.id}>
                    {text(stage.seq)}. {text(stage.name)} · {text(stage.status)}
                    {stage.dueAt ? ` · 期限 ${text(stage.dueAt)}` : ""}
                    {stage.lastRejectReason ? ` · 驳回原因 ${text(stage.lastRejectReason)}` : ""}
                    {stage.status === "submitted" ? (
                      <>
                        {" "}
                        <input
                          aria-label={`驳回理由 ${text(stage.name)}`}
                          placeholder="驳回理由"
                          value={rejectReasons[stage.id ?? ""] ?? ""}
                          onChange={(e) =>
                            setRejectReasons((prev) => ({
                              ...prev,
                              [stage.id ?? ""]: e.target.value,
                            }))
                          }
                        />{" "}
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void act(
                              () => service.confirmStage(selected.id ?? "", stage.id ?? ""),
                              "阶段已确认。",
                            )
                          }
                        >
                          确认阶段
                        </button>{" "}
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() =>
                            void act(
                              () =>
                                service.rejectStage(selected.id ?? "", stage.id ?? "", {
                                  reason:
                                    rejectReasons[stage.id ?? ""] ||
                                    "交付不符合要求，请返工",
                                }),
                              "已驳回，服务者将返工该阶段。",
                            )
                          }
                        >
                          驳回返工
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
                    {text(material.name)}
                    {material.required ? " *" : ""} · {text(material.status)}
                    {material.reviewNote ? ` · ${text(material.reviewNote)}` : ""}
                    {material.source === "requester" &&
                    (material.status === "pending" || material.status === "rejected") ? (
                      <>
                        {" "}
                        <input
                          aria-label={`材料链接 ${text(material.name)}`}
                          placeholder="材料链接 https://…"
                          value={materialUrls[material.id ?? ""] ?? ""}
                          onChange={(e) =>
                            setMaterialUrls((prev) => ({
                              ...prev,
                              [material.id ?? ""]: e.target.value,
                            }))
                          }
                        />{" "}
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() => {
                            const url = materialUrls[material.id ?? ""];
                            if (!url) {
                              setError("请先填写材料链接。");
                              return;
                            }
                            void act(
                              () =>
                                service.submitMaterial(selected.id ?? "", material.id ?? "", [
                                  url,
                                ]),
                              "材料已提交。",
                            );
                          }}
                        >
                          提交材料
                        </button>
                      </>
                    ) : null}
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}

export default SdkworkOrderPcDispatchRequesterPage;
