//! Conformance validator for vendored `contracts/api-v1/` exported by `magatzem-api`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use magatzem_core::ApiErrorCode;
use serde_json::Value;
use thiserror::Error;

/// Complete v1 error code catalog (`error-codes.json`: 12 catalog codes + `InternalError` fallback).
pub const ALL_API_ERROR_CODES: [ApiErrorCode; 13] = [
    ApiErrorCode::ValidationError,
    ApiErrorCode::Unauthorized,
    ApiErrorCode::ForbiddenPermission,
    ApiErrorCode::NotFound,
    ApiErrorCode::VersionConflict,
    ApiErrorCode::InsufficientStock,
    ApiErrorCode::ExpiredBatchBlocked,
    ApiErrorCode::QuarantinedBatchBlocked,
    ApiErrorCode::BatchRequiredForPositiveAdjustment,
    ApiErrorCode::DuplicateEpc,
    ApiErrorCode::UnknownRfidTag,
    ApiErrorCode::MediaNotConfirmed,
    ApiErrorCode::InternalError,
];

/// Phase 1 REST/Sync endpoints required by the client.
pub const PHASE1_REQUIRED_PATHS: [(&str, &str); 9] = [
    ("/v1/auth/config", "get"),
    ("/v1/auth/login", "post"),
    ("/v1/auth/refresh", "post"),
    ("/v1/auth/logout", "post"),
    ("/v1/auth/me", "get"),
    ("/v1/workspaces/current", "get"),
    ("/v1/sync/snapshot", "get"),
    ("/v1/sync/changes", "get"),
    ("/v1/sync/operations", "post"),
];

/// Phase 2 REST, Media, Analytics, RFID, Operational & Sync endpoints required by v1 contract.
pub const PHASE2_REQUIRED_PATHS: [(&str, &str); 44] = [
    ("/v1/alerts/summary", "get"),
    ("/v1/analytics/abc", "get"),
    ("/v1/analytics/replenishment-recommendations", "get"),
    ("/v1/analytics/weekly-kpis", "get"),
    ("/v1/batches/{batchId}/quarantine", "post"),
    ("/v1/batches/{batchId}/release", "post"),
    ("/v1/categories", "get"),
    ("/v1/categories", "post"),
    ("/v1/categories/{categoryId}", "patch"),
    ("/v1/cycle-counts", "post"),
    ("/v1/cycle-counts/{cycleCountId}/submit", "post"),
    ("/v1/incidents", "get"),
    ("/v1/incidents", "post"),
    ("/v1/incidents/{incidentId}/resolve", "patch"),
    ("/v1/integration-tokens", "get"),
    ("/v1/integration-tokens", "post"),
    ("/v1/integration-tokens/{tokenId}", "delete"),
    ("/v1/items", "get"),
    ("/v1/items", "post"),
    ("/v1/items/{itemId}", "get"),
    ("/v1/items/{itemId}", "patch"),
    ("/v1/items/{itemId}/batches", "get"),
    ("/v1/items/{itemId}/movements", "get"),
    ("/v1/items/lookup", "get"),
    ("/v1/locations", "get"),
    ("/v1/locations", "post"),
    ("/v1/locations/{locationId}", "patch"),
    ("/v1/locations/lookup", "get"),
    ("/v1/media/presign-upload", "post"),
    ("/v1/media/{mediaId}/confirm", "post"),
    ("/v1/media/{mediaId}/presign-download", "get"),
    ("/v1/movements", "post"),
    ("/v1/restock/suggestions", "get"),
    ("/v1/restock-orders", "get"),
    ("/v1/restock-orders", "post"),
    ("/v1/restock-orders/{orderId}", "put"),
    ("/v1/restock-orders/{orderId}/receive", "post"),
    ("/v1/restock-orders/{orderId}/send", "post"),
    ("/v1/rfid/scan-sessions", "post"),
    ("/v1/rfid/tags", "post"),
    ("/v1/rfid/tags/{epc}", "get"),
    ("/v1/rfid/tags/{tagId}", "patch"),
    ("/v1/suppliers", "get"),
    ("/v1/suppliers", "post"),
];

/// Additional v1 administrative & conflict routes (`patch`, `put`, `get`, `post`).
pub const PHASE2_EXTRA_REQUIRED_PATHS: [(&str, &str); 5] = [
    ("/v1/suppliers/{supplierId}", "patch"),
    ("/v1/sync/conflicts/{operationId}/resolve", "post"),
    ("/v1/sync/stream", "get"),
    ("/v1/templates/{profile}/apply", "post"),
    ("/v1/workspace/members", "get"),
];

pub const WORKSPACE_MEMBER_PERMS_PATH: (&str, &str) =
    ("/v1/workspace/members/{userId}/permissions", "put");

/// Phase 1 offline-capable batch sync actions (`implementedInPhase == 1`, `syncBatchSupported == true`).
pub const PHASE1_SYNC_BATCH_ACTIONS: [&str; 10] = [
    "CreateLocation",
    "UpdateLocation",
    "CreateSupplier",
    "UpdateSupplier",
    "CreateItem",
    "UpdateItem",
    "UpsertItemUom",
    "RecordMovement",
    "QuarantineBatch",
    "ReleaseBatch",
];

