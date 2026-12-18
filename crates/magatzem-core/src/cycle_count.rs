use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::{ApiErrorCode, ItemKind, MAX_BASE_QTY};

/// Resolution recorded on a `cycle_count_lines` entry (`docs/database-schema.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleCountResolution {
    Unchanged,
    Adjusted,
    PendingBatchIntake,
    Incident,
}

/// Validation errors for cycle-count inputs and deserialized payloads.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CycleCountError {
    #[error("system_qty_snapshot must be between 0 and {MAX_BASE_QTY}, got {value}")]
    InvalidSystemQty { value: i64 },
    #[error("counted_qty must be between 0 and {MAX_BASE_QTY}, got {value}")]
    InvalidCountedQty { value: i64 },
    #[error("inconsistent delta {delta} for system={system_qty_snapshot}, counted={counted_qty}")]
    InconsistentDelta {
        system_qty_snapshot: u32,
        counted_qty: u32,
        delta: i64,
    },
    #[error("invalid resolution {resolution:?} for delta {delta} and code {blocking_reason_code:?}")]
    InvalidResolutionState {
        resolution: CycleCountResolution,
        delta: i64,
        blocking_reason_code: Option<ApiErrorCode>,
    },
}

fn validate_non_negative_int32_qty(value: i64) -> Option<u32> {
    if value < 0 || value > i64::from(MAX_BASE_QTY) {
        None
    } else {
        u32::try_from(value).ok()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCycleCountEvaluation {
    system_qty_snapshot: i64,
    counted_qty: i64,
    delta: i64,
    resolution: CycleCountResolution,
    blocking_reason_code: Option<ApiErrorCode>,
}

/// Validated evaluation of a physical cycle-count line against the system snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawCycleCountEvaluation", rename_all = "camelCase")]
pub struct CycleCountEvaluation {
    system_qty_snapshot: u32,
    counted_qty: u32,
    delta: i64,
    resolution: CycleCountResolution,
    #[serde(skip_serializing_if = "Option::is_none")]
    blocking_reason_code: Option<ApiErrorCode>,
}

impl TryFrom<RawCycleCountEvaluation> for CycleCountEvaluation {
    type Error = CycleCountError;

    fn try_from(raw: RawCycleCountEvaluation) -> Result<Self, Self::Error> {
        let system = validate_non_negative_int32_qty(raw.system_qty_snapshot).ok_or(
            CycleCountError::InvalidSystemQty {
                value: raw.system_qty_snapshot,
            },
        )?;
        let counted = validate_non_negative_int32_qty(raw.counted_qty).ok_or(
            CycleCountError::InvalidCountedQty {
                value: raw.counted_qty,
            },
        )?;
        let expected_delta = i64::from(counted) - i64::from(system);
        if raw.delta != expected_delta {
            return Err(CycleCountError::InconsistentDelta {
                system_qty_snapshot: system,
                counted_qty: counted,
                delta: raw.delta,
            });
        }

        let valid_state = match raw.resolution {
            CycleCountResolution::Unchanged => {
                raw.delta == 0 && raw.blocking_reason_code.is_none()
            }
            CycleCountResolution::Adjusted => {
                raw.delta != 0 && raw.blocking_reason_code.is_none()
            }
            CycleCountResolution::PendingBatchIntake => {
                raw.delta > 0
                    && raw.blocking_reason_code
                        == Some(ApiErrorCode::BatchRequiredForPositiveAdjustment)
            }
            CycleCountResolution::Incident => raw.blocking_reason_code.is_none(),
        };
        if !valid_state {
            return Err(CycleCountError::InvalidResolutionState {
                resolution: raw.resolution,
                delta: raw.delta,
                blocking_reason_code: raw.blocking_reason_code,
            });
        }

        Ok(Self {
            system_qty_snapshot: system,
            counted_qty: counted,
            delta: raw.delta,
            resolution: raw.resolution,
            blocking_reason_code: raw.blocking_reason_code,
        })
    }
}

impl CycleCountEvaluation {
    /// Returns the system quantity snapshot at count start.
    #[must_use]
    pub const fn system_qty_snapshot(&self) -> u32 {
        self.system_qty_snapshot
    }

    /// Returns the physically counted quantity.
    #[must_use]
    pub const fn counted_qty(&self) -> u32 {
        self.counted_qty
    }

    /// Returns the signed adjustment delta (`counted - system`).
    #[must_use]
    pub const fn delta(&self) -> i64 {
        self.delta
    }

    /// Returns the resulting line resolution.
    #[must_use]
    pub const fn resolution(&self) -> CycleCountResolution {
        self.resolution
    }

    /// Returns the API blocking code when direct adjustment is prohibited.
    #[must_use]
    pub const fn blocking_reason_code(&self) -> Option<ApiErrorCode> {
        self.blocking_reason_code
    }

    /// Returns `true` when positive surplus on an expirable item requires batch/expiry intake.
    #[must_use]
    pub const fn requires_batch_intake(&self) -> bool {
        matches!(self.resolution, CycleCountResolution::PendingBatchIntake)
    }
}

/// Evaluates a cycle-count line and blocks blind positive adjustments on `expirable_consumable`.
pub fn evaluate_cycle_count_line(
    item_kind: ItemKind,
    system_qty_snapshot: i64,
    counted_qty: i64,
) -> Result<CycleCountEvaluation, CycleCountError> {
    let system = validate_non_negative_int32_qty(system_qty_snapshot).ok_or(
        CycleCountError::InvalidSystemQty {
            value: system_qty_snapshot,
        },
    )?;
    let counted = validate_non_negative_int32_qty(counted_qty).ok_or(
        CycleCountError::InvalidCountedQty { value: counted_qty },
    )?;

    let delta = i64::from(counted) - i64::from(system);
    let (resolution, blocking_reason_code) = if delta == 0 {
        (CycleCountResolution::Unchanged, None)
    } else if delta > 0 && item_kind == ItemKind::ExpirableConsumable {
        (
            CycleCountResolution::PendingBatchIntake,
            Some(ApiErrorCode::BatchRequiredForPositiveAdjustment),
        )
    } else {
        (CycleCountResolution::Adjusted, None)
    };

    Ok(CycleCountEvaluation {
        system_qty_snapshot: system,
        counted_qty: counted,
        delta,
        resolution,
        blocking_reason_code,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_unchanged_and_negative_deltas_across_all_item_kinds() {
        for kind in [
            ItemKind::Consumable,
            ItemKind::ExpirableConsumable,
            ItemKind::ReusableAsset,
        ] {
            let unchanged = evaluate_cycle_count_line(kind, 10, 10).unwrap();
            assert_eq!(unchanged.delta(), 0);
            assert_eq!(unchanged.resolution(), CycleCountResolution::Unchanged);
            assert!(!unchanged.requires_batch_intake());
            assert_eq!(unchanged.blocking_reason_code(), None);

            let shortage = evaluate_cycle_count_line(kind, 10, 7).unwrap();
            assert_eq!(shortage.delta(), -3);
            assert_eq!(shortage.resolution(), CycleCountResolution::Adjusted);
            assert!(!shortage.requires_batch_intake());
            assert_eq!(shortage.blocking_reason_code(), None);
        }
    }

    #[test]
    fn blocks_positive_surplus_without_batch_only_for_expirable_consumable() {
        for kind in [ItemKind::Consumable, ItemKind::ReusableAsset] {
            let surplus = evaluate_cycle_count_line(kind, 4, 6).unwrap();
            assert_eq!(surplus.delta(), 2);
            assert_eq!(surplus.resolution(), CycleCountResolution::Adjusted);
            assert!(!surplus.requires_batch_intake());
            assert_eq!(surplus.blocking_reason_code(), None);
        }

        let blocked = evaluate_cycle_count_line(ItemKind::ExpirableConsumable, 4, 6).unwrap();
        assert_eq!(blocked.delta(), 2);
        assert_eq!(blocked.resolution(), CycleCountResolution::PendingBatchIntake);
        assert!(blocked.requires_batch_intake());
        assert_eq!(
            blocked.blocking_reason_code(),
            Some(ApiErrorCode::BatchRequiredForPositiveAdjustment)
        );
    }

    #[test]
    fn rejects_negative_or_oversized_quantities_and_enforces_serde_invariants() {
        assert_eq!(
            evaluate_cycle_count_line(ItemKind::Consumable, -1, 0).unwrap_err(),
            CycleCountError::InvalidSystemQty { value: -1 }
        );
        assert_eq!(
            evaluate_cycle_count_line(ItemKind::Consumable, 5, -2).unwrap_err(),
            CycleCountError::InvalidCountedQty { value: -2 }
        );
        let over_max = i64::from(MAX_BASE_QTY) + 1;
        assert_eq!(
            evaluate_cycle_count_line(ItemKind::Consumable, 0, over_max).unwrap_err(),
            CycleCountError::InvalidCountedQty { value: over_max }
        );

        let unchanged = evaluate_cycle_count_line(ItemKind::Consumable, 5, 5).unwrap();
        let unchanged_json = serde_json::to_string(&unchanged).unwrap();
        assert_eq!(
            unchanged_json,
            r#"{"systemQtySnapshot":5,"countedQty":5,"delta":0,"resolution":"unchanged"}"#
        );
        assert_eq!(
            serde_json::from_str::<CycleCountEvaluation>(&unchanged_json).unwrap(),
            unchanged
        );

        assert_eq!(
            serde_json::to_string(&CycleCountResolution::Adjusted).unwrap(),
            "\"adjusted\""
        );
        assert_eq!(
            serde_json::to_string(&CycleCountResolution::Incident).unwrap(),
            "\"incident\""
        );

        let blocked = evaluate_cycle_count_line(ItemKind::ExpirableConsumable, 5, 8).unwrap();
        let blocked_json = serde_json::to_string(&blocked).unwrap();
        assert_eq!(
            blocked_json,
            r#"{"systemQtySnapshot":5,"countedQty":8,"delta":3,"resolution":"pending_batch_intake","blockingReasonCode":"BATCH_REQUIRED_FOR_POSITIVE_ADJUSTMENT"}"#
        );
        assert_eq!(
            serde_json::from_str::<CycleCountEvaluation>(&blocked_json).unwrap(),
            blocked
        );

        // Reject negative quantities (both system and counted), mismatched delta, and invalid states
        assert!(
            serde_json::from_str::<CycleCountEvaluation>(
                r#"{"systemQtySnapshot":-1,"countedQty":0,"delta":1,"resolution":"adjusted"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<CycleCountEvaluation>(
                r#"{"systemQtySnapshot":5,"countedQty":-1,"delta":-6,"resolution":"adjusted"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<CycleCountEvaluation>(
                r#"{"systemQtySnapshot":5,"countedQty":8,"delta":2,"resolution":"adjusted"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<CycleCountEvaluation>(
                r#"{"systemQtySnapshot":5,"countedQty":8,"delta":3,"resolution":"pending_batch_intake"}"#
            )
            .is_err()
        );
    }
}
