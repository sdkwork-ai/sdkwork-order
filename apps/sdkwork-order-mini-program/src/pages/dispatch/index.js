const dispatchService = require("../../services/dispatch-service");
const session = require("../../services/session");

Page({
  data: {
    tasks: [],
    selectedId: "",
    stages: [],
    materials: [],
    loading: true,
    error: "",
    materialUrls: {},
    rejectReasons: {},
  },

  onShow() {
    if (!session.isLoggedIn()) {
      wx.navigateTo({ url: "/pages/login/index" });
      return;
    }
    this.loadTasks();
  },

  async loadTasks() {
    this.setData({ loading: true, error: "" });
    try {
      const result = await dispatchService.listMyTasks({ role: "requester", page: 1, pageSize: 50 });
      const tasks = result.items;
      this.setData({
        tasks,
        loading: false,
        selectedId: this.data.selectedId || (tasks[0] && tasks[0].id) || "",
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

  selectTask(event) {
    const taskId = event.currentTarget.dataset.id;
    this.setData({ selectedId: taskId });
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
    const task = this.data.tasks.find((item) => item.id === this.data.selectedId);
    if (!task) return;
    try {
      this.setData({ error: "" });
      await action(task);
      await this.loadTasks();
    } catch (error) {
      this.setData({ error: (error && error.message) || "操作失败" });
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
