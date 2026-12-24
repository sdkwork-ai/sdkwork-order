//! Backend API for dispatch operations: task oversight and manual
//! assignment, worker and credential review, dispatch policies, stage
//! templates, and earning holds/releases.

use std::sync::Arc;

use axum::extract::{Extension, Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use sdkwork_contract_service::CommerceServiceError;
use sdkwork_iam_context_service::IamAppContext;
use sdkwork_order_repository_sqlx::PostgresDispatchRepository;
use sdkwork_order_service::{DispatchPolicyUpsertCommand, DispatchStageTemplateCreateCommand};
use sdkwork_web_core::WebRequestContext;
use serde::Deserialize;
use sqlx::PgPool;

use crate::api_response::{
    map_service_error, parse_offset_list_params_validated, success_created_item, success_item,
    success_items,
};
use crate::backend_acl::require_backend_operator;

mod permissions {
    pub const TASKS_READ: &str = "commerce.dispatch.tasks.read";
    pub const TASKS_MANAGE: &str = "commerce.dispatch.tasks.manage";
    pub const TASKS_ASSIGN: &str = "commerce.dispatch.tasks.assign";
    pub const WORKERS_READ: &str = "commerce.dispatch.workers.read";
    pub const WORKERS_MANAGE: &str = "commerce.dispatch.workers.manage";
    pub const POLICIES_READ: &str = "commerce.dispatch.policies.read";
    pub const POLICIES_MANAGE: &str = "commerce.dispatch.policies.manage";
    pub const TEMPLATES_READ: &str = "commerce.dispatch.templates.read";
    pub const TEMPLATES_MANAGE: &str = "commerce.dispatch.templates.manage";
    pub const EARNINGS_READ: &str = "commerce.dispatch.earnings.read";
    pub const EARNINGS_MANAGE: &str = "commerce.dispatch.earnings.manage";
}

#[derive(Clone)]
struct BackendDispatchState {
    repository: Arc<PostgresDispatchRepository>,
}

#[derive(Debug, Deserialize)]
struct BackendDispatchTasksQuery {
    status: Option<String>,
    profile: Option<String>,
    service_type: Option<String>,
    order_id: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct BackendWorkersQuery {
    status: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct BackendPoliciesQuery {
    profile: Option<String>,
    service_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BackendTemplatesQuery {
    service_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BackendEarningsQuery {
    status: Option<String>,
    worker_id: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackendAssignBody {
    worker_user_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackendClaimHandoffBody {
    claim_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackendCancelBody {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackendRejectBody {
    #[serde(default)]
    reason: Option<String>,
}

/// Build the backend dispatch router.
pub fn backend_dispatch_router_with_postgres_pool(pool: PgPool) -> Router {
    let state = BackendDispatchState {
        repository: Arc::new(PostgresDispatchRepository::new(pool)),
    };
    Router::new()
        .route(
            "/backend/v3/api/orders/dispatch_tasks",
            get(list_dispatch_tasks_backend),
        )
        .route(
            "/backend/v3/api/orders/{orderId}/dispatch_tasks",
            post(create_dispatch_task_backend),
        )
        .route(
            "/backend/v3/api/orders/dispatch_claim_handoffs",
            post(create_claim_handoff),
        )
        .route(
            "/backend/v3/api/orders/dispatch_tasks/{taskId}",
            get(retrieve_dispatch_task_backend),
        )
        .route(
            "/backend/v3/api/orders/dispatch_tasks/{taskId}/assign",
            post(assign_dispatch_task),
        )
        .route(
            "/backend/v3/api/orders/dispatch_tasks/{taskId}/reassign",
            post(assign_dispatch_task),
        )
        .route(
            "/backend/v3/api/orders/dispatch_tasks/{taskId}/reopen",
            post(reopen_dispatch_task),
        )
        .route(
            "/backend/v3/api/orders/dispatch_tasks/{taskId}/cancel",
            post(cancel_dispatch_task_backend),
        )
        .route(
            "/backend/v3/api/orders/dispatch_workers",
            get(list_dispatch_workers_backend),
        )
        .route(
            "/backend/v3/api/orders/dispatch_workers/credentials",
            get(list_dispatch_credentials_review),
        )
        .route(
            "/backend/v3/api/orders/dispatch_workers/{workerId}/approve",
            post(approve_dispatch_worker),
        )
        .route(
            "/backend/v3/api/orders/dispatch_workers/{workerId}/suspend",
            post(suspend_dispatch_worker),
        )
        .route(
            "/backend/v3/api/orders/dispatch_workers/{workerId}/credentials/{credentialId}/verify",
            post(verify_dispatch_credential),
        )
        .route(
            "/backend/v3/api/orders/dispatch_workers/{workerId}/credentials/{credentialId}/reject",
            post(reject_dispatch_credential),
        )
        .route(
            "/backend/v3/api/orders/dispatch_policies",
            get(list_dispatch_policies).post(create_dispatch_policy),
        )
        .route(
            "/backend/v3/api/orders/dispatch_policies/{policyId}",
            put(update_dispatch_policy),
        )
        .route(
            "/backend/v3/api/orders/dispatch_stage_templates",
            get(list_dispatch_templates).post(create_dispatch_template),
        )
        .route(
            "/backend/v3/api/orders/dispatch_stage_templates/{templateId}",
            put(update_dispatch_template),
        )
        .route(
            "/backend/v3/api/orders/dispatch_stage_templates/{templateId}/activate",
            post(activate_dispatch_template),
        )
        .route(
            "/backend/v3/api/orders/dispatch_earnings",
            get(list_dispatch_earnings_backend),
        )
        .route(
            "/backend/v3/api/orders/dispatch_earnings/{earningId}/settle",
            post(settle_dispatch_earning),
        )
        .route(
            "/backend/v3/api/orders/dispatch_earnings/{earningId}/freeze",
            post(freeze_dispatch_earning),
        )
        .with_state(state)
}

async fn require_task_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    task_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .task_in_organization(tenant_id, organization_id, task_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("task not found"))
    }
}

async fn require_worker_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    worker_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .worker_in_organization(tenant_id, organization_id, worker_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("worker not found"))
    }
}

async fn require_credential_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    credential_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .credential_in_organization(tenant_id, organization_id, credential_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("credential not found"))
    }
}

async fn require_earning_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    earning_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .earning_in_organization(tenant_id, organization_id, earning_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("earning not found"))
    }
}

async fn require_policy_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    policy_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .policy_in_organization(tenant_id, organization_id, policy_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("policy not found"))
    }
}

