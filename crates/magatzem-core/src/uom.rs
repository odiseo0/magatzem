use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::MAX_BASE_QTY;

/// Errors returned by Multi-UOM factor validation and integer conversion.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UomError {
    #[error("factor_to_base must be in 1..={MAX_BASE_QTY}, got {factor_to_base}")]
    InvalidFactor { factor_to_base: u32 },
    #[error("quantity overflow converting {pack_qty} packs with factor {factor_to_base} (max {MAX_BASE_QTY})")]
    QuantityOverflow { pack_qty: u32, factor_to_base: u32 },
}

/// Strictly positive integer conversion factor (`1..=MAX_BASE_QTY`) from a UOM presentation to base units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct UomFactor(NonZeroU32);

impl UomFactor {
    /// Creates a validated UOM factor enforcing `1 <= factor_to_base <= MAX_BASE_QTY`.
    pub fn new(factor_to_base: u32) -> Result<Self, UomError> {
        if factor_to_base > MAX_BASE_QTY {
            return Err(UomError::InvalidFactor { factor_to_base });
        }
        NonZeroU32::new(factor_to_base)
            .map(Self)
            .ok_or(UomError::InvalidFactor { factor_to_base })
    }

    /// Returns the strictly positive factor as a `u32`.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl TryFrom<u32> for UomFactor {
    type Error = UomError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<UomFactor> for u32 {
    fn from(value: UomFactor) -> Self {
        value.0.get()
    }
}

/// Whole packs plus leftover base units for display and receiving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackBreakdown {
    pub packs: u32,
    pub remainder_base_units: u32,
}

/// Converts a quantity of packs into base units within `0..=MAX_BASE_QTY`.
pub fn to_base_units(pack_qty: u32, factor: UomFactor) -> Result<u32, UomError> {
    pack_qty
        .checked_mul(factor.get())
        .filter(|&qty| qty <= MAX_BASE_QTY)
        .ok_or(UomError::QuantityOverflow {
            pack_qty,
            factor_to_base: factor.get(),
        })
}

/// Decomposes a base-unit quantity into whole packs plus remainder base units.
#[must_use]
pub const fn from_base_units(base_qty: u32, factor: UomFactor) -> PackBreakdown {
    let f = factor.get();
    PackBreakdown {
        packs: base_qty / f,
        remainder_base_units: base_qty % f,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uom_factor_enforces_positive_int32_range_on_construct_and_deserialize() {
        assert_eq!(
            UomFactor::new(0).unwrap_err(),
            UomError::InvalidFactor { factor_to_base: 0 }
        );
        assert!(serde_json::from_str::<UomFactor>("0").is_err());

        assert_eq!(
            UomFactor::new(MAX_BASE_QTY + 1).unwrap_err(),
            UomError::InvalidFactor {
                factor_to_base: MAX_BASE_QTY + 1,
            }
        );
        assert!(serde_json::from_str::<UomFactor>(&(MAX_BASE_QTY + 1).to_string()).is_err());

        let factor = UomFactor::new(50).unwrap();
        assert_eq!(factor.get(), 50);
        assert_eq!(serde_json::to_string(&factor).unwrap(), "50");
        assert_eq!(serde_json::from_str::<UomFactor>("50").unwrap(), factor);
    }

    #[test]
    fn converts_packs_to_base_and_back_with_int32_overflow_protection() {
        let box_50 = UomFactor::new(50).unwrap();
        assert_eq!(to_base_units(0, box_50), Ok(0));
        assert_eq!(to_base_units(3, box_50), Ok(150));

        assert_eq!(
            to_base_units(MAX_BASE_QTY, UomFactor::new(2).unwrap()),
            Err(UomError::QuantityOverflow {
                pack_qty: MAX_BASE_QTY,
                factor_to_base: 2,
            })
        );

        let breakdown = from_base_units(127, box_50);
        assert_eq!(
            breakdown,
            PackBreakdown {
                packs: 2,
                remainder_base_units: 27,
            }
        );
        assert_eq!(
            to_base_units(breakdown.packs, box_50).unwrap() + breakdown.remainder_base_units,
            127
        );
        assert_eq!(
            serde_json::to_string(&breakdown).unwrap(),
            r#"{"packs":2,"remainderBaseUnits":27}"#
        );
    }
}
