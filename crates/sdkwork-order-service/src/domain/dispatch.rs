//! Dual-track dispatch domain: assignment of a paid order to a service
//! provider, shared by the instant local track (errand / delivery / home
//! service: location, grab, arrival, delivery) and the enterprise
//! professional track (legal, company registration, trademark, patent,
//! software copyright, algorithm filing, address service: credential
//! matching, material flow, staged delivery, deadlines).
//!
//! The task aggregate, the single-winner arbitration and the earning ledger
//! are shared; the fulfillment sub-models differ (instant milestones vs
//! stage instances + materials). `specs/DISPATCH_SPEC.md` is the product
//! contract. Repository SQL lives in
//! `sdkwork_order_repository_sqlx::postgres_dispatch`.

use sdkwork_contract_service::CommerceServiceError;

use crate::domain::demand_claim::{quote_major_to_minor, quote_minor_to_major};
use crate::validation::require_non_empty;

pub const DISPATCH_TASK_STATUS_PENDING: &str = "pending";
pub const DISPATCH_TASK_STATUS_OFFERING: &str = "offering";
pub const DISPATCH_TASK_STATUS_ASSIGNED: &str = "assigned";
pub const DISPATCH_TASK_STATUS_ARRIVED: &str = "arrived";
pub const DISPATCH_TASK_STATUS_IN_SERVICE: &str = "in_service";
pub const DISPATCH_TASK_STATUS_DELIVERED: &str = "delivered";
pub const DISPATCH_TASK_STATUS_COMPLETED: &str = "completed";
pub const DISPATCH_TASK_STATUS_SETTLED: &str = "settled";
pub const DISPATCH_TASK_STATUS_REASSIGNING: &str = "reassigning";
pub const DISPATCH_TASK_STATUS_CANCELLED: &str = "cancelled";
pub const DISPATCH_TASK_STATUS_EXPIRED: &str = "expired";

/// Fulfillment-track discriminator written on every task at creation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchProfile {
    Instant,
    Professional,
}

impl DispatchProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instant => "instant",
            Self::Professional => "professional",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "instant" => Some(Self::Instant),
            "professional" => Some(Self::Professional),
            _ => None,
        }
    }
}

/// Order subjects that create dispatch tasks.
pub const DISPATCH_SUBJECT_LOCAL_SERVICE: &str = "local_service";
pub const DISPATCH_SUBJECT_PROFESSIONAL_SERVICE: &str = "professional_service";
/// Demand-claim handoff subject reserved by DEMAND_CLAIM_SPEC §9 (Q13).
pub const DISPATCH_SUBJECT_DEMAND_CLAIM: &str = "demand_claim";

/// Task lifecycle states. Both tracks share the machine; the professional
/// track uses the `assigned -> in_service -> delivered` subset (no arrived).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchTaskStatus {
    Pending,
    Offering,
    Assigned,
    Arrived,
    InService,
    Delivered,
    Completed,
    Settled,
    Reassigning,
    Cancelled,
    Expired,
}

impl DispatchTaskStatus {
    pub const ALL: [Self; 11] = [
        Self::Pending,
        Self::Offering,
        Self::Assigned,
        Self::Arrived,
        Self::InService,
        Self::Delivered,
        Self::Completed,
        Self::Settled,
        Self::Reassigning,
        Self::Cancelled,
        Self::Expired,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => DISPATCH_TASK_STATUS_PENDING,
            Self::Offering => DISPATCH_TASK_STATUS_OFFERING,
            Self::Assigned => DISPATCH_TASK_STATUS_ASSIGNED,
            Self::Arrived => DISPATCH_TASK_STATUS_ARRIVED,
            Self::InService => DISPATCH_TASK_STATUS_IN_SERVICE,
            Self::Delivered => DISPATCH_TASK_STATUS_DELIVERED,
            Self::Completed => DISPATCH_TASK_STATUS_COMPLETED,
            Self::Settled => DISPATCH_TASK_STATUS_SETTLED,
            Self::Reassigning => DISPATCH_TASK_STATUS_REASSIGNING,
            Self::Cancelled => DISPATCH_TASK_STATUS_CANCELLED,
            Self::Expired => DISPATCH_TASK_STATUS_EXPIRED,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|status| status.as_str() == value.trim())
            .copied()
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Settled | Self::Cancelled)
    }

    /// Statuses in which the assigned worker is actively engaged.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Assigned | Self::Arrived | Self::InService)
    }
}