/// Phase 2 offline-capable sync actions (`implementedInPhase == 2`, `syncBatchSupported == true`).
pub const PHASE2_OFFLINE_SYNC_ACTIONS: [&str; 11] = [
    "CreateCategory",
    "UpdateCategory",
    "ApplyStarterTemplate",
    "SubmitCycleCount",
    "CreateIncident",
    "ResolveIncident",
    "UpsertRestockOrder",
    "SendRestockOrder",
    "ReceiveRestockOrder",
    "RegisterRfidTag",
    "UpdateRfidTag",
];

/// Online-only administrative, ingestion, and reconciliation actions (`mode == "online_only"`).
pub const ONLINE_ONLY_ACTIONS: [&str; 5] = [
    "IngestRfidScanSession",
    "SetMemberPermissions",
    "CreateIntegrationToken",
    "RevokeIntegrationToken",
    "ResolveEscalatedSyncConflict",
];

const VENDORED_CONTRACT_FILES: [&str; 4] = [
    "openapi.json",
    "schemas.json",
    "error-codes.json",
    "sync-operations.json",
];

/// Raw JSON payloads for the 4 vendored `contracts/api-v1/` artifacts.
#[derive(Debug, Clone, Copy)]
pub struct ContractBundleRaw<'a> {
    pub openapi: &'a str,
    pub schemas: &'a str,
    pub error_codes: &'a str,
    pub sync_operations: &'a str,
}

/// Drift or parsing error detected while validating a vendored `contracts/api-v1/` bundle.
#[derive(Debug, Error)]
pub enum ContractDriftError {
    #[error("failed to read vendored contract file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("missing vendored contract file: {0}")]
    MissingContractFile(&'static str),
    #[error("invalid JSON in vendored contract {file}: {source}")]
    InvalidJson {
        file: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("missing expected v1 operation in OpenAPI contract: {method} {path}")]
    MissingPath {
        path: &'static str,
        method: &'static str,
    },
    #[error("forbidden legacy auth path present in OpenAPI contract: {0}")]
    ForbiddenPathPresent(&'static str),
    #[error("missing expected schema definition: {0}")]
    MissingSchema(&'static str),
    #[error("schema contract mismatch in {schema}: {detail}")]
    SchemaMismatch {
        schema: &'static str,
        detail: &'static str,
    },
    #[error("missing expected error code in {file}: {code}")]
    MissingErrorCode {
        file: &'static str,
        code: &'static str,
    },
    #[error("missing expected sync action in sync-operations.json: {0}")]
    MissingSyncAction(&'static str),
    #[error("sync action mismatch for {action}: {detail}")]
    SyncActionMismatch {
        action: &'static str,
        detail: &'static str,
    },
}

/// Summary counts produced by `validate_contract_bundle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContractCheckReport {
    pub checked_paths: usize,
    pub checked_error_codes: usize,
    pub checked_schemas: usize,
    pub checked_phase1_batch_actions: usize,
    pub checked_total_actions: usize,
}

fn parse_contract_json(raw: &str, file: &'static str) -> Result<Value, ContractDriftError> {
    serde_json::from_str(raw).map_err(|source| ContractDriftError::InvalidJson { file, source })
}

/// Validates all 4 raw vendored `contracts/api-v1/` JSON documents against client expectations.
pub fn validate_contract_bundle(
    raw: ContractBundleRaw<'_>,
) -> Result<ContractCheckReport, ContractDriftError> {
    let openapi = parse_contract_json(raw.openapi, "openapi.json")?;
    let schemas = parse_contract_json(raw.schemas, "schemas.json")?;
    let error_codes = parse_contract_json(raw.error_codes, "error-codes.json")?;
    let sync_operations = parse_contract_json(raw.sync_operations, "sync-operations.json")?;

    let checked_error_codes = validate_error_codes_doc(&error_codes)?;
    let checked_paths = validate_openapi_doc(&openapi)?;
    let (defs, checked_schemas) = validate_schemas_doc(&schemas)?;
    let (checked_phase1_batch_actions, checked_total_actions) =
        validate_sync_operations_doc(&sync_operations, defs)?;

    Ok(ContractCheckReport {
        checked_paths,
        checked_error_codes,
        checked_schemas,
        checked_phase1_batch_actions,
        checked_total_actions,
    })
}

/// Reads and validates all 4 vendored `contracts/api-v1/` files in `dir`.
pub fn validate_vendored_contract_dir(dir: &Path) -> Result<ContractCheckReport, ContractDriftError> {
    let mut contents = Vec::with_capacity(VENDORED_CONTRACT_FILES.len());
    for file in VENDORED_CONTRACT_FILES {
        let path = dir.join(file);
        if !path.is_file() {
            return Err(ContractDriftError::MissingContractFile(file));
        }
        let raw = std::fs::read_to_string(&path).map_err(|source| ContractDriftError::Io {
            path,
            source,
        })?;
        contents.push(raw);
    }

    validate_contract_bundle(ContractBundleRaw {
        openapi: &contents[0],
        schemas: &contents[1],
        error_codes: &contents[2],
        sync_operations: &contents[3],
    })
}

fn all_expected_error_codes() -> impl Iterator<Item = &'static str> {
    ALL_API_ERROR_CODES.iter().map(|code| code.as_str())
}

fn validate_error_code_enum(
    enum_val: Option<&Value>,
    missing_schema_name: &'static str,
    file_name: &'static str,
) -> Result<(), ContractDriftError> {
    let array = enum_val
        .and_then(Value::as_array)
        .ok_or(ContractDriftError::MissingSchema(missing_schema_name))?;
    let present: HashSet<&str> = array.iter().filter_map(Value::as_str).collect();
    for code in all_expected_error_codes() {
        if !present.contains(code) {
            return Err(ContractDriftError::MissingErrorCode {
                file: file_name,
                code,
            });
        }
    }
    Ok(())
}

fn validate_error_codes_doc(doc: &Value) -> Result<usize, ContractDriftError> {
    let codes_arr = doc
        .get("codes")
        .and_then(Value::as_array)
        .ok_or(ContractDriftError::MissingSchema("error-codes.json#codes"))?;
    let present: HashSet<&str> = codes_arr
        .iter()
        .filter_map(|entry| entry.get("code").and_then(Value::as_str))
        .collect();

    let mut checked = 0usize;
    for code in ALL_API_ERROR_CODES {
        let wire = code.as_str();
        if code == ApiErrorCode::InternalError {
            let fallback = doc
                .pointer("/fallbackCode/code")
                .and_then(Value::as_str)
                .ok_or(ContractDriftError::MissingErrorCode {
                    file: "error-codes.json",
                    code: wire,
                })?;
            if fallback != wire {
                return Err(ContractDriftError::MissingErrorCode {
                    file: "error-codes.json",
                    code: wire,
                });
            }
        } else if !present.contains(wire) {
            return Err(ContractDriftError::MissingErrorCode {
                file: "error-codes.json",
                code: wire,
            });
        }
        checked += 1;
    }

    Ok(checked)
}

fn has_workspace_id_header_param(op_obj: &serde_json::Map<String, Value>) -> bool {
    op_obj
        .get("parameters")
        .and_then(Value::as_array)
        .is_some_and(|params| {
            params.iter().any(|param| {
                param.get("$ref").and_then(Value::as_str)
                    == Some("#/components/parameters/WorkspaceIDHeader")
                    || param.get("name").and_then(Value::as_str) == Some("X-Workspace-Id")
            })
        })
}

fn validate_openapi_doc(doc: &Value) -> Result<usize, ContractDriftError> {
    let paths_obj = doc
        .get("paths")
        .and_then(Value::as_object)
        .ok_or(ContractDriftError::MissingPath {
            path: "/v1/sync/snapshot",
            method: "get",
        })?;

    let mut checked_paths = 0usize;
    for (path, method) in PHASE1_REQUIRED_PATHS
        .into_iter()
        .chain(PHASE2_REQUIRED_PATHS)
        .chain(PHASE2_EXTRA_REQUIRED_PATHS)
        .chain(std::iter::once(WORKSPACE_MEMBER_PERMS_PATH))
    {
        let op = paths_obj
            .get(path)
            .and_then(Value::as_object)
            .and_then(|item| item.get(method))
            .and_then(Value::as_object)
            .ok_or(ContractDriftError::MissingPath { path, method })?;

        if (path == "/v1/workspaces/current" || path == "/v1/categories")
            && !has_workspace_id_header_param(op)
        {
            return Err(ContractDriftError::SchemaMismatch {
                schema: "paths.workspace_header_required",
                detail: "must require WorkspaceIDHeader (X-Workspace-Id)",
            });
        }
        if matches!(
            path,
            "/v1/auth/me" | "/v1/auth/login" | "/v1/auth/refresh" | "/v1/auth/logout"
        ) && has_workspace_id_header_param(op)
        {
            return Err(ContractDriftError::SchemaMismatch {
                schema: "paths.auth.parameters",
                detail: "must not require WorkspaceIDHeader (X-Workspace-Id)",
            });
        }
        checked_paths += 1;
    }

    validate_error_code_enum(
        doc.pointer("/components/schemas/ErrorCode/enum"),
        "components.schemas.ErrorCode.enum",
        "openapi.json",
    )?;

    Ok(checked_paths)
}

fn schema_def<'a>(
    defs: &'a serde_json::Map<String, Value>,
    name: &'static str,
) -> Result<&'a Value, ContractDriftError> {
    let val = defs
        .get(name)
        .filter(|v| v.is_object())
        .ok_or(ContractDriftError::MissingSchema(name))?;
    Ok(val)
}

