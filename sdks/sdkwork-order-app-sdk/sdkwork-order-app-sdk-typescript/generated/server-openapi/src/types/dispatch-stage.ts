export interface DispatchStage {
  id: string;
  taskId: string;
  stageCode: string;
  name: string;
  seq: number;
  status: 'pending' | 'active' | 'blocked' | 'submitted' | 'confirmed' | 'skipped';
  dueAt?: string;
  startedAt?: string;
  submittedAt?: string;
  confirmedAt?: string;
  deliverableNote?: string;
  deliverableAttachmentUrls: string;
  reworkCount: number;
  lastRejectReason?: string;
  earningWeightBp: number;
  requiredMaterialCodes: string;
  createdAt: string;
  updatedAt: string;
}
