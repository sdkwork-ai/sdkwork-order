const dispatchService = require("../../services/dispatch-service");
const session = require("../../services/session");

function formatCountdown(expiresAt, nowMs) {
  if (!expiresAt) return "";
  const remaining = Date.parse(expiresAt) - nowMs;
  if (Number.isNaN(remaining)) return "";
  if (remaining <= 0) return "已过期";
  const seconds = Math.floor(remaining / 1000);
  const minutes = Math.floor(seconds / 60);
  return minutes > 0 ? `剩余 ${minutes} 分 ${seconds % 60} 秒` : `剩余 ${seconds} 秒`;
}

Page({
  data: {
    hall: [],
    worker: null,
    coords: null,
    loading: true,
    busy: false,
    error: "",
    nowMs: Date.now(),
  },

  _countdownTimer: null,
  _refreshTimer: null,

  onShow() {
    if (!session.isLoggedIn()) {
      wx.navigateTo({ url: "/pages/login/index" });
      return;
    }
    this.loadAll();
    this.stopTimers();
    this._countdownTimer = setInterval(() => {
      const now = Date.now();
      this.setData({
        nowMs: now,
        hall: this.data.hall.map((item) => ({
          ...item,
          countdownText: formatCountdown(item.offerExpiresAt, now),
        })),
      });
    }, 1000);
    this._refreshTimer = setInterval(() => {
      this.loadHall();
    }, 5000);
  },

  onHide() {
    this.stopTimers();
  },

  onUnload() {
    this.stopTimers();
  },

  stopTimers() {
    if (this._countdownTimer) {
      clearInterval(this._countdownTimer);
      this._countdownTimer = null;
    }
    if (this._refreshTimer) {
      clearInterval(this._refreshTimer);
      this._refreshTimer = null;
    }
  },

  async loadAll() {
    this.setData({ loading: true, error: "" });
    try {
      const worker = await dispatchService.myWorker().catch(() => null);
      this.setData({ worker });
      await this.loadHall();
    } catch (error) {
      this.setData({ error: (error && error.message) || "加载失败" });
    } finally {
      this.setData({ loading: false });
    }
  },

  async loadHall() {
    try {
      const coords = this.data.coords;
      const result = await dispatchService.listHall({
        page: 1,
        pageSize: 50,
        lat: coords ? coords.lat : undefined,
        lng: coords ? coords.lng : undefined,
      });
      const now = Date.now();
      this.setData({
        hall: result.items.map((item) => ({
          ...item,
          countdownText: formatCountdown(item.offerExpiresAt, now),
        })),
      });
    } catch (error) {
      this.setData({ error: (error && error.message) || "加载失败" });
    }
  },

  shareLocation() {
    wx.getLocation({
      type: "gcj02",
      success: (res) => {
        const coords = { lat: res.latitude, lng: res.longitude };
        this.setData({ coords });
        dispatchService
          .updateLocation(coords.lat, coords.lng)
          .catch(() => undefined)
          .then(() => this.loadHall());
      },
      fail: () => {
        this.setData({ error: "定位被拒绝，可继续在无位置模式下抢单" });
      },
    });
  },

  async grabItem(event) {
    if (this.data.busy) return;
    const taskId = event.currentTarget.dataset.id;
    this.setData({ busy: true });
    try {
      const grabbed = await dispatchService.grabTask(taskId);
      wx.showToast({ title: "抢单成功", icon: "success" });
      wx.navigateTo({ url: `/pages/worker/index?taskId=${grabbed.id}` });
    } catch (error) {
      this.setData({ error: (error && error.message) || "抢单失败，任务可能已被抢走" });
      this.loadHall();
    } finally {
      this.setData({ busy: false });
    }
  },

  goWorker() {
    wx.navigateTo({ url: "/pages/worker/index" });
  },
});
