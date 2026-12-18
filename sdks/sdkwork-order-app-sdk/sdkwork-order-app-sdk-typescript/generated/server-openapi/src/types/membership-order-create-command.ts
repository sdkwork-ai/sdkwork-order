export interface MembershipOrderCreateCommand {
  /** Membership lifecycle action. Recharge adds quota to the current active subscription's entitlement account. `renew` and `upgrade` preserve the current licensed seat count for seat-priced team packages: omit `quantity` to keep the team subscription's `seats_purchased`, or pass a value equal to it; a different explicit value is a validation error. `add_seats` is the only seat-expansion action and expands the buyer organization's existing active/grace-period team subscription by `quantity` seats without extending the period (charged at the package's full seat price for the current term); it participates in business purchase-intent identity. */
  action: 'purchase' | 'renew' | 'upgrade' | 'recharge' | 'add_seats';
  /** Catalog package external id. All actions, including recharge, load the package from the server-owned membership catalog; recharge requires a package-priced package with an active ai_quota benefit. */
  packageId: string;
  paymentMethod: string;
  /** QR payment product. H5 returns the order-bound cashierUrl; native products create a provider payment intent. */
  paymentProduct?: 'mobile_cashier_h5' | 'wechat_native' | 'alipay_native';
  clientRequestNo?: string;
  source?: string;
  /** Quota units to add to the membership entitlement account (required for action=recharge and must exactly match the selected package's server-side active ai_quota benefit grant quantity). */
  grantQuantity?: string;
  /** Deprecated client-supplied recharge price. Recharge is server-priced from the selected catalog package; supplying this field is rejected for every action. */
  amount?: string;
  /** Seat quantity for team/organization packages whose priceAmount is the price of one seat for one billing period. Allowed for action purchase, renew, upgrade, and add_seats; rejected for recharge. Omitted defaults to 1, except that an omitted `renew` or `upgrade` on a seat-priced team package adopts the current subscription's seats_purchased. For a seat-priced team package, the seat count is immutable on `renew` and `upgrade`: omit quantity or provide a value equal to seats_purchased; a different explicit value is rejected with a validation error. For `add_seats` it is the number of seats to ADD to the existing subscription (1..10000), not the new total; add_seats is the only action that expands the licensed seat count. */
  quantity?: string;
}
