use std::collections::BTreeMap;
use std::fmt::Write as _;

use uuid::Uuid;

use crate::types::CountingUnit;
use crate::uom::{UomFactor, from_base_units};

/// Fallback label when restock items have no preferred supplier assigned.
pub const UNASSIGNED_SUPPLIER_LABEL: &str = "Sin proveedor asignado";

/// Fallback label when a supplier ID exists without a non-empty supplier name.
pub const UNNAMED_SUPPLIER_LABEL: &str = "Proveedor sin nombre";

/// Display metadata for showing Multi-UOM pack breakdown in WhatsApp orders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UomPackDisplay {
    pub singular_label: String,
    pub plural_label: String,
    pub factor: UomFactor,
}

/// Normalized restock line owned by a `SupplierRestockGroup` without redundant supplier metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockOrderLine {
    pub sku: Option<String>,
    pub item_name: String,
    pub suggested_qty: u32,
    pub counting_unit: CountingUnit,
    pub pack_size_note: Option<String>,
    pub uom_pack: Option<UomPackDisplay>,
}

/// Input line associating a `RestockOrderLine` with its optional preferred supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockLineInput {
    pub supplier_id: Option<Uuid>,
    pub supplier_name: Option<String>,
    pub line: RestockOrderLine,
}

/// Restock lines grouped under a single preferred supplier (or unassigned bucket).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierRestockGroup {
    pub supplier_id: Option<Uuid>,
    pub supplier_name: String,
    pub lines: Vec<RestockOrderLine>,
}

struct SupplierBucket {
    candidate_names: Vec<String>,
    lines: Vec<RestockOrderLine>,
}

fn sanitize_single_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_non_empty(raw: Option<&str>) -> Option<String> {
    raw.map(sanitize_single_line).filter(|s| !s.is_empty())
}

fn format_pack_breakdown_note(
    qty: u32,
    counting_unit: CountingUnit,
    pack: &UomPackDisplay,
) -> Option<String> {
    let singular = clean_non_empty(Some(&pack.singular_label));
    let plural = clean_non_empty(Some(&pack.plural_label));
    let (singular_label, plural_label) = match (singular, plural) {
        (Some(s), Some(p)) => (s, p),
        (Some(s), None) => (s.clone(), s),
        (None, Some(p)) => (p.clone(), p),
        (None, None) => return None,
    };

    let breakdown = from_base_units(qty, pack.factor);
    if breakdown.packs == 0 {
        return None;
    }

    let pack_label = if breakdown.packs == 1 {
        singular_label
    } else {
        plural_label
    };

    if breakdown.remainder_base_units == 0 {
        Some(format!("{} {pack_label}", breakdown.packs))
    } else {
        Some(format!(
            "{} {pack_label} + {} {}",
            breakdown.packs,
            breakdown.remainder_base_units,
            format_counting_unit_es(counting_unit, breakdown.remainder_base_units),
        ))
    }
}

