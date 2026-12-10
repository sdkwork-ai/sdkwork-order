export interface DispatchMaterial {
  id: string;
  taskId: string;
  stageId?: string;
  materialCode: string;
  name: string;
  required: boolean;
  source: 'requester' | 'worker';
  status: 'pending' | 'submitted' | 'accepted' | 'rejected' | 'waived';
  attachmentUrls: string;
  submittedBy?: string;
  submittedAt?: string;
  submitCount: number;
  reviewedBy?: string;
  reviewedAt?: string;
  reviewNote?: string;
  createdAt: string;
  updatedAt: string;
}
