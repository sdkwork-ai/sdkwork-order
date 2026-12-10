export interface DispatchHallItem {
  id: string;
  dispatchNo: string;
  profile: 'instant' | 'professional';
  serviceType: string;
  mode: 'assign' | 'grab' | 'auto';
  pickupArea?: string;
  distanceMeters?: number;
  amount: string;
  workerEarning: string;
  currency: string;
  roundNo: number;
  offerExpiresAt?: string;
  scheduledAt?: string;
  createdAt: string;
}
