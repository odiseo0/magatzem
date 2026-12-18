use std::collections::HashSet;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::types::{BatchStatus, MAX_BASE_QTY};

/// Deterministic expiry band relative to the workspace's local civil date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExpiryBand {
    #[serde(rename = "expired")]
    Expired,
    #[serde(rename = "expiring_30d")]
    Expiring30d,
    #[serde(rename = "expiring_60d")]
    Expiring60d,
    #[serde(rename = "expiring_90d")]
    Expiring90d,
    #[serde(rename = "valid")]
    Valid,
}

/// Classifies an expiry date into deterministic windows (`<0`, `0..30`, `31..60`, `61..90`, `>90` days).
#[must_use]
pub fn classify_expiry_band(expires_at: NaiveDate, local_civil_date: NaiveDate) -> ExpiryBand {
    let days = (expires_at - local_civil_date).num_days();
    if days < 0 {
        ExpiryBand::Expired
    } else if days <= 30 {
        ExpiryBand::Expiring30d
    } else if days <= 60 {
        ExpiryBand::Expiring60d
    } else if days <= 90 {
        ExpiryBand::Expiring90d
    } else {
        ExpiryBand::Valid
    }
}

/// Errors returned by batch validation and automatic FEFO allocation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FefoError {
    #[error("FEFO deduction quantity must be > 0")]
    ZeroQuantityRequested,
    #[error("FEFO allocation qty_deducted must be > 0")]
    ZeroAllocationQuantity,
    #[error("quantity {value} exceeds PostgreSQL integer max ({MAX_BASE_QTY})")]
    QuantityExceedsInt32Max { value: u32 },
    #[error("duplicate batch id in FEFO input: {batch_id}")]
    DuplicateBatchId { batch_id: Uuid },
    #[error("invalid batch state {status:?} with qty_remaining {qty_remaining}")]
    InvalidBatchState {
        status: BatchStatus,
        qty_remaining: u32,
    },
    #[error("insufficient eligible FEFO stock: requested {requested}, available {available}")]
    InsufficientEligibleStock { requested: u32, available: u32 },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFefoBatch {
    id: Uuid,
    expires_at: NaiveDate,
    qty_remaining: u32,
    status: BatchStatus,
}

/// Validated candidate batch input enforcing `docs/database-schema.md` batch status and `int4` invariants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawFefoBatch", rename_all = "camelCase")]
pub struct FefoBatch {
    id: Uuid,
    expires_at: NaiveDate,
    qty_remaining: u32,
    status: BatchStatus,
}

impl TryFrom<RawFefoBatch> for FefoBatch {
    type Error = FefoError;

    fn try_from(raw: RawFefoBatch) -> Result<Self, Self::Error> {
        Self::new(raw.id, raw.expires_at, raw.qty_remaining, raw.status)
    }
}

impl FefoBatch {
    /// Constructs a validated batch enforcing `qty_remaining <= MAX_BASE_QTY` and:
    /// `(status == Depleted && qty == 0) || (status == Active && qty > 0) || status == Quarantined`.
    pub fn new(
        id: Uuid,
        expires_at: NaiveDate,
        qty_remaining: u32,
        status: BatchStatus,
    ) -> Result<Self, FefoError> {
        if qty_remaining > MAX_BASE_QTY {
            return Err(FefoError::QuantityExceedsInt32Max {
                value: qty_remaining,
            });
        }
        let valid = match status {
            BatchStatus::Active => qty_remaining > 0,
            BatchStatus::Depleted => qty_remaining == 0,
            BatchStatus::Quarantined => true,
        };
        if !valid {
            return Err(FefoError::InvalidBatchState {
                status,
                qty_remaining,
            });
        }
        Ok(Self {
            id,
            expires_at,
            qty_remaining,
            status,
        })
    }

    /// Returns the batch identifier.
    #[must_use]
    pub const fn id(self) -> Uuid {
        self.id
    }

    /// Returns the batch civil expiration date.
    #[must_use]
    pub const fn expires_at(self) -> NaiveDate {
        self.expires_at
    }

