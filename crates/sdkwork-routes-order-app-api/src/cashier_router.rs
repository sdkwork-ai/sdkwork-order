//! Anonymous (no-login) cashier endpoints.
//!
//! A scanned cashier QR must work without a platform session. The capability
//! token in the URL proves "this order may be paid"; it is **not** a login and
//! must never be treated as one.
//!
//! Security invariants enforced here:
//!
//! - The token is verified with the tenant key derived from the tenant carried in
//!   the claims; a token claiming another tenant cannot verify.
//! - Every failure (unknown, tampered, expired, order mismatch) collapses to the
//!   same `404` so an anonymous caller learns nothing about which part failed.
//! - `owner_user_id` / `organization_id` are resolved **from the order row**, not
//!   from the request, and are never serialized. The anonymous path therefore
//!   acts on the order's behalf instead of widening what the caller may see.
//! - The charged amount and currency must match the order; a token whose amount
//!   drifts from the stored order is rejected rather than silently honoured.
//! - `balance` is not offered anonymously; it is an identity-bound instrument.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use sdkwork_order_repository_sqlx::cashier_order::{
    load_cashier_link_order_postgres, load_cashier_order_postgres, CashierOrderRecord,
};
use sdkwork_payment_repository_sqlx::cashier_token::{
    mint_cashier_token_with_secret, CashierTokenSubject, CASHIER_TOKEN_TTL_SECONDS,
};
use sdkwork_payment_repository_sqlx::cashier_token_setting::load_cashier_token_signing_secrets_postgres;
use sdkwork_payment_service::{
    PayOwnerOrderCommand, PayOwnerOrderCommandInput, PayOwnerOrderOutcome,
};
use sdkwork_utils_rust::{
    cashier_openid_binding_message, commerce_cashier_scene,
    datetime::{add_minutes, format_datetime, now, parse_datetime},
    derive_cashier_token_key_with_epoch, extract_client_ip_from_headers, hmac_sha256_base64url,
    secure_compare, CashierTokenClaims,
};
use sdkwork_web_core::WebRequestContext;

use crate::api_response::{
    conflict, map_service_error, not_found, success_created_item, success_item, validation,
};
use crate::order_router::OwnerOrderPaymentStore;

/// Payment methods the anonymous cashier may request.
///
/// `balance` is deliberately absent (identity-bound). `wechat_jsapi` is allowed
/// only with an openid issued by the IAM anonymous payment OAuth and bound to this
/// token (see [`verify_openid_binding`]); the caller can never supply an openid of
/// its own choosing.
const ANONYMOUS_PAYMENT_METHODS: &[&str] = &[
    "wechat_pay",
    "wechat_h5",
    "wechat_jsapi",
    "alipay",
    "alipay_wap",
];

/// Platform scene for a cashier payment method, in the vocabulary used by
/// channel `scene_code` and route-rule `client_platform` (`web` / `api` /
/// `mini_program`). The cashier used to send no scene at all, so those
/// operator configurations never matched cashier-page payments.
fn cashier_payment_scene(payment_method: &str) -> Option<&'static str> {
    match payment_method.trim().to_ascii_lowercase().as_str() {
        "wechat_pay" => Some("api"),
        "wechat_h5" | "alipay" | "alipay_wap" => Some("web"),
        "wechat_jsapi" => Some("mini_program"),
        _ => None,
    }
}

#[derive(Clone)]
pub struct AppCashierState {
    pool: PgPool,
    payments: Arc<dyn OwnerOrderPaymentStore>,
}

/// Public wire view of a payable order.
///
/// Everything here is safe for an anonymous caller. Ownership facts, item-level
/// addresses, and the payer identity are intentionally not part of this type.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashierOrderResponse {
    pub order_id: String,
    pub order_sn: String,
    pub subject: String,
    pub amount: String,
    pub currency_code: String,
    pub status: String,
    pub payable: bool,
    pub scene: String,
    pub allowed_methods: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expire_time: Option<String>,
    /// Deadline after which this cashier session can no longer be paid even
    /// though the order stays payable longer: the anonymous capability token,
    /// the short link and the provider trade all stop at this instant. Clients
    /// must count down and hide the QR at this deadline, never at
    /// [`Self::expire_time`].
    pub capability_expires_at: String,
}

