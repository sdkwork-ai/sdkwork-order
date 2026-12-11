import '../logic/envelope.dart';
import '../logic/idempotency.dart';
import '../models/dispatch_models.dart';
import '../transport/order_transport.dart';

/// Dual-track dispatch domain service over `/orders/dispatch_tasks`,
/// `/orders/dispatch_hall`, `/orders/dispatch_workers` and
/// `/orders/dispatch_earnings` (order app-api only).
///
/// Instant track: grab hall, arrival/start/deliver milestones.
/// Professional track: stage submissions, material flow, credential-gated
/// matching. Write commands carry a fresh per-attempt `Idempotency-Key`;
/// the server resolves tenant/organization from the credential (clients
/// never send tenant selectors).
class DispatchService {
  DispatchService(this._transport);

  final OrderApiTransport _transport;

  static const String _tasks = '/orders/dispatch_tasks';

  Future<List<DispatchTask>> listMyTasks({
    required String role,
    String? status,
    String? profile,
    int page = 1,
    int pageSize = 20,
  }) async {
    final data = await _transport.request(
      _tasks,
      query: <String, String>{
        'role': role,
        'page': '$page',
        'page_size': '$pageSize',
        if (status != null && status.isNotEmpty) 'status': status,
        if (profile != null && profile.isNotEmpty) 'profile': profile,
      },
    );
    return listItems(data).map(DispatchTask.fromWire).toList();
  }

  Future<DispatchTask> _taskAction(
    String taskId,
    String action, {
    Map<String, dynamic> body = const <String, dynamic>{},
  }) async {
    final data = await _transport.request(
      '$_tasks/$taskId/$action',
      method: 'POST',
      body: body,
      idempotencyKey: newIdempotencyKey(),
    );
    return DispatchTask.fromWire(resourceItem(data));
  }

  Future<DispatchTask> grabTask(String taskId) => _taskAction(taskId, 'grab');
  Future<DispatchTask> acceptTask(String taskId) => _taskAction(taskId, 'accept');
  Future<DispatchTask> declineTask(String taskId, {String? reason}) =>
      _taskAction(taskId, 'decline', body: <String, dynamic>{
        if (reason != null && reason.isNotEmpty) 'reason': reason,
      });
  Future<DispatchTask> arriveTask(String taskId, {double? lat, double? lng}) =>
      _taskAction(taskId, 'arrive', body: <String, dynamic>{
        'lat': ?lat,
        'lng': ?lng,
      });
  Future<DispatchTask> startTask(String taskId) => _taskAction(taskId, 'start');
  Future<DispatchTask> deliverTask(
    String taskId, {
    String? deliveryNote,
    List<String> attachmentUrls = const <String>[],
  }) =>
      _taskAction(taskId, 'deliver', body: <String, dynamic>{
        if (deliveryNote != null && deliveryNote.isNotEmpty)
          'deliveryNote': deliveryNote,
        'attachmentUrls': attachmentUrls,
      });
  Future<DispatchTask> completeTask(String taskId, {int? rating}) =>
      _taskAction(taskId, 'complete', body: <String, dynamic>{
        'rating': ?rating,
      });
  Future<DispatchTask> reworkTask(String taskId, {String? reason}) =>
      _taskAction(taskId, 'rework', body: <String, dynamic>{
        if (reason != null && reason.isNotEmpty) 'reason': reason,
      });
  Future<DispatchTask> releaseTask(String taskId, {String? reason}) =>
      _taskAction(taskId, 'release', body: <String, dynamic>{
        if (reason != null && reason.isNotEmpty) 'reason': reason,
      });
  Future<DispatchTask> cancelTask(String taskId, {String? reason}) =>
      _taskAction(taskId, 'cancel', body: <String, dynamic>{
        if (reason != null && reason.isNotEmpty) 'reason': reason,
      });

  Future<List<DispatchStage>> listStages(String taskId) async {
    final data = await _transport.request('$_tasks/$taskId/stages');
    return listItems(data).map(DispatchStage.fromWire).toList();
  }

  Future<List<DispatchStage>> submitStage(
    String taskId,
    String stageId, {
    String? deliverableNote,
    List<String> attachmentUrls = const <String>[],
  }) async {
    final data = await _transport.request(
      '$_tasks/$taskId/stages/$stageId/submit',
      method: 'POST',
      body: <String, dynamic>{
        if (deliverableNote != null && deliverableNote.isNotEmpty)
          'deliverableNote': deliverableNote,
        'attachmentUrls': attachmentUrls,
      },
      idempotencyKey: newIdempotencyKey(),
    );
    return _stageList(data);
  }

  Future<List<DispatchStage>> confirmStage(String taskId, String stageId) async {
    final data = await _transport.request(
      '$_tasks/$taskId/stages/$stageId/confirm',
      method: 'POST',
      body: const <String, dynamic>{},
      idempotencyKey: newIdempotencyKey(),
    );
    return _stageList(data);
  }

  Future<List<DispatchStage>> rejectStage(
    String taskId,
    String stageId, {
    required String reason,
  }) async {
    if (reason.trim().isEmpty) {
      throw OrderApiException('驳回阶段必须填写理由');
    }
    final data = await _transport.request(
      '$_tasks/$taskId/stages/$stageId/reject',
      method: 'POST',
      body: <String, dynamic>{'reason': reason.trim()},
      idempotencyKey: newIdempotencyKey(),
    );
    return _stageList(data);
  }

  List<DispatchStage> _stageList(Map<String, dynamic> data) {
    final item = resourceItem(data);
    final raw = item['item'];
    if (raw is List) {
      return raw
          .whereType<Map<String, dynamic>>()
          .map(DispatchStage.fromWire)
          .toList();
    }
    return listItems(data).map(DispatchStage.fromWire).toList();
  }

