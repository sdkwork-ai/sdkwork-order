export interface DispatchPolicyUpsertCommand {
  organizationId?: string;
  serviceType: string;
  profile: 'instant' | 'professional';
  defaultMode?: 'assign' | 'grab' | 'auto';
  radiusMeters?: number;
  maxRounds?: number;
  offerTtlSeconds?: number;
  assignTtlSeconds?: number;
  commissionRateBp?: number;
  minCreditScore?: number;
  maxConcurrentTasks?: number;
  allowGrab?: boolean;
  requiredCredentialTypes?: string[];
  restrictToMerchantOrg?: boolean;
  stageOverdueWarnHours?: number;
}