/// Public wire view of a created payment.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashierPaymentResponse {
    pub payment_id: String,
    pub order_id: String,
    pub out_trade_no: String,
    pub amount: String,
    pub payment_method: String,
    pub payment_params: BTreeMap<String, String>,
}

/// Public wire view of the payment status.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashierStatusResponse {
    pub order_id: String,
    pub status: String,
    pub paid: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateCashierPaymentRequest {
    payment_method: Option<String>,
    /// WeChat payer openid issued by the anonymous IAM payment OAuth.
    openid: Option<String>,
    /// Signature binding `openid` to this capability token.
    openid_binding: Option<String>,
}

/// Builds the anonymous cashier router.
pub fn build_app_cashier_router(pool: PgPool, payments: Arc<dyn OwnerOrderPaymentStore>) -> Router {
    Router::new()
        // A legacy QR carries `{orderId}?outTradeNo=..` instead of a signed
        // token. The page exchanges that pair for a token, so an already-issued
        // link opens the cashier without a session. Static segment: axum ranks it
        // above `/cashier/{token}` for this method.
        .route("/app/v3/api/cashier/links", post(create_cashier_link))
        .route("/app/v3/api/cashier/{token}", get(retrieve_cashier))
        .route(
            "/app/v3/api/cashier/{token}/payments",
            post(create_cashier_payment),
        )
        .route(
            "/app/v3/api/cashier/{token}/status",
            get(retrieve_cashier_status),
        )
        .with_state(AppCashierState { pool, payments })
}

/// Request body of the legacy-link exchange.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateCashierLinkRequest {
    order_id: Option<String>,
    out_trade_no: Option<String>,
}

/// Wire view of a minted capability token.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashierLinkResponse {
    pub token: String,
}