  Future<List<DispatchMaterial>> listMaterials(String taskId) async {
    final data = await _transport.request('$_tasks/$taskId/materials');
    return listItems(data).map(DispatchMaterial.fromWire).toList();
  }

  Future<List<DispatchMaterial>> submitMaterial(
    String taskId,
    String materialId,
    List<String> attachmentUrls,
  ) async {
    if (attachmentUrls.isEmpty) {
      throw OrderApiException('材料链接不能为空');
    }
    final data = await _transport.request(
      '$_tasks/$taskId/materials/$materialId/submit',
      method: 'POST',
      body: <String, dynamic>{'attachmentUrls': attachmentUrls},
      idempotencyKey: newIdempotencyKey(),
    );
    return _materialList(data);
  }

  Future<List<DispatchMaterial>> reviewMaterial(
    String taskId,
    String materialId, {
    required String action,
    String? reviewNote,
  }) async {
    final data = await _transport.request(
      '$_tasks/$taskId/materials/$materialId/review',
      method: 'POST',
      body: <String, dynamic>{
        'action': action,
        if (reviewNote != null && reviewNote.isNotEmpty) 'reviewNote': reviewNote,
      },
      idempotencyKey: newIdempotencyKey(),
    );
    return _materialList(data);
  }

  List<DispatchMaterial> _materialList(Map<String, dynamic> data) {
    final item = resourceItem(data);
    final raw = item['item'];
    if (raw is List) {
      return raw
          .whereType<Map<String, dynamic>>()
          .map(DispatchMaterial.fromWire)
          .toList();
    }
    return listItems(data).map(DispatchMaterial.fromWire).toList();
  }

  Future<List<DispatchHallItem>> listHall({
    String? serviceType,
    String? profile,
    double? lat,
    double? lng,
    int page = 1,
    int pageSize = 20,
  }) async {
    final data = await _transport.request(
      '/orders/dispatch_hall',
      query: <String, String>{
        'page': '$page',
        'page_size': '$pageSize',
        if (serviceType != null && serviceType.isNotEmpty)
          'service_type': serviceType,
        if (profile != null && profile.isNotEmpty) 'profile': profile,
        if (lat != null) 'lat': '$lat',
        if (lng != null) 'lng': '$lng',
      },
    );
    return listItems(data).map(DispatchHallItem.fromWire).toList();
  }

  Future<DispatchWorker?> myWorker() async {
    try {
      final data = await _transport.request('/orders/dispatch_workers/me');
      final wire = resourceItem(data);
      if (wire.isEmpty) {
        return null;
      }
      return DispatchWorker.fromWire(wire);
    } on OrderApiException catch (error) {
      if (error.statusCode == 404) {
        return null;
      }
      rethrow;
    }
  }

  Future<DispatchWorker> applyWorker({
    required List<String> serviceTypes,
    List<String> serviceAreaCodes = const <String>[],
  }) async {
    final data = await _transport.request(
      '/orders/dispatch_workers/me/apply',
      method: 'POST',
      body: <String, dynamic>{
        'serviceTypes': serviceTypes,
        'serviceAreaCodes': serviceAreaCodes,
      },
      idempotencyKey: newIdempotencyKey(),
    );
    return DispatchWorker.fromWire(resourceItem(data));
  }

  Future<DispatchWorker> setOnline(bool online) async {
    final data = await _transport.request(
      '/orders/dispatch_workers/me/${online ? 'online' : 'offline'}',
      method: 'POST',
      body: const <String, dynamic>{},
      idempotencyKey: newIdempotencyKey(),
    );
    return DispatchWorker.fromWire(resourceItem(data));
  }

  Future<DispatchWorker> updateLocation({
    required double lat,
    required double lng,
  }) async {
    final data = await _transport.request(
      '/orders/dispatch_workers/me/location',
      method: 'PUT',
      body: <String, dynamic>{'lat': lat, 'lng': lng},
      idempotencyKey: newIdempotencyKey(),
    );
    return DispatchWorker.fromWire(resourceItem(data));
  }

  Future<List<DispatchCredential>> listCredentials() async {
    final data = await _transport.request('/orders/dispatch_workers/me/credentials');
    return listItems(data).map(DispatchCredential.fromWire).toList();
  }

  Future<DispatchCredential> createCredential({
    required String credentialType,
    required String certNo,
    String? issuingAuthority,
    List<String> attachmentUrls = const <String>[],
  }) async {
    final data = await _transport.request(
      '/orders/dispatch_workers/me/credentials',
      method: 'POST',
      body: <String, dynamic>{
        'credentialType': credentialType,
        'certNo': certNo,
        if (issuingAuthority != null && issuingAuthority.isNotEmpty)
          'issuingAuthority': issuingAuthority,
        'attachmentUrls': attachmentUrls,
      },
      idempotencyKey: newIdempotencyKey(),
    );
    return DispatchCredential.fromWire(resourceItem(data));
  }

  /// Outstanding push offers addressed to the signed-in worker.
  Future<List<DispatchOffer>> listMyOffers() async {
    final data = await _transport.request('/orders/dispatch_workers/me/offers');
    return listItems(data).map(DispatchOffer.fromWire).toList();
  }

  Future<List<DispatchEarning>> listEarnings({
    int page = 1,
    int pageSize = 20,
  }) async {
    final data = await _transport.request(
      '/orders/dispatch_earnings',
      query: <String, String>{
        'page': '$page',
        'page_size': '$pageSize',
      },
    );
    return listItems(data).map(DispatchEarning.fromWire).toList();
  }

  Future<DispatchEarningSummary> earningSummary() async {
    final data = await _transport.request('/orders/dispatch_earnings/summary');
    return DispatchEarningSummary.fromWire(resourceItem(data));
  }
}
