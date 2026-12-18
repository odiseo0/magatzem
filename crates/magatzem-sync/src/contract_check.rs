//! Conformance validator for vendored `contracts/api-v1/` exported by `magatzem-api`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use magatzem_core::ApiErrorCode;
use thiserror::Error;

/// Complete v1 error code catalog defined in `docs/api-v1.md` §1.1.
pub const ALL_API_ERROR_CODES: [ApiErrorCode; 12] = [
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
];

/// Core REST/SSE paths required by Phase 2 (`docs/api-v1.md` §2.1, §2.2, §2.9).
pub const CORE_SYNC_API_PATHS: [&str; 10] = [
    "/v1/auth/login",
    "/v1/auth/refresh",
    "/v1/workspaces/current",
    "/v1/media/presign-upload",
    "/v1/media/{mediaId}/confirm",
    "/v1/media/{mediaId}/presign-download",
    "/v1/sync/snapshot",
    "/v1/sync/changes",
    "/v1/sync/operations",
    "/v1/sync/stream",
];

/// Offline-capable sync actions (`docs/api-v1.md` §3).
pub const OFFLINE_SYNC_ACTIONS: [&str; 19] = [
    "CreateLocation",
    "UpdateLocation",
    "CreateSupplier",
    "UpdateSupplier",
    "CreateItem",
    "UpdateItem",
    "UpsertItemUom",
    "ApplyStarterTemplate",
    "RecordMovement",
    "SubmitCycleCount",
    "QuarantineBatch",
    "ReleaseBatch",
    "CreateIncident",
    "ResolveIncident",
    "UpsertRestockOrder",
    "SendRestockOrder",
    "ReceiveRestockOrder",
    "RegisterRfidTag",
    "UpdateRfidTag",
];

/// Online-only administrative/reconciliation actions (`docs/api-v1.md` §3).
pub const ONLINE_ONLY_ACTIONS: [&str; 4] = [
    "SetMemberPermissions",
    "CreateIntegrationToken",
    "RevokeIntegrationToken",
    "ResolveEscalatedSyncConflict",
];

