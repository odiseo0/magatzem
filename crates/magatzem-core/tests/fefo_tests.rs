use chrono::NaiveDate;
use magatzem_core::{
    BatchStatus, ExpiryBand, FefoAllocation, FefoBatch, FefoError, MAX_BASE_QTY, allocate_fefo,
    classify_expiry_band,
};
use uuid::Uuid;

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

fn id(byte: u8) -> Uuid {
    Uuid::from_bytes([0, 0, 0, 0, 0, 0, 0x70, 0, 0x80, 0, 0, 0, 0, 0, 0, byte])
}

#[test]
fn classifies_expiry_bands_at_exact_day_boundaries_and_wire_names() {
    let today = d(2026, 12, 17);

    let cases = [
        (d(2026, 12, 16), ExpiryBand::Expired, "\"expired\""),
        (today, ExpiryBand::Expiring30d, "\"expiring_30d\""),
        (d(2027, 1, 16), ExpiryBand::Expiring30d, "\"expiring_30d\""),
        (d(2027, 1, 17), ExpiryBand::Expiring60d, "\"expiring_60d\""),
        (d(2027, 2, 15), ExpiryBand::Expiring60d, "\"expiring_60d\""),
        (d(2027, 2, 16), ExpiryBand::Expiring90d, "\"expiring_90d\""),
        (d(2027, 3, 17), ExpiryBand::Expiring90d, "\"expiring_90d\""),
        (d(2027, 3, 18), ExpiryBand::Valid, "\"valid\""),
    ];

    for (expires_at, expected_band, expected_json) in cases {
        let band = classify_expiry_band(expires_at, today);
        assert_eq!(band, expected_band, "for expiry date {expires_at}");
        assert_eq!(serde_json::to_string(&band).unwrap(), expected_json);
    }
}

#[test]
fn allocates_fefo_across_multiple_batches_with_id_tie_breaker() {
    let today = d(2026, 12, 17);
    let batch_late = FefoBatch::new(id(0x01), d(2027, 2, 1), 10, BatchStatus::Active).unwrap();
    let batch_same_day_higher_id =
        FefoBatch::new(id(0x20), d(2027, 1, 10), 4, BatchStatus::Active).unwrap();
    let batch_same_day_lower_id =
        FefoBatch::new(id(0x10), d(2027, 1, 10), 3, BatchStatus::Active).unwrap();

    let allocations = allocate_fefo(
        &[batch_late, batch_same_day_higher_id, batch_same_day_lower_id],
        8,
        today,
    )
    .unwrap();

    assert_eq!(
        allocations,
        vec![
            FefoAllocation::new(id(0x10), 3, 0).unwrap(),
            FefoAllocation::new(id(0x20), 4, 0).unwrap(),
            FefoAllocation::new(id(0x01), 1, 9).unwrap(),
        ]
    );
}

#[test]
fn fefo_excludes_expired_quarantined_and_depleted_batches() {
    let today = d(2026, 12, 17);
    let batches = [
        FefoBatch::new(id(1), d(2026, 12, 16), 10, BatchStatus::Active).unwrap(),
        FefoBatch::new(id(2), d(2027, 1, 5), 10, BatchStatus::Quarantined).unwrap(),
        FefoBatch::new(id(3), d(2027, 1, 5), 0, BatchStatus::Depleted).unwrap(),
        FefoBatch::new(id(4), d(2027, 1, 5), 0, BatchStatus::Quarantined).unwrap(),
        FefoBatch::new(id(5), today, 2, BatchStatus::Active).unwrap(),
    ];

    let ok = allocate_fefo(&batches, 2, today).unwrap();
    assert_eq!(ok, vec![FefoAllocation::new(id(5), 2, 0).unwrap()]);

    let err = allocate_fefo(&batches, 3, today).unwrap_err();
    assert_eq!(
        err,
        FefoError::InsufficientEligibleStock {
            requested: 3,
            available: 2,
        }
    );
}

