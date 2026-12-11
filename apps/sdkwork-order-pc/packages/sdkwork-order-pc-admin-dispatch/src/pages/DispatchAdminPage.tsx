import { useCallback, useEffect, useState, type FormEvent } from "react";
import { RefreshCw } from "lucide-react";
import { uuid } from "@sdkwork/utils/id";
import { getSdkworkOrderBackendSdkClient } from "@sdkwork/order-pc-admin-core";
import {
  createDispatchAdminService,
  type DispatchAdminService,
} from "../service";

export interface SdkworkOrderAdminDispatchPageProps {
  /** Injected service override (tests / composition hosts). */
  service?: DispatchAdminService;
}

const TASK_STATUSES = [
  "pending",
  "offering",
  "assigned",
  "arrived",
  "in_service",
  "delivered",
  "completed",
  "settled",
  "reassigning",
  "cancelled",
  "expired",
] as const;

function text(value: unknown): string {
  return value === null || value === undefined ? "" : String(value);
}

/**
 * Operator dispatch console (backend-admin surface): dual-track task
 * oversight (instant local + enterprise professional), manual assignment,
 * worker approval, credential review, stage-template activation, and
 * earning holds. All actions go through the injected backend SDK client;
 * the page never constructs HTTP calls itself.
 */
export function SdkworkOrderAdminDispatchPage({ service }: SdkworkOrderAdminDispatchPageProps) {
  const [resolvedService] = useState<DispatchAdminService>(
    () => service ?? createDispatchAdminService(getSdkworkOrderBackendSdkClient()),
  );
  const [error, setError] = useState<string>("");
  const [loading, setLoading] = useState(true);
  const [statusFilter, setStatusFilter] = useState("");
  const [profileFilter, setProfileFilter] = useState("");
  const [serviceTypeFilter, setServiceTypeFilter] = useState("");
  const [tasks, setTasks] = useState<unknown[]>([]);
  const [workers, setWorkers] = useState<unknown[]>([]);
  const [credentials, setCredentials] = useState<unknown[]>([]);
  const [templates, setTemplates] = useState<unknown[]>([]);
  const [earnings, setEarnings] = useState<unknown[]>([]);
  const [policies, setPolicies] = useState<unknown[]>([]);
  const [assignInputs, setAssignInputs] = useState<Record<string, string>>({});
  const [rejectReasons, setRejectReasons] = useState<Record<string, string>>({});
  const [templateForm, setTemplateForm] = useState({ serviceType: "", lines: "" });
  const [claimId, setClaimId] = useState("");
  const [handoffNotice, setHandoffNotice] = useState("");
  const [policyForm, setPolicyForm] = useState({
    serviceType: "",
    profile: "instant",
    defaultMode: "grab",
    maxRounds: "3",
    offerTtlSeconds: "300",
    commissionRateBp: "1000",
  });

  const reportError = useCallback((cause: unknown) => {
    setError(cause instanceof Error ? cause.message : "派单操作失败，请稍后重试。");
  }, []);

  const reload = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const [taskResult, workerResult, credentialResult, templateResult, earningResult, policyResult] =
        await Promise.all([
          resolvedService.listTasks({
            page: 1,
            pageSize: 50,
            status: statusFilter || undefined,
            profile: profileFilter || undefined,
            serviceType: serviceTypeFilter || undefined,
          }),
          resolvedService.listWorkers({ page: 1, pageSize: 50 }),
          resolvedService.listCredentialReviews({ page: 1, pageSize: 50 }),
          resolvedService.listTemplates(),
          resolvedService.listEarnings({ page: 1, pageSize: 50 }),
          resolvedService.listPolicies(),
        ]);
      setTasks(taskResult.items);
      setWorkers(workerResult.items);
      setCredentials(credentialResult.items);
      setTemplates(templateResult);
      setEarnings(earningResult.items);
      setPolicies(policyResult);
    } catch (cause) {
      reportError(cause);
    } finally {
      setLoading(false);
    }
  }, [resolvedService, statusFilter, profileFilter, serviceTypeFilter, reportError]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const [busy, setBusy] = useState(false);

  const act = async (run: () => Promise<unknown>) => {
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      setError("");
      await run();
      await reload();
    } catch (cause) {
      reportError(cause);
    } finally {
      setBusy(false);
    }
  };

  const onFilterSubmit = (event: FormEvent) => {
    event.preventDefault();
    void reload();
  };

  const onCreateTemplate = (event: FormEvent) => {
    event.preventDefault();
    const lines = templateForm.lines
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean)
      .map((line, index) => {
        const [stageCode = "", name = "", seqText = "", daysText = "", weightText = "", bizText = ""] =
          line.split("|").map((part) => part.trim());
        return {
          stageCode,
          name: name || stageCode,
          seq: Number(seqText) || index + 1,
          defaultDurationDays: Number(daysText) || 1,
          durationIsBusinessDays: bizText.toLowerCase() === "biz" || bizText.toLowerCase() === "true",
          deliverableRequired: true,
          clientConfirmRequired: true,
          earningWeightBp: Number(weightText) || 0,
          requiredMaterialCodes: [] as string[],
        };
      });
    void act(() =>
      resolvedService.createTemplate(
        { serviceType: templateForm.serviceType.trim(), items: lines },
        uuid(),
      ),
    );
  };

  return (
    <div className="dispatch-admin-page">
      <header>
        <h1>派单运营台</h1>
        <p>即时任务与企业专业服务的任务监督、人工指派、服务者与资质审核、阶段模板与收益冻结。</p>
        <button type="button" onClick={() => void reload()} aria-label="刷新派单数据">
          <RefreshCw aria-hidden size={16} /> 刷新
        </button>
      </header>
      {error ? (
        <p role="alert" className="dispatch-admin-error">
          {error}
        </p>
      ) : null}
      {loading ? <p aria-live="polite">加载中…</p> : null}

      <section aria-labelledby="dispatch-claim-handoff-title">
        <h2 id="dispatch-claim-handoff-title">需求认领交接</h2>
        <p>为已授予的需求认领创建交接订单（幂等：重复提交返回既有订单）。订单付款成功后自动生成记录型派单任务。</p>
        <label>
          认领 ID{" "}
          <input
            aria-label="认领 ID"
            value={claimId}
            onChange={(event) => setClaimId(event.target.value)}
            placeholder="demand claim id"
          />
        </label>{" "}
        <button
          type="button"
          disabled={busy || !claimId.trim()}
          onClick={() =>
            void act(async () => {
              const handoff = await resolvedService.createClaimHandoff(claimId.trim(), uuid());
              setHandoffNotice(
                `交接订单 ${handoff.orderNo}（${handoff.status}）${handoff.reused ? "，既有订单复用" : "，已创建"}`,
              );
            })
          }
        >
          创建交接订单
        </button>
        {handoffNotice ? (
          <p role="status" className="dispatch-admin-notice">
            {handoffNotice}
          </p>
        ) : null}
      </section>

      <section aria-labelledby="dispatch-tasks-title">
        <h2 id="dispatch-tasks-title">派单任务</h2>
        <form onSubmit={onFilterSubmit} aria-label="任务筛选">
          <label>
            状态{" "}
            <select
              aria-label="任务状态"
              value={statusFilter}
              onChange={(event) => setStatusFilter(event.target.value)}
            >
              <option value="">全部</option>
              {TASK_STATUSES.map((status) => (
                <option key={status} value={status}>
                  {status}
                </option>
              ))}
            </select>
          </label>{" "}
          <label>
            轨道{" "}
            <select
              aria-label="业务轨道"
              value={profileFilter}
              onChange={(event) => setProfileFilter(event.target.value)}
            >
              <option value="">全部</option>
              <option value="instant">即时任务</option>
              <option value="professional">企业专业服务</option>
            </select>
          </label>{" "}
          <label>
            服务类型{" "}
            <input
              aria-label="服务类型"
              value={serviceTypeFilter}
              onChange={(event) => setServiceTypeFilter(event.target.value)}
              placeholder="如 errand / trademark"
            />
          </label>{" "}
          <button type="submit">查询</button>
        </form>
        <table>
          <thead>
            <tr>
              <th scope="col">任务号</th>
              <th scope="col">轨道 / 品类</th>
              <th scope="col">状态</th>
              <th scope="col">金额 / 服务者收益</th>
              <th scope="col">下单人</th>
              <th scope="col">服务者</th>
              <th scope="col">操作</th>
            </tr>
          </thead>
          <tbody>
            {(tasks as Record<string, unknown>[]).map((task) => {
              const taskId = text(task["id"]);
              return (
                <tr key={taskId}>
                  <td>{text(task["dispatchNo"])}</td>
                  <td>
                    {text(task["profile"])} / {text(task["serviceType"])}
                  </td>
                  <td>{text(task["status"])}</td>
                  <td>
                    {text(task["amount"])} {text(task["currency"])} / {text(task["workerEarning"])}
                  </td>
                  <td>{text(task["requesterUserId"])}</td>
                  <td>{text(task["assignedWorkerId"]) || "—"}</td>
                  <td>
                    <input
                      aria-label={`指派服务者用户 ID（任务 ${taskId}）`}
                      placeholder="服务者 userId"
                      value={assignInputs[taskId] ?? ""}
                      onChange={(event) =>
                        setAssignInputs((prev) => ({ ...prev, [taskId]: event.target.value }))
                      }
                    />{" "}
                    <button
                      type="button"
                      onClick={() =>
                        void act(() =>
                          resolvedService.assignTask(taskId, assignInputs[taskId] ?? "", uuid()),
                        )
                      }
                    >
                      指派
                    </button>{" "}
                    <button
                      type="button"
                      onClick={() => void act(() => resolvedService.reopenTask(taskId, uuid()))}
                    >
                      重开
                    </button>{" "}
                    <button
                      type="button"
                      onClick={() => void act(() => resolvedService.cancelTask(taskId, undefined, uuid()))}
                    >
                      取消
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {tasks.length === 0 && !loading ? <p>暂无派单任务。</p> : null}
      </section>

      <section aria-labelledby="dispatch-workers-title">
        <h2 id="dispatch-workers-title">服务者</h2>
        <table>
          <thead>
            <tr>
              <th scope="col">编号</th>
              <th scope="col">用户</th>
              <th scope="col">状态</th>
              <th scope="col">品类</th>
              <th scope="col">评分 / 完成数</th>
              <th scope="col">操作</th>
            </tr>
          </thead>
          <tbody>
            {(workers as Record<string, unknown>[]).map((worker) => {
              const workerId = text(worker["id"]);
              return (
                <tr key={workerId}>
                  <td>{text(worker["workerNo"])}</td>
                  <td>{text(worker["userId"])}</td>
                  <td>{text(worker["status"])}</td>
                  <td>{Array.isArray(worker["serviceTypes"]) ? (worker["serviceTypes"] as string[]).join("、") : ""}</td>
                  <td>
                    {text(worker["rating"])} / {text(worker["completedCount"])}
                  </td>
                  <td>
                    <button type="button" onClick={() => void act(() => resolvedService.approveWorker(workerId, uuid()))}>
                      通过
                    </button>{" "}
                    <button type="button" onClick={() => void act(() => resolvedService.suspendWorker(workerId, uuid()))}>
                      停用
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </section>

      <section aria-labelledby="dispatch-credentials-title">
        <h2 id="dispatch-credentials-title">资质证件审核</h2>
        <table>
          <thead>
            <tr>
              <th scope="col">证件类型</th>
              <th scope="col">证号</th>
              <th scope="col">服务者</th>
              <th scope="col">操作</th>
            </tr>
          </thead>
          <tbody>
            {(credentials as Record<string, unknown>[]).map((credential) => {
              const credentialId = text(credential["id"]);
              const workerId = text(credential["workerId"]);
              return (
                <tr key={credentialId}>
                  <td>{text(credential["credentialType"])}</td>
                  <td>{text(credential["certNo"])}</td>
                  <td>{workerId}</td>
                  <td>
                    <input
                      aria-label={`驳回理由（证件 ${credentialId}）`}
                      placeholder="驳回理由"
                      value={rejectReasons[credentialId] ?? ""}
                      onChange={(event) =>
                        setRejectReasons((prev) => ({ ...prev, [credentialId]: event.target.value }))
                      }
                    />{" "}
                    <button
                      type="button"
                      onClick={() => void act(() => resolvedService.verifyCredential(workerId, credentialId, uuid()))}
                    >
                      通过
                    </button>{" "}
                    <button
                      type="button"
                      onClick={() =>
                        void act(() =>
                          resolvedService.rejectCredential(
                            workerId,
                            credentialId,
                            rejectReasons[credentialId] ?? "",
                            uuid(),
                          ),
                        )
                      }
                    >
                      驳回
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {credentials.length === 0 && !loading ? <p>暂无待审核证件。</p> : null}
      </section>

      <section aria-labelledby="dispatch-templates-title">
        <h2 id="dispatch-templates-title">专业阶段模板</h2>
        <table>
          <thead>
            <tr>
              <th scope="col">品类</th>
              <th scope="col">版本</th>
              <th scope="col">状态</th>
              <th scope="col">阶段数</th>
              <th scope="col">操作</th>
            </tr>
          </thead>
          <tbody>
            {(templates as Record<string, unknown>[]).map((template) => {
              const templateId = text(template["id"]);
              const items = Array.isArray(template["items"]) ? (template["items"] as unknown[]) : [];
              return (
                <tr key={templateId}>
                  <td>{text(template["serviceType"])}</td>
                  <td>v{text(template["version"])}</td>
                  <td>{text(template["status"])}</td>
                  <td>{items.length}</td>
                  <td>
                    <button
                      type="button"
                      onClick={() => void act(() => resolvedService.activateTemplate(templateId, uuid()))}
                    >
                      激活
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        <form onSubmit={onCreateTemplate} aria-label="新建阶段模板">
          <h3>新建模板（草稿）</h3>
          <label>
            服务类型{" "}
            <input
              aria-label="模板服务类型"
              required
              value={templateForm.serviceType}
              onChange={(event) => setTemplateForm((prev) => ({ ...prev, serviceType: event.target.value }))}
              placeholder="company_registration"
            />
          </label>
          <div>
            <label htmlFor="dispatch-template-lines">阶段行（每行：代码|名称|序号|工期天数|收益权重基点|可选 biz=按工作日）</label>
            <textarea
              id="dispatch-template-lines"
              required
              rows={4}
              value={templateForm.lines}
              onChange={(event) => setTemplateForm((prev) => ({ ...prev, lines: event.target.value }))}
              placeholder={"collect|材料收集|1|2|2000\nfile|提交登记|2|5|3000"}
            />
          </div>
          <button type="submit">创建草稿</button>
        </form>
      </section>

      <section aria-labelledby="dispatch-policies-title">
        <h2 id="dispatch-policies-title">派单策略</h2>
        <table>
          <thead>
            <tr>
              <th scope="col">品类</th>
              <th scope="col">轨道</th>
              <th scope="col">默认模式</th>
              <th scope="col">轮次 / TTL</th>
              <th scope="col">佣金基点</th>
            </tr>
          </thead>
          <tbody>
            {(policies as Record<string, unknown>[]).map((policy) => (
              <tr key={text(policy["id"])}>
                <td>{text(policy["serviceType"])}</td>
                <td>{text(policy["profile"])}</td>
                <td>{text(policy["defaultMode"])}</td>
                <td>
                  {text(policy["maxRounds"])} / {text(policy["offerTtlSeconds"])}s
                </td>
                <td>{text(policy["commissionRateBp"])}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void act(() =>
              resolvedService.upsertPolicy(
                {
                  organizationId: "0",
                  serviceType: policyForm.serviceType.trim(),
                  profile: policyForm.profile as "instant" | "professional",
                  defaultMode: policyForm.defaultMode as "assign" | "grab" | "auto",
                  maxRounds: Number(policyForm.maxRounds) || undefined,
                  offerTtlSeconds: Number(policyForm.offerTtlSeconds) || undefined,
                  commissionRateBp: Number(policyForm.commissionRateBp) || undefined,
                },
                uuid(),
              ),
            );
          }}
          aria-label="新建或更新派单策略"
        >
          <h3>新建 / 更新策略（按品类+轨道 upsert）</h3>
          <label>
            品类{" "}
            <input
              aria-label="策略品类"
              value={policyForm.serviceType}
              onChange={(event) => setPolicyForm((prev) => ({ ...prev, serviceType: event.target.value }))}
              placeholder="如 errand / trademark"
            />
          </label>{" "}
          <label>
            轨道{" "}
            <select
              aria-label="策略轨道"
              value={policyForm.profile}
              onChange={(event) => setPolicyForm((prev) => ({ ...prev, profile: event.target.value }))}
            >
              <option value="instant">即时任务</option>
              <option value="professional">企业专业服务</option>
            </select>
          </label>{" "}
          <label>
            默认模式{" "}
            <select
              aria-label="策略默认模式"
              value={policyForm.defaultMode}
              onChange={(event) => setPolicyForm((prev) => ({ ...prev, defaultMode: event.target.value }))}
            >
              <option value="grab">抢单</option>
              <option value="assign">指派</option>
              <option value="auto">自动</option>
            </select>
          </label>{" "}
          <label>
            轮次{" "}
            <input
              aria-label="最大轮次"
              value={policyForm.maxRounds}
              onChange={(event) => setPolicyForm((prev) => ({ ...prev, maxRounds: event.target.value }))}
              size={4}
            />
          </label>{" "}
          <label>
            TTL秒{" "}
            <input
              aria-label="邀约TTL秒"
              value={policyForm.offerTtlSeconds}
              onChange={(event) => setPolicyForm((prev) => ({ ...prev, offerTtlSeconds: event.target.value }))}
              size={5}
            />
          </label>{" "}
          <label>
            佣金基点{" "}
            <input
              aria-label="佣金基点"
              value={policyForm.commissionRateBp}
              onChange={(event) => setPolicyForm((prev) => ({ ...prev, commissionRateBp: event.target.value }))}
              size={6}
            />
          </label>{" "}
          <button type="submit" disabled={busy || !policyForm.serviceType.trim()}>
            保存策略
          </button>
        </form>
      </section>

      <section aria-labelledby="dispatch-earnings-title">
        <h2 id="dispatch-earnings-title">服务者收益</h2>
        <table>
          <thead>
            <tr>
              <th scope="col">任务</th>
              <th scope="col">状态</th>
              <th scope="col">净收益</th>
              <th scope="col">操作</th>
            </tr>
          </thead>
          <tbody>
            {(earnings as Record<string, unknown>[]).map((earning) => {
              const earningId = text(earning["id"]);
              return (
                <tr key={earningId}>
                  <td>{text(earning["taskId"])}</td>
                  <td>{text(earning["status"])}</td>
                  <td>
                    {text(earning["netAmount"])} {text(earning["currency"])}
                  </td>
                  <td>
                    <button type="button" onClick={() => void act(() => resolvedService.settleEarning(earningId, uuid()))}>
                      解冻结算
                    </button>{" "}
                    <button type="button" onClick={() => void act(() => resolvedService.freezeEarning(earningId, uuid()))}>
                      冻结
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </section>
    </div>
  );
}

export default SdkworkOrderAdminDispatchPage;
