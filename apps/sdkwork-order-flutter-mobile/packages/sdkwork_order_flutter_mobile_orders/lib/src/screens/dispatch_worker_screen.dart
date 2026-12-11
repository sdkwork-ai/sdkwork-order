import 'dart:async';

import 'package:flutter/material.dart';

import 'package:sdkwork_order_flutter_mobile_core/sdkwork_order_flutter_mobile_core.dart';

/// 服务者工作台：注册/上线、资质提交、抢单大厅、履约里程碑、专业阶段提交
/// 与材料审核、收益概览。位置经纬度手动输入上报（本应用未接入定位
/// 插件）；未共享位置时仅走无位置模式，服务端按区域/品类继续派单，
/// 大厅不展示距离排序。
class DispatchWorkerScreen extends StatefulWidget {
  const DispatchWorkerScreen({super.key, required this.dispatchService});

  final DispatchService dispatchService;

  @override
  State<DispatchWorkerScreen> createState() => _DispatchWorkerScreenState();
}

class _DispatchWorkerScreenState extends State<DispatchWorkerScreen> {
  DispatchWorker? _worker;
  DispatchEarningSummary? _summary;
  List<DispatchEarning> _earnings = const <DispatchEarning>[];
  List<DispatchCredential> _credentials = const <DispatchCredential>[];
  List<DispatchHallItem> _hall = const <DispatchHallItem>[];
  List<DispatchOffer> _offers = const <DispatchOffer>[];
  List<DispatchTask> _tasks = const <DispatchTask>[];
  List<DispatchStage> _stages = const <DispatchStage>[];
  List<DispatchMaterial> _materials = const <DispatchMaterial>[];
  DispatchTask? _selected;
  final TextEditingController _applyTypes =
      TextEditingController(text: 'errand');
  final TextEditingController _offerTaskId = TextEditingController();
  final TextEditingController _deliverNote = TextEditingController();
  final TextEditingController _deliverUrl = TextEditingController();
  final TextEditingController _credType = TextEditingController();
  final TextEditingController _credNo = TextEditingController();
  final TextEditingController _credAuthority = TextEditingController();
  final TextEditingController _credUrl = TextEditingController();
  final TextEditingController _latInput = TextEditingController();
  final TextEditingController _lngInput = TextEditingController();
  ({double lat, double lng})? _coords;
  final Map<String, TextEditingController> _stageNotes =
      <String, TextEditingController>{};
  String? _failure;
  bool _loading = true;
  bool _busy = false;
  int _tab = 0; // 0 = 接单中心, 1 = 抢单中心
  int _nowMs = DateTime.now().millisecondsSinceEpoch;
  Timer? _countdownTimer;
  Timer? _hallRefreshTimer;

