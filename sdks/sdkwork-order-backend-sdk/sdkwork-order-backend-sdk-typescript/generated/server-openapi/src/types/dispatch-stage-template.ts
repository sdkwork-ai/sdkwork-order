import type { DispatchStageTemplateItemView } from './dispatch-stage-template-item-view';

export interface DispatchStageTemplate {
  id: string;
  serviceType: string;
  version: number;
  status: 'draft' | 'active' | 'retired';
  items: DispatchStageTemplateItemView[];
  createdAt: string;
  updatedAt: string;
}