fn assert_required_and_properties(
    def: &Value,
    schema: &'static str,
    required_fields: &[&'static str],
    required_properties: &[&'static str],
) -> Result<(), ContractDriftError> {
    let required: HashSet<&str> = def
        .get("required")
        .and_then(Value::as_array)
        .ok_or(ContractDriftError::SchemaMismatch {
            schema,
            detail: "missing required array",
        })?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for field in required_fields {
        if !required.contains(field) {
            return Err(ContractDriftError::SchemaMismatch {
                schema,
                detail: "missing expected field in required list",
            });
        }
    }

    let props = def
        .get("properties")
        .and_then(Value::as_object)
        .ok_or(ContractDriftError::SchemaMismatch {
            schema,
            detail: "missing properties object",
        })?;
    for prop in required_properties {
        if !props.contains_key(*prop) {
            return Err(ContractDriftError::SchemaMismatch {
                schema,
                detail: "missing expected property",
            });
        }
    }
    Ok(())
}

fn assert_required_fields_and_props(
    def: &Value,
    schema: &'static str,
    fields: &[&'static str],
) -> Result<(), ContractDriftError> {
    assert_required_and_properties(def, schema, fields, fields)
}

fn validate_schemas_doc(
    doc: &Value,
) -> Result<(&serde_json::Map<String, Value>, usize), ContractDriftError> {
    let defs = doc
        .get("$defs")
        .and_then(Value::as_object)
        .ok_or(ContractDriftError::MissingSchema("$defs"))?;
    let mut checked_schemas = 0usize;

    validate_error_code_enum(
        schema_def(defs, "ErrorCode")?.get("enum"),
        "$defs.ErrorCode.enum",
        "schemas.json",
    )?;
    checked_schemas += 1;

    let role_enum: HashSet<&str> = schema_def(defs, "WorkspaceRole")?
        .get("enum")
        .and_then(Value::as_array)
        .ok_or(ContractDriftError::SchemaMismatch {
            schema: "WorkspaceRole",
            detail: "missing enum array",
        })?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for role in ["owner", "member", "integration"] {
        if !role_enum.contains(role) {
            return Err(ContractDriftError::SchemaMismatch {
                schema: "WorkspaceRole",
                detail: "must include owner, member, and integration",
            });
        }
    }
    checked_schemas += 1;

    let auth_cfg = schema_def(defs, "AuthPublicConfig")?;
    assert_required_fields_and_props(
        auth_cfg,
        "AuthPublicConfig",
        &["provider", "issuerUrl", "audience", "clientId", "nativeLoginEnabled"],
    )?;
    let provider_has_authentik = auth_cfg
        .pointer("/properties/provider/enum")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("authentik")));
    if !provider_has_authentik {
        return Err(ContractDriftError::SchemaMismatch {
            schema: "AuthPublicConfig",
            detail: "provider enum must include authentik",
        });
    }
    checked_schemas += 1;

    let auth_login_req = schema_def(defs, "AuthLoginRequest")?;
    assert_required_and_properties(
        auth_login_req,
        "AuthLoginRequest",
        &["identifier", "password"],
        &["identifier", "password", "deviceId"],
    )?;
    checked_schemas += 1;

    let auth_refresh_req = schema_def(defs, "AuthRefreshRequest")?;
    assert_required_and_properties(
        auth_refresh_req,
        "AuthRefreshRequest",
        &["refreshToken"],
        &["refreshToken", "deviceId"],
    )?;
    checked_schemas += 1;

    let auth_logout_req = schema_def(defs, "AuthLogoutRequest")?;
    assert_required_and_properties(auth_logout_req, "AuthLogoutRequest", &[], &["refreshToken"])
        .or_else(|_| {
            if auth_logout_req
                .pointer("/properties/refreshToken")
                .is_some()
            {
                Ok(())
            } else {
                Err(ContractDriftError::SchemaMismatch {
                    schema: "AuthLogoutRequest",
                    detail: "missing refreshToken property",
                })
            }
        })?;
    checked_schemas += 1;

    let auth_token_pair = schema_def(defs, "AuthTokenPair")?;
    assert_required_fields_and_props(
        auth_token_pair,
        "AuthTokenPair",
        &["tokenType", "accessToken", "refreshToken", "expiresAt", "expiresIn", "user"],
    )?;
    checked_schemas += 1;

    let category = schema_def(defs, "Category")?;
    assert_required_fields_and_props(
        category,
        "Category",
        &["id", "workspaceId", "name", "status", "createdAt", "updatedAt", "version"],
    )?;
    checked_schemas += 1;

    let sync_create_cat = schema_def(defs, "SyncCreateCategoryPayload")?;
    assert_required_fields_and_props(sync_create_cat, "SyncCreateCategoryPayload", &["name"])?;
    checked_schemas += 1;

    let sync_update_cat = schema_def(defs, "SyncUpdateCategoryPayload")?;
    assert_required_fields_and_props(
        sync_update_cat,
        "SyncUpdateCategoryPayload",
        &["categoryId", "expectedVersion"],
    )?;
    checked_schemas += 1;

    let loc_type_enum: HashSet<&str> = schema_def(defs, "LocationType")?
        .get("enum")
        .and_then(Value::as_array)
        .ok_or(ContractDriftError::SchemaMismatch {
            schema: "LocationType",
            detail: "missing enum array",
        })?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for lt in ["warehouse", "zone", "aisle", "rack", "level", "position", "bin"] {
        if !loc_type_enum.contains(lt) {
            return Err(ContractDriftError::SchemaMismatch {
                schema: "LocationType",
                detail: "must include warehouse, zone, aisle, rack, level, position, and bin",
            });
        }
    }
    checked_schemas += 1;

    let incident = schema_def(defs, "Incident")?;
    assert_required_and_properties(
        incident,
        "Incident",
        &["id", "workspaceId", "incidentType", "status", "createdAt"],
        &["id", "workspaceId", "incidentType", "status", "createdAt", "resolutionNote"],
    )?;
    checked_schemas += 1;

    let user_profile = schema_def(defs, "UserProfile")?;
    assert_required_fields_and_props(
        user_profile,
        "UserProfile",
        &["userId", "email", "fullName", "status", "workspaces"],
    )?;
    checked_schemas += 1;

    let ws_summary = schema_def(defs, "WorkspaceSummary")?;
    assert_required_fields_and_props(
        ws_summary,
        "WorkspaceSummary",
        &[
            "workspaceId",
            "name",
            "timeZone",
            "defaultCurrency",
            "status",
            "role",
            "inventoryRead",
            "inventoryUse",
            "inventoryManage",
            "analyticsRead",
        ],
    )?;
    checked_schemas += 1;

    let ws_ctx = schema_def(defs, "WorkspaceContext")?;
    assert_required_fields_and_props(
        ws_ctx,
        "WorkspaceContext",
        &[
            "workspaceId",
            "name",
            "timeZone",
            "defaultCurrency",
            "status",
            "role",
            "permissions",
        ],
    )?;
    if ws_ctx.pointer("/properties/role/$ref").and_then(Value::as_str)
        != Some("#/$defs/WorkspaceRole")
    {
        return Err(ContractDriftError::SchemaMismatch {
            schema: "WorkspaceContext",
            detail: "role must reference #/$defs/WorkspaceRole",
        });
    }
    checked_schemas += 1;

    let snapshot = schema_def(defs, "SyncSnapshot")?;
    assert_required_fields_and_props(
        snapshot,
        "SyncSnapshot",
        &[
            "cursor",
            "generatedAt",
            "workspace",
            "locations",
            "categories",
            "suppliers",
            "items",
            "itemUoms",
            "stockBalances",
            "batches",
        ],
    )?;
    if snapshot.pointer("/properties/snapshotAt").is_some() {
        return Err(ContractDriftError::SchemaMismatch {
            schema: "SyncSnapshot",
            detail: "must use generatedAt rather than legacy snapshotAt",
        });
    }
    checked_schemas += 1;

    let changes = schema_def(defs, "SyncChangesResult")?;
    assert_required_fields_and_props(
        changes,
        "SyncChangesResult",
        &["cursor", "nextCursor", "hasMore", "changes"],
    )?;
    checked_schemas += 1;

    let receipt = schema_def(defs, "SyncOperationReceipt")?;
    assert_required_and_properties(
        receipt,
        "SyncOperationReceipt",
        &["operationId", "status"],
        &["operationId", "status", "cursor", "errorCode", "message", "details"],
    )?;
    if receipt.pointer("/properties/errorMessage").is_some() {
        return Err(ContractDriftError::SchemaMismatch {
            schema: "SyncOperationReceipt",
            detail: "must use message rather than legacy errorMessage",
        });
    }
    checked_schemas += 1;

    let decimal_coord = schema_def(defs, "DecimalCoord")?;
    if decimal_coord.get("type").and_then(Value::as_str) != Some("string")
        || decimal_coord
            .get("pattern")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(ContractDriftError::SchemaMismatch {
            schema: "DecimalCoord",
            detail: "must be a string schema with a non-empty pattern",
        });
    }
    checked_schemas += 1;

    let location = schema_def(defs, "Location")?;
    for ptr in ["/properties/mapX/$ref", "/properties/mapY/$ref"] {
        if location.pointer(ptr).and_then(Value::as_str) != Some("#/$defs/DecimalCoord") {
            return Err(ContractDriftError::SchemaMismatch {
                schema: "Location",
                detail: "mapX and mapY must reference #/$defs/DecimalCoord",
            });
        }
    }
    checked_schemas += 1;

    // Phase 2 domain schemas (Media, ResolveSyncConflict, Analytics, RBAC, Tokens, RFID).
    let media_asset = schema_def(defs, "MediaAsset")?;
    assert_required_fields_and_props(
        media_asset,
        "MediaAsset",
        &[
            "id",
            "workspaceId",
            "purpose",
            "mimeType",
            "byteSize",
            "status",
            "createdByUserId",
            "createdAt",
            "updatedAt",
        ],
    )?;
    checked_schemas += 1;

    let resolve_req = schema_def(defs, "ResolveSyncConflictRequest")?;
    assert_required_and_properties(
        resolve_req,
        "ResolveSyncConflictRequest",
        &["resolution"],
        &["resolution", "note", "replacementOperationId"],
    )?;
    checked_schemas += 1;

    let resolve_res = schema_def(defs, "ResolveSyncConflictResult")?;
    assert_required_fields_and_props(
        resolve_res,
        "ResolveSyncConflictResult",
        &[
            "operationId",
            "action",
            "status",
            "resolution",
            "resolvedByUserId",
            "resolvedAt",
            "pendingReviewCount",
        ],
    )?;
    checked_schemas += 1;

    let weekly_kpis = schema_def(defs, "WeeklyKPIs")?;
    assert_required_fields_and_props(
        weekly_kpis,
        "WeeklyKPIs",
        &[
            "currency",
            "daysOfInventoryOnHand",
            "categoryAStockoutPct",
            "deadStockCount",
            "deadStockValue",
            "gmroi",
            "costCoveragePct",
        ],
    )?;
    checked_schemas += 1;

    let abc = schema_def(defs, "ABCClassificationResult")?;
    assert_required_fields_and_props(
        abc,
        "ABCClassificationResult",
        &[
            "windowDays",
            "currency",
            "totalConsumptionValue",
            "totalSkus",
            "classACount",
            "classBCount",
            "classCCount",
            "items",
        ],
    )?;
    checked_schemas += 1;

    let replenishment = schema_def(defs, "ReplenishmentRecommendationsResponse")?;
    assert_required_fields_and_props(
        replenishment,
        "ReplenishmentRecommendationsResponse",
        &["items"],
    )?;
    checked_schemas += 1;

    let member = schema_def(defs, "Member")?;
    assert_required_fields_and_props(
        member,
        "Member",
        &[
            "id",
            "workspaceId",
            "userId",
            "email",
            "fullName",
            "userStatus",
            "role",
            "permissions",
            "status",
            "version",
            "createdAt",
            "updatedAt",
        ],
    )?;
    checked_schemas += 1;

    let created_token = schema_def(defs, "CreatedIntegrationToken")?;
    assert_required_fields_and_props(
        created_token,
        "CreatedIntegrationToken",
        &[
            "id",
            "workspaceId",
            "name",
            "tokenPrefix",
            "scopes",
            "status",
            "createdByUserId",
            "createdAt",
            "updatedAt",
            "token",
        ],
    )?;
    checked_schemas += 1;

    let rfid_tag = schema_def(defs, "RFIDTag")?;
    assert_required_fields_and_props(
        rfid_tag,
        "RFIDTag",
        &[
            "id",
            "workspaceId",
            "epc",
            "tagType",
            "targetType",
            "status",
            "assignedAt",
            "createdAt",
            "updatedAt",
            "version",
        ],
    )?;
    checked_schemas += 1;

    Ok((defs, checked_schemas))
}