async fn require_template_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    template_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .stage_template_in_organization(tenant_id, organization_id, template_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("template not found"))
    }
}

async fn require_order_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    order_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .order_in_organization(tenant_id, organization_id, order_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("order not found"))
    }
}

async fn require_claim_scope(
    state: &BackendDispatchState,
    tenant_id: &str,
    organization_id: Option<&str>,
    claim_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .demand_claim_in_organization(tenant_id, organization_id, claim_id)
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("claim not found"))
    }
}

async fn list_dispatch_tasks_backend(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<BackendDispatchTasksQuery>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let page_params = match parse_offset_list_params_validated(ctx, params.page, params.page_size) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    match state
        .repository
        .list_tasks_backend_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            params.status.as_deref(),
            params.profile.as_deref(),
            params.service_type.as_deref(),
            params.order_id.as_deref(),
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((items, total)) => success_items(ctx, items, total, page_params),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn retrieve_dispatch_task_backend(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(task_id): Path<String>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    match state
        .repository
        .find_task_any_scoped(&subject.tenant_id, subject.organization_id.as_deref(), &task_id)
        .await
    {
        Ok(Some(task)) => success_item(ctx, task),
        Ok(None) => map_service_error(
            ctx,
            CommerceServiceError::not_found("dispatch task not found"),
        ),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_dispatch_task_backend(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(order_id): Path<String>,
    _body: Option<Json<serde_json::Value>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_order_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &order_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .create_task_for_order_backend(&subject.tenant_id, &order_id)
        .await
    {
        Ok(task) => success_created_item(ctx, task),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_claim_handoff(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Json(body): Json<BackendClaimHandoffBody>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_claim_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &body.claim_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .create_order_from_awarded_claim(
            &subject.tenant_id,
            &body.claim_id,
            &format!("claim-handoff:{}", body.claim_id),
        )
        .await
    {
        Ok(handoff) => success_created_item(ctx, handoff),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn assign_dispatch_task(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(task_id): Path<String>,
    Json(body): Json<BackendAssignBody>,
) -> Response {
    let ctx = Some(&request_context.0);
    let operator_id = runtime_context.user_id.clone();
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_ASSIGN) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_task_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &task_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .worker_user_in_organization(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &body.worker_user_id,
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return map_service_error(ctx, CommerceServiceError::not_found("worker not found"))
        }
        Err(error) => return map_service_error(ctx, error),
    }
    match state
        .repository
        .assign_task(
            &subject.tenant_id,
            &task_id,
            &body.worker_user_id,
            &operator_id,
        )
        .await
    {
        Ok(task) => success_item(ctx, task),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn reopen_dispatch_task(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(task_id): Path<String>,
    _body: Option<Json<serde_json::Value>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let operator_id = runtime_context.user_id.clone();
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_task_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &task_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .reopen_task(&subject.tenant_id, &task_id, &operator_id)
        .await
    {
        Ok(task) => success_item(ctx, task),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn cancel_dispatch_task_backend(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(task_id): Path<String>,
    body: Option<Json<BackendCancelBody>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let operator_id = runtime_context.user_id.clone();
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TASKS_MANAGE) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let reason = body.and_then(|Json(value)| value.reason);
    if let Err(error) = require_task_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &task_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .cancel_task_as_operator(
            &subject.tenant_id,
            &task_id,
            &operator_id,
            reason.as_deref(),
        )
        .await
    {
        Ok(task) => success_item(ctx, task),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_dispatch_workers_backend(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<BackendWorkersQuery>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::WORKERS_READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let page_params = match parse_offset_list_params_validated(ctx, params.page, params.page_size) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    match state
        .repository
        .list_workers_backend_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            params.status.as_deref(),
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((items, total)) => success_items(ctx, items, total, page_params),
        Err(error) => map_service_error(ctx, error),
    }
}

macro_rules! worker_review {
    ($name:ident, $approve:expr) => {
        async fn $name(
            State(state): State<BackendDispatchState>,
            Extension(runtime_context): Extension<IamAppContext>,
            request_context: Extension<WebRequestContext>,
            Path(worker_id): Path<String>,
            _body: Option<Json<serde_json::Value>>,
        ) -> Response {
            let ctx = Some(&request_context.0);
            let subject =
                match require_backend_operator(ctx, runtime_context, permissions::WORKERS_MANAGE) {
                    Ok(subject) => subject,
                    Err(response) => return *response,
                };
            if let Err(error) = require_worker_scope(
                &state,
                &subject.tenant_id,
                subject.organization_id.as_deref(),
                &worker_id,
            )
            .await
            {
                return map_service_error(ctx, error);
            }
            match state
                .repository
                .review_worker(&subject.tenant_id, &worker_id, $approve)
                .await
            {
                Ok(Some(worker)) => success_item(ctx, worker),
                Ok(None) => {
                    map_service_error(ctx, CommerceServiceError::not_found("worker not found"))
                }
                Err(error) => map_service_error(ctx, error),
            }
        }
    };
}

worker_review!(approve_dispatch_worker, true);
worker_review!(suspend_dispatch_worker, false);

async fn list_dispatch_credentials_review(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<BackendWorkersQuery>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::WORKERS_READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let page_params = match parse_offset_list_params_validated(ctx, params.page, params.page_size) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    match state
        .repository
        .list_credentials_review_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((items, total)) => success_items(ctx, items, total, page_params),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn verify_dispatch_credential(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path((_worker_id, credential_id)): Path<(String, String)>,
    _body: Option<Json<serde_json::Value>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let operator_id = runtime_context.user_id.clone();
    let subject = match require_backend_operator(ctx, runtime_context, permissions::WORKERS_MANAGE)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_credential_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &credential_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .review_credential(&subject.tenant_id, &credential_id, true, &operator_id, None)
        .await
    {
        Ok(credential) => success_item(ctx, credential),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn reject_dispatch_credential(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path((_worker_id, credential_id)): Path<(String, String)>,
    body: Option<Json<BackendRejectBody>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let operator_id = runtime_context.user_id.clone();
    let subject = match require_backend_operator(ctx, runtime_context, permissions::WORKERS_MANAGE)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let reason = body.and_then(|Json(value)| value.reason);
    if let Err(error) = require_credential_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &credential_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .review_credential(
            &subject.tenant_id,
            &credential_id,
            false,
            &operator_id,
            reason.as_deref(),
        )
        .await
    {
        Ok(credential) => success_item(ctx, credential),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_dispatch_policies(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<BackendPoliciesQuery>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::POLICIES_READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    match state
        .repository
        .list_policies_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            params.profile.as_deref(),
            params.service_type.as_deref(),
        )
        .await
    {
        Ok(policies) => {
            let total = policies.len() as i64;
            success_items(
                ctx,
                policies,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(200)),
            )
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_dispatch_policy(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Json(mut command): Json<DispatchPolicyUpsertCommand>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::POLICIES_MANAGE)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    command.organization_id = Some(
        subject
            .organization_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("0")
            .to_owned(),
    );
    match state
        .repository
        .upsert_policy(&subject.tenant_id, &command)
        .await
    {
        Ok(policy) => success_created_item(ctx, policy),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn update_dispatch_policy(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(policy_id): Path<String>,
    Json(mut command): Json<DispatchPolicyUpsertCommand>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::POLICIES_MANAGE)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_policy_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &policy_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    let existing = match state
        .repository
        .find_policy_by_id(&subject.tenant_id, &policy_id)
        .await
    {
        Ok(Some(policy)) => policy,
        Ok(None) => {
            return map_service_error(
                ctx,
                CommerceServiceError::not_found("dispatch policy not found"),
            )
        }
        Err(error) => return map_service_error(ctx, error),
    };
    // Scope (organization / service type / profile) is immutable on update.
    if command.service_type.trim() != existing.service_type
        || command.profile.trim() != existing.profile
    {
        return map_service_error(
            ctx,
            CommerceServiceError::validation(
                "policy scope (serviceType/profile) cannot change on update",
            ),
        );
    }
    command.organization_id = Some(existing.organization_id.clone());
    match state
        .repository
        .upsert_policy(&subject.tenant_id, &command)
        .await
    {
        Ok(policy) => success_item(ctx, policy),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_dispatch_templates(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<BackendTemplatesQuery>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::TEMPLATES_READ)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    match state
        .repository
        .list_stage_templates_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            params.service_type.as_deref(),
        )
        .await
    {
        Ok(templates) => {
            let total = templates.len() as i64;
            success_items(
                ctx,
                templates,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(200)),
            )
        }
        Err(error) => map_service_error(ctx, error),
    }
}

async fn create_dispatch_template(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Json(command): Json<DispatchStageTemplateCreateCommand>,
) -> Response {
    let ctx = Some(&request_context.0);
    let operator_id = runtime_context.user_id.clone();
    let subject =
        match require_backend_operator(ctx, runtime_context, permissions::TEMPLATES_MANAGE) {
            Ok(subject) => subject,
            Err(response) => return *response,
        };
    match state
        .repository
        .create_stage_template(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &operator_id,
            &command,
        )
        .await
    {
        Ok(template) => success_created_item(ctx, template),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn update_dispatch_template(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(template_id): Path<String>,
    Json(command): Json<DispatchStageTemplateCreateCommand>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject =
        match require_backend_operator(ctx, runtime_context, permissions::TEMPLATES_MANAGE) {
            Ok(subject) => subject,
            Err(response) => return *response,
        };
    if let Err(error) = require_template_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &template_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .update_stage_template(&subject.tenant_id, &template_id, &command)
        .await
    {
        Ok(template) => success_item(ctx, template),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn activate_dispatch_template(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(template_id): Path<String>,
    _body: Option<Json<serde_json::Value>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject =
        match require_backend_operator(ctx, runtime_context, permissions::TEMPLATES_MANAGE) {
            Ok(subject) => subject,
            Err(response) => return *response,
        };
    if let Err(error) = require_template_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &template_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .activate_stage_template(&subject.tenant_id, &template_id)
        .await
    {
        Ok(template) => success_item(ctx, template),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn list_dispatch_earnings_backend(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Query(params): Query<BackendEarningsQuery>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::EARNINGS_READ) {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    let page_params = match parse_offset_list_params_validated(ctx, params.page, params.page_size) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    match state
        .repository
        .list_earnings_backend_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            params.status.as_deref(),
            params.worker_id.as_deref(),
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((items, total)) => success_items(ctx, items, total, page_params),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn settle_dispatch_earning(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(earning_id): Path<String>,
    _body: Option<Json<serde_json::Value>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::EARNINGS_MANAGE)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_earning_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &earning_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .release_earning_for_settlement(&subject.tenant_id, &earning_id)
        .await
    {
        Ok(earning) => success_item(ctx, earning),
        Err(error) => map_service_error(ctx, error),
    }
}

async fn freeze_dispatch_earning(
    State(state): State<BackendDispatchState>,
    Extension(runtime_context): Extension<IamAppContext>,
    request_context: Extension<WebRequestContext>,
    Path(earning_id): Path<String>,
    _body: Option<Json<serde_json::Value>>,
) -> Response {
    let ctx = Some(&request_context.0);
    let subject = match require_backend_operator(ctx, runtime_context, permissions::EARNINGS_MANAGE)
    {
        Ok(subject) => subject,
        Err(response) => return *response,
    };
    if let Err(error) = require_earning_scope(
        &state,
        &subject.tenant_id,
        subject.organization_id.as_deref(),
        &earning_id,
    )
    .await
    {
        return map_service_error(ctx, error);
    }
    match state
        .repository
        .freeze_earning(&subject.tenant_id, &earning_id)
        .await
    {
        Ok(earning) => success_item(ctx, earning),
        Err(error) => map_service_error(ctx, error),
    }
}
