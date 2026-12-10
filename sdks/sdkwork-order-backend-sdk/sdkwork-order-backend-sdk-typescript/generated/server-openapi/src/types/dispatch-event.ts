export interface DispatchEvent {
  id: string;
  taskId: string;
  eventNo: string;
  eventType: string;
  fromStatus?: string;
  toStatus: string;
  actorType: string;
  actorId?: string;
  message?: string;
  payloadJson: string;
  createdAt: string;
}
