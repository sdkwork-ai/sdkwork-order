/// Typed read models for dual-track dispatch (instant local tasks and
/// enterprise professional services) over the order app-api
/// `/orders/dispatch_*` surface. Wire resources are the
/// `DispatchTaskView`-family projections; reads stay defensive and
/// ids/money stay strings (amounts are major-unit decimal strings).
library;

import '../logic/envelope.dart';

String? _optional(Map<String, dynamic> wire, List<String> keys) {
  for (final key in keys) {
    final value = wire[key];
    if (value != null && value.toString().isNotEmpty) {
      return value.toString();
    }
  }
  return null;
}

/// One dispatch task (`DispatchTaskView`).
class DispatchTask {
  const DispatchTask({
    required this.id,
    required this.dispatchNo,
    required this.orderId,
    required this.profile,
    required this.serviceType,
    required this.mode,
    required this.status,
    required this.amount,
    required this.currency,
    required this.workerEarning,
    required this.createdAt,
    required this.updatedAt,
    this.pickupAddress,
    this.serviceRegionCode,
    this.assignedWorkerId,
    this.workerNickname,
    this.workerRating,
    this.offerExpiresAt,
    this.role,
  });

  final String id;
  final String dispatchNo;
  final String orderId;
  final String profile;
  final String serviceType;
  final String mode;
  final String status;
  final String amount;
  final String currency;
  final String workerEarning;
  final String createdAt;
  final String updatedAt;
  final String? pickupAddress;
  final String? serviceRegionCode;
  final String? assignedWorkerId;
  final String? workerNickname;
  final String? workerRating;
  final String? offerExpiresAt;
  final String? role;

  static DispatchTask fromWire(Map<String, dynamic> wire) => DispatchTask(
        id: asString(wire, const ['id']),
        dispatchNo: asString(wire, const ['dispatchNo']),
        orderId: asString(wire, const ['orderId']),
        profile: asString(wire, const ['profile'], fallback: 'instant'),
        serviceType: asString(wire, const ['serviceType']),
        mode: asString(wire, const ['mode'], fallback: 'grab'),
        status: asString(wire, const ['status'], fallback: 'pending'),
        amount: asString(wire, const ['amount'], fallback: '0'),
        currency: asString(wire, const ['currency'], fallback: 'CNY'),
        workerEarning: asString(wire, const ['workerEarning'], fallback: '0'),
        createdAt: asString(wire, const ['createdAt']),
        updatedAt: asString(wire, const ['updatedAt']),
        pickupAddress: _optional(wire, const ['pickupAddress']),
        serviceRegionCode: _optional(wire, const ['serviceRegionCode']),
        assignedWorkerId: _optional(wire, const ['assignedWorkerId']),
        workerNickname: _optional(wire, const ['workerNickname']),
        workerRating: _optional(wire, const ['workerRating']),
        offerExpiresAt: _optional(wire, const ['offerExpiresAt']),
        role: _optional(wire, const ['role']),
      );
}

/// One grab-hall summary row (`DispatchHallItemView`, PII-minimal).
class DispatchHallItem {
  const DispatchHallItem({
    required this.id,
    required this.dispatchNo,
    required this.profile,
    required this.serviceType,
    required this.amount,
    required this.workerEarning,
    required this.currency,
    required this.createdAt,
    this.pickupArea,
    this.distanceMeters,
    this.offerExpiresAt,
  });

  final String id;
  final String dispatchNo;
  final String profile;
  final String serviceType;
  final String amount;
  final String workerEarning;
  final String currency;
  final String createdAt;
  final String? pickupArea;
  final int? distanceMeters;
  final String? offerExpiresAt;