  @override
  void dispose() {
    _countdownTimer?.cancel();
    _hallRefreshTimer?.cancel();
    _applyTypes.dispose();
    _offerTaskId.dispose();
    _deliverNote.dispose();
    _deliverUrl.dispose();
    _credType.dispose();
    _credNo.dispose();
    _credAuthority.dispose();
    _credUrl.dispose();
    _latInput.dispose();
    _lngInput.dispose();
    for (final controller in _stageNotes.values) {
      controller.dispose();
    }
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _failure = null;
    });
    try {
      final worker = await widget.dispatchService.myWorker();
      final hall = await widget.dispatchService.listHall(
        pageSize: 50,
        lat: _coords?.lat,
        lng: _coords?.lng,
      );
      final tasks = await widget.dispatchService.listMyTasks(role: 'worker');
      List<DispatchCredential> credentials = const <DispatchCredential>[];
      DispatchEarningSummary? summary;
      List<DispatchEarning> earnings = const <DispatchEarning>[];
      if (worker != null) {
        credentials = await widget.dispatchService.listCredentials();
        summary = await widget.dispatchService.earningSummary();
        earnings = await widget.dispatchService
            .listEarnings(pageSize: 20)
            .catchError((_) => const <DispatchEarning>[]);
      }
      if (!mounted) {
        return;
      }
      final offers = worker == null
          ? const <DispatchOffer>[]
          : await widget.dispatchService.listMyOffers().catchError(
                (_) => const <DispatchOffer>[],
              );
      if (!mounted) {
        return;
      }
      setState(() {
        _worker = worker;
        _offers = offers;
        _hall = hall;
        _tasks = tasks;
        _credentials = credentials;
        _summary = summary;
        _earnings = earnings;
        _loading = false;
        _selected = tasks.isEmpty
            ? null
            : tasks.firstWhere(
                (task) => task.id == _selected?.id,
                orElse: () => tasks.first,
              );
      });
      await _loadDetail();
    } catch (error) {
      if (!mounted) {
        return;
      }
      setState(() {
        _failure = '$error';
        _loading = false;
      });
    }
  }

  Future<void> _loadDetail() async {
    final selected = _selected;
    if (selected == null) {
      return;
    }
    try {
      final results = await Future.wait<dynamic>(<Future<dynamic>>[
        widget.dispatchService.listStages(selected.id).catchError(
              (_) => <DispatchStage>[],
            ),
        widget.dispatchService.listMaterials(selected.id).catchError(
              (_) => <DispatchMaterial>[],
            ),
      ]);
      if (!mounted) {
        return;
      }
      setState(() {
        _stages = results[0] as List<DispatchStage>;
        _materials = results[1] as List<DispatchMaterial>;
      });
    } catch (_) {
      // Detail is best-effort for instant tasks.
    }
  }

  Future<void> _act(Future<dynamic> Function() run) async {
    if (_busy) {
      return;
    }
    setState(() {
      _busy = true;
      _failure = null;
    });
    try {
      await run();
      await _load();
    } catch (error) {
      if (mounted) {
        setState(() => _failure = '$error');
      }
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  @override
  void initState() {
    super.initState();
    _load();
  }

  void _setTab(int tab) {
    setState(() => _tab = tab);
    _countdownTimer?.cancel();
    _hallRefreshTimer?.cancel();
    if (tab == 1) {
      _countdownTimer = Timer.periodic(const Duration(seconds: 1), (_) {
        if (mounted) {
          setState(() => _nowMs = DateTime.now().millisecondsSinceEpoch);
        }
      });
      // Silent hall refresh every 5s while the grab tab is open (matches
      // H5/PC); manual refresh button remains available.
      _hallRefreshTimer =
          Timer.periodic(const Duration(seconds: 5), (_) => _refreshHall());
    }
  }

  Future<void> _refreshHall() async {
    try {
      final hall = await widget.dispatchService.listHall(
        pageSize: 50,
        lat: _coords?.lat,
        lng: _coords?.lng,
      );
      if (mounted) {
        setState(() => _hall = hall);
      }
    } catch (_) {
      // Silent refresh: keep the last hall snapshot on transient failures.
    }
  }

  String _formatCountdown(String? expiresAt) {
    if (expiresAt == null || expiresAt.isEmpty) {
      return '';
    }
    final remaining = DateTime.tryParse(expiresAt)?.millisecondsSinceEpoch;
    if (remaining == null) {
      return '';
    }
    final diff = remaining - _nowMs;
    if (diff <= 0) {
      return '已过期';
    }
    final seconds = diff ~/ 1000;
    final minutes = seconds ~/ 60;
    return minutes > 0 ? '剩余 $minutes 分 ${seconds % 60} 秒' : '剩余 $seconds 秒';
  }

  @override
  Widget build(BuildContext context) {
    final worker = _worker;
    final selected = _selected;
    return Scaffold(
      appBar: AppBar(
        title: const Text('服务者工作台'),
        actions: <Widget>[
          IconButton(
            icon: const Icon(Icons.refresh),
            tooltip: '刷新',
            onPressed: _loading ? null : _load,
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.all(20),
        children: <Widget>[
          if (_failure != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 16),
              child: Text(_failure!, style: const TextStyle(color: Colors.red)),
            ),
          Row(
            children: <Widget>[
              Expanded(
                child: FilledButton(
                  onPressed: _tab == 0 ? null : () => _setTab(0),
                  child: const Text('接单中心'),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: FilledButton(
                  onPressed: _tab == 1 ? null : () => _setTab(1),
                  child: const Text('抢单中心'),
                ),
              ),
            ],
          ),
          const SizedBox(height: 16),
          if (_loading)
            const Center(child: CircularProgressIndicator())
          else if (_tab == 0 && worker == null) ...<Widget>[
            const Text('注册为服务者', style: TextStyle(fontWeight: FontWeight.bold)),
            const SizedBox(height: 8),
            TextField(
              controller: _applyTypes,
              decoration: const InputDecoration(
                labelText: '可承接的服务类型（逗号分隔）',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 12),
            FilledButton(
              onPressed: () => _act(
                () => widget.dispatchService.applyWorker(
                  serviceTypes: _applyTypes.text
                      .split(',')
                      .map((part) => part.trim())
                      .where((part) => part.isNotEmpty)
                      .toList(),
                ),
              ),
              child: const Text('提交注册（待审核）'),
            ),
          ] else if (_tab == 0) ...<Widget>[
            Text(
              '${worker!.workerNo} · ${worker.status} · ${worker.onlineStatus} · 评分 ${worker.rating} · 完成 ${worker.completedCount}',
            ),
            if (_summary != null)
              Text('可提现收益 ¥${_summary!.availableAmount} · 待结算 ¥${_summary!.pendingAmount}'),
            if (_earnings.isNotEmpty) ...<Widget>[
              const SizedBox(height: 8),
              const Text('收益明细', style: TextStyle(fontWeight: FontWeight.bold)),
              ..._earnings.map(
                (earning) => Text(
                  '¥${earning.netAmount} · ${earning.status} · ${earning.createdAt}${earning.stageId != null ? ' · 阶段收益' : ' · 任务收益'}',
                  style: const TextStyle(fontSize: 13),
                ),
              ),
            ],
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: <Widget>[
                FilledButton(
                  onPressed: () => _act(() => widget.dispatchService.setOnline(true)),
                  child: const Text('上线'),
                ),
                OutlinedButton(
                  onPressed: () => _act(() => widget.dispatchService.setOnline(false)),
                  child: const Text('下线'),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    controller: _latInput,
                    keyboardType: TextInputType.numberWithOptions(decimal: true, signed: true),
                    decoration: const InputDecoration(
                      labelText: '纬度（如 31.2304）',
                      border: OutlineInputBorder(),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: TextField(
                    controller: _lngInput,
                    keyboardType: TextInputType.numberWithOptions(decimal: true, signed: true),
                    decoration: const InputDecoration(
                      labelText: '经度（如 121.4737）',
                      border: OutlineInputBorder(),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            OutlinedButton(
              onPressed: _busy
                  ? null
                  : () {
                      final lat = double.tryParse(_latInput.text.trim());
                      final lng = double.tryParse(_lngInput.text.trim());
                      if (lat == null || lng == null || lat.abs() > 90 || lng.abs() > 180) {
                        setState(() => _failure = '请输入有效的经纬度坐标');
                        return;
                      }
                      setState(() => _coords = (lat: lat, lng: lng));
                      _act(() => widget.dispatchService.updateLocation(lat: lat, lng: lng));
                    },
              child: const Text('共享位置'),
            ),
            const SizedBox(height: 16),
            const Text('专业资质证件', style: TextStyle(fontWeight: FontWeight.bold)),
            ..._credentials.map(
              (credential) => Text(
                '${credential.credentialType} · ${credential.certNo} · ${credential.status}',
                style: const TextStyle(fontSize: 13),
              ),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _credType,
              decoration: const InputDecoration(
                labelText: '证件类型（如 trademark_agent）',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _credNo,
              decoration: const InputDecoration(
                labelText: '证件编号',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _credAuthority,
              decoration: const InputDecoration(
                labelText: '发证机关',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _credUrl,
              decoration: const InputDecoration(
                labelText: '证件附件链接',
                hintText: 'https://…',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 8),
            FilledButton(
              onPressed: () => _act(
                () => widget.dispatchService.createCredential(
                  credentialType: _credType.text.trim(),
                  certNo: _credNo.text.trim(),
                  issuingAuthority: _credAuthority.text.trim(),
                  attachmentUrls: _credUrl.text.trim().isEmpty
                      ? const <String>[]
                      : <String>[_credUrl.text.trim()],
                ),
              ),
              child: const Text('提交证件（待审核）'),
            ),
          ],
          if (_tab == 1) ...<Widget>[
            const SizedBox(height: 4),
            const Text('抢单大厅', style: TextStyle(fontWeight: FontWeight.bold)),
            if (_hall.isEmpty && !_loading)
              const Padding(
                padding: EdgeInsets.only(top: 8),
                child: Text('暂无可抢任务。'),
              ),
            ..._hall.map(
              (item) => Card(
                child: ListTile(
                  title: Text(item.serviceType),
                  subtitle: Text(
                    '${item.pickupArea ?? item.profile} · ¥${item.amount} · 预计收益 ¥${item.workerEarning}'
                    '${item.offerExpiresAt == null ? '' : ' · ${_formatCountdown(item.offerExpiresAt)}'}',
                  ),
                  trailing: FilledButton(
                    onPressed: _busy
                        ? null
                        : () => _act(() async {
                      final grabbed = await widget.dispatchService.grabTask(item.id);
                      if (mounted) {
                        setState(() {
                          _selected = grabbed;
                          _setTab(0);
                        });
                      }
                    }),
                    child: const Text('抢单'),
                  ),
                ),
              ),
            ),
          ],
          if (_tab == 0 && _offers.isNotEmpty) ...<Widget>[
            const SizedBox(height: 12),
            const Text('我的邀约', style: TextStyle(fontWeight: FontWeight.bold)),
            ..._offers.map(
              (offer) => Card(
                child: ListTile(
                  title: Text(offer.serviceType),
                  subtitle: Text(
                    '¥${offer.amount} · 预计收益 ¥${offer.workerEarning}'
                    '${offer.expiresAt == null ? '' : ' · 有效期 ${offer.expiresAt}'}',
                  ),
                  trailing: Wrap(
                    spacing: 8,
                    children: <Widget>[
                      FilledButton(
                        onPressed: () =>
                            _act(() => widget.dispatchService.acceptTask(offer.taskId)),
                        child: const Text('接受'),
                      ),
                      OutlinedButton(
                        onPressed: () =>
                            _act(() => widget.dispatchService.declineTask(offer.taskId)),
                        child: const Text('拒绝'),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ],
          if (_tab == 0) ...<Widget>[
          const SizedBox(height: 12),
          Row(
            children: <Widget>[
              Expanded(
                child: TextField(
                  controller: _offerTaskId,
                  decoration: const InputDecoration(
                    labelText: '邀约任务 ID',
                    border: OutlineInputBorder(),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton(
                onPressed: () => _act(
                  () => widget.dispatchService.acceptTask(_offerTaskId.text.trim()),
                ),
                child: const Text('接受'),
              ),
              const SizedBox(width: 8),
              OutlinedButton(
                onPressed: () => _act(
                  () => widget.dispatchService.declineTask(_offerTaskId.text.trim()),
                ),
                child: const Text('拒绝'),
              ),
            ],
          ),
          const SizedBox(height: 20),
          const Text('我的任务', style: TextStyle(fontWeight: FontWeight.bold)),
          ..._tasks.map(
            (task) => Card(
              child: ListTile(
                selected: task.id == selected?.id,
                title: Text(task.dispatchNo.isEmpty ? task.id : task.dispatchNo),
                subtitle: Text(
                  '${task.serviceType} · ¥${task.amount} · ${task.status}',
                ),
                onTap: () {
                  setState(() => _selected = task);
                  _loadDetail();
                },
              ),
            ),
          ),
          if (selected != null) ...<Widget>[
            const SizedBox(height: 12),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: <Widget>[
                if (selected.status == 'assigned' && selected.profile == 'instant')
                  FilledButton(
                    onPressed: () => _act(() => widget.dispatchService.arriveTask(selected.id)),
                    child: const Text('我已到达'),
                  ),
                if (selected.status == 'assigned' || selected.status == 'arrived') ...<Widget>[
                  FilledButton(
                    onPressed: () => _act(() => widget.dispatchService.startTask(selected.id)),
                    child: const Text('开始服务'),
                  ),
                  OutlinedButton(
                    onPressed: () => _act(
                      () => widget.dispatchService.releaseTask(
                        selected.id,
                        reason: '无法继续履约',
                      ),
                    ),
                    child: const Text('放弃任务'),
                  ),
                ],
              ],
            ),
            if (selected.status == 'in_service' && selected.profile == 'instant') ...<Widget>[
              const SizedBox(height: 12),
              TextField(
                controller: _deliverNote,
                decoration: const InputDecoration(
                  labelText: '交付说明',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 8),
              TextField(
                controller: _deliverUrl,
                decoration: const InputDecoration(
                  labelText: '交付凭证链接',
                  hintText: 'https://…',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 8),
              FilledButton(
                onPressed: () => _act(
                  () => widget.dispatchService.deliverTask(
                    selected.id,
                    deliveryNote: _deliverNote.text,
                    attachmentUrls: _deliverUrl.text.trim().isEmpty
                        ? const <String>[]
                        : <String>[_deliverUrl.text.trim()],
                  ),
                ),
                child: const Text('提交交付'),
              ),
            ],
            if (_stages.isNotEmpty) ...<Widget>[
              const SizedBox(height: 16),
              const Text('办理阶段', style: TextStyle(fontWeight: FontWeight.bold)),
              ..._stages.map(
                (stage) => Card(
                  child: Padding(
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text('${stage.seq}. ${stage.name} · ${stage.status}'),
                        if (stage.status == 'active' || stage.status == 'blocked') ...<Widget>[
                          const SizedBox(height: 8),
                          TextField(
                            controller: _stageNotes.putIfAbsent(
                              stage.id,
                              TextEditingController.new,
                            ),
                            decoration: const InputDecoration(
                              labelText: '阶段交付说明',
                              border: OutlineInputBorder(),
                            ),
                          ),
                          const SizedBox(height: 8),
                          FilledButton(
                            onPressed: () => _act(
                              () => widget.dispatchService.submitStage(
                                selected.id,
                                stage.id,
                                deliverableNote: _stageNotes[stage.id]?.text,
                                attachmentUrls: const <String>[],
                              ),
                            ),
                            child: const Text('提交阶段'),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ),
            ],
            if (_materials.isNotEmpty) ...<Widget>[
              const SizedBox(height: 16),
              const Text('办理材料', style: TextStyle(fontWeight: FontWeight.bold)),
              ..._materials.map(
                (material) => ListTile(
                  title: Text('${material.name} · ${material.status}'),
                  trailing: material.source == 'requester' && material.status == 'submitted'
                      ? Wrap(
                          spacing: 8,
                          children: <Widget>[
                            FilledButton(
                              onPressed: () => _act(
                                () => widget.dispatchService.reviewMaterial(
                                  selected.id,
                                  material.id,
                                  action: 'accept',
                                ),
                              ),
                              child: const Text('通过'),
                            ),
                            OutlinedButton(
                              onPressed: () => _act(
                                () => widget.dispatchService.reviewMaterial(
                                  selected.id,
                                  material.id,
                                  action: 'reject',
                                  reviewNote: '材料不完整，请补充',
                                ),
                              ),
                              child: const Text('驳回'),
                            ),
                          ],
                        )
                      : null,
                ),
              ),
            ],
          ],
          ],
        ],
      ),
    );
  }
}
