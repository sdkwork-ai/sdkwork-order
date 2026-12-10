const dispatchService = require("../../services/dispatch-service");
const session = require("../../services/session");

Page({
  data: {
    tasks: [],
    selectedId: "",
    selectedTask: null,
    stages: [],
    materials: [],
    loading: true,
    busy: false,
    error: "",
    materialUrls: {},
    rejectReasons: {},
  },

  _waitTimer: null,

  onShow() {
    if (!session.isLoggedIn()) {
      wx.navigateTo({ url: "/pages/login/index" });
      return;
    }
    this.loadTasks();
    this.stopWaitTimer();
    // Waiting-room polling: while any task is pending/offering, quietly
    // refresh every 3s so assignment lands without a manual reload.
    this._waitTimer = setInterval(() => {
      const waiting = this.data.tasks.some(
        (task) => task.status === "pending" || task.status === "offering",
      );
      if (waiting && !this.data.busy) {
        this.loadTasks(true);
      }
    }, 3000);
  },

  onHide() {
    this.stopWaitTimer();
  },

  onUnload() {
    this.stopWaitTimer();
  },

  stopWaitTimer() {
    if (this._waitTimer) {
      clearInterval(this._waitTimer);
      this._waitTimer = null;
    }
  },

  async loadTasks(quiet = false) {
    if (!quiet) {
      this.setData({ loading: true, error: "" });
    }
    try {
      const result = await dispatchService.listMyTasks({ role: "requester", page: 1, pageSize: 50 });
      const tasks = result.items;
      const selectedId =
        this.data.selectedId || (tasks[0] && tasks[0].id) || "";
      this.setData({
        tasks,
        loading: false,
        selectedId,
        selectedTask: tasks.find((item) => item.id === selectedId) || null,
      });
      this.loadDetail(this.data.selectedId);
    } catch (error) {
      if (!quiet) {
        this.setData({ loading: false, error: (error && error.message) || "加载失败" });
      }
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

  selectTask(event) {
    const taskId = event.currentTarget.dataset.id;
    this.setData({
      selectedId: taskId,
      selectedTask:
        this.data.tasks.find((item) => item.id === taskId) || null,
    });
    this.loadDetail(taskId);
  },

  onMaterialUrlInput(event) {
    const materialId = event.currentTarget.dataset.id;
    this.setData({ [`materialUrls.${materialId}`]: event.detail.value });
  },

  onRejectReasonInput(event) {
    const stageId = event.currentTarget.dataset.id;
    this.setData({ [`rejectReasons.${stageId}`]: event.detail.value });
  },

  async runAction(action) {
    if (this.data.busy) return;
    const task = this.data.tasks.find((item) => item.id === this.data.selectedId);
    if (!task) return;
    this.setData({ busy: true });
    try {
      this.setData({ error: "" });
      await action(task);
      await this.loadTasks();
    } catch (error) {
      this.setData({ error: (error && error.message) || "操作失败" });
    } finally {
      this.setData({ busy: false });
    }
  },

  cancelSelected() {
    this.runAction((task) => dispatchService.cancelTask(task.id, "小程序取消"));
  },

  completeSelected() {
    this.runAction((task) => dispatchService.completeTask(task.id));
  },

  reworkSelected() {
    this.runAction((task) => dispatchService.reworkTask(task.id, "交付不符合要求，请返工"));
  },

  confirmStage(event) {
    const stageId = event.currentTarget.dataset.id;
    this.runAction((task) => dispatchService.confirmStage(task.id, stageId));
  },

  rejectStage(event) {
    const stageId = event.currentTarget.dataset.id;
    const reason = this.data.rejectReasons[stageId] || "";
    this.runAction((task) => dispatchService.rejectStage(task.id, stageId, reason));
  },

  submitMaterial(event) {
    const materialId = event.currentTarget.dataset.id;
    const url = this.data.materialUrls[materialId] || "";
    this.runAction((task) => dispatchService.submitMaterial(task.id, materialId, [url]));
  },
});
