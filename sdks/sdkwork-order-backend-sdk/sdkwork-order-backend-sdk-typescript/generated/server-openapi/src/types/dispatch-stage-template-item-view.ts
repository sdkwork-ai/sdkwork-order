export interface DispatchStageTemplateItemView {
  id: string;
  stageCode: string;
  name: string;
  seq: number;
  description?: string;
  defaultDurationDays: number;
  deliverableRequired: boolean;
  clientConfirmRequired: boolean;
  autoConfirmDays?: number;
  earningWeightBp: number;
  requiredMaterialCodes: string;
  durationIsBusinessDays: boolean;
}