  static DispatchHallItem fromWire(Map<String, dynamic> wire) => DispatchHallItem(
        id: asString(wire, const ['id']),
        dispatchNo: asString(wire, const ['dispatchNo']),
        profile: asString(wire, const ['profile'], fallback: 'instant'),
        serviceType: asString(wire, const ['serviceType']),
        amount: asString(wire, const ['amount'], fallback: '0'),
        workerEarning: asString(wire, const ['workerEarning'], fallback: '0'),
        currency: asString(wire, const ['currency'], fallback: 'CNY'),
        createdAt: asString(wire, const ['createdAt']),
        pickupArea: _optional(wire, const ['pickupArea']),
        distanceMeters: wire['distanceMeters'] is num
            ? (wire['distanceMeters'] as num).toInt()
            : null,
        offerExpiresAt: _optional(wire, const ['offerExpiresAt']),
      );
}

/// One outstanding push offer (`DispatchOfferView`).
class DispatchOffer {
  const DispatchOffer({
    required this.id,
    required this.taskId,
    required this.dispatchNo,
    required this.profile,
    required this.serviceType,
    required this.amount,
    required this.workerEarning,
    required this.currency,
    this.pickupArea,
    this.expiresAt,
  });

  final String id;
  final String taskId;
  final String dispatchNo;
  final String profile;
  final String serviceType;
  final String amount;
  final String workerEarning;
  final String currency;
  final String? pickupArea;
  final String? expiresAt;

  static DispatchOffer fromWire(Map<String, dynamic> wire) => DispatchOffer(
        id: asString(wire, const ['id']),
        taskId: asString(wire, const ['taskId']),
        dispatchNo: asString(wire, const ['dispatchNo']),
        profile: asString(wire, const ['profile'], fallback: 'instant'),
        serviceType: asString(wire, const ['serviceType']),
        amount: asString(wire, const ['amount'], fallback: '0'),
        workerEarning: asString(wire, const ['workerEarning'], fallback: '0'),
        currency: asString(wire, const ['currency'], fallback: 'CNY'),
        pickupArea: _optional(wire, const ['pickupArea']),
        expiresAt: _optional(wire, const ['expiresAt']),
      );
}

/// Professional-track stage instance (`DispatchStageView`).
class DispatchStage {
  const DispatchStage({
    required this.id,
    required this.taskId,
    required this.stageCode,
    required this.name,
    required this.seq,
    required this.status,
    required this.reworkCount,
    this.dueAt,
    this.deliverableNote,
  });

  final String id;
  final String taskId;
  final String stageCode;
  final String name;
  final int seq;
  final String status;
  final int reworkCount;
  final String? dueAt;
  final String? deliverableNote;

  static DispatchStage fromWire(Map<String, dynamic> wire) => DispatchStage(
        id: asString(wire, const ['id']),
        taskId: asString(wire, const ['taskId']),
        stageCode: asString(wire, const ['stageCode']),
        name: asString(wire, const ['name']),
        seq: asInt(wire, const ['seq']),
        status: asString(wire, const ['status'], fallback: 'pending'),
        reworkCount: asInt(wire, const ['reworkCount']),
        dueAt: _optional(wire, const ['dueAt']),
        deliverableNote: _optional(wire, const ['deliverableNote']),
      );
}

/// Material checklist row (`DispatchMaterialView`).
class DispatchMaterial {
  const DispatchMaterial({
    required this.id,
    required this.taskId,
    required this.materialCode,
    required this.name,
    required this.required,
    required this.source,
    required this.status,
    this.stageId,
    this.reviewNote,
  });

  final String id;
  final String taskId;
  final String materialCode;
  final String name;
  final bool required;
  final String source;
  final String status;
  final String? stageId;
  final String? reviewNote;

  static DispatchMaterial fromWire(Map<String, dynamic> wire) => DispatchMaterial(
        id: asString(wire, const ['id']),
        taskId: asString(wire, const ['taskId']),
        materialCode: asString(wire, const ['materialCode']),
        name: asString(wire, const ['name']),
        required: asBool(wire, const ['required'], fallback: true),
        source: asString(wire, const ['source'], fallback: 'requester'),
        status: asString(wire, const ['status'], fallback: 'pending'),
        stageId: _optional(wire, const ['stageId']),
        reviewNote: _optional(wire, const ['reviewNote']),
      );
}