/// Drift or parsing error detected while validating a vendored `contracts/api-v1/` bundle.
#[derive(Debug, Error)]
pub enum ContractDriftError {
    #[error("failed to read vendored contract file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid OpenAPI JSON in vendored contract: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("missing expected v1 path in OpenAPI contract: {0}")]
    MissingPath(&'static str),
    #[error("missing expected schema definition in OpenAPI contract: {0}")]
    MissingSchema(&'static str),
    #[error("missing expected ApiErrorCode in OpenAPI contract: {0}")]
    MissingErrorCode(&'static str),
    #[error("missing expected sync action in OpenAPI contract: {0}")]
    MissingSyncAction(&'static str),
}

/// Summary counts produced by `validate_openapi_contract_json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContractCheckReport {
    pub checked_paths: usize,
    pub checked_error_codes: usize,
    pub checked_actions: usize,
}

/// Result of inspecting a vendored `contracts/api-v1/` directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VendoredContractStatus {
    AwaitingBackendExport,
    Verified {
        openapi_path: PathBuf,
        report: ContractCheckReport,
    },
}

/// Validates an OpenAPI JSON document against `magatzem-sync` v1 paths, error codes, and actions.
pub fn validate_openapi_contract_json(raw_json: &str) -> Result<ContractCheckReport, ContractDriftError> {
    let doc: serde_json::Value = serde_json::from_str(raw_json)?;
    let paths_obj = doc
        .get("paths")
        .and_then(serde_json::Value::as_object)
        .ok_or(ContractDriftError::MissingPath("/v1/sync/snapshot"))?;

    for required_path in CORE_SYNC_API_PATHS {
        if !paths_obj.contains_key(required_path) {
            return Err(ContractDriftError::MissingPath(required_path));
        }
    }

    let error_enum = doc
        .pointer("/components/schemas/ApiErrorCode/enum")
        .and_then(serde_json::Value::as_array)
        .ok_or(ContractDriftError::MissingSchema(
            "components.schemas.ApiErrorCode.enum",
        ))?;
    let present_codes: HashSet<&str> = error_enum
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let mut checked_error_codes = 0usize;
    for code in ALL_API_ERROR_CODES {
        let wire = code.as_str();
        if !present_codes.contains(wire) {
            return Err(ContractDriftError::MissingErrorCode(wire));
        }
        checked_error_codes += 1;
    }

    let action_enum = doc
        .pointer("/components/schemas/SyncAction/enum")
        .or_else(|| doc.pointer("/x-magatzem-sync-actions"))
        .and_then(serde_json::Value::as_array)
        .ok_or(ContractDriftError::MissingSchema(
            "components.schemas.SyncAction.enum",
        ))?;
    let present_actions: HashSet<&str> = action_enum
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let mut checked_actions = 0usize;
    for action in OFFLINE_SYNC_ACTIONS
        .iter()
        .chain(ONLINE_ONLY_ACTIONS.iter())
    {
        if !present_actions.contains(*action) {
            return Err(ContractDriftError::MissingSyncAction(action));
        }
        checked_actions += 1;
    }

    Ok(ContractCheckReport {
        checked_paths: CORE_SYNC_API_PATHS.len(),
        checked_error_codes,
        checked_actions,
    })
}

/// Checks `dir/openapi.json` if `magatzem-api` has exported it; otherwise reports awaiting export.
pub fn validate_vendored_contract_dir(dir: &Path) -> Result<VendoredContractStatus, ContractDriftError> {
    let openapi_path = dir.join("openapi.json");
    if !openapi_path.exists() {
        return Ok(VendoredContractStatus::AwaitingBackendExport);
    }

    let raw = std::fs::read_to_string(&openapi_path).map_err(|source| ContractDriftError::Io {
        path: openapi_path.clone(),
        source,
    })?;
    let report = validate_openapi_contract_json(&raw)?;
    Ok(VendoredContractStatus::Verified {
        openapi_path,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn sample_openapi_json() -> serde_json::Value {
        let mut paths = serde_json::Map::new();
        for p in CORE_SYNC_API_PATHS {
            paths.insert(p.to_string(), serde_json::json!({}));
        }
        let error_codes: Vec<&str> = ALL_API_ERROR_CODES.iter().map(|c| c.as_str()).collect();
        let actions: Vec<&str> = OFFLINE_SYNC_ACTIONS
            .iter()
            .chain(ONLINE_ONLY_ACTIONS.iter())
            .copied()
            .collect();

        serde_json::json!({
            "openapi": "3.1.0",
            "paths": paths,
            "components": {
                "schemas": {
                    "ApiErrorCode": {
                        "type": "string",
                        "enum": error_codes
                    },
                    "SyncAction": {
                        "type": "string",
                        "enum": actions
                    }
                }
            }
        })
    }

    #[test]
    fn repo_vendored_contract_dir_validates_or_awaits_backend_export() {
        let unique_codes: HashSet<&str> = ALL_API_ERROR_CODES.iter().map(|c| c.as_str()).collect();
        assert_eq!(unique_codes.len(), 12);

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let contracts_dir = manifest_dir.join("..").join("..").join("contracts").join("api-v1");
        assert!(
            contracts_dir.join("README.md").exists(),
            "contracts/api-v1/README.md must exist"
        );

        let status = validate_vendored_contract_dir(&contracts_dir).unwrap();
        assert_eq!(status, VendoredContractStatus::AwaitingBackendExport);
    }

    #[test]
    fn openapi_fixture_passes_and_detects_missing_path_code_or_action() {
        let valid = sample_openapi_json().to_string();
        let report = validate_openapi_contract_json(&valid).unwrap();
        assert_eq!(report.checked_paths, 10);
        assert_eq!(report.checked_error_codes, 12);
        assert_eq!(report.checked_actions, 23);

        let mut missing_path = sample_openapi_json();
        missing_path["paths"].as_object_mut().unwrap().remove("/v1/sync/stream");
        let err = validate_openapi_contract_json(&missing_path.to_string()).unwrap_err();
        assert!(matches!(err, ContractDriftError::MissingPath("/v1/sync/stream")));

        let mut missing_code = sample_openapi_json();
        missing_code["components"]["schemas"]["ApiErrorCode"]["enum"]
            .as_array_mut()
            .unwrap()
            .pop();
        let err = validate_openapi_contract_json(&missing_code.to_string()).unwrap_err();
        assert!(matches!(err, ContractDriftError::MissingErrorCode(_)));

        let mut missing_action = sample_openapi_json();
        missing_action["components"]["schemas"]["SyncAction"]["enum"]
            .as_array_mut()
            .unwrap()
            .pop();
        let err = validate_openapi_contract_json(&missing_action.to_string()).unwrap_err();
        assert!(matches!(
            err,
            ContractDriftError::MissingSyncAction("ResolveEscalatedSyncConflict")
        ));

        let mut missing_err_schema = sample_openapi_json();
        missing_err_schema["components"]["schemas"]
            .as_object_mut()
            .unwrap()
            .remove("ApiErrorCode");
        let err = validate_openapi_contract_json(&missing_err_schema.to_string()).unwrap_err();
        assert!(matches!(
            err,
            ContractDriftError::MissingSchema("components.schemas.ApiErrorCode.enum")
        ));

        let mut missing_action_schema = sample_openapi_json();
        missing_action_schema["components"]["schemas"]
            .as_object_mut()
            .unwrap()
            .remove("SyncAction");
        let err = validate_openapi_contract_json(&missing_action_schema.to_string()).unwrap_err();
        assert!(matches!(
            err,
            ContractDriftError::MissingSchema("components.schemas.SyncAction.enum")
        ));
    }
}
