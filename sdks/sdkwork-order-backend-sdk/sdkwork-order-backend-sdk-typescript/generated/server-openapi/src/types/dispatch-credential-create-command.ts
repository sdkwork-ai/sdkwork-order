export interface DispatchCredentialCreateCommand {
  credentialType: string;
  certNo: string;
  issuingAuthority?: string;
  issuedAt?: string;
  expiresAt?: string;
  attachmentUrls?: string[];
}
