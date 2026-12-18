export interface MembershipSeatShrinkCreateCommand {
  subscriptionId: string;
  /** Current team subscription version. */
  expectedVersion: string;
  /** New licensed seat total; a lower value between the floor and current capacity. */
  targetSeats: string;
}