/// One task-level action and the states it may start from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchTaskAction {
    Grab,
    Accept,
    Decline,
    Arrive,
    Start,
    Deliver,
    Complete,
    Rework,
    Release,
    Cancel,
}

impl DispatchTaskAction {
    pub fn from_statuses(self) -> &'static [DispatchTaskStatus] {
        use DispatchTaskStatus::*;
        match self {
            Self::Grab | Self::Accept | Self::Decline => &[Offering],
            Self::Arrive => &[Assigned],
            Self::Start => &[Assigned, Arrived],
            Self::Deliver => &[InService],
            Self::Complete => &[Delivered],
            Self::Rework => &[Delivered],
            Self::Release => &[Assigned, Arrived],
            Self::Cancel => &[Pending, Offering],
        }
    }

    pub fn to_status(self) -> DispatchTaskStatus {
        use DispatchTaskStatus::*;
        match self {
            Self::Grab | Self::Accept => Assigned,
            Self::Decline => Offering,
            Self::Arrive => Arrived,
            Self::Start => InService,
            Self::Deliver => Delivered,
            Self::Complete => Completed,
            Self::Rework => InService,
            Self::Release => Reassigning,
            Self::Cancel => Cancelled,
        }
    }

    pub fn validate(
        self,
        current: DispatchTaskStatus,
    ) -> Result<DispatchTaskStatus, CommerceServiceError> {
        if self.from_statuses().contains(&current) {
            Ok(self.to_status())
        } else {
            Err(CommerceServiceError::invalid_state(format!(
                "dispatch action {self:?} is not allowed from status {}",
                current.as_str()
            )))
        }
    }
}

/// Who acts on a task. Actor types mirror the demand-claim vocabulary plus
/// the requester role of the dispatch buyer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchActorType {
    Requester,
    Worker,
    Operator,
    System,
}

impl DispatchActorType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requester => "requester",
            Self::Worker => "worker",
            Self::Operator => "operator",
            Self::System => "system",
        }
    }
}

/// Which side of a task list query is scoped to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchViewerRole {
    Requester,
    Worker,
    Operator,
}

impl DispatchViewerRole {
    pub fn parse(value: Option<&str>) -> Result<Self, CommerceServiceError> {
        match value.map(str::trim).filter(|item| !item.is_empty()) {
            None | Some("requester") => Ok(Self::Requester),
            Some("worker") => Ok(Self::Worker),
            Some("operator") => Ok(Self::Operator),
            Some(other) => Err(CommerceServiceError::validation(format!(
                "unknown dispatch role: {other}"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requester => "requester",
            Self::Worker => "worker",
            Self::Operator => "operator",
        }
    }
}

/// Offer lifecycle states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchOfferStatus {
    Offered,
    Accepted,
    Declined,
    Expired,
    Revoked,
}

impl DispatchOfferStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offered => "offered",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
        }
    }
}

/// Professional-track stage instance states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchStageStatus {
    Pending,
    Active,
    Blocked,
    Submitted,
    Confirmed,
    Skipped,
}

impl DispatchStageStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Blocked => "blocked",
            Self::Submitted => "submitted",
            Self::Confirmed => "confirmed",
            Self::Skipped => "skipped",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Confirmed | Self::Skipped)
    }
}

/// Material flow states (task-scoped checklist items).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchMaterialStatus {
    Pending,
    Submitted,
    Accepted,
    Rejected,
    Waived,
}

impl DispatchMaterialStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Submitted => "submitted",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Waived => "waived",
        }
    }

    pub fn is_satisfied(self) -> bool {
        matches!(self, Self::Accepted | Self::Waived)
    }
}

/// Body of a task action; the same shape is used by every transition so the
/// router keeps one extractor.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchTaskActionCommand {
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub delivery_note: Option<String>,
    #[serde(default)]
    pub attachment_urls: Vec<String>,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lng: Option<f64>,
    #[serde(default)]
    pub rating: Option<i32>,
}