/// Exchanges a legacy `{orderId}?outTradeNo=..` link for a capability token.
///
/// The order id alone is never sufficient: the caller must also present the
/// trade number the order/checkout flow bound to it. Every failure collapses to
/// the same `404` so the endpoint cannot be used to enumerate orders or to learn
/// which part of the pair was wrong.
async fn create_cashier_link(
    State(state): State<AppCashierState>,
    request_context: Option<Extension<WebRequestContext>>,
    body: Option<Json<CreateCashierLinkRequest>>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    // `Option<Json<_>>` keeps a missing or malformed body inside the SDKWork
    // ProblemDetail envelope instead of axum's plain-text rejection.
    let Some(Json(request)) = body else {
        return validation(ctx, "a JSON body with orderId and outTradeNo is required");
    };
    let order_id = request
        .order_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let out_trade_no = request
        .out_trade_no
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let (Some(order_id), Some(out_trade_no)) = (order_id, out_trade_no) else {
        return validation(ctx, "orderId and outTradeNo are required");
    };
    let Some(link) = load_cashier_link_order_postgres(&state.pool, order_id)
        .await
        .ok()
        .flatten()
    else {
        return not_found(ctx, "cashier link is not payable");
    };
    let Some(matched_out_trade_no) = link.matched_out_trade_no(out_trade_no) else {
        return not_found(ctx, "cashier link is not payable");
    };
    let matched_out_trade_no = matched_out_trade_no.to_owned();
    let Some(order) = load_cashier_order_postgres(&state.pool, &link.tenant_id, order_id)
        .await
        .ok()
        .flatten()
    else {
        return not_found(ctx, "cashier link is not payable");
    };
    let scene = commerce_cashier_scene(Some(order.subject.as_str()));
    let material =
        sdkwork_payment_repository_sqlx::cashier_token::resolve_cashier_token_mint_material(
            &state.pool,
            &link.tenant_id,
        )
        .await;
    let material = match material {
        Ok(material) => material,
        // A configured-but-unreadable stored secret is an infrastructure error,
        // not an unknown link: surface it instead of collapsing to 404.
        Err(error) => return map_service_error(ctx, error),
    };
    let Some((secret, key_epoch)) = material else {
        // No stored secret and no deployment secret: the anonymous cashier is
        // not enabled, so the page keeps the login-required entry.
        return not_found(ctx, "cashier link is not payable");
    };
    let subject = CashierTokenSubject {
        tenant_id: &link.tenant_id,
        order_id: &order.order_id,
        out_trade_no: &matched_out_trade_no,
        amount: order.amount.as_str(),
        currency_code: order.currency_code.as_str(),
        scene,
        key_epoch,
    };
    let token_id = uuid::Uuid::new_v4().to_string();
    match mint_cashier_token_with_secret(
        &secret,
        &subject,
        sdkwork_utils_rust::now().timestamp(),
        &token_id,
    ) {
        Ok(token) => {
            // Audit fields only; the raw token must never reach logs.
            tracing::info!(
                tenant_id = %link.tenant_id,
                order_id = %order.order_id,
                out_trade_no = %matched_out_trade_no,
                "minted a cashier capability token for a legacy link"
            );
            success_created_item(ctx, CashierLinkResponse { token })
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn retrieve_cashier(
    State(state): State<AppCashierState>,
    request_context: Option<Extension<WebRequestContext>>,
    Path(token): Path<String>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let claims = match verify_request_token(&state.pool, &token).await {
        Some(claims) => claims,
        None => return not_found(ctx, "cashier link is not payable"),
    };
    let Some(order) = load_order(&state, &claims).await else {
        return not_found(ctx, "cashier link is not payable");
    };
    if !amount_and_currency_match(&claims, &order) {
        return not_found(ctx, "cashier link is not payable");
    }
    success_item(ctx, to_cashier_view(&claims, &order))
}

async fn create_cashier_payment(
    State(state): State<AppCashierState>,
    request_context: Option<Extension<WebRequestContext>>,
    headers: HeaderMap,
    Path(token): Path<String>,
    body: Option<Json<CreateCashierPaymentRequest>>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let claims = match verify_request_token(&state.pool, &token).await {
        Some(claims) => claims,
        None => return not_found(ctx, "cashier link is not payable"),
    };
    let Some(order) = load_order(&state, &claims).await else {
        return not_found(ctx, "cashier link is not payable");
    };
    if !amount_and_currency_match(&claims, &order) {
        return conflict(
            ctx,
            "the order amount changed after this cashier link was issued",
        );
    }
    if !order.is_payable() {
        return conflict(ctx, "the order is not payable in its current state");
    }
    let requested_body = body.map(|Json(value)| value);
    let requested = requested_body
        .as_ref()
        .and_then(|value| value.payment_method.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);
    let payment_method = match requested {
        Some(method) if ANONYMOUS_PAYMENT_METHODS.contains(&method.as_str()) => method,
        Some(method) => {
            return validation(
                ctx,
                format!("payment method {method} is not available without signing in"),
            )
        }
        None => {
            return validation(ctx, "a payment method is required");
        }
    };
    // `wechat_jsapi` needs the payer openid. It is accepted only when the IAM
    // anonymous payment OAuth signed it against this very token, so a caller can
    // never bind an arbitrary openid to the charge.
    let payer_openid = if payment_method == "wechat_jsapi" {
        let openid = requested_body
            .as_ref()
            .and_then(|value| value.openid.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let binding = requested_body
            .as_ref()
            .and_then(|value| value.openid_binding.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty());
        match (openid, binding) {
            (Some(openid), Some(binding)) => {
                match verify_openid_binding(
                    &state.pool,
                    &claims.tenant_id,
                    &claims.token_id,
                    claims.epoch,
                    openid,
                    binding,
                )
                .await
                {
                    Some(openid) => Some(openid),
                    None => return validation(ctx, "the WeChat payer authorization is not valid"),
                }
            }
            _ => {
                return validation(
                    ctx,
                    "wechat_jsapi requires an authorized WeChat payer for this cashier link",
                )
            }
        }
    } else {
        None
    };
    // A capability token is shared by every person who scans the QR. The
    // provider metadata differs per payer (`openid` for JSAPI, `client_ip` for
    // WeChat H5), so a token+method idempotency key made the second payer's
    // create a replay with different parameters (409). Scope the key to the
    // payer while keeping native scan trades shared: those carry no payer
    // identity and must keep one provider trade.
    let client_ip = client_ip_from_headers(&headers);
    let payer_key = cashier_payer_key(
        &payment_method,
        payer_openid.as_deref(),
        client_ip.as_deref(),
    );
    let payment_metadata = anonymous_payment_metadata(
        &payment_method,
        client_ip.as_deref(),
        payer_openid.as_deref(),
    );
    let payment_request_key =
        cashier_payment_request_key(&claims.token_id, &payment_method, payer_key.as_deref());
    let payment_scene = cashier_payment_scene(&payment_method).map(str::to_owned);
    let command = match PayOwnerOrderCommand::new(PayOwnerOrderCommandInput {
        tenant_id: claims.tenant_id.clone(),
        organization_id: order.organization_id.clone(),
        // The capability speaks for the order, never for the caller: the owner is
        // resolved server-side from the order row.
        owner_user_id: order.owner_user_id.clone(),
        order_id: order.order_id.clone(),
        payment_method: payment_method.clone(),
        // The provider method key still comes from `payment_method`; the scene
        // is the platform hint used by channel `scene_code` preference and
        // route-rule `client_platform` matching. The payment service keeps the
        // persisted scene unchanged for the same request.
        payment_scene,
        payment_attempt_callback_payload: None,
        payment_metadata,
        request_no: payment_request_key.clone(),
        idempotency_key: payment_request_key,
    }) {
        Ok(command) => command,
        Err(error) => return map_service_error(ctx, error),
    };
    match state.payments.pay_owner_order(command).await {
        Ok(outcome) => success_item(ctx, to_payment_view(outcome)),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn retrieve_cashier_status(
    State(state): State<AppCashierState>,
    request_context: Option<Extension<WebRequestContext>>,
    Path(token): Path<String>,
) -> Response {
    let ctx = request_context.as_ref().map(|value| &value.0);
    let claims = match verify_request_token(&state.pool, &token).await {
        Some(claims) => claims,
        None => return not_found(ctx, "cashier link is not payable"),
    };
    let Some(order) = load_order(&state, &claims).await else {
        return not_found(ctx, "cashier link is not payable");
    };
    success_item(
        ctx,
        CashierStatusResponse {
            order_id: order.order_id.clone(),
            paid: is_paid(&order.status),
            status: order.status.clone(),
        },
    )
}

/// Verifies the capability token, returning `None` for every failure mode.
///
/// The failure modes are deliberately indistinguishable to the caller; the caller
/// must not learn whether a link was unknown, tampered, or expired. Verification
/// uses the payment-center managed signing secret (active and the rotation grace
/// secret) and falls back to the deployment secret for legacy installs.
async fn verify_request_token(pool: &PgPool, token: &str) -> Option<CashierTokenClaims> {
    // The QR carries `s1.<22>`; resolve it to the signed token stored encrypted
    // in the payment-side mapping, then run the existing signature verification.
    let signed_token = if sdkwork_utils_rust::is_cashier_short_link_segment(token) {
        let short_id = token
            .trim()
            .strip_prefix(sdkwork_utils_rust::CASHIER_SHORT_LINK_PREFIX)?;
        sdkwork_payment_repository_sqlx::cashier_link::resolve_cashier_short_link_token_postgres(
            pool, short_id,
        )
        .await
        .ok()
        .flatten()?
    } else {
        token.to_owned()
    };
    sdkwork_payment_repository_sqlx::cashier_token::verify_cashier_token_from_store(
        pool,
        &signed_token,
        sdkwork_utils_rust::now().timestamp(),
    )
    .await
}

async fn load_order(
    state: &AppCashierState,
    claims: &CashierTokenClaims,
) -> Option<CashierOrderRecord> {
    load_cashier_order_postgres(&state.pool, &claims.tenant_id, &claims.order_id)
        .await
        .ok()
        .flatten()
}

/// Rejects a link whose bound amount or currency drifted from the stored order.
fn amount_and_currency_match(claims: &CashierTokenClaims, order: &CashierOrderRecord) -> bool {
    claims.amount.trim() == order.amount.trim()
        && claims
            .currency_code
            .trim()
            .eq_ignore_ascii_case(order.currency_code.trim())
}

fn to_cashier_view(
    claims: &CashierTokenClaims,
    order: &CashierOrderRecord,
) -> CashierOrderResponse {
    CashierOrderResponse {
        order_id: order.order_id.clone(),
        order_sn: order.order_sn.clone(),
        subject: order.subject.clone(),
        amount: order.amount.clone(),
        currency_code: order.currency_code.clone(),
        status: order.status.clone(),
        payable: order.is_payable(),
        scene: claims.scene.clone(),
        allowed_methods: ANONYMOUS_PAYMENT_METHODS
            .iter()
            .map(|value| (*value).to_owned())
            .collect(),
        expire_time: order.expire_time.clone(),
        capability_expires_at: cashier_capability_expires_at(
            order.expire_time.as_deref(),
            claims.expires_at,
        ),
    }
}

/// The anonymous cashier capability deadline.
///
/// The capability token, its short link and the provider trade all stop at the
/// token's own `expiresAt`, which is shorter than the order's payment window.
/// The view must publish that instant instead of `now + TTL`: re-opening a QR
/// that was minted ten minutes ago leaves five minutes, not fifteen, and a
/// countdown that overstates the deadline keeps a dead QR on screen. The
/// order's window is still honoured when it closes first.
fn cashier_capability_expires_at(order_expire_time: Option<&str>, token_expires_at: i64) -> String {
    let token_deadline = chrono::DateTime::<chrono::Utc>::from_timestamp(token_expires_at, 0)
        .unwrap_or_else(|| add_minutes(now(), CASHIER_TOKEN_TTL_SECONDS / 60));
    let deadline = match order_expire_time.and_then(|value| parse_datetime(value.trim(), None)) {
        Some(order_deadline) => order_deadline.min(token_deadline),
        None => token_deadline,
    };
    format_datetime(deadline, None)
}

fn to_payment_view(outcome: PayOwnerOrderOutcome) -> CashierPaymentResponse {
    CashierPaymentResponse {
        payment_id: outcome.payment_id,
        order_id: outcome.order_id,
        out_trade_no: outcome.out_trade_no,
        amount: outcome.amount.as_str().to_owned(),
        payment_method: outcome.payment_method,
        payment_params: outcome.payment_params,
    }
}

/// Builds provider metadata for the anonymous methods.
///
/// `wechat_h5` needs the payer's real client IP (the provider trade is bound to
/// it); `wechat_jsapi` needs the openid that the anonymous payment OAuth bound to
/// this capability token.
fn anonymous_payment_metadata(
    payment_method: &str,
    client_ip: Option<&str>,
    payer_openid: Option<&str>,
) -> serde_json::Value {
    if let Some(openid) = payer_openid {
        return serde_json::json!({ "openid": openid });
    }
    if payment_method == "wechat_h5" {
        return serde_json::json!({ "client_ip": client_ip.unwrap_or_default() });
    }
    serde_json::json!({})
}

/// The payer's real client IP, when the request carries one.
fn client_ip_from_headers(headers: &HeaderMap) -> Option<String> {
    let ip = extract_client_ip_from_headers(|name| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    })
    .to_string();
    let trimmed = ip.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Stable, non-reversible discriminator for the payer behind one request.
///
/// Only methods whose provider metadata is payer-specific are scoped: a native
/// scan trade has no payer identity and must stay one shared attempt, while two
/// people paying the same QR through JSAPI/H5 each need their own attempt.
fn cashier_payer_key(
    payment_method: &str,
    payer_openid: Option<&str>,
    client_ip: Option<&str>,
) -> Option<String> {
    let secret = match payment_method {
        "wechat_jsapi" => payer_openid,
        "wechat_h5" => client_ip,
        _ => None,
    }?
    .trim();
    if secret.is_empty() {
        return None;
    }
    Some(sdkwork_utils_rust::crypto::sha256_hash(secret.as_bytes()))
}

/// Idempotency key / request number for one anonymous cashier payment.
fn cashier_payment_request_key(
    token_id: &str,
    payment_method: &str,
    payer_key: Option<&str>,
) -> String {
    match payer_key {
        Some(payer_key) => format!("cashier-{token_id}-{payment_method}-{payer_key}"),
        None => format!("cashier-{token_id}-{payment_method}"),
    }
}

/// Verifies that `openid` was issued for this capability token.
///
/// The IAM anonymous payment OAuth signs `tokenId|openid` with the tenant's
/// cashier-token key after the WeChat `snsapi_base` exchange. Recomputing that
/// signature here means the payer identifier is authenticated without any shared
/// server-side session: a caller cannot invent an openid, and one issued for a
/// different token does not verify.
async fn verify_openid_binding(
    pool: &PgPool,
    tenant_id: &str,
    token_id: &str,
    key_epoch: i64,
    openid: &str,
    binding: &str,
) -> Option<String> {
    let Some(resolved) = load_cashier_token_signing_secrets_postgres(pool, tenant_id)
        .await
        .ok()
        .flatten()
    else {
        return None;
    };
    // A disabled tenant (or an unreadable stored secret) fails closed.
    if !resolved.enabled {
        return None;
    }
    let mut secrets = vec![resolved.current_secret];
    if let Some(previous) = resolved.previous_secret {
        secrets.push(previous);
    }
    for secret in secrets {
        let Ok(key) = derive_cashier_token_key_with_epoch(&secret, tenant_id, key_epoch) else {
            continue;
        };
        let expected = hmac_sha256_base64url(
            cashier_openid_binding_message(token_id, openid).as_bytes(),
            &key,
        );
        if secure_compare(&expected, binding) {
            return Some(openid.to_owned());
        }
    }
    None
}

fn is_paid(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "paid" | "fulfilled" | "completed" | "refunding" | "refunded"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(amount: &str, currency: &str) -> CashierTokenClaims {
        CashierTokenClaims {
            tenant_id: "100001".to_owned(),
            order_id: "ORD-1".to_owned(),
            out_trade_no: "OT-1".to_owned(),
            amount: amount.to_owned(),
            currency_code: currency.to_owned(),
            scene: "checkout".to_owned(),
            audience: sdkwork_utils_rust::CASHIER_TOKEN_AUDIENCE.to_owned(),
            epoch: 1,
            issued_at: 0,
            expires_at: now().timestamp() + CASHIER_TOKEN_TTL_SECONDS,
            token_id: "jti-1".to_owned(),
        }
    }

    fn order(amount: &str, currency: &str) -> CashierOrderRecord {
        CashierOrderRecord {
            order_id: "ORD-1".to_owned(),
            order_sn: "SW1".to_owned(),
            subject: "Membership".to_owned(),
            amount: amount.to_owned(),
            currency_code: currency.to_owned(),
            quantity: 1,
            status: "pending_payment".to_owned(),
            expire_time: None,
            owner_user_id: "user-1".to_owned(),
            organization_id: Some("0".to_owned()),
        }
    }

    fn order_deadline(minutes: i64) -> String {
        format_datetime(add_minutes(now(), minutes), None)
    }

    #[test]
    fn capability_deadline_uses_the_order_window_when_it_closes_first() {
        // A short-lived order must stop the cashier at its own deadline.
        let order_expiry = order_deadline(5);
        let token_expiry = now().timestamp() + CASHIER_TOKEN_TTL_SECONDS;
        assert_eq!(
            cashier_capability_expires_at(Some(&order_expiry), token_expiry),
            order_expiry
        );
    }

    #[test]
    fn capability_deadline_never_exceeds_the_token_expiry() {
        // The QR may be scanned minutes after it was minted. The remaining
        // token window, not a fresh TTL, is what the page must count down.
        let token_expiry = now().timestamp() + 120;
        let far_order = order_deadline(30);
        let deadline = cashier_capability_expires_at(Some(&far_order), token_expiry);
        let parsed = parse_datetime(&deadline, None).expect("capability deadline parses");
        let expected = chrono::DateTime::<chrono::Utc>::from_timestamp(token_expiry, 0)
            .expect("token expiry is a valid timestamp");
        assert!(
            sdkwork_utils_rust::datetime::diff_millis(parsed, expected).abs() < 1_000,
            "deadline {deadline} must be the token expiry, not now + TTL"
        );
    }

    #[test]
    fn capability_deadline_caps_a_long_order_window_at_the_capability_ttl() {
        // The order stays payable for 30 minutes; the capability token, short
        // link and provider trade all stop at 15. Clients must see the earlier
        // deadline or they keep rendering a scannable, dead QR.
        let far = order_deadline(30);
        let token_expiry = now().timestamp() + CASHIER_TOKEN_TTL_SECONDS;
        let deadline = cashier_capability_expires_at(Some(&far), token_expiry);
        assert_ne!(deadline, far);
        let parsed = parse_datetime(&deadline, None).expect("capability deadline parses");
        let expected = chrono::DateTime::<chrono::Utc>::from_timestamp(token_expiry, 0)
            .expect("token expiry is a valid timestamp");
        assert!(
            sdkwork_utils_rust::datetime::diff_millis(parsed, expected).abs() < 1_000,
            "deadline {deadline} must be about now + {CASHIER_TOKEN_TTL_SECONDS}s"
        );
    }

    #[test]
    fn capability_deadline_defaults_to_the_capability_ttl_without_an_order_window() {
        let token_expiry = now().timestamp() + CASHIER_TOKEN_TTL_SECONDS;
        let deadline = cashier_capability_expires_at(None, token_expiry);
        let parsed = parse_datetime(&deadline, None).expect("capability deadline parses");
        let expected = chrono::DateTime::<chrono::Utc>::from_timestamp(token_expiry, 0)
            .expect("token expiry is a valid timestamp");
        assert!(sdkwork_utils_rust::datetime::diff_millis(parsed, expected).abs() < 1_000);
    }
    #[test]
    fn amount_and_currency_must_match_the_stored_order() {
        assert!(amount_and_currency_match(
            &claims("6990", "CNY"),
            &order("6990", "CNY")
        ));
        assert!(amount_and_currency_match(
            &claims("6990", "cny"),
            &order(" 6990 ", "CNY")
        ));
        assert!(!amount_and_currency_match(
            &claims("1", "CNY"),
            &order("6990", "CNY")
        ));
        assert!(!amount_and_currency_match(
            &claims("6990", "USD"),
            &order("6990", "CNY")
        ));
    }

    #[test]
    fn the_public_view_never_carries_ownership_facts() {
        let serialized = serde_json::to_string(&to_cashier_view(
            &claims("6990", "CNY"),
            &order("6990", "CNY"),
        ))
        .expect("serialize");
        assert!(!serialized.contains("user-1"));
        assert!(!serialized.contains("ownerUserId"));
        assert!(!serialized.contains("organizationId"));
        assert!(serialized.contains("\"payable\":true"));
    }

    #[test]
    fn balance_is_never_offered_anonymously() {
        assert!(!ANONYMOUS_PAYMENT_METHODS.contains(&"balance"));
        assert!(ANONYMOUS_PAYMENT_METHODS.contains(&"wechat_jsapi"));
        assert!(ANONYMOUS_PAYMENT_METHODS.contains(&"wechat_h5"));
        assert!(ANONYMOUS_PAYMENT_METHODS.contains(&"alipay_wap"));
    }

    #[test]
    fn cashier_payment_scene_maps_methods_to_channel_platforms() {
        assert_eq!(cashier_payment_scene("wechat_pay"), Some("api"));
        assert_eq!(cashier_payment_scene("wechat_h5"), Some("web"));
        assert_eq!(cashier_payment_scene("alipay"), Some("web"));
        assert_eq!(cashier_payment_scene("alipay_wap"), Some("web"));
        assert_eq!(cashier_payment_scene("wechat_jsapi"), Some("mini_program"));
        assert_eq!(cashier_payment_scene("balance"), None);
    }

    #[test]
    fn a_shared_cashier_token_scopes_idempotency_to_the_payer() {
        // Two people scanning the same QR with different WeChat accounts must
        // get distinct attempts; a replay by the same payer must stay idempotent.
        let first = cashier_payer_key("wechat_jsapi", Some("o-payer-1"), Some("10.0.0.1"));
        let second = cashier_payer_key("wechat_jsapi", Some("o-payer-2"), Some("10.0.0.1"));
        let repeated = cashier_payer_key("wechat_jsapi", Some("o-payer-1"), Some("10.0.0.1"));
        assert!(first.is_some());
        assert_ne!(first, second);
        assert_eq!(first, repeated);
        assert_ne!(
            cashier_payment_request_key("jti-1", "wechat_jsapi", first.as_deref()),
            cashier_payment_request_key("jti-1", "wechat_jsapi", second.as_deref())
        );
        // The payer key never exposes the raw openid.
        assert!(!first.as_deref().unwrap_or_default().contains("o-payer-1"));
    }

    #[test]
    fn wechat_h5_scopes_idempotency_by_client_ip_but_native_trades_do_not() {
        let h5_a = cashier_payer_key("wechat_h5", None, Some("10.0.0.1"));
        let h5_b = cashier_payer_key("wechat_h5", None, Some("10.0.0.2"));
        assert_ne!(h5_a, h5_b);
        // A native scan trade carries no payer identity: every scanner must
        // reach the same provider trade, otherwise each scan creates a new one.
        assert_eq!(
            cashier_payer_key("wechat_pay", None, Some("10.0.0.1")),
            None
        );
        assert_eq!(cashier_payer_key("alipay", None, Some("10.0.0.1")), None);
        assert_eq!(
            cashier_payment_request_key("jti-1", "wechat_pay", None),
            "cashier-jti-1-wechat_pay"
        );
    }

    #[test]
    fn openid_binding_message_is_token_scoped() {
        assert_eq!(
            cashier_openid_binding_message("jti-1", "o_payer"),
            "cashier-openid|jti-1|o_payer"
        );
        // A binding minted for another token must not collide.
        assert_ne!(
            cashier_openid_binding_message("jti-1", "o_payer"),
            cashier_openid_binding_message("jti-2", "o_payer")
        );
    }

    #[test]
    fn a_tampered_payload_cannot_select_a_tenant_key() {
        // Base64url of `{"tenantId":"100001"}` is decodable but carries no valid
        // signature, so verification must fail even though peeking succeeds.
        let tampered = "v1.eyJ0ZW5hbnRJZCI6IjEwMDAwMSJ9.not-a-signature";
        let secret = b"sdkwork-cashier-token-test-secret-0001";
        let key = derive_cashier_token_key_with_epoch(secret, "100001", 1).expect("key");
        assert!(sdkwork_utils_rust::verify_cashier_token(
            tampered,
            &key,
            0,
            sdkwork_utils_rust::CASHIER_TOKEN_AUDIENCE
        )
        .is_err());
    }
}
