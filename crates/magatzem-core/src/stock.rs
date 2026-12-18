use serde::{Deserialize, Serialize};

use crate::types::StockThresholds;

/// Derived stock traffic-light status independent of visual styling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockStatus {
    OutOfStock,
    LowStock,
    Ok,
}

/// Derives `out_of_stock | low_stock | ok` from current quantity and `min_stock`.
#[must_use]
pub const fn derive_stock_status(current_qty: u32, thresholds: StockThresholds) -> StockStatus {
    if current_qty == 0 {
        StockStatus::OutOfStock
    } else if current_qty <= thresholds.min_stock() {
        StockStatus::LowStock
    } else {
        StockStatus::Ok
    }
}

/// Computes suggested replenishment quantity: `max(par_level - current_qty, 0)`.
#[must_use]
pub const fn suggested_restock_qty(current_qty: u32, thresholds: StockThresholds) -> u32 {
    thresholds.par_level().saturating_sub(current_qty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MAX_BASE_QTY;

    #[test]
    fn derives_stock_status_including_zero_min_stock_boundary() {
        let zero_min = StockThresholds::new(0, 5).unwrap();
        assert_eq!(derive_stock_status(0, zero_min), StockStatus::OutOfStock);
        assert_eq!(derive_stock_status(1, zero_min), StockStatus::Ok);

        let min_five = StockThresholds::new(5, 12).unwrap();
        assert_eq!(derive_stock_status(0, min_five), StockStatus::OutOfStock);
        assert_eq!(derive_stock_status(1, min_five), StockStatus::LowStock);
        assert_eq!(derive_stock_status(5, min_five), StockStatus::LowStock);
        assert_eq!(derive_stock_status(6, min_five), StockStatus::Ok);
    }

    #[test]
    fn computes_suggested_restock_without_underflow_or_overflow() {
        let thresholds = StockThresholds::new(5, 12).unwrap();
        assert_eq!(suggested_restock_qty(0, thresholds), 12);
        assert_eq!(suggested_restock_qty(5, thresholds), 7);
        assert_eq!(suggested_restock_qty(12, thresholds), 0);
        assert_eq!(suggested_restock_qty(25, thresholds), 0);
        assert_eq!(suggested_restock_qty(u32::MAX, thresholds), 0);

        let max_thresholds = StockThresholds::new(MAX_BASE_QTY, MAX_BASE_QTY).unwrap();
        assert_eq!(suggested_restock_qty(0, max_thresholds), MAX_BASE_QTY);
    }

    #[test]
    fn serializes_stock_status_as_snake_case() {
        assert_eq!(
            serde_json::to_string(&StockStatus::OutOfStock).unwrap(),
            "\"out_of_stock\""
        );
        assert_eq!(
            serde_json::to_string(&StockStatus::LowStock).unwrap(),
            "\"low_stock\""
        );
        assert_eq!(serde_json::to_string(&StockStatus::Ok).unwrap(), "\"ok\"");
    }
}