fn validate_sync_operations_doc(
    doc: &Value,
    schema_defs: &serde_json::Map<String, Value>,
) -> Result<(usize, usize), ContractDriftError> {
    let limits = doc
        .get("batchLimits")
        .and_then(Value::as_object)
        .ok_or(ContractDriftError::MissingSchema("sync-operations.json#batchLimits"))?;
    for key in [
        "maxBatchOperations",
        "maxDeviceIdBytes",
        "defaultChangesLimit",
        "maxChangesLimit",
    ] {
        if !limits.get(key).and_then(Value::as_u64).is_some_and(|v| v > 0) {
            return Err(ContractDriftError::SchemaMismatch {
                schema: "batchLimits",
                detail: "all batch limit fields must be positive integers",
            });
        }
    }

    let operations = doc
        .get("operations")
        .and_then(Value::as_array)
        .ok_or(ContractDriftError::MissingSchema("sync-operations.json#operations"))?;
    let mut by_action: HashMap<&str, &serde_json::Map<String, Value>> =
        HashMap::with_capacity(operations.len());
    for op in operations {
        if let Some(obj) = op.as_object()
            && let Some(action) = obj.get("action").and_then(Value::as_str)
        {
            by_action.insert(action, obj);
        }
    }

    let mut checked_phase1 = 0usize;
    let mut checked_total = 0usize;

    for action in PHASE1_SYNC_BATCH_ACTIONS {
        let op = by_action
            .get(action)
            .ok_or(ContractDriftError::MissingSyncAction(action))?;
        if op.get("mode").and_then(Value::as_str) != Some("offline_and_online") {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected mode == offline_and_online",
            });
        }
        if op.get("implementedInPhase").and_then(Value::as_u64) != Some(1) {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected implementedInPhase == 1",
            });
        }
        if op.get("syncBatchSupported").and_then(Value::as_bool) != Some(true) {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected syncBatchSupported == true",
            });
        }
        let schema_ref = op
            .get("payloadSchemaRef")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix("schemas.json#/$defs/"))
            .ok_or(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected payloadSchemaRef targeting schemas.json#/$defs/<Def>",
            })?;
        if !schema_defs.contains_key(schema_ref) {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "payloadSchemaRef target missing from schemas.json $defs",
            });
        }
        checked_phase1 += 1;
        checked_total += 1;
    }

    for action in PHASE2_OFFLINE_SYNC_ACTIONS {
        let op = by_action
            .get(action)
            .ok_or(ContractDriftError::MissingSyncAction(action))?;
        if op.get("mode").and_then(Value::as_str) != Some("offline_and_online")
            || op.get("implementedInPhase").and_then(Value::as_u64) != Some(2)
            || op.get("syncBatchSupported").and_then(Value::as_bool) != Some(true)
        {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected offline_and_online Phase 2 action with syncBatchSupported == true",
            });
        }
        let schema_ref = op
            .get("payloadSchemaRef")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix("schemas.json#/$defs/"))
            .ok_or(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected payloadSchemaRef targeting schemas.json#/$defs/<Def>",
            })?;
        if !schema_defs.contains_key(schema_ref) {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "payloadSchemaRef target missing from schemas.json $defs",
            });
        }
        checked_total += 1;
    }

    for action in ONLINE_ONLY_ACTIONS {
        let op = by_action
            .get(action)
            .ok_or(ContractDriftError::MissingSyncAction(action))?;
        if op.get("mode").and_then(Value::as_str) != Some("online_only")
            || op.get("syncBatchSupported").and_then(Value::as_bool) != Some(false)
        {
            return Err(ContractDriftError::SyncActionMismatch {
                action,
                detail: "expected online_only action with syncBatchSupported == false",
            });
        }
        checked_total += 1;
    }

    Ok((checked_phase1, checked_total))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMBEDDED_OPENAPI: &str = include_str!("../../../contracts/api-v1/openapi.json");
    const EMBEDDED_SCHEMAS: &str = include_str!("../../../contracts/api-v1/schemas.json");
    const EMBEDDED_ERROR_CODES: &str = include_str!("../../../contracts/api-v1/error-codes.json");
    const EMBEDDED_SYNC_OPS: &str = include_str!("../../../contracts/api-v1/sync-operations.json");

    struct ParsedFixtures {
        openapi: Value,
        schemas: Value,
        error_codes: Value,
        sync_operations: Value,
    }

    impl ParsedFixtures {
        fn load() -> Self {
            Self {
                openapi: serde_json::from_str(EMBEDDED_OPENAPI).unwrap(),
                schemas: serde_json::from_str(EMBEDDED_SCHEMAS).unwrap(),
                error_codes: serde_json::from_str(EMBEDDED_ERROR_CODES).unwrap(),
                sync_operations: serde_json::from_str(EMBEDDED_SYNC_OPS).unwrap(),
            }
        }

        fn validate(&self) -> Result<ContractCheckReport, ContractDriftError> {
            let openapi = self.openapi.to_string();
            let schemas = self.schemas.to_string();
            let error_codes = self.error_codes.to_string();
            let sync_operations = self.sync_operations.to_string();
            validate_contract_bundle(ContractBundleRaw {
                openapi: &openapi,
                schemas: &schemas,
                error_codes: &error_codes,
                sync_operations: &sync_operations,
            })
        }
    }

    #[test]
    fn embedded_and_disk_vendored_contracts_validate_strictly() {
        let unique_codes: HashSet<&str> = all_expected_error_codes().collect();
        assert_eq!(unique_codes.len(), 13);

        let embedded_report = validate_contract_bundle(ContractBundleRaw {
            openapi: EMBEDDED_OPENAPI,
            schemas: EMBEDDED_SCHEMAS,
            error_codes: EMBEDDED_ERROR_CODES,
            sync_operations: EMBEDDED_SYNC_OPS,
        })
        .unwrap();
        assert_eq!(embedded_report.checked_paths, 59);
        assert_eq!(embedded_report.checked_error_codes, 13);
        assert_eq!(embedded_report.checked_schemas, 29);
        assert_eq!(embedded_report.checked_phase1_batch_actions, 10);
        assert_eq!(embedded_report.checked_total_actions, 26);

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let contracts_dir = manifest_dir.join("..").join("..").join("contracts").join("api-v1");
        assert!(
            contracts_dir.join("README.md").exists(),
            "contracts/api-v1/README.md must exist"
        );
        let disk_report = validate_vendored_contract_dir(&contracts_dir).unwrap();
        assert_eq!(disk_report, embedded_report);
    }

    #[test]
    fn detects_missing_or_forbidden_paths_and_workspace_header_drift() {
        let mut missing_cfg = ParsedFixtures::load();
        missing_cfg.openapi["paths"]
            .as_object_mut()
            .unwrap()
            .remove("/v1/auth/config");
        assert!(matches!(
            missing_cfg.validate().unwrap_err(),
            ContractDriftError::MissingPath {
                path: "/v1/auth/config",
                method: "get"
            }
        ));

        let mut missing_me = ParsedFixtures::load();
        missing_me.openapi["paths"]
            .as_object_mut()
            .unwrap()
            .remove("/v1/auth/me");
        assert!(matches!(
            missing_me.validate().unwrap_err(),
            ContractDriftError::MissingPath {
                path: "/v1/auth/me",
                method: "get"
            }
        ));

        let mut missing_login = ParsedFixtures::load();
        missing_login.openapi["paths"]
            .as_object_mut()
            .unwrap()
            .remove("/v1/auth/login");
        assert!(matches!(
            missing_login.validate().unwrap_err(),
            ContractDriftError::MissingPath {
                path: "/v1/auth/login",
                method: "post"
            }
        ));

        let mut missing_refresh = ParsedFixtures::load();
        missing_refresh.openapi["paths"]
            .as_object_mut()
            .unwrap()
            .remove("/v1/auth/refresh");
        assert!(matches!(
            missing_refresh.validate().unwrap_err(),
            ContractDriftError::MissingPath {
                path: "/v1/auth/refresh",
                method: "post"
            }
        ));

        let mut missing_logout = ParsedFixtures::load();
        missing_logout.openapi["paths"]
            .as_object_mut()
            .unwrap()
            .remove("/v1/auth/logout");
        assert!(matches!(
            missing_logout.validate().unwrap_err(),
            ContractDriftError::MissingPath {
                path: "/v1/auth/logout",
                method: "post"
            }
        ));

        let mut missing_categories = ParsedFixtures::load();
        missing_categories.openapi["paths"]
            .as_object_mut()
            .unwrap()
            .remove("/v1/categories");
        assert!(matches!(
            missing_categories.validate().unwrap_err(),
            ContractDriftError::MissingPath {
                path: "/v1/categories",
                method: "get"
            }
        ));

        let mut ws_no_header = ParsedFixtures::load();
        ws_no_header.openapi["paths"]["/v1/workspaces/current"]["get"]["parameters"] =
            serde_json::json!([]);
        assert!(matches!(
            ws_no_header.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "paths.workspace_header_required",
                ..
            }
        ));

        let mut me_with_header = ParsedFixtures::load();
        me_with_header.openapi["paths"]["/v1/auth/me"]["get"]["parameters"] =
            serde_json::json!([{ "$ref": "#/components/parameters/WorkspaceIDHeader" }]);
        assert!(matches!(
            me_with_header.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "paths.auth.parameters",
                ..
            }
        ));
    }

    #[test]
    fn detects_missing_error_codes_across_error_codes_schemas_and_openapi() {
        let mut missing_fallback = ParsedFixtures::load();
        missing_fallback.error_codes["fallbackCode"]["code"] = serde_json::json!("OTHER");
        assert!(matches!(
            missing_fallback.validate().unwrap_err(),
            ContractDriftError::MissingErrorCode {
                file: "error-codes.json",
                code: "INTERNAL_ERROR"
            }
        ));

        let mut missing_in_catalog = ParsedFixtures::load();
        missing_in_catalog.error_codes["codes"]
            .as_array_mut()
            .unwrap()
            .retain(|entry| entry.get("code").and_then(Value::as_str) != Some("INSUFFICIENT_STOCK"));
        assert!(matches!(
            missing_in_catalog.validate().unwrap_err(),
            ContractDriftError::MissingErrorCode {
                file: "error-codes.json",
                code: "INSUFFICIENT_STOCK"
            }
        ));

        let mut missing_in_schemas = ParsedFixtures::load();
        missing_in_schemas.schemas["$defs"]["ErrorCode"]["enum"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_str() != Some("INTERNAL_ERROR"));
        assert!(matches!(
            missing_in_schemas.validate().unwrap_err(),
            ContractDriftError::MissingErrorCode {
                file: "schemas.json",
                code: "INTERNAL_ERROR"
            }
        ));

        let mut missing_in_openapi = ParsedFixtures::load();
        missing_in_openapi.openapi["components"]["schemas"]["ErrorCode"]["enum"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_str() != Some("INSUFFICIENT_STOCK"));
        assert!(matches!(
            missing_in_openapi.validate().unwrap_err(),
            ContractDriftError::MissingErrorCode {
                file: "openapi.json",
                code: "INSUFFICIENT_STOCK"
            }
        ));
    }

    #[test]
    fn detects_schema_field_regressions_for_phase1_dtos() {
        let mut no_generated_at = ParsedFixtures::load();
        no_generated_at.schemas["$defs"]["SyncSnapshot"]["required"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_str() != Some("generatedAt"));
        assert!(matches!(
            no_generated_at.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "SyncSnapshot",
                ..
            }
        ));

        let mut no_next_cursor = ParsedFixtures::load();
        no_next_cursor.schemas["$defs"]["SyncChangesResult"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove("nextCursor");
        assert!(matches!(
            no_next_cursor.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "SyncChangesResult",
                ..
            }
        ));

        let mut no_receipt_message = ParsedFixtures::load();
        no_receipt_message.schemas["$defs"]["SyncOperationReceipt"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove("message");
        assert!(matches!(
            no_receipt_message.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "SyncOperationReceipt",
                ..
            }
        ));

        let mut bad_map_x = ParsedFixtures::load();
        bad_map_x.schemas["$defs"]["Location"]["properties"]["mapX"] =
            serde_json::json!({ "type": "number" });
        assert!(matches!(
            bad_map_x.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "Location",
                ..
            }
        ));

        let mut bad_decimal_coord = ParsedFixtures::load();
        bad_decimal_coord.schemas["$defs"]["DecimalCoord"]["type"] = serde_json::json!("number");
        assert!(matches!(
            bad_decimal_coord.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "DecimalCoord",
                ..
            }
        ));

        let mut no_integration_role = ParsedFixtures::load();
        no_integration_role.schemas["$defs"]["WorkspaceRole"]["enum"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_str() != Some("integration"));
        assert!(matches!(
            no_integration_role.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "WorkspaceRole",
                ..
            }
        ));

        let mut no_issuer_url = ParsedFixtures::load();
        no_issuer_url.schemas["$defs"]["AuthPublicConfig"]["required"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_str() != Some("issuerUrl"));
        assert!(matches!(
            no_issuer_url.validate().unwrap_err(),
            ContractDriftError::SchemaMismatch {
                schema: "AuthPublicConfig",
                ..
            }
        ));
    }

    #[test]
    fn detects_sync_operations_drift_and_incomplete_contract_dir() {
        let mut missing_batch_action = ParsedFixtures::load();
        missing_batch_action.sync_operations["operations"]
            .as_array_mut()
            .unwrap()
            .retain(|op| op.get("action").and_then(Value::as_str) != Some("RecordMovement"));
        assert!(matches!(
            missing_batch_action.validate().unwrap_err(),
            ContractDriftError::MissingSyncAction("RecordMovement")
        ));

        let mut disabled_batch_flag = ParsedFixtures::load();
        for op in disabled_batch_flag.sync_operations["operations"]
            .as_array_mut()
            .unwrap()
        {
            if op.get("action").and_then(Value::as_str) == Some("CreateLocation") {
                op["syncBatchSupported"] = serde_json::json!(false);
            }
        }
        assert!(matches!(
            disabled_batch_flag.validate().unwrap_err(),
            ContractDriftError::SyncActionMismatch {
                action: "CreateLocation",
                ..
            }
        ));

        let mut broken_schema_ref = ParsedFixtures::load();
        for op in broken_schema_ref.sync_operations["operations"]
            .as_array_mut()
            .unwrap()
        {
            if op.get("action").and_then(Value::as_str) == Some("CreateLocation") {
                op["payloadSchemaRef"] = serde_json::json!("schemas.json#/$defs/DoesNotExist");
            }
        }
        assert!(matches!(
            broken_schema_ref.validate().unwrap_err(),
            ContractDriftError::SyncActionMismatch {
                action: "CreateLocation",
                ..
            }
        ));

        let mut missing_online_only = ParsedFixtures::load();
        missing_online_only.sync_operations["operations"]
            .as_array_mut()
            .unwrap()
            .retain(|op| {
                op.get("action").and_then(Value::as_str) != Some("ResolveEscalatedSyncConflict")
            });
        assert!(matches!(
            missing_online_only.validate().unwrap_err(),
            ContractDriftError::MissingSyncAction("ResolveEscalatedSyncConflict")
        ));

        let empty_dir = std::env::temp_dir().join(format!(
            "magatzem-contract-check-missing-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&empty_dir);
        std::fs::create_dir_all(&empty_dir).unwrap();
        let err = validate_vendored_contract_dir(&empty_dir).unwrap_err();
        let _ = std::fs::remove_dir_all(&empty_dir);
        assert!(matches!(
            err,
            ContractDriftError::MissingContractFile("openapi.json")
        ));
    }
}