/// Groups restock lines with `suggested_qty > 0` and non-empty `item_name` by `supplier_id`.
///
/// Unassigned lines (`supplier_id == None`) are always placed last, and supplier name selection
/// is permutation-invariant across input order.
#[must_use]
pub fn group_restock_by_supplier(lines: &[RestockLineInput]) -> Vec<SupplierRestockGroup> {
    let mut buckets: BTreeMap<Option<Uuid>, SupplierBucket> = BTreeMap::new();

    for input in lines {
        if input.line.suggested_qty == 0 {
            continue;
        }
        let clean_name = sanitize_single_line(&input.line.item_name);
        if clean_name.is_empty() {
            continue;
        }

        let bucket = buckets
            .entry(input.supplier_id)
            .or_insert_with(|| SupplierBucket {
                candidate_names: Vec::new(),
                lines: Vec::new(),
            });

        if let Some(name) = clean_non_empty(input.supplier_name.as_deref()) {
            bucket.candidate_names.push(name);
        }

        let uom_pack = input.line.uom_pack.as_ref().and_then(|pack| {
            let singular = clean_non_empty(Some(&pack.singular_label));
            let plural = clean_non_empty(Some(&pack.plural_label));
            match (singular, plural) {
                (None, None) => None,
                (Some(s), Some(p)) => Some(UomPackDisplay {
                    singular_label: s,
                    plural_label: p,
                    factor: pack.factor,
                }),
                (Some(s), None) => Some(UomPackDisplay {
                    singular_label: s.clone(),
                    plural_label: s,
                    factor: pack.factor,
                }),
                (None, Some(p)) => Some(UomPackDisplay {
                    singular_label: p.clone(),
                    plural_label: p,
                    factor: pack.factor,
                }),
            }
        });

        bucket.lines.push(RestockOrderLine {
            sku: clean_non_empty(input.line.sku.as_deref()),
            item_name: clean_name,
            suggested_qty: input.line.suggested_qty,
            counting_unit: input.line.counting_unit,
            pack_size_note: clean_non_empty(input.line.pack_size_note.as_deref()),
            uom_pack,
        });
    }

    let mut groups: Vec<SupplierRestockGroup> = buckets
        .into_iter()
        .map(|(supplier_id, mut bucket)| {
            bucket.lines.sort_by_cached_key(|line| {
                (
                    line.item_name.to_lowercase(),
                    line.sku.as_deref().unwrap_or("").to_string(),
                    line.item_name.clone(),
                )
            });

            let resolved_name = bucket
                .candidate_names
                .into_iter()
                .min_by_key(|name| (name.to_lowercase(), name.clone()));

            let supplier_name = match (supplier_id, resolved_name) {
                (None, _) => UNASSIGNED_SUPPLIER_LABEL.to_string(),
                (Some(_), Some(name)) => name,
                (Some(_), None) => UNNAMED_SUPPLIER_LABEL.to_string(),
            };

            SupplierRestockGroup {
                supplier_id,
                supplier_name,
                lines: bucket.lines,
            }
        })
        .collect();

    groups.sort_by_cached_key(|g| {
        (
            g.supplier_id.is_none(),
            g.supplier_name.to_lowercase(),
            g.supplier_id,
        )
    });

    groups
}

/// Formats a `CountingUnit` in Spanish singular or plural for readable WhatsApp orders.
#[must_use]
pub const fn format_counting_unit_es(unit: CountingUnit, qty: u32) -> &'static str {
    let (singular, plural) = match unit {
        CountingUnit::Unit => ("unidad", "unidades"),
        CountingUnit::Box => ("caja", "cajas"),
        CountingUnit::Pack => ("paquete", "paquetes"),
        CountingUnit::Bottle => ("botella", "botellas"),
        CountingUnit::Roll => ("rollo", "rollos"),
        CountingUnit::Set => ("juego", "juegos"),
        CountingUnit::Kit => ("kit", "kits"),
        CountingUnit::Tray => ("bandeja", "bandejas"),
    };
    if qty == 1 { singular } else { plural }
}

