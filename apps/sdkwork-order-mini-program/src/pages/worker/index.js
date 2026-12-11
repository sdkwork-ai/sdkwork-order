const dispatchService = require("../../services/dispatch-service");
const session = require("../../services/session");

Page({
  data: {
    worker: null,
    applyTypesText: "errand",
    offers: [],
    tasks: [],
    selectedId: "",
    stages: [],
    materials: [],
    earnings: null,
    loading: true,
    busy: false,
    error: "",
    deliverNote: "",
    deliverUrl: "",
    stageNotes: {},
    coords: null,
    credentials: [],
    earningItems: [],
    credType: "",
    credNo: "",
    credAuthority: "",
    credUrl: "",
  },

  _heartbeatTimer: null,

  onLoad(options) {
    if (options && options.taskId) {
      this.setData({ selectedId: options.taskId });
    }
  },

  onShow() {
    if (!session.isLoggedIn()) {
      wx.navigateTo({ url: "/pages/login/index" });
      return;
    }
    this.loadAll();
  },

  async loadAll() {
    this.setData({ loading: true, error: "" });
    try {
      const worker = await dispatchService.myWorker().catch(() => null);
      const [taskResult, offers, summary, credentials, earningItems] = await Promise.all([
        dispatchService.listMyTasks({ role: "worker", page: 1, pageSize: 50 }).catch(() => ({ items: [] })),
        worker ? dispatchService.listMyOffers().catch(() => []) : Promise.resolve([]),
        worker ? dispatchService.earningSummary().catch(() => null) : Promise.resolve(null),
        worker ? dispatchService.listCredentials().catch(() => []) : Promise.resolve([]),
        worker ? dispatchService.listEarnings().catch(() => []) : Promise.resolve([]),
      ]);
      this.setData({
        worker,
        tasks: taskResult.items,
        offers,
        earnings: summary,
        credentials,
        earningItems,
        loading: false,
        selectedId: this.data.selectedId || (taskResult.items[0] && taskResult.items[0].id) || "",
      });
      this.loadDetail(this.data.selectedId);
    } catch (error) {
      this.setData({ loading: false, error: (error && error.message) || "加载失败" });
    }
  },

  async loadDetail(taskId) {
    if (!taskId) {
      this.setData({ stages: [], materials: [] });
      return;
    }
    try {
      const [stages, materials] = await Promise.all([
        dispatchService.listStages(taskId).catch(() => []),
        dispatchService.listMaterials(taskId).catch(() => []),
      ]);
      this.setData({ stages, materials });
    } catch (error) {
      this.setData({ stages: [], materials: [] });
    }
  },

  async runAction(action) {
    if (this.data.busy) return null;
    this.setData({ busy: true });
    try {
      this.setData({ error: "" });
      const result = await action();
      await this.loadAll();
      return result;
    } catch (error) {
      this.setData({ error: (error && error.message) || "操作失败" });
      return null;
    } finally {
      this.setData({ busy: false });
    }
  },

  selectedTask() {
    return this.data.tasks.find((task) => task.id === this.data.selectedId) || null;
  },

  onApplyTypesInput(event) {
    this.setData({ applyTypesText: event.detail.value });
  },

  onDeliverNoteInput(event) {
    this.setData({ deliverNote: event.detail.value });
  },

  onDeliverUrlInput(event) {
    this.setData({ deliverUrl: event.detail.value });
  },

  onCredTypeInput(event) {
    this.setData({ credType: event.detail.value });
  },

  onCredNoInput(event) {
    this.setData({ credNo: event.detail.value });
  },

  onCredAuthorityInput(event) {
    this.setData({ credAuthority: event.detail.value });
  },

  onCredUrlInput(event) {
    this.setData({ credUrl: event.detail.value });
  },

  submitCredential() {
    if (!this.data.credType.trim() || !this.data.credNo.trim()) {
      this.setData({ error: "请填写证件类型与证件编号" });
      return;
    }
    this.runAction(() =>
      dispatchService.createCredential({
        credentialType: this.data.credType.trim(),
        certNo: this.data.credNo.trim(),
        issuingAuthority: this.data.credAuthority.trim() || undefined,
        attachmentUrls: this.data.credUrl ? [this.data.credUrl] : [],
      }),
    );
  },

  onStageNoteInput(event) {
    const stageId = event.currentTarget.dataset.id;
    this.setData({ [`stageNotes.${stageId}`]: event.detail.value });
  },

  selectTask(event) {
    const taskId = event.currentTarget.dataset.id;
    this.setData({ selectedId: taskId });
    this.loadDetail(taskId);
  },

  applyWorker() {
    const serviceTypes = this.data.applyTypesText
      .split(",")
      .map((part) => part.trim())
      .filter(Boolean);
    this.runAction(() => dispatchService.applyWorker(serviceTypes));
  },

  toggleOnline() {
    const online = !this.data.worker || this.data.worker.onlineStatus !== "online";
    this.runAction(() => dispatchService.setWorkerOnline(online));
  },

  onHide() {
    this.stopHeartbeat();
  },

  onUnload() {
    this.stopHeartbeat();
  },

  stopHeartbeat() {
    if (this._heartbeatTimer) {
      clearInterval(this._heartbeatTimer);
      this._heartbeatTimer = null;
    }
  },

  startHeartbeat(coords) {
    this.stopHeartbeat();
    // Heartbeat: refresh the server-side position every minute while this
    // page is open so auto-dispatch freshness filters keep matching.
    this._heartbeatTimer = setInterval(() => {
      if (this.data.worker && this.data.worker.onlineStatus === "online") {
        dispatchService.updateLocation(coords.lat, coords.lng).catch(() => undefined);
      }
    }, 60000);
  },

  shareLocation() {
    wx.getLocation({
      type: "gcj02",
      success: (res) => {
        const coords = { lat: res.latitude, lng: res.longitude };
        this.setData({ coords });
        this.startHeartbeat(coords);
        this.runAction(() => dispatchService.updateLocation(coords.lat, coords.lng));
      },
      fail: () => this.setData({ error: "定位被拒绝，可继续在无位置模式下接单" }),
    });
  },

  acceptOffer(event) {
    const taskId = event.currentTarget.dataset.id;
    this.runAction(async () => {
      await dispatchService.acceptTask(taskId);
      this.setData({ selectedId: taskId });
    });
  },

  declineOffer(event) {
    const taskId = event.currentTarget.dataset.id;
    this.runAction(() => dispatchService.declineTask(taskId));
  },

  arrive() {
    const task = this.selectedTask();
    if (task) this.runAction(() => dispatchService.arriveTask(task.id));
  },

  start() {
    const task = this.selectedTask();
    if (task) this.runAction(() => dispatchService.startTask(task.id));
  },

  release() {
    const task = this.selectedTask();
    if (task) this.runAction(() => dispatchService.releaseTask(task.id, "无法继续履约"));
  },

  deliver() {
    const task = this.selectedTask();
    if (!task) return;
    const urls = this.data.deliverUrl ? [this.data.deliverUrl] : [];
    this.runAction(() => dispatchService.deliverTask(task.id, this.data.deliverNote, urls));
  },

  submitStage(event) {
    const stageId = event.currentTarget.dataset.id;
    const task = this.selectedTask();
    if (!task) return;
    this.runAction(() =>
      dispatchService.submitStage(task.id, stageId, this.data.stageNotes[stageId] || "", []),
    );
  },

  reviewMaterial(event) {
    const materialId = event.currentTarget.dataset.id;
    const action = event.currentTarget.dataset.action;
    const task = this.selectedTask();
    if (!task) return;
    this.runAction(() =>
      dispatchService.reviewMaterial(
        task.id,
        materialId,
        action,
        action === "reject" ? "材料不完整，请补充" : undefined,
      ),
    );
  },

  goGrab() {
    wx.navigateTo({ url: "/pages/grab/index" });
  },
});
