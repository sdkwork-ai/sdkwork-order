export interface DispatchMaterialReviewCommand {
  action: 'accept' | 'reject' | 'waive';
  reviewNote?: string;
  waive?: boolean;
}