/// Formats a supplier restock group as clean plain text ready to copy and send via WhatsApp.
#[must_use]
pub fn format_whatsapp_order(group: &SupplierRestockGroup, workspace_name: &str) -> String {
    let active_lines: Vec<(&RestockOrderLine, String)> = group
        .lines
        .iter()
        .filter(|line| line.suggested_qty > 0)
        .filter_map(|line| {
            let clean = sanitize_single_line(&line.item_name);
            (!clean.is_empty()).then_some((line, clean))
        })
        .collect();

    if active_lines.is_empty() {
        return String::new();
    }

    let mut out = String::new();
    let trimmed_ws = sanitize_single_line(workspace_name);
    if trimmed_ws.is_empty() {
        out.push_str("Pedido de reposición\n");
    } else {
        let _ = writeln!(out, "Pedido de reposición — {trimmed_ws}");
    }

    let supplier_label = match (group.supplier_id, sanitize_single_line(&group.supplier_name)) {
        (None, s) if s.is_empty() => UNASSIGNED_SUPPLIER_LABEL.to_string(),
        (Some(_), s) if s.is_empty() => UNNAMED_SUPPLIER_LABEL.to_string(),
        (_, s) => s,
    };
    let _ = writeln!(out, "Proveedor: {supplier_label}\n");

    for (line, item_name) in &active_lines {
        let _ = write!(out, "- {item_name}");
        if let Some(sku) = clean_non_empty(line.sku.as_deref()) {
            let _ = write!(out, " [SKU: {sku}]");
        }
        let unit = format_counting_unit_es(line.counting_unit, line.suggested_qty);
        let _ = write!(out, ": {} {unit}", line.suggested_qty);

        let pack_note = line
            .uom_pack
            .as_ref()
            .and_then(|pack| format_pack_breakdown_note(line.suggested_qty, line.counting_unit, pack))
            .or_else(|| clean_non_empty(line.pack_size_note.as_deref()));

        if let Some(note) = pack_note {
            let _ = write!(out, " ({note})");
        }
        out.push('\n');
    }

    out.trim_end_matches('\n').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(byte: u8) -> Uuid {
        Uuid::from_bytes([0, 0, 0, 0, 0, 0, 0x70, 0, 0x80, 0, 0, 0, 0, 0, 0, byte])
    }

    fn line(item_name: &str, suggested_qty: u32, counting_unit: CountingUnit) -> RestockOrderLine {
        RestockOrderLine {
            sku: None,
            item_name: item_name.into(),
            suggested_qty,
            counting_unit,
            pack_size_note: None,
            uom_pack: None,
        }
    }

    #[test]
    fn groups_deterministically_across_input_order_and_ignores_blank_or_zero_lines() {
        let sup_a = id(0x01);
        let sup_unnamed = id(0x03);

        let lines_order_1 = vec![
            RestockLineInput {
                supplier_id: None,
                supplier_name: None,
                line: line("Cinta aislante", 4, CountingUnit::Roll),
            },
            RestockLineInput {
                supplier_id: Some(id(0x02)),
                supplier_name: Some("Distribuidora Beta".into()),
                line: RestockOrderLine {
                    sku: Some("SKU-B1".into()),
                    ..line("Tornillo 3/8", 0, CountingUnit::Box)
                },
            },
            RestockLineInput {
                supplier_id: Some(id(0x02)),
                supplier_name: Some("Distribuidora Beta".into()),
                line: line("   \n  ", 5, CountingUnit::Unit),
            },
            RestockLineInput {
                supplier_id: Some(sup_unnamed),
                supplier_name: Some("   ".into()),
                line: line("Guante nitrilo", 3, CountingUnit::Pack),
            },
            RestockLineInput {
                supplier_id: Some(sup_a),
                supplier_name: Some("Zeta Alias".into()),
                line: RestockOrderLine {
                    sku: Some("AC-02".into()),
                    ..line("  Tuerca M8", 12, CountingUnit::Unit)
                },
            },
            RestockLineInput {
                supplier_id: Some(sup_a),
                supplier_name: Some("  Acero Norte  ".into()),
                line: RestockOrderLine {
                    sku: Some("AC-01".into()),
                    pack_size_note: Some("Caja x 100".into()),
                    ..line("Arandela M8", 1, CountingUnit::Box)
                },
            },
        ];

        let mut lines_order_2 = lines_order_1.clone();
        lines_order_2.reverse();

        let groups_1 = group_restock_by_supplier(&lines_order_1);
        let groups_2 = group_restock_by_supplier(&lines_order_2);
        assert_eq!(groups_1, groups_2);

        assert_eq!(groups_1.len(), 3);
        assert_eq!(groups_1[0].supplier_id, Some(sup_a));
        assert_eq!(groups_1[0].supplier_name, "Acero Norte");
        assert_eq!(groups_1[0].lines[0].item_name, "Arandela M8");
        assert_eq!(groups_1[0].lines[1].item_name, "Tuerca M8");

        assert_eq!(groups_1[1].supplier_id, Some(sup_unnamed));
        assert_eq!(groups_1[1].supplier_name, UNNAMED_SUPPLIER_LABEL);

        assert_eq!(groups_1[2].supplier_id, None);
        assert_eq!(groups_1[2].supplier_name, UNASSIGNED_SUPPLIER_LABEL);
    }

    #[test]
    fn formats_all_counting_units_in_spanish() {
        let cases = [
            (CountingUnit::Unit, "unidad", "unidades"),
            (CountingUnit::Box, "caja", "cajas"),
            (CountingUnit::Pack, "paquete", "paquetes"),
            (CountingUnit::Bottle, "botella", "botellas"),
            (CountingUnit::Roll, "rollo", "rollos"),
            (CountingUnit::Set, "juego", "juegos"),
            (CountingUnit::Kit, "kit", "kits"),
            (CountingUnit::Tray, "bandeja", "bandejas"),
        ];
        for (unit, singular, plural) in cases {
            assert_eq!(format_counting_unit_es(unit, 1), singular);
            assert_eq!(format_counting_unit_es(unit, 0), plural);
            assert_eq!(format_counting_unit_es(unit, 5), plural);
        }
    }

    #[test]
    fn formats_whatsapp_plain_text_and_uom_pack_edge_cases() {
        let empty = SupplierRestockGroup {
            supplier_id: None,
            supplier_name: String::new(),
            lines: Vec::new(),
        };
        assert_eq!(format_whatsapp_order(&empty, "Bodega Central"), "");

        let unassigned_blank_name = SupplierRestockGroup {
            supplier_id: None,
            supplier_name: "   ".into(),
            lines: vec![line("Cinta", 2, CountingUnit::Roll)],
        };
        assert!(
            format_whatsapp_order(&unassigned_blank_name, "   ")
                .starts_with("Pedido de reposición\nProveedor: Sin proveedor asignado\n")
        );

        let pack_50 = UomPackDisplay {
            singular_label: "caja máster".into(),
            plural_label: "cajas máster".into(),
            factor: UomFactor::new(50).unwrap(),
        };
        let blank_pack = UomPackDisplay {
            singular_label: "   ".into(),
            plural_label: "   ".into(),
            factor: UomFactor::new(50).unwrap(),
        };

        let group = SupplierRestockGroup {
            supplier_id: Some(id(0x01)),
            supplier_name: "Acero Norte".into(),
            lines: vec![
                RestockOrderLine {
                    sku: Some("AC-01".into()),
                    pack_size_note: Some("Caja x 100".into()),
                    ..line("Arandela M8", 1, CountingUnit::Box)
                },
                RestockOrderLine {
                    uom_pack: Some(pack_50.clone()),
                    ..line("Tornillo 3*8", 127, CountingUnit::Unit)
                },
                RestockOrderLine {
                    uom_pack: Some(pack_50.clone()),
                    ..line("Perno exacto", 100, CountingUnit::Unit)
                },
                RestockOrderLine {
                    uom_pack: Some(pack_50.clone()),
                    ..line("Perno unitario", 50, CountingUnit::Unit)
                },
                RestockOrderLine {
                    uom_pack: Some(pack_50),
                    pack_size_note: Some("Se vende por unidad".into()),
                    ..line("Menor al factor", 12, CountingUnit::Unit)
                },
                RestockOrderLine {
                    uom_pack: Some(blank_pack),
                    pack_size_note: Some("Nota respaldo".into()),
                    ..line("Etiqueta en blanco", 100, CountingUnit::Unit)
                },
            ],
        };

        let formatted = format_whatsapp_order(&group, "Bodega Central");
        let expected = "\
Pedido de reposición — Bodega Central
Proveedor: Acero Norte

- Arandela M8 [SKU: AC-01]: 1 caja (Caja x 100)
- Tornillo 3*8: 127 unidades (2 cajas máster + 27 unidades)
- Perno exacto: 100 unidades (2 cajas máster)
- Perno unitario: 50 unidades (1 caja máster)
- Menor al factor: 12 unidades (Se vende por unidad)
- Etiqueta en blanco: 100 unidades (Nota respaldo)";
        assert_eq!(formatted, expected);
    }
}
