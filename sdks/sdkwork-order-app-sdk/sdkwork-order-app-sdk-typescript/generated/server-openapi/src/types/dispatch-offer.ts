export interface DispatchOffer {
  id: string;
  taskId: string;
  dispatchNo: string;
  orderId: string;
  profile: 'instant' | 'professional';
  serviceType: string;
  amount: string;
  workerEarning: string;
  currency: string;
  pickupArea?: string;
  serviceRegionCode?: string;
  roundNo: number;
  expiresAt?: string;
  createdAt: string;
}
