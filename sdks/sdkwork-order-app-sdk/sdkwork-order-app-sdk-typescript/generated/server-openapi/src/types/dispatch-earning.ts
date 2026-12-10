export interface DispatchEarning {
  id: string;
  taskId: string;
  stageId?: string;
  orderId: string;
  workerId: string;
  grossAmount: string;
  platformFee: string;
  netAmount: string;
  currency: string;
  status: 'pending' | 'available' | 'frozen' | 'settled' | 'reversed';
  availableAt?: string;
  disputeDeadlineAt?: string;
  settledAt?: string;
  createdAt: string;
  updatedAt: string;
}