/// Full task projection returned to participants. Money crosses the wire as
/// major-unit decimal strings (minor units stay in the database).
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchTaskView {
    pub id: String,
    pub dispatch_no: String,
    pub order_id: String,
    pub order_no: Option<String>,
    pub source: String,
    pub profile: String,
    pub service_type: String,
    pub mode: String,
    pub status: String,
    pub priority: i32,
    pub requester_user_id: String,
    pub requester_org_id: Option<String>,
    pub claim_id: Option<String>,
    pub service_region_code: Option<String>,
    pub pickup_address: Option<String>,
    pub pickup_contact_name: Option<String>,
    pub pickup_contact_phone: Option<String>,
    pub pickup_lat: Option<String>,
    pub pickup_lng: Option<String>,
    pub dropoff_address: Option<String>,
    pub dropoff_lat: Option<String>,
    pub dropoff_lng: Option<String>,
    pub distance_meters: Option<i32>,
    pub estimated_duration_minutes: Option<i32>,
    pub scheduled_at: Option<String>,
    pub service_deadline_at: Option<String>,
    pub goods_note: Option<String>,
    pub amount: String,
    pub currency: String,
    pub platform_fee: String,
    pub worker_earning: String,
    pub commission_rate_bp: i32,
    pub round_no: i32,
    pub max_rounds: i32,
    pub offer_expires_at: Option<String>,
    pub assigned_worker_id: Option<String>,
    pub assigned_worker_org_id: Option<String>,
    pub assigned_offer_id: Option<String>,
    /// Assigned worker display facts (requester-facing, PII-minimal).
    pub worker_nickname: Option<String>,
    pub worker_rating: Option<String>,
    pub worker_completed_count: Option<i64>,
    pub accepted_at: Option<String>,
    pub arrived_at: Option<String>,
    pub started_at: Option<String>,
    pub delivered_at: Option<String>,
    pub completed_at: Option<String>,
    pub cancelled_at: Option<String>,
    pub cancel_reason: Option<String>,
    pub delivery_note: Option<String>,
    pub delivery_attachment_urls: String,
    pub role: String,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Hall summary: deliberately excludes full address and contact data.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchHallItemView {
    pub id: String,
    pub dispatch_no: String,
    pub profile: String,
    pub service_type: String,
    pub mode: String,
    /// Coarse pickup area label (geohash prefix area / region code).
    pub pickup_area: Option<String>,
    pub distance_meters: Option<i64>,
    pub amount: String,
    pub worker_earning: String,
    pub currency: String,
    pub round_no: i32,
    pub offer_expires_at: Option<String>,
    pub scheduled_at: Option<String>,
    pub created_at: String,
}

/// One outstanding push offer visible to its worker (offer inbox).
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchOfferView {
    pub id: String,
    pub task_id: String,
    pub dispatch_no: String,
    pub order_id: String,
    pub profile: String,
    pub service_type: String,
    pub amount: String,
    pub worker_earning: String,
    pub currency: String,
    pub pickup_area: Option<String>,
    pub service_region_code: Option<String>,
    pub round_no: i32,
    pub expires_at: Option<String>,
    pub created_at: String,
}

/// Result of the demand-claim → order handoff (backend operation).
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchClaimHandoffView {
    pub order_id: String,
    pub order_no: String,
    pub claim_id: String,
    pub status: String,
    pub reused: bool,
}

/// Append-only task timeline row.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchEventView {
    pub id: String,
    pub task_id: String,
    pub event_no: String,
    pub event_type: String,
    pub from_status: Option<String>,
    pub to_status: String,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub message: Option<String>,
    pub payload_json: String,
    pub created_at: String,
}

/// Tab counts for the requester/worker task lists.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchTaskStatisticsView {
    pub pending: i64,
    pub offering: i64,
    pub assigned: i64,
    pub in_service: i64,
    pub delivered: i64,
    pub completed: i64,
    pub closed: i64,
    pub total: i64,
}

/// Hall statistics for the worker console.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchHallStatisticsView {
    pub available: i64,
    pub urgent: i64,
}

