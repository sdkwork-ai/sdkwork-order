export interface DispatchWorker {
  id: string;
  userId: string;
  organizationId: string;
  workerNo: string;
  status: 'pending' | 'active' | 'suspended';
  serviceTypes: string[];
  serviceAreaCodes: string[];
  rating: string;
  completedCount: number;
  cancelCount: number;
  declineCount: number;
  creditScore: number;
  capacity: number;
  onlineStatus: 'online' | 'offline';
  lastLat?: string;
  lastLng?: string;
  lastHeartbeatAt?: string;
  verifiedAt?: string;
  createdAt: string;
  updatedAt: string;
}
