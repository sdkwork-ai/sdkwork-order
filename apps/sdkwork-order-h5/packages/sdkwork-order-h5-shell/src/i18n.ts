import i18n from "i18next";
import { initReactI18next } from "react-i18next";

/**
 * Shell-owned react-i18next initialization for the order H5 root (im-h5
 * commons pattern: the side-effect module is imported by the shell barrel, so
 * consuming the shell readies i18n before any `useTranslation` call).
 *
 * The default locale is `zh-CN`; the pages of the composed mobile packages
 * render inline fallbacks for keys this fragment does not carry, so the
 * surface stays readable in every host locale.
 */
const ORDER_H5_I18N_RESOURCES = {
  zh: {
    translation: {
      shell: {
        app_title: "SDKWork 订单",
        tab_orders: "订单",
        tab_value: "价值",
        tab_withdraw: "提现",
        tab_dispatch: "派单",
        value_title: "账户价值",
        value_subtitle: "会员订阅、算力储备与券码兑换",
        value_vip: "VIP 订阅",
        value_vip_desc: "开通/续费会员权益",
        value_token_bank: "Token Bank",
        value_token_bank_desc: "算力额度充值",
        value_coupon: "券码兑换",
        value_coupon_desc: "兑换优惠券到账户",
        value_refunds: "我的退款",
        value_refunds_desc: "退款申请与进度",
      },
      subscription: {
        coupon_title: "优惠券兑换",
        coupon_banner_title: "兑换优惠券",
        coupon_banner_desc: "输入兑换码，激活会员权益或向 Token Bank 存入算力额度。",
        coupon_code_label: "兑换码",
        coupon_code_placeholder: "请输入兑换码",
        coupon_code_required: "请输入兑换码",
        coupon_redeem: "立即兑换",
        coupon_redeeming: "正在兑换...",
        coupon_redeemed: "兑换成功",
        coupon_token_bank_credited: "算力额度已存入 Token Bank：{{amount}}",
        coupon_points_credited: "会员积分已发放：{{amount}}",
        coupon_cash_credited: "现金已发放：{{amount}}",
        coupon_subscription_activated: "会员订阅已激活",
        coupon_credited: "权益已发放",
        coupon_redeem_again: "继续兑换",
        coupon_notice: "温馨提示：兑换码激活的权益以平台规则为准，不可转赠、不可提现。",
        coupon_benefit_delivery_failed: "券已核销，但权益发放失败；请重试，重试不会重复扣券。",
        coupon_invalid_or_expired: "兑换码无效或当前账号不可用，请核对兑换码。",
        coupon_organization_mismatch: "该兑换码属于其他组织，请切换到发放该券的组织后重试。",
        coupon_not_started: "该兑换码尚未到生效时间，请在有效期内重试。",
        coupon_expired: "该兑换码已过期。",
        coupon_disabled: "该兑换码已停用，无法兑换。",
        coupon_issue_limit_reached: "该兑换码已达兑换上限。",
        coupon_already_used: "该优惠券已被使用。",
        coupon_already_redeemed_by_subject: "你已使用过该兑换码。",
        coupon_subject_limit_reached: "当前账号已达到该兑换码的使用上限。",
        coupon_idempotency_conflict: "本次兑换请求与之前提交的内容不一致，请重新发起兑换。",
        coupon_redemption_in_progress: "该兑换请求正在处理中，请稍后重试。",
        coupon_benefit_invalid: "该兑换码的权益配置异常，请联系客服。",
        coupon_rate_limited: "兑换尝试过于频繁，请稍后重试。",
        coupon_not_redeemable: "钱包中的该优惠券已不可兑换。",
        coupon_wallet_expired: "钱包中的该优惠券已过期。",
        coupon_audience_not_eligible: "当前账号不符合该优惠券的使用条件。",
        coupon_benefit_changed: "优惠权益已发生变化，请刷新后重试。",
        coupon_city_required: "该兑换码仅限指定城市使用，请填写当前城市后重试。",
        coupon_city_not_eligible: "该兑换码不适用于当前填写的城市。",
        coupon_city_label: "使用城市（城市限定券必填）",
        coupon_city_placeholder: "例如 310000 或 shanghai",
        coupon_request_failed: "兑换请求未完成，请稍后重试。",
        coupon_error_code: "错误码",
        coupon_support_hint: "如多次失败，请联系客服并提供追踪号",
        coupon_trace_id: "追踪号",
        coupon_trace_id_copy: "复制",
        coupon_trace_id_copied: "已复制",
        coupon_retry: "重试",
      },
    },
  },
  en: {
    translation: {
      shell: {
        app_title: "SDKWork Orders",
        tab_orders: "Orders",
        tab_value: "Value",
        tab_withdraw: "Withdraw",
        tab_dispatch: "Dispatch",
        value_title: "Account Value",
        value_subtitle: "Membership, Token Bank and coupon redemption",
        value_vip: "VIP Subscription",
        value_vip_desc: "Purchase or renew membership",
        value_token_bank: "Token Bank",
        value_token_bank_desc: "Top up compute points",
        value_coupon: "Coupon Code",
        value_coupon_desc: "Redeem a coupon to your account",
        value_refunds: "My Refunds",
        value_refunds_desc: "Refund requests and progress",
      },
      subscription: {
        coupon_title: "Redeem a coupon",
        coupon_banner_title: "Redeem your coupon",
        coupon_banner_desc:
          "Enter a redemption code to activate membership benefits or add compute quota to your Token Bank.",
        coupon_code_label: "Redemption code",
        coupon_code_placeholder: "Enter your redemption code",
        coupon_code_required: "Enter a redemption code",
        coupon_redeem: "Redeem now",
        coupon_redeeming: "Redeeming...",
        coupon_redeemed: "Redeemed",
        coupon_token_bank_credited: "Compute quota added to Token Bank: {{amount}}",
        coupon_points_credited: "Membership points credited: {{amount}}",
        coupon_cash_credited: "Cash credited: {{amount}}",
        coupon_subscription_activated: "Membership subscription activated",
        coupon_credited: "Benefit granted",
        coupon_redeem_again: "Redeem another code",
        coupon_notice:
          "Note: benefits activated by a redemption code follow the platform rules and cannot be transferred or withdrawn.",
        coupon_benefit_delivery_failed:
          "The coupon was redeemed, but the benefit could not be delivered. Please retry — retrying will not consume another coupon.",
        coupon_invalid_or_expired: "This code is invalid or unavailable for this account. Check the code and try again.",
        coupon_organization_mismatch:
          "This code belongs to another organization. Switch to the organization that issued it and try again.",
        coupon_not_started: "This code is not active yet. Try again during its validity window.",
        coupon_expired: "This code has expired.",
        coupon_disabled: "This code has been disabled and can no longer be redeemed.",
        coupon_issue_limit_reached: "This code has reached its redemption limit.",
        coupon_already_used: "This coupon has already been used.",
        coupon_already_redeemed_by_subject: "You have already redeemed this code.",
        coupon_subject_limit_reached: "This account has reached the redemption limit for this code.",
        coupon_idempotency_conflict:
          "This redemption request differs from the earlier request with the same Idempotency-Key. Start a new redemption.",
        coupon_redemption_in_progress:
          "This redemption is still being processed. Please try again shortly.",
        coupon_benefit_invalid:
          "This coupon's benefit configuration is invalid. Please contact support.",
        coupon_rate_limited: "Too many redemption attempts. Please try again later.",
        coupon_not_redeemable: "The coupon in this wallet is no longer redeemable.",
        coupon_wallet_expired: "The coupon in this wallet has expired.",
        coupon_audience_not_eligible: "This account is not eligible for this coupon.",
        coupon_benefit_changed:
          "The coupon benefit changed. Refresh the coupon and try again.",
        coupon_city_required:
          "This coupon is restricted to specific cities. Enter your city code and try again.",
        coupon_city_not_eligible: "This coupon is not available for the entered city.",
        coupon_city_label: "City (required for city-restricted coupons)",
        coupon_city_placeholder: "For example 310000 or shanghai",
        coupon_request_failed: "The redemption request did not complete. Please try again.",
        coupon_error_code: "Error code",
        coupon_support_hint: "If it keeps failing, contact support and provide the trace ID.",
        coupon_trace_id: "Trace ID",
        coupon_trace_id_copy: "Copy",
        coupon_trace_id_copied: "Copied",
        coupon_retry: "Retry",
      },
    },
  },
} as const;

if (!i18n.isInitialized) {
  void i18n
    .use(initReactI18next)
    .init({
      defaultNS: "translation",
      fallbackLng: "zh-CN",
      interpolation: {
        escapeValue: false,
      },
      lng: "zh-CN",
      resources: ORDER_H5_I18N_RESOURCES,
      returnNull: false,
    });
}

export default i18n;