/// Worker registration / status projection.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchWorkerView {
    pub id: String,
    pub user_id: String,
    pub organization_id: String,
    pub worker_no: String,
    pub status: String,
    pub service_types: Vec<String>,
    pub service_area_codes: Vec<String>,
    pub rating: String,
    pub completed_count: i64,
    pub cancel_count: i64,
    pub decline_count: i64,
    pub credit_score: i32,
    pub capacity: i32,
    pub online_status: String,
    pub last_lat: Option<String>,
    pub last_lng: Option<String>,
    pub last_heartbeat_at: Option<String>,
    pub verified_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Worker self-service payloads.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchWorkerApplyCommand {
    #[serde(default)]
    pub service_types: Vec<String>,
    #[serde(default)]
    pub service_area_codes: Vec<String>,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchWorkerUpdateCommand {
    #[serde(default)]
    pub service_types: Option<Vec<String>>,
    #[serde(default)]
    pub service_area_codes: Option<Vec<String>>,
    #[serde(default)]
    pub capacity: Option<i32>,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchWorkerLocationCommand {
    pub lat: f64,
    pub lng: f64,
}

/// Professional-track stage instance projection.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageView {
    pub id: String,
    pub task_id: String,
    pub stage_code: String,
    pub name: String,
    pub seq: i32,
    pub status: String,
    pub due_at: Option<String>,
    pub started_at: Option<String>,
    pub submitted_at: Option<String>,
    pub confirmed_at: Option<String>,
    pub deliverable_note: Option<String>,
    pub deliverable_attachment_urls: String,
    pub rework_count: i32,
    pub last_reject_reason: Option<String>,
    pub earning_weight_bp: i32,
    pub required_material_codes: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Stage submit payload (provider side).
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageSubmitCommand {
    #[serde(default)]
    pub deliverable_note: Option<String>,
    #[serde(default)]
    pub attachment_urls: Vec<String>,
}

/// Stage reject payload (requester side); reason is mandatory.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageRejectCommand {
    pub reason: String,
}

/// Material checklist projection.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchMaterialView {
    pub id: String,
    pub task_id: String,
    pub stage_id: Option<String>,
    pub material_code: String,
    pub name: String,
    pub required: bool,
    pub source: String,
    pub status: String,
    pub attachment_urls: String,
    pub submitted_by: Option<String>,
    pub submitted_at: Option<String>,
    pub submit_count: i32,
    pub reviewed_by: Option<String>,
    pub reviewed_at: Option<String>,
    pub review_note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Material submit payload; attachment_urls is mandatory for a submission.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchMaterialSubmitCommand {
    pub attachment_urls: Vec<String>,
}

/// Material review payload: action is accept|reject; reject requires a note.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchMaterialReviewCommand {
    pub action: String,
    #[serde(default)]
    pub review_note: Option<String>,
    /// Operator/provider may waive a required material with action=waive.
    #[serde(default)]
    pub waive: bool,
}

/// Worker credential projection.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchCredentialView {
    pub id: String,
    pub worker_id: String,
    pub credential_type: String,
    pub cert_no: String,
    pub issuing_authority: Option<String>,
    pub issued_at: Option<String>,
    pub expires_at: Option<String>,
    pub status: String,
    pub attachment_urls: String,
    pub verified_by: Option<String>,
    pub verified_at: Option<String>,
    pub reject_reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Credential submission payload (worker side).
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchCredentialCreateCommand {
    pub credential_type: String,
    pub cert_no: String,
    #[serde(default)]
    pub issuing_authority: Option<String>,
    #[serde(default)]
    pub issued_at: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub attachment_urls: Vec<String>,
}

/// Stage-template item definition from the backend API.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageTemplateItemCommand {
    pub stage_code: String,
    pub name: String,
    pub seq: i32,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_duration_days")]
    pub default_duration_days: i32,
    /// True when `default_duration_days` counts working days (Mon–Fri minus
    /// configured holidays) instead of calendar days.
    #[serde(default)]
    pub duration_is_business_days: bool,
    #[serde(default = "default_true")]
    pub deliverable_required: bool,
    #[serde(default = "default_true")]
    pub client_confirm_required: bool,
    #[serde(default)]
    pub auto_confirm_days: Option<i32>,
    #[serde(default)]
    pub earning_weight_bp: i32,
    #[serde(default)]
    pub required_material_codes: Vec<String>,
}

