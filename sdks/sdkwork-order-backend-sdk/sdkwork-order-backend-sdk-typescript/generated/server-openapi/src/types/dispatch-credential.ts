export interface DispatchCredential {
  id: string;
  workerId: string;
  credentialType: string;
  certNo: string;
  issuingAuthority?: string;
  issuedAt?: string;
  expiresAt?: string;
  status: 'pending' | 'verified' | 'rejected' | 'expired';
  attachmentUrls: string;
  verifiedBy?: string;
  verifiedAt?: string;
  rejectReason?: string;
  createdAt: string;
  updatedAt: string;
}