    /// Returns the remaining quantity in base units.
    #[must_use]
    pub const fn qty_remaining(self) -> u32 {
        self.qty_remaining
    }

    /// Returns the batch lifecycle status.
    #[must_use]
    pub const fn status(self) -> BatchStatus {
        self.status
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFefoAllocation {
    batch_id: Uuid,
    qty_deducted: u32,
    qty_after: u32,
}

/// Validated single batch deduction computed by automatic FEFO (`qty_deducted > 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawFefoAllocation", rename_all = "camelCase")]
pub struct FefoAllocation {
    batch_id: Uuid,
    qty_deducted: u32,
    qty_after: u32,
}

impl TryFrom<RawFefoAllocation> for FefoAllocation {
    type Error = FefoError;

    fn try_from(raw: RawFefoAllocation) -> Result<Self, Self::Error> {
        Self::new(raw.batch_id, raw.qty_deducted, raw.qty_after)
    }
}

impl FefoAllocation {
    /// Constructs a validated FEFO allocation enforcing `0 < qty_deducted <= MAX_BASE_QTY`.
    pub fn new(batch_id: Uuid, qty_deducted: u32, qty_after: u32) -> Result<Self, FefoError> {
        if qty_deducted == 0 {
            return Err(FefoError::ZeroAllocationQuantity);
        }
        if qty_deducted > MAX_BASE_QTY {
            return Err(FefoError::QuantityExceedsInt32Max {
                value: qty_deducted,
            });
        }
        if qty_after > MAX_BASE_QTY {
            return Err(FefoError::QuantityExceedsInt32Max { value: qty_after });
        }
        Ok(Self {
            batch_id,
            qty_deducted,
            qty_after,
        })
    }

    /// Returns the deducted batch ID.
    #[must_use]
    pub const fn batch_id(self) -> Uuid {
        self.batch_id
    }

    /// Returns the strictly positive deducted quantity.
    #[must_use]
    pub const fn qty_deducted(self) -> u32 {
        self.qty_deducted
    }

    /// Returns the remaining batch quantity after deduction.
    #[must_use]
    pub const fn qty_after(self) -> u32 {
        self.qty_after
    }
}

/// Allocates `requested_qty` across eligible active non-expired batches ordered `expires_at ASC, id ASC`.
pub fn allocate_fefo(
    batches: &[FefoBatch],
    requested_qty: u32,
    local_civil_date: NaiveDate,
) -> Result<Vec<FefoAllocation>, FefoError> {
    if requested_qty == 0 {
        return Err(FefoError::ZeroQuantityRequested);
    }
    if requested_qty > MAX_BASE_QTY {
        return Err(FefoError::QuantityExceedsInt32Max {
            value: requested_qty,
        });
    }

    let mut seen_ids = HashSet::with_capacity(batches.len());
    for batch in batches {
        if !seen_ids.insert(batch.id()) {
            return Err(FefoError::DuplicateBatchId {
                batch_id: batch.id(),
            });
        }
    }

    let mut eligible: Vec<FefoBatch> = batches
        .iter()
        .copied()
        .filter(|b| b.status() == BatchStatus::Active && b.expires_at() >= local_civil_date)
        .collect();

    eligible.sort_by_key(|b| (b.expires_at(), b.id()));

    let total_available: u64 = eligible.iter().map(|b| u64::from(b.qty_remaining())).sum();
    if total_available < u64::from(requested_qty) {
        return Err(FefoError::InsufficientEligibleStock {
            requested: requested_qty,
            available: u32::try_from(total_available).unwrap_or(MAX_BASE_QTY),
        });
    }

    let mut remaining = requested_qty;
    let mut allocations = Vec::new();
    for batch in eligible {
        if remaining == 0 {
            break;
        }
        let deducted = remaining.min(batch.qty_remaining());
        allocations.push(FefoAllocation::new(
            batch.id(),
            deducted,
            batch.qty_remaining() - deducted,
        )?);
        remaining -= deducted;
    }

    Ok(allocations)
}