fn default_duration_days() -> i32 {
    1
}

fn default_true() -> bool {
    true
}

/// Stage-template creation payload (backend).
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageTemplateCreateCommand {
    pub service_type: String,
    #[serde(default)]
    pub items: Vec<DispatchStageTemplateItemCommand>,
}

/// Template projection with its items.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageTemplateView {
    pub id: String,
    pub service_type: String,
    pub version: i32,
    pub status: String,
    pub items: Vec<DispatchStageTemplateItemView>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchStageTemplateItemView {
    pub id: String,
    pub stage_code: String,
    pub name: String,
    pub seq: i32,
    pub description: Option<String>,
    pub default_duration_days: i32,
    pub duration_is_business_days: bool,
    pub deliverable_required: bool,
    pub client_confirm_required: bool,
    pub auto_confirm_days: Option<i32>,
    pub earning_weight_bp: i32,
    pub required_material_codes: String,
}

/// Dispatch policy projection (backend).
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchPolicyView {
    pub id: String,
    pub organization_id: String,
    pub service_type: String,
    pub profile: String,
    pub default_mode: String,
    pub radius_meters: i32,
    pub max_rounds: i32,
    pub offer_ttl_seconds: i32,
    pub assign_ttl_seconds: i32,
    pub commission_rate_bp: i32,
    pub min_credit_score: i32,
    pub max_concurrent_tasks: i32,
    pub allow_grab: bool,
    pub required_credential_types: String,
    pub restrict_to_merchant_org: bool,
    pub stage_overdue_warn_hours: i32,
    pub status: String,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Policy upsert payload (backend).
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchPolicyUpsertCommand {
    #[serde(default)]
    pub organization_id: Option<String>,
    pub service_type: String,
    pub profile: String,
    #[serde(default)]
    pub default_mode: Option<String>,
    #[serde(default)]
    pub radius_meters: Option<i32>,
    #[serde(default)]
    pub max_rounds: Option<i32>,
    #[serde(default)]
    pub offer_ttl_seconds: Option<i32>,
    #[serde(default)]
    pub assign_ttl_seconds: Option<i32>,
    #[serde(default)]
    pub commission_rate_bp: Option<i32>,
    #[serde(default)]
    pub min_credit_score: Option<i32>,
    #[serde(default)]
    pub max_concurrent_tasks: Option<i32>,
    #[serde(default)]
    pub allow_grab: Option<bool>,
    #[serde(default)]
    pub required_credential_types: Option<Vec<String>>,
    #[serde(default)]
    pub restrict_to_merchant_org: Option<bool>,
    #[serde(default)]
    pub stage_overdue_warn_hours: Option<i32>,
}

/// Earning projection (one row per task on the instant track, one per stage
/// tranche on the professional track).
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchEarningView {
    pub id: String,
    pub task_id: String,
    pub stage_id: Option<String>,
    pub order_id: String,
    pub worker_id: String,
    pub gross_amount: String,
    pub platform_fee: String,
    pub net_amount: String,
    pub currency: String,
    pub status: String,
    pub available_at: Option<String>,
    pub dispute_deadline_at: Option<String>,
    pub settled_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Earning totals by lifecycle bucket (worker console header).
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchEarningSummaryView {
    pub pending_amount: String,
    pub available_amount: String,
    pub frozen_amount: String,
    pub settled_amount: String,
    pub reversed_amount: String,
    pub pending_count: i64,
    pub available_count: i64,
    pub settled_count: i64,
}

/// Split an order amount into platform fee and worker earning (minor units,
/// fee rounded half-up, earning is the remainder so the sum always equals the
/// gross).
pub fn split_dispatch_amount(amount_minor: i128, commission_rate_bp: i32) -> (i128, i128) {
    let bp = i128::from(commission_rate_bp.clamp(0, 10_000));
    let fee = (amount_minor * bp + 5_000) / 10_000;
    (fee, amount_minor - fee)
}

/// Tranche amount for one professional stage. The last weighted stage takes
/// the remainder so tranches always sum to the gross amount.
pub fn stage_tranche_amount(
    gross_minor: i128,
    weight_bp: i32,
    is_last: bool,
    allocated_before_minor: i128,
) -> i128 {
    if is_last {
        (gross_minor - allocated_before_minor).max(0)
    } else {
        gross_minor * i128::from(weight_bp.clamp(0, 10_000)) / 10_000
    }
}

/// Refundable amount for a professional task: the share of the gross that
/// belongs to not-yet-confirmed stages (weights in basis points).
pub fn professional_refundable_minor(gross_minor: i128, unconfirmed_weight_bp: i32) -> i128 {
    (gross_minor * i128::from(unconfirmed_weight_bp.clamp(0, 10_000)) + 5_000) / 10_000
}

/// Standard geohash encoding (base32, precision 7 ≈ 150m cell), used for the
/// hall rough filter. Deterministic and dependency-free.
pub fn geohash_encode(lat: f64, lng: f64, precision: usize) -> String {
    const BASE32: &[u8; 32] = b"0123456789bcdefghjkmnpqrstuvwxyz";
    let (mut lat_min, mut lat_max) = (-90.0_f64, 90.0_f64);
    let (mut lng_min, mut lng_max) = (-180.0_f64, 180.0_f64);
    let mut out = String::with_capacity(precision);
    let mut bit = 0_u32;
    let mut ch_idx = 0_u32;
    let mut even = true;
    while out.len() < precision {
        if even {
            let mid = (lng_min + lng_max) / 2.0;
            if lng >= mid {
                ch_idx |= 1 << (4 - bit);
                lng_min = mid;
            } else {
                lng_max = mid;
            }
        } else {
            let mid = (lat_min + lat_max) / 2.0;
            if lat >= mid {
                ch_idx |= 1 << (4 - bit);
                lat_min = mid;
            } else {
                lat_max = mid;
            }
        }
        even = !even;
        if bit == 4 {
            out.push(BASE32[ch_idx as usize] as char);
            bit = 0;
            ch_idx = 0;
        } else {
            bit += 1;
        }
    }
    out
}

/// Coarse area label for hall cards: the leading administrative segment of a
/// free-text address (up to and including the first 市 or 区 marker). Never
/// exposes street-level detail before assignment.
pub fn rough_area_label(address: &str) -> Option<String> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return None;
    }
    let area_end = trimmed
        .char_indices()
        .find_map(|(idx, ch)| {
            if ch == '市' || ch == '区' {
                Some(idx + ch.len_utf8())
            } else {
                None
            }
        })
        .filter(|end| *end >= 4);
    match area_end {
        Some(end) => Some(trimmed[..end].to_owned()),
        None => trimmed.chars().take(6).collect::<String>().into(),
    }
}

