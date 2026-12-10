import 'dart:async';

import 'package:flutter/material.dart';

import 'package:sdkwork_order_flutter_mobile_core/sdkwork_order_flutter_mobile_core.dart';

/// 下单方派单跟踪：我的派单任务、专业阶段确认、材料提交与最终验收。
class DispatchRequesterScreen extends StatefulWidget {
  const DispatchRequesterScreen({super.key, required this.dispatchService});

  final DispatchService dispatchService;

  @override
  State<DispatchRequesterScreen> createState() => _DispatchRequesterScreenState();
}

class _DispatchRequesterScreenState extends State<DispatchRequesterScreen> {
  List<DispatchTask> _tasks = const <DispatchTask>[];
  List<DispatchStage> _stages = const <DispatchStage>[];
  List<DispatchMaterial> _materials = const <DispatchMaterial>[];
  DispatchTask? _selected;
  final Map<String, TextEditingController> _materialUrls =
      <String, TextEditingController>{};
  final Map<String, TextEditingController> _rejectReasons =
      <String, TextEditingController>{};
  String? _failure;
  bool _loading = true;
  bool _busy = false;
  Timer? _waitTimer;

  @override
  void dispose() {
    _waitTimer?.cancel();
    for (final controller in _materialUrls.values) {
      controller.dispose();
    }
    for (final controller in _rejectReasons.values) {
      controller.dispose();
    }
    super.dispose();
  }

  Future<void> _load([bool quiet = false]) async {
    if (!quiet) {
      setState(() {
        _loading = true;
        _failure = null;
      });
    }
    try {
      final tasks = await widget.dispatchService.listMyTasks(role: 'requester');
      if (!mounted) {
        return;
      }
      setState(() {
        _tasks = tasks;
        _loading = false;
        _selected = tasks.isEmpty ? null : (tasks.firstWhere(
          (task) => task.id == _selected?.id,
          orElse: () => tasks.first,
        ));
      });
      await _loadDetail();
    } catch (error) {
      if (!mounted || quiet) {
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
      // Stage/material detail is best-effort for instant tasks.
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
    // Waiting-room polling: while any task is pending/offering, quietly
    // refresh every 3s so assignment lands without a manual reload.
    _waitTimer = Timer.periodic(const Duration(seconds: 3), (_) {
      if (!mounted || _busy || _loading) {
        return;
      }
      final waiting = _tasks.any(
        (task) => task.status == 'pending' || task.status == 'offering',
      );
      if (waiting) {
        _load(true);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final selected = _selected;
    return Scaffold(
      appBar: AppBar(
        title: const Text('我的派单'),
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
          if (_loading)
            const Center(child: CircularProgressIndicator())
          else if (_tasks.isEmpty)
            const Text('暂无派单中的服务订单。')
          else
            ..._tasks.map(
              (task) => Card(
                child: ListTile(
                  selected: task.id == selected?.id,
                  title: Text(task.dispatchNo.isEmpty ? task.id : task.dispatchNo),
                  subtitle: Text(
                    '${task.profile} · ${task.serviceType} · ¥${task.amount} · ${task.status}',
                  ),
                  trailing: task.assignedWorkerId == null
                      ? const Text('等待接单')
                      : Text(task.workerNickname ?? task.assignedWorkerId!),
                  onTap: () {
                    setState(() => _selected = task);
                    _loadDetail();
                  },
                ),
              ),
            ),
          if (selected != null && (selected.status == 'pending' || selected.status == 'offering'))
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: FilledButton(
                onPressed: () => _act(() => widget.dispatchService.cancelTask(selected.id)),
                child: const Text('取消订单并退款'),
              ),
            ),
          if (selected != null && selected.status == 'delivered')
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: FilledButton(
                      onPressed: () => _act(() => widget.dispatchService.completeTask(selected.id)),
                      child: const Text('确认完成'),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: OutlinedButton(
                      onPressed: () => _act(
                        () => widget.dispatchService.reworkTask(
                          selected.id,
                          reason: '交付不符合要求，请返工',
                        ),
                      ),
                      child: const Text('返工'),
                    ),
                  ),
                ],
              ),
            ),
          if (_stages.isNotEmpty) ...<Widget>[
            const SizedBox(height: 20),
            const Text('办理阶段', style: TextStyle(fontWeight: FontWeight.bold)),
            ..._stages.map(
              (stage) => Card(
                child: Padding(
                  padding: const EdgeInsets.all(12),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text('${stage.seq}. ${stage.name} · ${stage.status}'),
                      if (stage.dueAt != null)
                        Text('期限：${stage.dueAt}', style: const TextStyle(fontSize: 12)),
                      if (stage.status == 'submitted') ...<Widget>[
                        const SizedBox(height: 8),
                        TextField(
                          controller: _rejectReasons.putIfAbsent(
                            stage.id,
                            TextEditingController.new,
                          ),
                          decoration: const InputDecoration(
                            labelText: '驳回理由',
                            border: OutlineInputBorder(),
                          ),
                        ),
                        const SizedBox(height: 8),
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: FilledButton(
                                onPressed: () => _act(
                                  () => widget.dispatchService.confirmStage(selected!.id, stage.id),
                                ),
                                child: const Text('确认阶段'),
                              ),
                            ),
                            const SizedBox(width: 12),
                            Expanded(
                              child: OutlinedButton(
                                onPressed: () => _act(
                                  () => widget.dispatchService.rejectStage(
                                    selected!.id,
                                    stage.id,
                                    reason: _rejectReasons[stage.id]?.text ?? '',
                                  ),
                                ),
                                child: const Text('驳回返工'),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ],
          if (_materials.isNotEmpty) ...<Widget>[
            const SizedBox(height: 20),
            const Text('办理材料', style: TextStyle(fontWeight: FontWeight.bold)),
            ..._materials.map(
              (material) => Card(
                child: Padding(
                  padding: const EdgeInsets.all(12),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        '${material.name}${material.required ? ' *' : ''} · ${material.status}',
                      ),
                      if (material.reviewNote != null)
                        Text(
                          material.reviewNote!,
                          style: const TextStyle(color: Colors.red, fontSize: 12),
                        ),
                      if (material.source == 'requester' &&
                          (material.status == 'pending' || material.status == 'rejected')) ...<Widget>[
                        const SizedBox(height: 8),
                        TextField(
                          controller: _materialUrls.putIfAbsent(
                            material.id,
                            TextEditingController.new,
                          ),
                          decoration: const InputDecoration(
                            labelText: '材料链接',
                            hintText: 'https://…',
                            border: OutlineInputBorder(),
                          ),
                        ),
                        const SizedBox(height: 8),
                        FilledButton(
                          onPressed: () => _act(
                            () => widget.dispatchService.submitMaterial(
                              selected!.id,
                              material.id,
                              <String>[_materialUrls[material.id]?.text ?? ''],
                            ),
                          ),
                          child: const Text('提交材料'),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}
