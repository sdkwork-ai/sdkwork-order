import type { DispatchStageTemplateItemCommand } from './dispatch-stage-template-item-command';

export interface DispatchStageTemplateCreateCommand {
  serviceType: string;
  items: DispatchStageTemplateItemCommand[];
}