/// Worker registration view (`DispatchWorkerView`).
class DispatchWorker {
  const DispatchWorker({
    required this.id,
    required this.userId,
    required this.workerNo,
    required this.status,
    required this.onlineStatus,
    required this.rating,
    required this.completedCount,
    required this.serviceTypes,
  });

  final String id;
  final String userId;
  final String workerNo;
  final String status;
  final String onlineStatus;
  final String rating;
  final int completedCount;
  final List<String> serviceTypes;

  static DispatchWorker fromWire(Map<String, dynamic> wire) => DispatchWorker(
        id: asString(wire, const ['id']),
        userId: asString(wire, const ['userId']),
        workerNo: asString(wire, const ['workerNo']),
        status: asString(wire, const ['status'], fallback: 'pending'),
        onlineStatus: asString(wire, const ['onlineStatus'], fallback: 'offline'),
        rating: asString(wire, const ['rating'], fallback: '0'),
        completedCount: asInt(wire, const ['completedCount']),
        serviceTypes: asList(wire['serviceTypes'])
            .map((item) => item.toString())
            .toList(),
      );
}

/// Worker credential view (`DispatchCredentialView`).
class DispatchCredential {
  const DispatchCredential({
    required this.id,
    required this.workerId,
    required this.credentialType,
    required this.certNo,
    required this.status,
  });

  final String id;
  final String workerId;
  final String credentialType;
  final String certNo;
  final String status;

  static DispatchCredential fromWire(Map<String, dynamic> wire) => DispatchCredential(
        id: asString(wire, const ['id']),
        workerId: asString(wire, const ['workerId']),
        credentialType: asString(wire, const ['credentialType']),
        certNo: asString(wire, const ['certNo']),
        status: asString(wire, const ['status'], fallback: 'pending'),
      );
}

/// Earning summary (`DispatchEarningSummaryView`; amounts are major-unit
/// decimal strings, counts are plain integers).
class DispatchEarningSummary {
  const DispatchEarningSummary({
    required this.pendingAmount,
    required this.availableAmount,
    required this.frozenAmount,
    required this.settledAmount,
  });

  final String pendingAmount;
  final String availableAmount;
  final String frozenAmount;
  final String settledAmount;

  static DispatchEarningSummary fromWire(Map<String, dynamic> wire) =>
      DispatchEarningSummary(
        pendingAmount: asString(wire, const ['pendingAmount'], fallback: '0'),
        availableAmount: asString(wire, const ['availableAmount'], fallback: '0'),
        frozenAmount: asString(wire, const ['frozenAmount'], fallback: '0'),
        settledAmount: asString(wire, const ['settledAmount'], fallback: '0'),
      );
}

/// One earning row (`DispatchEarningView`); amounts are major-unit decimal
/// strings. `stageId` is set for professional stage tranches.
class DispatchEarning {
  const DispatchEarning({
    required this.id,
    required this.taskId,
    required this.netAmount,
    required this.status,
    required this.createdAt,
    this.stageId,
  });

  final String id;
  final String taskId;
  final String? stageId;
  final String netAmount;
  final String status;
  final String createdAt;

  static DispatchEarning fromWire(Map<String, dynamic> wire) {
    final stageId = asString(wire, const ['stageId']);
    return DispatchEarning(
      id: asString(wire, const ['id']),
      taskId: asString(wire, const ['taskId']),
      stageId: stageId.isEmpty ? null : stageId,
      netAmount: asString(wire, const ['netAmount'], fallback: '0'),
      status: asString(wire, const ['status'], fallback: 'pending'),
      createdAt: asString(wire, const ['createdAt']),
    );
  }
}