/// Great-circle distance in meters.
pub fn haversine_meters(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    const EARTH_RADIUS_M: f64 = 6_371_000.0;
    let phi1 = lat1.to_radians();
    let phi2 = lat2.to_radians();
    let dphi = (lat2 - lat1).to_radians();
    let dlambda = (lng2 - lng1).to_radians();
    let a = (dphi / 2.0).sin().powi(2) + phi1.cos() * phi2.cos() * (dlambda / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * a.sqrt().asin().min(1.0)
}

/// Money helpers re-exported for the dispatch repository/router layers.
pub fn dispatch_major_to_minor(value: &str) -> Result<String, CommerceServiceError> {
    quote_major_to_minor(value)
}

pub fn dispatch_minor_to_major(minor: &str) -> String {
    quote_minor_to_major(minor)
}

/// Validate a stage-template creation payload: at least one item, unique
/// stage codes and seq values, weights summing to 10000bp when any weight is
/// set (all-zero weights mean "no split configured" and stay valid).
pub fn validate_stage_template_command(
    command: &DispatchStageTemplateCreateCommand,
) -> Result<(), CommerceServiceError> {
    require_non_empty("serviceType", &command.service_type)?;
    if command.items.is_empty() {
        return Err(CommerceServiceError::validation(
            "stage template requires at least one item",
        ));
    }
    let mut codes: Vec<&str> = Vec::with_capacity(command.items.len());
    let mut seqs: Vec<i32> = Vec::with_capacity(command.items.len());
    let mut weight_sum: i64 = 0;
    for item in &command.items {
        require_non_empty("stageCode", &item.stage_code)?;
        require_non_empty("name", &item.name)?;
        if item.seq < 1 {
            return Err(CommerceServiceError::validation("stage seq must be >= 1"));
        }
        if item.default_duration_days < 1 {
            return Err(CommerceServiceError::validation(
                "defaultDurationDays must be >= 1",
            ));
        }
        if item.earning_weight_bp < 0 || item.earning_weight_bp > 10_000 {
            return Err(CommerceServiceError::validation(
                "earningWeightBp must be between 0 and 10000",
            ));
        }
        if codes.contains(&item.stage_code.as_str()) {
            return Err(CommerceServiceError::validation(format!(
                "duplicate stageCode: {}",
                item.stage_code
            )));
        }
        if seqs.contains(&item.seq) {
            return Err(CommerceServiceError::validation(format!(
                "duplicate stage seq: {}",
                item.seq
            )));
        }
        codes.push(item.stage_code.as_str());
        seqs.push(item.seq);
        weight_sum += i64::from(item.earning_weight_bp);
    }
    if weight_sum != 0 && weight_sum != 10_000 {
        return Err(CommerceServiceError::validation(
            "earningWeightBp values must sum to 10000",
        ));
    }
    Ok(())
}

/// Build a human-readable dispatch number (`DP` + compact timestamp + short id).
pub fn build_dispatch_no(now: &str, id: &str) -> String {
    let stamp: String = now
        .chars()
        .filter(|ch| ch.is_ascii_digit())
        .take(14)
        .collect();
    let tail: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(6)
        .collect();
    format!("DP{stamp}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geohash_known_vector() {
        // (42.6, -5.6) at precision 5 is the classic geohash example "ezs42".
        assert_eq!(geohash_encode(42.6, -5.6, 5), "ezs42");
    }

    #[test]
    fn haversine_zero_and_city_scale() {
        assert_eq!(haversine_meters(31.23, 121.47, 31.23, 121.47), 0.0);
        let d = haversine_meters(31.23, 121.47, 31.24, 121.48);
        assert!((1_300.0..1_700.0).contains(&d), "unexpected distance {d}");
    }

    #[test]
    fn split_amount_sums_to_gross() {
        for amount in [0_i128, 1, 999, 12_000, 123_456_789] {
            for bp in [0, 1, 1000, 3333, 10_000] {
                let (fee, earning) = split_dispatch_amount(amount, bp);
                assert_eq!(fee + earning, amount, "amount={amount} bp={bp}");
                assert!(fee >= 0 && earning >= 0);
            }
        }
    }

    #[test]
    fn tranches_sum_with_last_remainder() {
        let gross = 10_001_i128;
        let weights = [3333, 3333, 3334];
        let mut allocated = 0_i128;
        for (idx, weight) in weights.iter().enumerate() {
            let last = idx + 1 == weights.len();
            let tranche = stage_tranche_amount(gross, *weight, last, allocated);
            allocated += tranche;
        }
        assert_eq!(allocated, gross);
    }

    #[test]
    fn task_action_state_machine() {
        assert_eq!(
            DispatchTaskAction::Grab
                .validate(DispatchTaskStatus::Offering)
                .unwrap(),
            DispatchTaskStatus::Assigned
        );
        assert!(DispatchTaskAction::Arrive
            .validate(DispatchTaskStatus::Offering)
            .is_err());
        assert_eq!(
            DispatchTaskAction::Deliver
                .validate(DispatchTaskStatus::InService)
                .unwrap(),
            DispatchTaskStatus::Delivered
        );
    }

    #[test]
    fn template_validation_rejects_bad_weights() {
        let cmd = DispatchStageTemplateCreateCommand {
            service_type: "trademark".to_owned(),
            items: vec![DispatchStageTemplateItemCommand {
                stage_code: "search".to_owned(),
                name: "检索".to_owned(),
                seq: 1,
                description: None,
                default_duration_days: 2,
                duration_is_business_days: false,
                deliverable_required: true,
                client_confirm_required: true,
                auto_confirm_days: None,
                earning_weight_bp: 5000,
                required_material_codes: vec![],
            }],
        };
        assert!(validate_stage_template_command(&cmd).is_err());
    }
}
