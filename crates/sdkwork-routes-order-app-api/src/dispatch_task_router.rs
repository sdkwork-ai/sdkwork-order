//! App API for the dual-track dispatch lifecycle (instant local tasks and
//! enterprise professional services).
//!
//! Thin HTTP layer over [`PostgresDispatchRepository`]: authenticated
//! subject resolution, request validation, role checks, and the standard
//! v3 response envelope. Arbitration, state machines and projections live
//! in the repository and `sdkwork_order_service::domain::dispatch`.

use std::sync::Arc;

use axum::extract::{Extension, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use sdkwork_contract_service::CommerceServiceError;
use sdkwork_iam_context_service::IamAppContext;
use sdkwork_order_repository_sqlx::PostgresDispatchRepository;
use sdkwork_order_service::{
    DispatchCredentialCreateCommand, DispatchMaterialReviewCommand, DispatchMaterialSubmitCommand,
    DispatchStageRejectCommand, DispatchStageSubmitCommand, DispatchTaskActionCommand,
    DispatchViewerRole, DispatchWorkerApplyCommand, DispatchWorkerLocationCommand,
    DispatchWorkerUpdateCommand,
};
use sdkwork_web_core::WebRequestContext;
use serde::Deserialize;
use sqlx::PgPool;

use crate::api_response::{
    map_service_error, parse_offset_list_params_validated, success_created_item, success_item,
    success_items,
};
use crate::subject::{app_runtime_subject_from_contexts, AppRuntimeSubject};

#[derive(Clone)]
struct DispatchState {
    repository: Arc<PostgresDispatchRepository>,
}

#[derive(Debug, Deserialize)]
struct DispatchTasksQuery {
    status: Option<String>,
    status_group: Option<String>,
    profile: Option<String>,
    service_type: Option<String>,
    order_id: Option<String>,
    role: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct DispatchHallQuery {
    service_type: Option<String>,
    profile: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
    page: Option<i64>,
    page_size: Option<i64>,
}

/// Build the dispatch app router.
pub fn app_dispatch_task_router_with_postgres_pool(pool: PgPool) -> Router {
    let state = DispatchState {
        repository: Arc::new(PostgresDispatchRepository::new(pool)),
    };
    Router::new()
        .route(
            "/app/v3/api/orders/dispatch_tasks",
            get(list_dispatch_tasks),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/statistics",
            get(dispatch_task_statistics),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}",
            get(retrieve_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/events",
            get(list_dispatch_events),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/grab",
            post(grab_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/accept",
            post(accept_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/decline",
            post(decline_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/arrive",
            post(arrive_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/start",
            post(start_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/deliver",
            post(deliver_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/complete",
            post(complete_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/rework",
            post(rework_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/release",
            post(release_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/cancel",
            post(cancel_dispatch_task),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/stages",
            get(list_dispatch_stages),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/stages/{stageId}/submit",
            post(submit_dispatch_stage),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/stages/{stageId}/confirm",
            post(confirm_dispatch_stage),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/stages/{stageId}/reject",
            post(reject_dispatch_stage),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/materials",
            get(list_dispatch_materials),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/materials/{materialId}/submit",
            post(submit_dispatch_material),
        )
        .route(
            "/app/v3/api/orders/dispatch_tasks/{taskId}/materials/{materialId}/review",
            post(review_dispatch_material),
        )
        .route("/app/v3/api/orders/dispatch_hall", get(list_dispatch_hall))
        .route(
            "/app/v3/api/orders/dispatch_hall/statistics",
            get(dispatch_hall_statistics),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me/apply",
            post(apply_dispatch_worker),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me",
            get(retrieve_my_worker).put(update_my_worker),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me/online",
            post(online_dispatch_worker),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me/offline",
            post(offline_dispatch_worker),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me/location",
            put(update_dispatch_location),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me/credentials",
            get(list_my_credentials).post(create_my_credential),
        )
        .route(
            "/app/v3/api/orders/dispatch_earnings",
            get(list_my_earnings),
        )
        .route(
            "/app/v3/api/orders/dispatch_workers/me/offers",
            get(list_my_offers),
        )
        .route(
            "/app/v3/api/orders/dispatch_earnings/summary",
            get(dispatch_earning_summary),
        )
        .with_state(state)
}

fn subject_from(
    iam: Option<&Extension<IamAppContext>>,
    context: Option<&WebRequestContext>,
) -> Result<AppRuntimeSubject, CommerceServiceError> {
    app_runtime_subject_from_contexts(iam.cloned(), context)
        .map_err(CommerceServiceError::unauthorized)
}

fn resolved_request_no(context: Option<&WebRequestContext>, headers: &HeaderMap) -> String {
    if let Some(value) = context.map(WebRequestContext::resolved_trace_id) {
        if !value.trim().is_empty() {
            return value;
        }
    }
    headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| sdkwork_utils_rust::uuid())
}

fn status_filter_from(
    status: Option<&str>,
    status_group: Option<&str>,
) -> Result<Option<String>, CommerceServiceError> {
    let group = status_group
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(group) = group {
        let statuses: &[&str] = match group {
            "offering" => &["pending", "offering", "reassigning"],
            "in_progress" => &["assigned", "arrived", "in_service"],
            "awaiting_acceptance" => &["delivered"],
            "completed" => &["completed", "settled"],
            "closed" => &["cancelled", "expired"],
            other => {
                return Err(CommerceServiceError::validation(format!(
                    "unknown dispatch status group: {other}"
                )))
            }
        };
        return Ok(Some(statuses.join(",")));
    }
    Ok(status
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned))
}

async fn require_task_scope(
    state: &DispatchState,
    subject: &AppRuntimeSubject,
    task_id: &str,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .task_in_organization(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            task_id,
        )
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found("dispatch task not found"))
    }
}

async fn require_worker_scope(
    state: &DispatchState,
    subject: &AppRuntimeSubject,
) -> Result<(), CommerceServiceError> {
    if state
        .repository
        .worker_user_in_organization(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
        )
        .await?
    {
        Ok(())
    } else {
        Err(CommerceServiceError::not_found(
            "worker registration not found",
        ))
    }
}

async fn list_dispatch_tasks(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Query(params): Query<DispatchTasksQuery>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let page_params =
        match parse_offset_list_params_validated(request_context, params.page, params.page_size) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    let role = match DispatchViewerRole::parse(params.role.as_deref()) {
        Ok(value) => value,
        Err(error) => return map_service_error(request_context, error),
    };
    if role == DispatchViewerRole::Operator {
        return map_service_error(
            request_context,
            CommerceServiceError::unauthorized(
                "operator task scope is not available on the app API",
            ),
        );
    }
    let status_filter =
        match status_filter_from(params.status.as_deref(), params.status_group.as_deref()) {
            Ok(value) => value,
            Err(error) => return map_service_error(request_context, error),
        };
    match state
        .repository
        .list_tasks_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
            role,
            status_filter.as_deref(),
            params.profile.as_deref(),
            params.service_type.as_deref(),
            params.order_id.as_deref(),
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((items, total)) => success_items(request_context, items, total, page_params),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn dispatch_task_statistics(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Query(params): Query<DispatchTasksQuery>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let role = match DispatchViewerRole::parse(params.role.as_deref()) {
        Ok(value) => value,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .task_statistics_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
            role,
        )
        .await
    {
        Ok(stats) => success_item(request_context, stats),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn retrieve_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .find_task_for_viewer_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &task_id,
            &subject.user_id,
        )
        .await
    {
        Ok(Some(task)) => success_item(request_context, task),
        Ok(None) => map_service_error(
            request_context,
            CommerceServiceError::not_found("dispatch task not found"),
        ),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_dispatch_events(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .find_task_for_viewer_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &task_id,
            &subject.user_id,
        )
        .await
    {
        Ok(Some(_)) => {}
        Ok(None) => {
            return map_service_error(
                request_context,
                CommerceServiceError::not_found("dispatch task not found"),
            )
        }
        Err(error) => return map_service_error(request_context, error),
    }
    match state
        .repository
        .list_events_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &task_id,
            200,
        )
        .await
    {
        Ok(events) => {
            let total = events.len() as i64;
            success_items(
                request_context,
                events,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(200)),
            )
        }
        Err(error) => map_service_error(request_context, error),
    }
}

type ActionBody = Option<Json<DispatchTaskActionCommand>>;

fn action_command(body: ActionBody) -> DispatchTaskActionCommand {
    body.map(|Json(command)| command).unwrap_or_default()
}

async fn grab_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    _body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let request_no = resolved_request_no(request_context, &headers);
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .grab_task(&subject.tenant_id, &task_id, &subject.user_id, &request_no)
        .await
    {
        Ok(task) => success_item(request_context, task),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn accept_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    _body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let request_no = resolved_request_no(request_context, &headers);
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .accept_offer(&subject.tenant_id, &task_id, &subject.user_id, &request_no)
        .await
    {
        Ok(task) => success_item(request_context, task),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn decline_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
    body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let command = action_command(body);
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .decline_offer(
            &subject.tenant_id,
            &task_id,
            &subject.user_id,
            command.reason.as_deref().or(command.note.as_deref()),
        )
        .await
    {
        Ok(task) => success_item(request_context, task),
        Err(error) => map_service_error(request_context, error),
    }
}

macro_rules! worker_action {
    ($name:ident, $method:ident) => {
        async fn $name(
            State(state): State<DispatchState>,
            context: Option<Extension<WebRequestContext>>,
            iam: Option<Extension<IamAppContext>>,
            Path(task_id): Path<String>,
            body: ActionBody,
        ) -> Response {
            let request_context = context.as_ref().map(|Extension(value)| value);
            let subject = match subject_from(iam.as_ref(), request_context) {
                Ok(subject) => subject,
                Err(error) => return map_service_error(request_context, error),
            };
            let command = action_command(body);
            if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
                return map_service_error(request_context, error);
            }
            match state
                .repository
                .$method(&subject.tenant_id, &task_id, &subject.user_id, &command)
                .await
            {
                Ok(task) => success_item(request_context, task),
                Err(error) => map_service_error(request_context, error),
            }
        }
    };
}

worker_action!(arrive_dispatch_task, arrive_task);
worker_action!(start_dispatch_task, start_task);
worker_action!(deliver_dispatch_task, deliver_task);
worker_action!(release_dispatch_task, release_task);

async fn complete_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
    body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let command = action_command(body);
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .complete_task(&subject.tenant_id, &task_id, &subject.user_id, &command)
        .await
    {
        Ok(task) => success_item(request_context, task),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn rework_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
    body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let command = action_command(body);
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .rework_task(&subject.tenant_id, &task_id, &subject.user_id, &command)
        .await
    {
        Ok(task) => success_item(request_context, task),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn cancel_dispatch_task(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
    body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let command = action_command(body);
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .cancel_task(&subject.tenant_id, &task_id, &subject.user_id, &command)
        .await
    {
        Ok(task) => success_item(request_context, task),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_dispatch_stages(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .list_stages_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &task_id,
            &subject.user_id,
        )
        .await
    {
        Ok(stages) => {
            let total = stages.len() as i64;
            success_items(
                request_context,
                stages,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(200)),
            )
        }
        Err(error) => map_service_error(request_context, error),
    }
}

async fn submit_dispatch_stage(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path((task_id, stage_id)): Path<(String, String)>,
    Json(command): Json<DispatchStageSubmitCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .submit_stage(
            &subject.tenant_id,
            &task_id,
            &stage_id,
            &subject.user_id,
            &command,
        )
        .await
    {
        Ok(stages) => success_item(request_context, stages),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn confirm_dispatch_stage(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path((task_id, stage_id)): Path<(String, String)>,
    _body: ActionBody,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .confirm_stage(&subject.tenant_id, &task_id, &stage_id, &subject.user_id)
        .await
    {
        Ok(stages) => success_item(request_context, stages),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn reject_dispatch_stage(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path((task_id, stage_id)): Path<(String, String)>,
    Json(command): Json<DispatchStageRejectCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .reject_stage(
            &subject.tenant_id,
            &task_id,
            &stage_id,
            &subject.user_id,
            &command,
        )
        .await
    {
        Ok(stages) => success_item(request_context, stages),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_dispatch_materials(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path(task_id): Path<String>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .list_materials_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &task_id,
            &subject.user_id,
        )
        .await
    {
        Ok(materials) => {
            let total = materials.len() as i64;
            success_items(
                request_context,
                materials,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(200)),
            )
        }
        Err(error) => map_service_error(request_context, error),
    }
}

async fn submit_dispatch_material(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path((task_id, material_id)): Path<(String, String)>,
    Json(command): Json<DispatchMaterialSubmitCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .submit_material(
            &subject.tenant_id,
            &task_id,
            &material_id,
            &subject.user_id,
            &command.attachment_urls,
        )
        .await
    {
        Ok(materials) => success_item(request_context, materials),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn review_dispatch_material(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Path((task_id, material_id)): Path<(String, String)>,
    Json(command): Json<DispatchMaterialReviewCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_task_scope(&state, &subject, &task_id).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .review_material(
            &subject.tenant_id,
            &task_id,
            &material_id,
            &subject.user_id,
            &command,
        )
        .await
    {
        Ok(materials) => success_item(request_context, materials),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_dispatch_hall(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Query(params): Query<DispatchHallQuery>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let (Some(lat), Some(lng)) = (params.lat, params.lng) {
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lng) {
            return map_service_error(
                request_context,
                CommerceServiceError::validation("coordinates out of range"),
            );
        }
    }
    let page_params =
        match parse_offset_list_params_validated(request_context, params.page, params.page_size) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    match state
        .repository
        .list_hall_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
            params.service_type.as_deref(),
            params.profile.as_deref(),
            params.lat,
            params.lng,
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((items, total)) => success_items(request_context, items, total, page_params),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn dispatch_hall_statistics(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .hall_statistics_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
        )
        .await
    {
        Ok(stats) => success_item(request_context, stats),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn apply_dispatch_worker(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Json(command): Json<DispatchWorkerApplyCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .apply_worker(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
            &command,
        )
        .await
    {
        Ok(worker) => success_item(request_context, worker),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn retrieve_my_worker(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .find_worker_view_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
        )
        .await
    {
        Ok(Some(worker)) => success_item(request_context, worker),
        Ok(None) => map_service_error(
            request_context,
            CommerceServiceError::not_found("worker registration not found"),
        ),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn update_my_worker(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Json(command): Json<DispatchWorkerUpdateCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_worker_scope(&state, &subject).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .update_worker_me(&subject.tenant_id, &subject.user_id, &command)
        .await
    {
        Ok(worker) => success_item(request_context, worker),
        Err(error) => map_service_error(request_context, error),
    }
}

macro_rules! worker_online_action {
    ($name:ident, $online:expr) => {
        async fn $name(
            State(state): State<DispatchState>,
            context: Option<Extension<WebRequestContext>>,
            iam: Option<Extension<IamAppContext>>,
            _body: ActionBody,
        ) -> Response {
            let request_context = context.as_ref().map(|Extension(value)| value);
            let subject = match subject_from(iam.as_ref(), request_context) {
                Ok(subject) => subject,
                Err(error) => return map_service_error(request_context, error),
            };
            if let Err(error) = require_worker_scope(&state, &subject).await {
                return map_service_error(request_context, error);
            }
            match state
                .repository
                .set_worker_online(&subject.tenant_id, &subject.user_id, $online)
                .await
            {
                Ok(worker) => success_item(request_context, worker),
                Err(error) => map_service_error(request_context, error),
            }
        }
    };
}

worker_online_action!(online_dispatch_worker, true);
worker_online_action!(offline_dispatch_worker, false);

async fn update_dispatch_location(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Json(command): Json<DispatchWorkerLocationCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_worker_scope(&state, &subject).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .update_worker_location(&subject.tenant_id, &subject.user_id, &command)
        .await
    {
        Ok(worker) => success_item(request_context, worker),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_my_credentials(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .list_my_credentials_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
        )
        .await
    {
        Ok(credentials) => {
            let total = credentials.len() as i64;
            success_items(
                request_context,
                credentials,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(200)),
            )
        }
        Err(error) => map_service_error(request_context, error),
    }
}

async fn create_my_credential(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Json(command): Json<DispatchCredentialCreateCommand>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    if let Err(error) = require_worker_scope(&state, &subject).await {
        return map_service_error(request_context, error);
    }
    match state
        .repository
        .create_credential(&subject.tenant_id, &subject.user_id, &command)
        .await
    {
        Ok(credential) => success_created_item(request_context, credential),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_my_earnings(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
    Query(params): Query<DispatchTasksQuery>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    let page_params =
        match parse_offset_list_params_validated(request_context, params.page, params.page_size) {
            Ok(value) => value,
            Err(response) => return *response,
        };
    match state
        .repository
        .list_my_earnings_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
            page_params.page,
            page_params.page_size,
        )
        .await
    {
        Ok((earnings, total)) => success_items(request_context, earnings, total, page_params),
        Err(error) => map_service_error(request_context, error),
    }
}

async fn list_my_offers(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .list_my_offers_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
        )
        .await
    {
        Ok(offers) => {
            let total = offers.len() as i64;
            success_items(
                request_context,
                offers,
                total,
                crate::api_response::parse_offset_list_params(Some(1), Some(50)),
            )
        }
        Err(error) => map_service_error(request_context, error),
    }
}

async fn dispatch_earning_summary(
    State(state): State<DispatchState>,
    context: Option<Extension<WebRequestContext>>,
    iam: Option<Extension<IamAppContext>>,
) -> Response {
    let request_context = context.as_ref().map(|Extension(value)| value);
    let subject = match subject_from(iam.as_ref(), request_context) {
        Ok(subject) => subject,
        Err(error) => return map_service_error(request_context, error),
    };
    match state
        .repository
        .earning_summary_scoped(
            &subject.tenant_id,
            subject.organization_id.as_deref(),
            &subject.user_id,
        )
        .await
    {
        Ok(summary) => success_item(request_context, summary),
        Err(error) => map_service_error(request_context, error),
    }
}
