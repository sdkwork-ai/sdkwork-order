export interface DispatchPolicy {
  id: string;
  organizationId: string;
  serviceType: string;
  profile: 'instant' | 'professional';
  defaultMode: 'assign' | 'grab' | 'auto';
  radiusMeters: number;
  maxRounds: number;
  offerTtlSeconds: number;
  assignTtlSeconds: number;
  commissionRateBp: number;
  minCreditScore: number;
  maxConcurrentTasks: number;
  allowGrab: boolean;
  requiredCredentialTypes: string;
  restrictToMerchantOrg: boolean;
  stageOverdueWarnHours: number;
  status: 'active' | 'retired';
  version: number;
  createdAt: string;
  updatedAt: string;
}