#[test]
fn fefo_rejects_duplicate_ids_invalid_states_and_zero_or_int32_overflow_allocations() {
    let today = d(2026, 12, 17);

    // Invalid batch states rejected both in constructor and Deserialize
    assert_eq!(
        FefoBatch::new(id(1), today, 0, BatchStatus::Active).unwrap_err(),
        FefoError::InvalidBatchState {
            status: BatchStatus::Active,
            qty_remaining: 0,
        }
    );
    assert_eq!(
        FefoBatch::new(id(1), today, 5, BatchStatus::Depleted).unwrap_err(),
        FefoError::InvalidBatchState {
            status: BatchStatus::Depleted,
            qty_remaining: 5,
        }
    );
    assert_eq!(
        FefoBatch::new(id(1), today, MAX_BASE_QTY + 1, BatchStatus::Active).unwrap_err(),
        FefoError::QuantityExceedsInt32Max {
            value: MAX_BASE_QTY + 1,
        }
    );

    let invalid_active_json = r#"{"id":"00000000-0000-7000-8000-000000000001","expiresAt":"2027-01-01","qtyRemaining":0,"status":"active"}"#;
    assert!(serde_json::from_str::<FefoBatch>(invalid_active_json).is_err());

    let invalid_depleted_json = r#"{"id":"00000000-0000-7000-8000-000000000001","expiresAt":"2027-01-01","qtyRemaining":2,"status":"depleted"}"#;
    assert!(serde_json::from_str::<FefoBatch>(invalid_depleted_json).is_err());

    // FefoAllocation rejects qty_deducted == 0 and > MAX_BASE_QTY in constructor and Deserialize
    assert_eq!(
        FefoAllocation::new(id(1), 0, 5).unwrap_err(),
        FefoError::ZeroAllocationQuantity
    );
    let zero_alloc_json =
        r#"{"batchId":"00000000-0000-7000-8000-000000000001","qtyDeducted":0,"qtyAfter":5}"#;
    assert!(serde_json::from_str::<FefoAllocation>(zero_alloc_json).is_err());

    let valid_alloc = FefoAllocation::new(id(1), 3, 2).unwrap();
    let alloc_json = serde_json::to_string(&valid_alloc).unwrap();
    assert_eq!(
        serde_json::from_str::<FefoAllocation>(&alloc_json).unwrap(),
        valid_alloc
    );

    // Duplicate IDs rejected before double-counting
    let dup_a = FefoBatch::new(id(9), today, 5, BatchStatus::Active).unwrap();
    let dup_b = FefoBatch::new(id(9), d(2027, 1, 1), 5, BatchStatus::Active).unwrap();
    assert_eq!(
        allocate_fefo(&[dup_a, dup_b], 6, today).unwrap_err(),
        FefoError::DuplicateBatchId { batch_id: id(9) }
    );
}

#[test]
fn fefo_rejects_zero_or_oversized_qty_and_handles_max_base_totals_without_overflow() {
    let today = d(2026, 12, 17);
    assert_eq!(
        allocate_fefo(&[], 0, today).unwrap_err(),
        FefoError::ZeroQuantityRequested
    );
    assert_eq!(
        allocate_fefo(&[], MAX_BASE_QTY + 1, today).unwrap_err(),
        FefoError::QuantityExceedsInt32Max {
            value: MAX_BASE_QTY + 1,
        }
    );

    let huge = [
        FefoBatch::new(id(1), today, MAX_BASE_QTY, BatchStatus::Active).unwrap(),
        FefoBatch::new(id(2), d(2027, 1, 1), 10, BatchStatus::Active).unwrap(),
    ];
    let allocations = allocate_fefo(&huge, MAX_BASE_QTY, today).unwrap();
    assert_eq!(allocations.len(), 1);
    assert_eq!(allocations[0].qty_deducted(), MAX_BASE_QTY);
    assert_eq!(allocations[0].qty_after(), 0);
}
